// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

mod bootstrap;
mod config;
mod dev_home;
mod headless;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod malloc_arenas;
mod proc_name;
mod sagas;
mod server;
#[cfg(target_os = "windows")]
mod srv_ipc;
mod system_drive;
mod tray_helper;
mod drone;
mod messaging;
mod open_cli;
mod pack_cli;
mod channel_import_cli;
mod vault_key_cli;
mod account_cli;
mod update_cli;
mod update_offline;
#[cfg(windows)]
mod crash_monitor;

/// The system allocator with counters in front of it, so the `srv memory` log line can say how much
/// of what the process has committed is in use (`backend::mem_census::alloc`).
#[global_allocator]
static ALLOCATOR: agentmux_srv_core::backend::mem_census::alloc::CountingAlloc = agentmux_srv_core::backend::mem_census::alloc::CountingAlloc;

use agentmux_srv_core::{agents, ambient, backend, boot_timing, broker, channel_import, connectivity, event_log, http_client, identity, migrations, muxbus, persist, persist_subscriber, reducer, registry, srv_info, state, util};
use server::build_routers;

#[cfg(test)]
use agentmux_srv_core::test_support;

#[cfg(test)]
mod data_env_tests;
// `agentmux status`'s copy of the presence rule, compiled here to be held to the server's.
#[cfg(test)]
#[allow(dead_code)]
#[path = "agentmux_cli/reach.rs"]
mod reach_cli;
#[cfg(test)]
mod own_folder_test_init;
#[cfg(test)]
mod reach_rule_tests;
#[cfg(test)]
mod tls_test_init;

fn main() {
    // Before anything is spawned or any thread exists: the launcher's secrets leave
    // the environment, so no child inherits them and /proc/<pid>/environ shows none.
    agentmux_common::secret_env::stash_startup_secrets();
    agentmux_common::tls_provider::install_ring_provider(); // reqwest 0.13 builds no client without it
    // A bare environment has no SystemDrive, and the Windows shell then makes a
    // folder named "%SystemDrive%" in the current directory (#2524).
    system_drive::ensure();
    // Linux (glibc): cap malloc arenas before any thread exists, so the runtime's
    // workers below share them (malloc_arenas.rs).
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    malloc_arenas::apply();
    // What a bare `#[tokio::main]` expands to (tokio-macros 2.7: the multi-thread
    // flavor, `enable_all`, no worker count, thread name or other setting, and the
    // same panic message), built by hand so the call above runs first: the runtime
    // starts its worker threads when it is built. This is on EVERY platform. The one
    // addition is a note of which threads are the workers (`thread_roles`), which
    // changes nothing about the runtime.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .on_thread_start(backend::thread_roles::thread_started)
        .build()
        .expect("Failed building the Runtime");
    backend::thread_roles::settle(runtime.metrics().num_workers());
    runtime.block_on(app_main());
    // Unlike the bare macro, the end does not wait for ever (bootstrap/runtime_end.rs).
    bootstrap::end_runtime(runtime);
}

/// Runs the document-reading or file-icon child srv was started as, and exits; returns when
/// this is an ordinary start.
fn exit_if_helper_child() {
    // -2. Document reading child: srv re-runs itself to parse one attached
    //     document (PDF, Word, Excel, PowerPoint, ODF, RTF) out of process,
    //     since parsers can crash, recurse or run long on hostile input and
    //     the parent kills the child at its deadline
    //     (SPEC_AGENT_PANE_FILE_ATTACHMENTS_2026_09_26.md §6). Nothing else
    //     may start in this mode.
    {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some(backend::attachments::extract::CHILD_ARG) {
            proc_name::set(proc_name::DOC_CHILD);
            std::process::exit(backend::attachments::extract::run_child(&args[2..]));
        }
    }
    // -2b. File icon child: srv re-runs itself to ask the operating system for a file type's
    //      icon, since the shell loads third-party code that can hang or crash; the parent
    //      kills it at its deadline (SPEC_FILES_SYSTEM_FILE_ICONS_2026_10_27.md §4.2).
    {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some(backend::file_icons::CHILD_ARG) {
            proc_name::set(proc_name::ICON_CHILD);
            std::process::exit(backend::file_icons::child::run_child());
        }
    }
    // -2c. The guard of a desktop takeover: a process of its own, so that its input
    //      hooks and overlays die together (SPEC_DESKTOP_TAKEOVER_2026_12_31.md §4.1).
    {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some(agentmux_takeover::CHILD_ARG) {
            std::process::exit(agentmux_takeover::run_guard());
        }
    }
}

/// Prepares the process for headless or launcher-owned running; true when headless.
fn prepare_process_mode() -> bool {
    dev_home::refuse_or_continue(); // a dev build by hand has no isolated home; before the first write (headless: its key file)
    // The kind is decided here, once, from how srv was launched; a request that contradicts itself is refused.
    let kind = match headless::launch_kind() {
        Ok(kind) => kind,
        Err(e) => {
            eprintln!("agentmux-srv: {e}");
            std::process::exit(1);
        }
    };
    agentmux_common::server_kind::set(kind);
    let headless = kind.is_hostless();
    if agentmux_common::process_hardening::deny_memory_access() && cfg!(windows) && !agentmux_common::process_restrictions::apply() {
        eprintln!("agentmux-srv: Windows refused at least one process mitigation policy; the Vault key service reads these back and will not hand this process the key");
    }
    if headless {
        match headless::prepare_env() {
            Ok(Some(key_file)) => eprintln!("agentmux-srv --headless: auth key written to {}", key_file.display()),
            Ok(None) => {}
            Err(e) => {
                eprintln!("agentmux-srv --headless: {e}");
                std::process::exit(1);
            }
        }
    } else {
        bootstrap::install_process_watchers();
        // An isolated test or dev instance never touches the person's keychain.
        if let Err(e) = crate::identity::secret_store::isolate_for_home_override() {
            eprintln!("agentmux-srv: {e}");
            std::process::exit(1);
        }
    }
    headless
}

async fn app_main() {
    exit_if_helper_child();
    // `agentmux-srv open` is a client of a running headless srv: it starts nothing of srv's own.
    open_cli::exit_if_requested().await;
    server::streamed_browser::exit_if_browser_host().await; // --streamed-browser-host: one person's browser, nothing else
    // -1. Crash monitor branch — must be checked before any other initialization.
    if bootstrap::maybe_run_crash_monitor() {
        return;
    }
    // Linux: a stable name for ps/top instead of the versioned file name's
    // first 15 bytes. This runs on the main thread (tokio's block_on).
    proc_name::set(proc_name::MAIN);

    // Before anything changes the environment (srv_info.rs).
    srv_info::capture_home_dir();

    // 0. Headless (no launcher/host): prepare the env the launcher would have
    //    provided, and don't tie srv's life to a parent or stdin. Otherwise start
    //    the parent process watcher BEFORE tokio runtime does real work
    //    (Linux/macOS only). docs/specs/SPEC_SRV_HEADLESS_MODE_2026_09_26.md.
    let headless = prepare_process_mode();

    // 0b. Attach out-of-process crash dump handler (Windows only).
    //     _crash_guard must stay alive — dropping it uninstalls the VEH handler.
    #[cfg(windows)]
    let _crash_guard = bootstrap::install_crash_guard();

    // 0c. Anchor the uptime clock before anything else can take time. Must be
    //     neither a wall-clock stamp (moves backwards on a clock step) nor an
    //     `Instant` (stops while suspended) — see `suspend_aware_now_ms` in
    //     `backend::sysinfo` for both bugs and the per-platform sources.
    backend::sysinfo::mark_process_start();

    // 1. Init tracing (stderr + rolling file)
    let _log_guard = bootstrap::init_logging();
    // The external host key registered by `prepare_process_mode`, if any: its fingerprint, now that there is a log to say it in.
    server::external_host::log_registered();

    // 1'. Count every panic from here on (`backend::panic_watch`): the log keeps its lines, and the status bar, `/health` and the
    //     agents hear of a storm (2026-11-15: 30,000 panics in two hours, and nothing said so).
    backend::panic_watch::install_hook();

    // 1a'. What the machine's certificates allow: with none, https requests fail and the log says so here, once
    //      (http_client.rs); the server starts and runs either way.
    http_client::no_system_certs();

    // 1a. Start the boot-path stopwatch. Logged as one summary line at
    //     ESTART below — see `boot_timing`'s module doc for why these numbers
    //     go to the log rather than the splash.
    boot_timing::init();

    // 1b. Direct-launch PATH fallback.
    bootstrap::enrich_path();

    // 2. Parse CLI args and build config (dispatches `migrate` subcommand internally).
    let config = bootstrap::load_config();
    let version = config.version.to_string();
    let build_time = config.build_time.to_string();

    let (stores, bg) = bootstrap::open_stores_and_background(&config, &version, &build_time);

    // 5. Bind TCP listeners, bring up LAN discovery / LSP supervisor / process tracker.
    let net = boot_timing::time_async(
        "bind_listeners_and_network",
        bootstrap::bind_listeners_and_network(&config, &bg.event_bus, &bg.broker, &version),
    )
    .await;

    // Phase E.2 — srv reducer plumbing (state, event bus, event log, persist subscriber).
    let reducer = bootstrap::spawn_reducer_plumbing(&stores.mstore, &bg.event_bus, &bg.subagent_watcher).await;

    let state = bootstrap::build_app_state(&config, version.clone(), stores, bg, &net, &reducer);

    bootstrap::install_state_hooks(&state);
    server::pack_handlers::settle_at_start(&state);
    bootstrap::start_job_ledger_and_cron(&state).await;
    bootstrap::resume_unresolved_sagas(&state).await;
    bootstrap::announce_ready(&state, &net, &reducer, &config, &version, &build_time);

    let viewer_router = server::build_viewer_router(state.clone());
    bootstrap::spawn_state_services(&state);
    bootstrap::publish_instance_record(&state);
    // A headless srv that serves its own UI signs a browser in on its web port.
    server::local_session_routes::enable(net.web_addr.port());
    let routers = build_routers(state.clone());
    backend::container::listener::set_router(routers.container);
    let router = routers.full;

    bootstrap::attach_listeners(&state, &net, routers.lan, viewer_router);

    // 8 & 9. Spawn stdin watch thread + SIGINT/SIGTERM handler (graceful shutdown).
    let stdin_token = bootstrap::install_shutdown_handlers(!headless);
    bootstrap::register_shutdown(&stdin_token, net.web_addr.port());

    bootstrap::spawn_serving_loops(&state, &stdin_token);
    tray_helper::start_headless(net.web_addr.port(), &config, &version);
    bootstrap::serve_until_shutdown(net.web_listener, net.ws_listener, router, &stdin_token).await;
    tray_helper::stop();
    bootstrap::shut_down(&state, &net.lan_discovery).await;
}

// This test binary must hold this checkout's code, not another clone's from
// a shared target directory (`agentmux_common::checkout`).
#[cfg(test)]
agentmux_common::checkout_guard!(agentmux_remote::CHECKOUT_DIR, agentmux_procstats::CHECKOUT_DIR);
