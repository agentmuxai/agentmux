// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use crate::host_spawn::{spawn_host_unix, terminate_child_gracefully};
use crate::logging::log;
use crate::second_instance::bind_socket_with_recovery;
use crate::supervisor::srv_exit::{respawn_srv, signal_name, srv_exit_action, Srv, SrvAction};
use crate::supervisor::{HOST_RESTART_BUDGET, HOST_RESTART_WINDOW};
use crate::{
    event_log, hash, host_pipe, ipc, mem_supervisor, srv_spawner, startup_events, state, tray,
};

/// Await the next delivery of a Unix signal, or never resolve if the
/// signal stream couldn't be installed. Lets `run_unix`'s `select!`
/// treat an absent handler as "this branch is dormant" rather than
/// special-casing `Option` at every poll.
#[cfg(not(target_os = "windows"))]
async fn next_signal(s: &mut Option<tokio::signal::unix::Signal>) {
    match s {
        Some(sig) => {
            sig.recv().await;
        }
        None => std::future::pending::<()>().await,
    }
}

/// Unix (macOS/Linux) main flow: resolve paths → bind launcher IPC
/// socket (single-instance signal) → set up reducer / event log / saga
/// coordinator / IPC server → spawn srv → spawn host with srv endpoints
/// AND the launcher socket path in env → supervised wait → cleanup.
///
/// As of A1 (SPEC_LAUNCHER_LINUX_PACKAGED_AND_SPLASH_2026_06_05.md §4)
/// the launcher's window/pool/instance reducer + durable saga
/// coordinator are now live on Linux. The 17 host-side `report_*` IPC
/// calls reach the reducer; the saga log persists at
/// `<data-dir>/db/launcher-sagas.db`; second-instance launches are
/// detected via socket-bind contention.
///
/// Differs from `run_windows` only where the OS forces it:
///   * No Job Object — A0 (`PR_SET_PDEATHSIG` in `spawn_host_unix` and
///     `srv_spawner`) gives the equivalent kernel-side reap when the
///     launcher dies abnormally.
///   * As of SPEC_LAUNCHER_TEARDOWN_BACKSTOP_2026_07_11 unix parity, host
///     and srv are each spawned into their OWN process group
///     (`.process_group(0)`) rather than inheriting the launcher's — the
///     prerequisite for `kill_process_group_forcefully`'s
///     `kill(-pgid, SIGKILL)` to be scoped to exactly what THIS launcher
///     spawned, never the launcher's own group. Side effect (reagent P1,
///     PR #2200): **a terminal Ctrl+C no longer reaches host/srv
///     directly** — only the launcher (still in the terminal's foreground
///     group) receives that SIGINT. Host/srv now die exclusively via the
///     launcher's own explicit `terminate_child_gracefully` SIGTERM in the
///     cleanup epilogue below (after the launcher's own SIGINT arm has
///     already won the `select!` and broken the loop), never by an
///     independent signal race inside the loop. See the (now narrower)
///     group-shutdown guard comments on the `host_child.wait()` /
///     `srv_child.wait()` arms for what scenario they still cover.
///     `kill <launcher-pid>` is unaffected — the launcher's own
///     SIGINT/SIGTERM handlers still catch it and drive the same cleanup.
///   * Unix-domain-socket IPC (A1) instead of named pipes; protocol on
///     the wire is identical (newline-delimited JSON Command/Event).
///     The launcher-side server uses `tokio::net::UnixListener`; the
///     host-side client uses `tokio::net::UnixStream`. See
///     `ipc::server::run_ipc_server` (Unix arm) and
///     `crates/cef/src/launcher_ipc/mod.rs::connect_to_launcher` (Unix arm).
///   * srv-side IPC is still skipped on Unix (srv is launched with an
///     empty `srv_pipe_path`); follow-up PR will bring srv's Unix
///     socket online too.
///   * Cleanup is SIGTERM-then-SIGKILL (we own the reap) rather than
///     KILL_ON_JOB_CLOSE.
///
/// srv's stdin write-end is held for the launcher's lifetime — its EOF is
/// srv's parent-death backstop if the launcher is SIGKILLed (the one case
/// our signal handlers can't cover).
#[cfg(not(target_os = "windows"))]
pub(crate) async fn run_unix(
    launcher_exe_dir: &std::path::Path,
    real_exe: &std::path::Path,
    args: &[String],
    // macOS/Linux: pre-created sink whose rx was already handed to the
    // splash thread in main() (both platforms paint the splash before
    // calling into here). Other Unix / splash disabled: None; a fresh sink
    // (rx dropped) is created below.
    startup_sink_opt: Option<startup_events::StartupEventSink>,
) {
    use tokio::signal::unix::{signal, SignalKind};

    let version = env!("CARGO_PKG_VERSION");

    // Startup telemetry bus, resolved up front (rather than after the
    // pre-supervisor work below, where it used to live) so that work itself
    // can be wrapped in a "prep" stage — previously invisible in the splash
    // panel on every platform (confirmed via grep: only "migrations"/
    // "backend"/"host" were ever reported; the selftest fixture's "prep"/
    // "Launcher setup" fixture data implied this stage already existed for
    // real, but it never did). See
    // docs/specs/PLAN_SPLASH_TELEMETRY_OPEN_ITEMS_2026_07_22.md item 4.
    let startup_sink = startup_sink_opt.unwrap_or_else(|| {
        let (s, rx) = startup_events::StartupEventSink::new();
        drop(rx);
        s
    });
    startup_sink.stage_begin("prep", "Launcher setup");
    let prep_t = std::time::Instant::now();

    // 1. Resolve + create data dirs (same authority as run_windows: srv +
    //    host receive these via env so they can't drift).
    let paths = super::prepare_launcher_paths(launcher_exe_dir, version);

    // -----------------------------------------------------------------
    // A1.1 — IPC server setup on Linux (the wire is up). Mirrors the
    // Windows path at the equivalent point in `run_windows`. Once this
    // lands the host's 17 `report_*` IPC calls reach the (already
    // platform-neutral) reducer, the window-pool / single-instance /
    // instance-numbering logic activates, sagas get persisted to the
    // launcher_saga.db SQLite log, and `--diag sagas` reads something
    // useful.
    //
    // Spec: docs/specs/SPEC_LAUNCHER_LINUX_PACKAGED_AND_SPLASH_2026_06_05.md §4
    // -----------------------------------------------------------------

    // Compute the socket path from a data-dir hash + version, identical
    // scoping rule to the Windows pipe namespace. `pipe_name` is now
    // pure on both platforms — the side-effecting ensure step lives
    // in `ensure_ipc_socket_dir` and is invoked separately below so
    // that any future read-only inspector (e.g. a Linux `--diag`
    // port) can call `pipe_name` without mutating the filesystem.
    let pipe_version = option_env!("AGENTMUX_BUILD_LABEL")
        .unwrap_or(env!("CARGO_PKG_VERSION"));
    let dir_hash = hash::data_dir_hash16(&paths.data_dir, pipe_version);
    let socket_path = ipc::pipe_name(&dir_hash);
    log(&format!(
        "launcher IPC socket = {} (data_dir={} pipe_version={})",
        socket_path,
        paths.data_dir.display(),
        pipe_version
    ));
    // Ensure the socket dir exists with safe ownership/perms BEFORE
    // any bind attempts. This may call std::process::exit(2) on a
    // hostile-dir-on-disk scenario (cross-user squatting attack).
    let _ = ipc::ensure_ipc_socket_dir();

    // Single-instance handshake (A1.6). The bind is the authoritative
    // signal: a second launcher pointing at the same data dir gets
    // `EADDRINUSE`. The Windows path enjoys atomic `first_pipe_
    // instance(true)`; Unix bind isn't atomic with respect to stale-
    // file recovery, so we serialize that recovery via an `flock(2)`
    // lockfile (codex P1 + reagent P1 on PR #1288).
    //
    // Concurrent-cleanup race the lockfile defends against:
    //   1. Stale socket file remains from a crashed prior launcher.
    //   2. Launcher A and B start concurrently. Both `bind` returns
    //      EADDRINUSE because the file exists.
    //   3. Without the lock: both A and B `connect` → ECONNREFUSED
    //      (no listener on the stale file), both `unlink`, both
    //      `bind` succeeds → two live launchers for one data dir,
    //      and B's `unlink` may have removed A's freshly-bound
    //      socket file before B bound its own.
    //   4. With the lock: A holds the lock → does probe + unlink +
    //      rebind atomically. B blocks on the lock. When A releases,
    //      B's retry-bind sees A's running listener (file exists) and
    //      B's `connect` succeeds → B exits cleanly as second
    //      instance. No double-recovery.
    //
    // The lockfile lives next to the socket as `<socket>.lock`. It is
    // intentionally NOT removed on clean shutdown — the inode is
    // tiny, and leaving it lets the next launcher reuse it without a
    // create-race. (Stale-lock-file scenarios are bounded: flock(2)
    // is auto-released on process exit even for SIGKILL.)
    let first_socket = bind_socket_with_recovery(&socket_path, &paths.data_dir, &dir_hash, &paths.common.channel);

    // macOS: we are the first instance (second-instance launches exit inside
    // bind_socket_with_recovery). Publish this instance's bound-socket identity
    // to the splash's reopen handler so a Finder double-click / `open` (no -n)
    // forwards open_new_window to exactly THIS (channel, version) instance —
    // never a recomputed hash. SPEC_MACOS_REOPEN_NEW_WINDOW_2026_06_22.md.
    #[cfg(target_os = "macos")]
    crate::splash_mac::set_reopen_target(paths.data_dir.clone(), dir_hash.clone());

    // Optional tray / menu-bar icon (issue #2977 Workstream 1). Same placement
    // rationale as the Windows supervisor: this is the first point where we
    // know we are THE instance (a second launch exits inside
    // `bind_socket_with_recovery`), so a second icon cannot appear, and
    // `data_dir`/`dir_hash` — all the actions need to reach the host — are
    // resolved. Fire-and-forget: `None` when the tray is off,
    // unsupported here, or failed to start; the action loop is a detached
    // thread that only ever forwards over the same authenticated channel a
    // second launch uses.
    if let Some(tray_rx) = tray::start_if_enabled(paths.data_dir.clone(), dir_hash.clone()) {
        tray::spawn_action_loop(tray_rx, paths.data_dir.clone(), dir_hash.clone());
    }

    // Task #35 (SPEC_WIN10_PAGEFILE_OOM_CRASH_2026_06_29.md P1) — read-only
    // detection of other, OLDER AgentMux instances still running, off the
    // async worker pool once this launcher won the single-instance socket.
    super::log_older_instances(&paths, version);

    // Broadcast bus for reducer-emitted events. Same capacity (1024)
    // and rationale as the Windows path.
    let (events_tx, _) =
        tokio::sync::broadcast::channel::<agentmux_common::ipc::Event>(1024);

    // Event log: in-memory ring + disk persistence at
    // <data-dir>/launcher-events.log. Disk writer task spawned next.
    let log_disk_path = paths.data_dir.join("launcher-events.log");
    let event_log = std::sync::Arc::new(event_log::EventLog::new(Some(log_disk_path)));
    let event_log_for_writer = std::sync::Arc::clone(&event_log);
    let disk_writer_rx = events_tx.subscribe();
    tokio::spawn(event_log::run_disk_writer(
        event_log_for_writer,
        disk_writer_rx,
    ));

    // Canonical state shared between IPC server + saga coordinator.
    let state = std::sync::Arc::new(tokio::sync::Mutex::new(state::State::default()));

    // Pillar 1 Step 6 — in-memory saga registry with best-effort cleanup of
    // the legacy durable files.
    let saga_log = super::new_saga_log_with_cleanup(&paths);

    // "prep" ends here — everything above (paths, IPC socket, single-instance
    // handshake, other-instances check, event log, saga registry legacy
    // cleanup) is done. What follows (saga coordinator + IPC server setup,
    // srv spawn) has its own stages/overlap already.
    startup_sink.stage_end(
        "prep",
        prep_t.elapsed().as_millis() as u64,
        startup_events::StartupStatus::Ok,
        None,
    );

    // Saga coordinator-setup/IPC-server-startup run concurrently with the
    // srv boot below (tokio::join!) instead of sequentially before it.
    // Neither branch depends on the other's output: this setup never reads
    // srv_result, and srv never connects back to the launcher's IPC socket
    // during its own startup. See SPEC_MACOS_LAUNCH_SPEED_AND_SPLASH_
    // TELEMETRY_2026_07_02.md §A.4 item 5.
    let launcher_setup = async {
        // Host pipe wrapper for saga-issued Commands → host. The IPC
        // server's per-connection handler installs the host's writer once
        // the host registers (see ipc/server.rs handle_connection's
        // ClientKind::Host branch).
        let host_pipe = std::sync::Arc::new(host_pipe::HostPipe::new(
            events_tx.clone(),
            std::sync::Arc::clone(&state),
        ));

        // Saga coordinator: platform-neutral construction and spawn.
        let saga_coord = super::start_saga_coordinator(&events_tx, &state, &saga_log, &host_pipe);

        let ipc_handle = ipc::run_ipc_server(
            socket_path.clone(),
            first_socket,
            ipc::server::ServerCtx {
                launcher_pid: std::process::id(),
                launcher_version: env!("CARGO_PKG_VERSION").to_string(),
                state: std::sync::Arc::clone(&state),
                events_tx,
                event_log,
                host_pipe: std::sync::Arc::clone(&host_pipe),
                startup_sink: Some(startup_sink.clone()),
            },
        );
        log(&format!("IPC server started on {}", socket_path));

        (saga_coord, ipc_handle, host_pipe)
    };

    // 2b. Spawn srv. The srv pipe path is the launcher-owned socket
    //    path scope (srv will gain its own Unix-socket bind in a
    //    follow-up; for now we still pass an empty string so srv's
    //    Windows-only IPC code stays disabled).
    let srv_pipe_path = String::new();
    // This launcher owns the data dir now (it won the single-instance socket
    // above), so an srv still holding the dir's lock was left behind by an
    // earlier launcher; stop it rather than fail to start.
    crate::stale_srv::reclaim_or_say_headless_running(&paths.data_dir, &socket_path);
    let (setup_result, srv_spawn_result) = tokio::join!(
        launcher_setup,
        srv_spawner::spawn_srv(launcher_exe_dir, &paths, &srv_pipe_path, &startup_sink, None)
    );
    let (saga_coord, _ipc_handle, host_pipe) = setup_result;
    crate::host_quit::install(std::sync::Arc::clone(&host_pipe), std::sync::Arc::clone(&state), &paths.data_dir, &dir_hash);
    let (first_srv_result, first_srv_child) = match srv_spawn_result {
        Ok(pair) => pair,
        Err(e) => {
            log(&format!("FATAL: srv spawn failed: {}", e));
            eprintln!("Failed to start backend: {}", e);
            // Let go of the single-instance socket first: a launch made while the box is up must not be handed to this one.
            let _ = std::fs::remove_file(&socket_path);
            // A new version from a package upgrade that can't start: offer the one before it.
            srv_spawner::report_spawn_failure(&e, &paths.data_dir, crate::install_gate::show_start_failure, || {
                offer_go_back(version, launcher_exe_dir, &paths.data_dir, "couldn't start its backend")
            });
            std::process::exit(1);
        }
    };

    // OS notification presenter (Linux: freedesktop notifications over D-Bus).
    // macOS has no toast backend yet (SPEC_OS_NOTIFICATIONS_SYSTEM_2026_09_24
    // §6.2) and gets the no-op presenter, but still needs the srv session: it
    // carries `app:startatlogin` to the menu-bar item and the LaunchAgent
    // (SPEC_START_WITH_OS_2026_09_25 §3.9).
    crate::notify::start(&first_srv_result.ws_endpoint, &first_srv_result.client_key, &first_srv_result.host_reg_secret, paths.data_dir.clone(), dir_hash.clone(), state.clone());

    // CRITICAL (same rationale as run_windows): `Srv::new` takes srv's stdin out
    // of the Child so tokio's wait() can't close it and trip srv's parent-watch
    // EOF, and holds it until launcher exit. It also takes srv's pid now: tokio's
    // `Child::id()` is `None` once the child has been waited on, which is exactly
    // when the cleanup needs it (srv died first, or `quiesce_srv` reaped it).
    let mut srv = Srv::new(first_srv_result, first_srv_child);

    // 3. Spawn the host with srv endpoints in env.
    // dir_hash was computed once above for socket_path; reuse it here
    // instead of re-hashing the same paths.data_dir + version.
    let mut host_env = paths.common.to_env_vars();
    host_env.push(("AGENTMUX_IPC_HASH", std::ffi::OsString::from(&dir_hash)));
    // A1.3 — IPC env handshake. Tell the host where to find the
    // launcher socket. The env var name `AGENTMUX_LAUNCHER_PIPE` is
    // reused from the Windows side even though the underlying resource
    // is a Unix-domain socket — keeps the `report_*` functions in
    // `crates/cef/src/launcher_ipc/reporters.rs` unchanged and avoids
    // touching the host's connect-on-startup code in `crates/cef/src/lib.rs`.
    host_env.push((
        "AGENTMUX_LAUNCHER_PIPE",
        std::ffi::OsString::from(&socket_path),
    ));
    // AGENTMUX_HOME = the host's runtime directory (siblings of the
    // host binary — libcef.so, paks, locales, etc). Mirrors the
    // Windows path so the host's asset-resolution code finds its
    // co-located data without searching $PATH-like fallbacks.
    if let Some(host_runtime) = real_exe.parent() {
        host_env.push((
            "AGENTMUX_HOME",
            std::ffi::OsString::from(host_runtime),
        ));
    }
    // "host" stage currently covers process-spawn latency only (begin →
    // spawn_host_unix returning a live Child), not full first-paint — the signal for "host painted its first
    // frame" (AGENTMUX_SPLASH_READY_FILE) is written by the host process itself and consumed exclusively by
    // the splash's own poll loop (splash_mac.rs / splash_linux); having the
    // supervisor also poll/remove that file risks a race with the splash's
    // consumer. Extending this stage to span to first-paint is a follow-up
    // once a race-safe signal exists (see SPEC_MACOS_LAUNCH_SPEED_AND_
    // SPLASH_TELEMETRY_2026_07_02.md §B.7). Spawn latency is still a real,
    // independently useful number.
    startup_sink.stage_begin("host", "Host startup");
    let host_spawn_t = std::time::Instant::now();
    let mut host_degraded = crate::gpu_safe_mode::start_degraded(&paths.common.cef_cache_dir, &paths.common.logs_dir, &paths.config_dir);
    let mut host_child = match spawn_host_unix(real_exe, args, &srv.result, &host_env, host_degraded) {
        Some(c) => {
            startup_sink.stage_end(
                "host",
                host_spawn_t.elapsed().as_millis() as u64,
                startup_events::StartupStatus::Ok,
                None,
            );
            crate::portable_command::follow_once_up();
            c
        }
        None => {
            startup_sink.stage_end(
                "host",
                host_spawn_t.elapsed().as_millis() as u64,
                startup_events::StartupStatus::Error,
                Some("spawn failed".to_string()),
            );
            log("FATAL: could not start CEF host — terminating");
            let _ = std::fs::remove_file(&socket_path);
            terminate_child_gracefully(&srv.child);
            let _ = srv.child.start_kill();
            crate::install_gate::host_start_failed();
            std::process::exit(1);
        }
    };

    // 4. Signal handlers for `kill <launcher-pid>` (a terminal Ctrl+C
    //    already signals the whole foreground group; these cover the
    //    launcher-only case and make Ctrl+C deterministic too).
    let mut sigint = signal(SignalKind::interrupt()).ok();
    let mut sigterm = signal(SignalKind::terminate()).ok();
    if sigint.is_none() || sigterm.is_none() {
        log("WARN: failed to install one or more signal handlers — \
             relying on default termination + srv stdin-EOF backstop");
    }

    // 5. Supervised wait loop — host crash budget mirrors run_windows.
    log("entering supervised host + srv wait (unix)");
    let mut host_restarts: Vec<std::time::Instant> = Vec::new();
    // Separate budget for system-OOM host exits (memory-aware relaunch); see
    // mem_supervisor + SPEC_MEMORY_PRESSURE_SUPERVISION_2026_06_16.
    let mut oom_restarts: Vec<std::time::Instant> = Vec::new();
    let mut last_abnormal_exit: Option<(i32, std::time::Instant)> = None;
    // srv's own restart budgets (SPEC_UNIX_SRV_RESTART_BUDGET_2026_10_24): crashes, and exits while
    // the computer was out of memory, which are waited out like the window process's.
    let mut srv_restarts: Vec<std::time::Instant> = Vec::new();
    let mut srv_oom_restarts: Vec<std::time::Instant> = Vec::new();
    // Set when the launcher itself ends the host because srv was started again: that host is wired to
    // the dead srv's endpoints. The host arm reads it first, so the exit is never taken for a crash.
    let mut srv_recycle_kill = false;
    // When the host's process group gets SIGKILL if it hasn't stopped by then (set with the SIGTERM).
    let mut host_kill_at: Option<tokio::time::Instant> = None;
    // SPEC_LAUNCHER_TEARDOWN_BACKSTOP_2026_07_11 unix parity — same shape as
    // `run_windows`'s Phase 1/Phase 2 pair. Low-rate UI-thread liveness
    // prober (60s, first tick delayed a full interval so a booting host
    // isn't logged as a false miss) plus a low-rate poll (5s) of the armed
    // teardown state machine (armed by the IPC server's post-reducer event
    // hook on PoolDrained/OrphanInstance — see `ipc/server.rs`, already
    // platform-neutral and unconsumed on unix until this — disarmed on
    // WindowOpened and on every host exit below).
    let mut ui_probe_interval = tokio::time::interval_at(
        tokio::time::Instant::now() + std::time::Duration::from_secs(60),
        std::time::Duration::from_secs(60),
    );
    ui_probe_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ui_probe_nonce: u64 = 0;
    let mut teardown_check_interval =
        tokio::time::interval(std::time::Duration::from_secs(5));
    teardown_check_interval
        .set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // "Upgrade & restart" (upgrade_restart.rs), as on Windows: srv's requests,
    // the user's answer in the native dialog, and what to start once quit.
    let mut upgrade_requests = crate::upgrade_restart::requests();
    let (upgrade_yes_tx, mut upgrade_yes) = tokio::sync::mpsc::unbounded_channel::<crate::upgrade_restart::Staged>();
    let mut relaunch: Option<(crate::upgrade_restart::Staged, std::time::Instant)> = None;
    // Set where the launcher gives up on this version for good (crashes past the budget, srv
    // that can't be started again): a package upgrade then offers the version before it.
    let mut gave_up: Option<&'static str> = None;
    let exit_code = loop {
        tokio::select! {
            Some(req) = upgrade_requests.recv() => {
                match crate::upgrade_restart::staged(&req, launcher_exe_dir, &paths.data_dir, &paths.common.instance_dir, version) {
                    Ok(staged) => {
                        log(&format!("upgrade: srv asks to restart into {staged}; {}", if req.confirmed { "already confirmed" } else { "asking the user" }));
                        let tx = upgrade_yes_tx.clone();
                        let stopping = crate::upgrade_restart::stopping_note(&paths.data_dir);
                        crate::upgrade_restart::ask_then(req.version, staged, stopping, paths.data_dir.clone(), None, req.confirmed, move |s| {
                            let _ = tx.send(s);
                        });
                    }
                    Err(e) => log(&format!("upgrade: refused srv's request: {e}")),
                }
            }
            _ = crate::host_quit::forced() => break 0,
            Some(staged) = upgrade_yes.recv() => {
                log(&format!("upgrade: going ahead (the restart is confirmed); quitting to restart into {staged}"));
                relaunch = Some((staged, std::time::Instant::now()));
                let (data_dir, hash) = (paths.data_dir.clone(), dir_hash.clone());
                tokio::task::spawn_blocking(move || crate::host_quit::quit_host(&data_dir, &hash));
            }
            _ = async {
                match host_kill_at {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                host_kill_at = None;
                log("host did not stop for the srv restart in time — killing its process group");
                crate::host_spawn::kill_process_group_forcefully(&host_child);
            }
            _ = teardown_check_interval.tick() => {
                let misses = crate::ui_liveness::consecutive_misses();
                if crate::teardown_backstop::should_teardown(misses) {
                    log(&format!(
                        "[teardown-backstop] host wedged with zero user windows — terminating process \
                         groups (armed > {}s grace, {} consecutive unanswered UI-thread probes)",
                        crate::teardown_backstop::TEARDOWN_GRACE.as_secs(),
                        misses,
                    ));
                    // I2/I3 hold by construction: each process group (host,
                    // srv) was created explicitly at spawn time via
                    // `.process_group(0)` — the blast radius is exactly the
                    // processes THIS launcher spawned and their descendants,
                    // never the launcher's own group. Mirrors the Windows J0
                    // TerminateJobObject backstop; the one deliberate
                    // exception to "never kill what a saga can reconcile" —
                    // zero user windows remain and the UI thread is provably
                    // dead, so there is nothing to reconcile.
                    //
                    // The host's group: SIGTERM first, brief grace, then the
                    // hard SIGKILL. srv is NOT presumed wedged (only the host
                    // lost track of its windows), so it is stopped by the
                    // cleanup below like on any quit: `quiesce_srv` lets it
                    // close every agent gracefully, and only then kills its
                    // group if it had to be forced.
                    crate::host_spawn::kill_process_group_gracefully(&host_child);
                    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                    crate::host_spawn::kill_process_group_forcefully(&host_child);
                    break crate::teardown_backstop::EXIT_CODE;
                }
            }
            _ = ui_probe_interval.tick() => {
                ui_probe_nonce += 1;
                if let Some((missed, sent_at)) = crate::ui_liveness::record_probe_sent(ui_probe_nonce) {
                    log(&format!(
                        "[ui-liveness] probe nonce={} unanswered after {}s — UI thread did not pump in that window",
                        missed,
                        sent_at.elapsed().as_secs()
                    ));
                }
                // Fail-fast send: try_send_command_no_buffer turns a
                // disconnected pipe into an immediate error instead of
                // buffering the probe through a crash-restart gap, where it
                // could age into a false "did not pump" miss (see
                // run_windows's identical comment for the full rationale).
                if let Err(e) = host_pipe
                    .try_send_command_no_buffer(&agentmux_common::ipc::Command::ProbeUiThread {
                        nonce: ui_probe_nonce,
                    })
                    .await
                {
                    crate::ui_liveness::retract_probe(ui_probe_nonce);
                    log(&format!(
                        "[ui-liveness] probe send failed (transport, not liveness): {:?}",
                        e
                    ));
                }
            }
            host_status = host_child.wait() => {
                // SPEC_LAUNCHER_TEARDOWN_BACKSTOP Phase 2 — the host exiting
                // (cleanly, crashing, or relaunched) always stands the armed
                // teardown down: an Armed machine's whole premise is "the
                // host is alive but wedged", and this is the crash-restart-
                // gap false-positive guard — the machine stays suspended
                // across the restart and can only re-arm from a fresh drain
                // report by the NEW host.
                if crate::teardown_backstop::disarm() {
                    log("[teardown-backstop] disarmed — host exited (supervised-exit path owns it now)");
                }
                use std::os::unix::process::ExitStatusExt;
                let status = match host_status {
                    Ok(s) => s,
                    Err(e) => {
                        log(&format!("FATAL: host wait failed: {}", e));
                        break 1;
                    }
                };
                // The launcher stopped this host because srv was started again: start one against
                // the new srv. It is srv's fault, counted in srv's budget, so it is not a host crash:
                // no host budget, no GPU ladder, whatever code or signal the host ended with. Read
                // before the exit is classified, or a SIGTERM would look like a group shutdown.
                host_kill_at = None;
                if std::mem::replace(&mut srv_recycle_kill, false) {
                    log("CEF host stopped for the srv restart — relaunching it against the new srv");
                    crate::host_quit::forget_dead_host_windows(&state).await;
                    match spawn_host_unix(real_exe, args, &srv.result, &host_env, host_degraded) {
                        Some(c) => {
                            host_child = c;
                            continue;
                        }
                        None => {
                            log("host relaunch failed to spawn — giving up");
                            break 1;
                        }
                    }
                }
                // Host killed by a signal. Originally written for the case
                // where a terminal Ctrl+C reached the host DIRECTLY (it used
                // to share our foreground process group) and host_child.wait()
                // could win the select! race against our own SIGINT arm.
                // Since PR #2200 gave host its own process group (prerequisite
                // for the teardown backstop's group-kill), a terminal Ctrl+C
                // no longer reaches host directly — only an EXTERNAL signal
                // sent straight to host's own pid (e.g. `kill <host-pid>
                // SIGTERM`, a container/systemd stop signal targeting it
                // specifically) can still land here mid-loop. Kept for that
                // case: without this guard such a signal-death has no exit
                // code → unwrap_or(1) → looks like a crash and we'd relaunch a
                // replacement host with nothing left to supervise it. Treat
                // the group-shutdown signals (SIGINT/SIGTERM/SIGHUP) as a
                // clean shutdown; real crash signals (SIGSEGV, SIGABRT, …)
                // still fall through to the crash-budget relaunch below.
                if let Some(sig) = status.signal() {
                    if sig == libc::SIGINT || sig == libc::SIGTERM || sig == libc::SIGHUP {
                        log(&format!("CEF host terminated by signal {} (group shutdown) — shutting down", sig));
                        break 0;
                    }
                    log(&format!("CEF host killed by signal {} (crash) — entering crash-budget relaunch", sig));
                }
                let code = status.code().unwrap_or(1);
                if super::clean_exit_ends_launcher(code, relaunch.as_ref().is_some_and(|(_, at)| crate::upgrade_restart::still_confirmed(*at)), || crate::host_quit::finished(&state), || true).await || super::is_sandbox_unavailable_exit(code) {
                    log(&super::final_host_exit_line(code));
                    break crate::last_words::host_left_code(code, relaunch.is_some());
                }
                crate::host_quit::forget_dead_host_windows(&state).await;
                // Classify system-OOM (wait it out) vs a genuine host fault
                // (existing fast budget), mirroring run_windows. SPEC_MEMORY_
                // PRESSURE_SUPERVISION_2026_06_16 §5.B. On Linux a kernel-OOM-kill
                // arrives as a SIGKILL (code 1 here) and is caught by the low-
                // commit reading (SPEC §9.4).
                let commit_free = mem_supervisor::commit_free_mb();
                match mem_supervisor::classify_host_exit(code, commit_free) {
                    mem_supervisor::HostExitClass::SystemOom => {
                        let now = std::time::Instant::now();
                        if mem_supervisor::budget_exhausted(
                            &mut oom_restarts,
                            now,
                            mem_supervisor::OOM_RESTART_WINDOW,
                            mem_supervisor::OOM_RESTART_BUDGET,
                        ) {
                            log(&format!(
                                "CEF host hit system OOM (code {}, {} MB commit-free); OOM restart \
                                 budget exhausted ({} in {}s) — giving up",
                                code,
                                commit_free,
                                mem_supervisor::OOM_RESTART_BUDGET,
                                mem_supervisor::OOM_RESTART_WINDOW.as_secs()
                            ));
                            crate::incidents::record(&crate::incidents::memory_give_up());
                            crate::last_words::out_of_memory();
                            break code;
                        }
                        log(&format!(
                            "CEF host hit system OOM (code {}, {} MB commit-free) — waiting for \
                             memory to recover before relaunch",
                            code, commit_free
                        ));
                        // Race the commit-recovery wait against shutdown + srv
                        // death so the supervisor stays responsive during the
                        // (up to OOM_RELAUNCH_DEADLINE) wait — without this the
                        // SIGINT/SIGTERM + srv arms are starved for the whole
                        // wait (reagent P2). Mirrors the outer select! arms.
                        // If srv dies meanwhile, the wait goes on (there is no
                        // running host to restart), and srv is started again
                        // once memory is back, before the host
                        // (SPEC_UNIX_SRV_RESTART_BUDGET_2026_10_24 §3.3).
                        let mut wait = Box::pin(mem_supervisor::await_commit_recovery("host", log));
                        let mut srv_stopped_during_wait: Option<crate::incidents::SrvStop> = None;
                        let recovered = tokio::select! {
                            r = &mut wait => r,
                            srv_status = srv.child.wait() => {
                                match srv_exit_action(srv_status, &mut srv_restarts, &mut srv_oom_restarts) {
                                    SrvAction::Stop(c) => break c,
                                    SrvAction::GiveUp(c) => {
                                        gave_up = Some("couldn't keep its backend running");
                                        break c;
                                    }
                                    SrvAction::Restart { why, .. } => srv_stopped_during_wait = Some(why),
                                }
                                tokio::select! {
                                    r = &mut wait => r,
                                    _ = next_signal(&mut sigint) => {
                                        log("received SIGINT during OOM wait — shutting down");
                                        break 0;
                                    }
                                    _ = next_signal(&mut sigterm) => {
                                        log("received SIGTERM during OOM wait — shutting down");
                                        break 0;
                                    }
                                }
                            }
                            _ = next_signal(&mut sigint) => {
                                log("received SIGINT during OOM wait — shutting down");
                                break 0;
                            }
                            _ = next_signal(&mut sigterm) => {
                                log("received SIGTERM during OOM wait — shutting down");
                                break 0;
                            }
                        };
                        if !recovered {
                            crate::incidents::record(&crate::incidents::memory_give_up());
                            crate::last_words::out_of_memory();
                            break code;
                        }
                        if let Some(why) = srv_stopped_during_wait {
                            if let Err(e) = respawn_srv(launcher_exe_dir, &paths, &startup_sink, why, &mut srv).await {
                                let code;
                                (code, relaunch) = srv_not_respawned(&e, launcher_exe_dir, &paths.common.instance_dir, &socket_path, &mut gave_up);
                                break code;
                            }
                        }
                        crate::incidents::record(&crate::incidents::host_restarted_low_memory());
                        match spawn_host_unix(real_exe, args, &srv.result, &host_env, true) {
                            Some(c) => host_child = c,
                            None => {
                                log("host relaunch failed to spawn — giving up");
                                break crate::last_words::give_up_code(code);
                            }
                        }
                    }
                    mem_supervisor::HostExitClass::Abnormal => {
                        let now = std::time::Instant::now();
                        host_restarts.retain(|t| now.duration_since(*t) < HOST_RESTART_WINDOW);
                        if host_restarts.len() >= HOST_RESTART_BUDGET {
                            log(&format!(
                                "CEF host exited abnormally (code {}); restart budget exhausted \
                                 ({} in {}s) — giving up",
                                code,
                                host_restarts.len(),
                                HOST_RESTART_WINDOW.as_secs()
                            ));
                            crate::incidents::record(&crate::incidents::crash_give_up(
                                crate::incidents::GaveUpOn::Window,
                                code,
                                host_restarts.len(),
                                HOST_RESTART_WINDOW.as_secs(),
                            ));
                            gave_up = Some("keeps crashing");
                            break crate::last_words::give_up_code(code);
                        }
                        host_restarts.push(now);
                        let was_degraded = host_degraded;
                        if super::repeats_crash(last_abnormal_exit, code, now) || crate::gpu_safe_mode::gpu_failed_since_spawn() {
                            host_degraded = true;
                        }
                        last_abnormal_exit = Some((code, now));
                        crate::incidents::record(&crate::incidents::host_restarted(code, host_degraded && !was_degraded));
                        log(&format!(
                            "CEF host exited abnormally (code {}) — relaunching (restart {}/{}{})",
                            code,
                            host_restarts.len(),
                            HOST_RESTART_BUDGET,
                            if host_degraded { ", degraded: --disable-gpu" } else { "" }
                        ));
                        match spawn_host_unix(real_exe, args, &srv.result, &host_env, host_degraded) {
                            Some(c) => host_child = relaunched(c, host_degraded),
                            None => {
                                log("host relaunch failed to spawn — giving up");
                                break crate::last_words::give_up_code(code);
                            }
                        }
                    }
                }
            }
            srv_status = srv.child.wait() => {
                // srv exited with the host still running. A clean exit or a group-shutdown signal is
                // the app stopping (see the host arm for why that still reaches here since PR #2200).
                // Anything else is srv dying: start it again and restart the host, which is wired to
                // the dead srv's endpoints, within srv's own budget — as run_windows does. Only a
                // spent budget, or a srv that cannot start, ends the app.
                let (why, wait_for_memory) = match srv_exit_action(srv_status, &mut srv_restarts, &mut srv_oom_restarts) {
                    SrvAction::Stop(c) => break c,
                    SrvAction::GiveUp(c) => {
                        gave_up = Some("couldn't keep its backend running");
                        break c;
                    }
                    SrvAction::Restart { why, wait_for_memory } => (why, wait_for_memory),
                };
                if wait_for_memory {
                    // Race the wait against the host dying and against shutdown, as the host arm does.
                    let recovered = tokio::select! {
                        r = mem_supervisor::await_commit_recovery("srv", log) => r,
                        host_status = host_child.wait() => {
                            use std::os::unix::process::ExitStatusExt;
                            match host_status {
                                Ok(s) if s.success() || matches!(s.signal(), Some(sig) if sig == libc::SIGINT || sig == libc::SIGTERM || sig == libc::SIGHUP) => {
                                    log("CEF host exited as part of shutdown (during the srv memory wait) — shutting down");
                                    break 0;
                                }
                                Ok(s) => log(&format!(
                                    "CEF host exited UNEXPECTEDLY during the srv memory wait {} — terminating launcher",
                                    srv_exit_text(&s)
                                )),
                                Err(e) => log(&format!("FATAL: host wait failed during the srv memory wait: {e}")),
                            }
                            break 1;
                        }
                        _ = next_signal(&mut sigint) => {
                            log("received SIGINT during the srv memory wait — shutting down");
                            break 0;
                        }
                        _ = next_signal(&mut sigterm) => {
                            log("received SIGTERM during the srv memory wait — shutting down");
                            break 0;
                        }
                    };
                    if !recovered {
                        crate::incidents::record(&crate::incidents::memory_give_up());
                        crate::last_words::out_of_memory();
                        break 1;
                    }
                }
                if let Err(e) = respawn_srv(launcher_exe_dir, &paths, &startup_sink, why, &mut srv).await {
                    let code;
                    (code, relaunch) = srv_not_respawned(&e, launcher_exe_dir, &paths.common.instance_dir, &socket_path, &mut gave_up);
                    break code;
                }
                // The running host holds connections to the dead srv. End it (SIGTERM so CEF flushes
                // its profile, SIGKILL if it hasn't stopped in time); the host arm starts the next
                // one against `srv.result`.
                srv_recycle_kill = true;
                crate::host_restart::begin();
                crate::host_spawn::kill_process_group_gracefully(&host_child);
                host_kill_at = Some(tokio::time::Instant::now() + std::time::Duration::from_millis(1500));
            }
            _ = next_signal(&mut sigint) => {
                log("received SIGINT — shutting down");
                break 0;
            }
            _ = next_signal(&mut sigterm) => {
                log("received SIGTERM — shutting down");
                break 0;
            }
        }
    };

    #[cfg(target_os = "linux")]
    crate::notify::shutdown();

    // Close any open saga brackets before tearing down children so the
    // durable log doesn't carry dangling SagaStarted entries into the
    // next startup's LSD-3 compensation pass.
    saga_coord.cancel_all_in_flight("launcher shutting down").await;

    // 6. Cleanup, both children at once. The host: SIGTERM so it reaps its
    //    render subprocesses, a short grace, then SIGKILL. srv: the one stop
    //    path (`quiesce_srv`), which lets it close every agent gracefully
    //    first (`agent_teardown::app_exit`) before any force-kill.
    log("stopping children (host: SIGTERM → grace → SIGKILL; srv: quiesce)");
    let stop_host = async {
        terminate_child_gracefully(&host_child);
        let _ = tokio::time::timeout(std::time::Duration::from_millis(1500), host_child.wait()).await;
        let _ = host_child.start_kill();
    };
    let stop_srv = crate::upgrade::quiesce_srv(
        &mut srv.child,
        srv.stdin.take(),
        agentmux_common::process::SRV_EXIT_WAIT,
    );
    let ((), srv_stopped) = tokio::join!(stop_host, stop_srv);
    let srv_gone = match srv_stopped {
        Ok((_, crate::upgrade::QuiesceOutcome::ExitedAfterForceKill)) => {
            // Killed mid-teardown, with its own process group (`quiesce_srv`
            // does that while srv is still unreaped). Its agent CLIs lead
            // groups of their own and are ended just below.
            log("WARN: srv didn't exit in time — killed it and its process group");
            true
        }
        Ok((_, outcome)) => {
            log(&format!("srv stopped ({outcome:?})"));
            true
        }
        Err(e) => {
            log(&format!("WARN: stopping srv failed: {e}"));
            false
        }
    };
    end_agents_left_by_srv(&paths.data_dir, srv.pid.filter(|_| srv_gone));
    // Nothing of this install runs now but this launcher: the helper can replace it once it exits.
    let mut asked = false;
    if let Some(why) = gave_up {
        let answer = offer_go_back(version, launcher_exe_dir, &paths.data_dir, why);
        asked = answer != srv_spawner::GoBack::NotOffered;
        if answer == srv_spawner::GoBack::Accepted {
            log("upgrade: going back to the version before the last upgrade; exiting for the helper");
        }
    }
    // Said once everything has stopped, with the single-instance socket let go first. One box: not after a question.
    if let Some((title, body)) = crate::last_words::at_the_end(exit_code).filter(|_| !asked) {
        let _ = std::fs::remove_file(&socket_path);
        crate::install_gate::show_start_failure(title, &body);
    }
    // srv has stopped, so the new version copies complete data on its first
    // start. Only after a clean quit the user confirmed recently.
    if let Some((staged, at)) = relaunch.filter(|(_, at)| exit_code == 0 && crate::upgrade_restart::still_confirmed(*at)) {
        match crate::upgrade_restart::relaunch(&staged) {
            Ok(()) => log(&format!("upgrade: started {staged} (confirmed {}s ago)", at.elapsed().as_secs())),
            Err(e) => {
                log(&format!("upgrade: couldn't start {staged}: {e}"));
                not_started(&staged, &e, launcher_exe_dir, &paths.common.instance_dir, &socket_path);
            }
        }
    }
    log(&format!("launcher exiting with code {}", exit_code));
    std::process::exit(exit_code);
}

/// A window process relaunched after a crash: a no-acceleration one is written down if it stays up (`gpu_safe_mode`).
fn relaunched(child: tokio::process::Child, degraded: bool) -> tokio::process::Child {
    crate::gpu_safe_mode::remember_if_it_stays_up(degraded, child.id());
    child
}

/// A `.deb`/`.rpm` upgrade the app did that now can't be kept running: offer the version
/// before it (`upgrade_package::offer_go_back`).
#[cfg(target_os = "linux")]
fn offer_go_back(version: &str, launcher_exe_dir: &std::path::Path, data_dir: &std::path::Path, why: &str) -> srv_spawner::GoBack {
    crate::upgrade_package::offer_go_back(version, launcher_exe_dir, data_dir, why)
}

#[cfg(not(target_os = "linux"))]
fn offer_go_back(_version: &str, _launcher_exe_dir: &std::path::Path, _data_dir: &std::path::Path, _why: &str) -> srv_spawner::GoBack {
    srv_spawner::GoBack::NotOffered
}

/// srv couldn't be started again (`why`): the code the launcher ends with, and what it starts after. Under a package a
/// system update replaced, that is the installed AgentMux; otherwise the launcher gives up.
fn srv_not_respawned(
    why: &srv_spawner::SrvSpawnError,
    exe_dir: &std::path::Path,
    instance_dir: &std::path::Path,
    socket_path: &str,
    gave_up: &mut Option<&'static str>,
) -> (i32, Option<(crate::upgrade_restart::Staged, std::time::Instant)>) {
    if let Some(installed) = installed_instead(exe_dir, instance_dir, socket_path) {
        return (0, Some((installed, std::time::Instant::now())));
    }
    log(&format!("FATAL: srv respawn failed: {why} — terminating launcher"));
    *gave_up = Some("couldn't keep its backend running");
    (1, None)
}

/// What to start when srv couldn't be started again because a system update replaced the package under the running app:
/// the installed AgentMux. `None` for any other failure.
fn installed_instead(exe_dir: &std::path::Path, instance_dir: &std::path::Path, socket_path: &str) -> Option<crate::upgrade_restart::Staged> {
    #[cfg(target_os = "linux")]
    {
        use crate::upgrade_package::{INSTALL_BIN, START_COMMAND};
        let version = agentmux_common::srv_binary::replaced_by(exe_dir, std::path::Path::new(INSTALL_BIN))?;
        log(&format!("a system update installed AgentMux {version} over this one: restarting into it"));
        crate::incidents::leave_for_next(instance_dir, &crate::incidents::restarted_after_system_update(&version));
        // The version that starts takes the single-instance socket.
        let _ = std::fs::remove_file(socket_path);
        Some(crate::upgrade_restart::Staged::Launcher(START_COMMAND.into()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (exe_dir, instance_dir, socket_path);
        None
    }
}

/// The new version did not start, because of `why`. A portable or an AppImage starts again itself, and its window says why;
/// otherwise it is said here. The single-instance socket goes first: the version that starts takes it.
fn not_started(staged: &crate::upgrade_restart::Staged, why: &std::io::Error, exe_dir: &std::path::Path, instance_dir: &std::path::Path, socket_path: &str) {
    let _ = std::fs::remove_file(socket_path);
    #[cfg(target_os = "linux")]
    if matches!(staged, crate::upgrade_restart::Staged::Launcher(new) if crate::upgrade_linux::start_this_version_again(new, why, exe_dir, instance_dir)) {
        return;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (exe_dir, instance_dir);
    crate::install_gate::show_start_failure("AgentMux upgrade", &format!("AgentMux couldn't start the new version:\n{staged}\n\n{why}"));
}

/// srv is gone. An agent CLI it didn't close (srv was killed, crashed, or ran
/// out of time) still runs in its own process group: end it and what it
/// started. srv deletes `agent-roots.json` when it closed every agent itself.
/// `srv_pid` is the pid taken when srv was spawned: tokio's `Child::id()` is
/// `None` once the child has been waited on, which is the case here.
pub(super) fn end_agents_left_by_srv(data_dir: &std::path::Path, srv_pid: Option<u32>) {
    let Some(srv_pid) = srv_pid else { return };
    if let Some(done) = agentmux_common::agent_roots::kill_orphans(data_dir, srv_pid) {
        log(&format!(
            "srv left agent CLIs running: killed {} agent cgroup(s) and {} CLI process group(s); {} had already exited",
            done.cgroups, done.groups, done.gone
        ));
    }
}

/// How srv ended, for the log: "with code 3", or "killed by signal 9
/// (SIGKILL)" when a signal ended it and there is no exit code. An outage on
/// 2026-10-24 logged "code 1" for an srv that was killed, which hid the signal.
fn describe_srv_exit(code: Option<i32>, signal: Option<i32>, core_dumped: bool) -> String {
    match (code, signal) {
        (Some(code), _) => format!("with code {code}"),
        (None, Some(sig)) => {
            let name = signal_name(sig);
            let core = if core_dumped { ", core dumped" } else { "" };
            if name.is_empty() {
                format!("killed by signal {sig}{core}")
            } else {
                format!("killed by signal {sig} ({name}){core}")
            }
        }
        (None, None) => "with no exit code or signal".to_string(),
    }
}

/// [`describe_srv_exit`] for a real exit status.
pub(super) fn srv_exit_text(s: &std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    describe_srv_exit(s.code(), s.signal(), s.core_dumped())
}

#[cfg(test)]
mod tests {
    use super::describe_srv_exit;

    #[test]
    fn an_exit_code_is_reported_as_a_code() {
        assert_eq!(describe_srv_exit(Some(1), None, false), "with code 1");
    }

    #[test]
    fn a_signal_is_named_not_reported_as_code_1() {
        assert_eq!(
            describe_srv_exit(None, Some(libc::SIGKILL), false),
            "killed by signal 9 (SIGKILL)"
        );
        assert_eq!(
            describe_srv_exit(None, Some(libc::SIGSEGV), true),
            "killed by signal 11 (SIGSEGV), core dumped"
        );
    }

    #[test]
    fn an_unnamed_signal_keeps_its_number() {
        assert_eq!(
            describe_srv_exit(None, Some(libc::SIGUSR2), false),
            format!("killed by signal {}", libc::SIGUSR2)
        );
    }

    #[test]
    fn a_real_kill_reaches_the_log_as_its_signal() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        child.kill().unwrap();
        let status = child.wait().unwrap();
        assert_eq!(
            super::srv_exit_text(&status),
            "killed by signal 9 (SIGKILL)"
        );
    }

    /// The case the cleanup exists for: srv is killed and reaped before the
    /// teardown runs. tokio has then forgotten its pid, so the launcher uses
    /// the one it took at spawn; the CLI srv recorded dies, a pid whose start
    /// time doesn't match is left alone.
    #[tokio::test]
    async fn a_cli_left_by_a_reaped_srv_is_ended() {
        let dir = std::env::temp_dir().join(format!("launcher-orphans-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut srv = tokio::process::Command::new("sleep").arg("30").process_group(0).spawn().unwrap();
        let srv_pid = srv.id();
        let mut cli = tokio::process::Command::new("sleep").arg("30").process_group(0).spawn().unwrap();
        let cli_pid = cli.id().unwrap();
        let roots = agentmux_common::agent_roots::AgentRoots {
            srv_pid: srv_pid.unwrap(),
            cgroup: None,
            roots: vec![agentmux_common::agent_roots::Root {
                pid: cli_pid,
                start: agentmux_common::process::process_start_time(cli_pid).unwrap(),
            }],
        };
        agentmux_common::agent_roots::write(&dir, &roots).unwrap();

        srv.kill().await.unwrap();
        assert_eq!(srv.id(), None, "tokio forgets the pid once srv is reaped");
        super::end_agents_left_by_srv(&dir, None);
        assert!(cli.try_wait().unwrap().is_none(), "no pid, no signal");

        super::end_agents_left_by_srv(&dir, srv_pid);
        let status = tokio::time::timeout(std::time::Duration::from_secs(5), cli.wait()).await.unwrap().unwrap();
        assert!(!status.success());
        assert_eq!(agentmux_common::agent_roots::read(&dir), None, "the file is deleted");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
