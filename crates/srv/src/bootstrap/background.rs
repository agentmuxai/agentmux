// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Split out of the single-file bootstrap module unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.3).

use super::*;

/// Output of [`spawn_background_subsystems`] — event/watcher infrastructure
/// that needs no `AppState` and can start before it is built.
pub struct BackgroundSubsystems {
    pub event_bus: Arc<EventBus>,
    pub broker: Arc<Broker>,
    pub editor_file_watcher: Arc<backend::editor_file_watcher::EditorFileWatcher>,
    pub media_file_watcher: Arc<backend::media_file_watcher::MediaFileWatcher>,
    pub files_watcher: Arc<backend::files_watcher::FilesWatcher>,
    pub fs_watch_pool: Arc<backend::fs_watch::FsWatchPool>,
    pub config_watcher: Arc<wconfig::ConfigState>,
    pub reactive_handler: &'static reactive::ReactiveHandler,
    pub poller: Arc<Poller>,
    pub messagebus: Arc<backend::messagebus::MessageBus>,
    pub subagent_watcher: Arc<backend::subagent_watcher::SubagentWatcher>,
    pub history_service: Arc<backend::history::HistoryService>,
}

/// Event infrastructure + all background task spawns that don't need
/// `AppState` to exist yet: event bus/broker, editor file watcher, config
/// watcher, sysinfo/watchdog/activity loops, the reactive handler + poller,
/// the cloud push subscriber, messaging bridges (Discord/Telegram/Slack/
/// WhatsApp), docsite dir, messagebus, subagent watcher, history service,
/// and the session archiver.
pub fn spawn_background_subsystems(
    mstore: &Arc<Store>,
    filestore: &Arc<FileStore>,
    id_store: &Arc<Store>,
    identity_store: &Arc<Store>,
    work_store: &Arc<Store>,
) -> BackgroundSubsystems {
    install_process_wide(mstore, id_store, identity_store);

    // Event infrastructure
    let event_bus = Arc::new(EventBus::new());
    let broker = Arc::new(Broker::new());
    backend::transcript::append::install_resync_broker(broker.clone());
    start_watches(&broker);

    // Bridge MPS events to WebSocket clients via EventBus
    let bridge = backend::eventbus::EventBusBridge::new(event_bus.clone());
    broker.set_client(Box::new(bridge));
    // Remote connections' status changes, from wherever a connection is used.
    backend::remote::link::init(broker.clone());
    // The History pane's agent list: one event while transcripts change (`history_changed.rs`).
    backend::history_changed::spawn_publisher(broker.clone());

    // Shared filesystem-watcher framework — constructed once, before any
    // consumer, all three of which now build on it (see
    // SPEC_SHARED_FS_WATCHER_FRAMEWORK_2026_08_07.md §5's migration order:
    // config_watcher_fs first, editor+media here, native memory as a future
    // consumer).
    let fs_watch_pool = backend::fs_watch::FsWatchPool::new();

    // Watches files open in editor/preview panes, publishing a per-block
    // wake signal on external changes. See SPEC_EDITOR_LIVE_FILE_RELOAD_2026_07_18.md.
    let editor_file_watcher = backend::editor_file_watcher::EditorFileWatcher::new(fs_watch_pool.clone(), broker.clone());

    // Watches directories a Media pane is pointed at, publishing a per-block
    // wake signal when a matching-extension file changes. See
    // SPEC_MEDIA_PANE_2026_07_26.md.
    let media_file_watcher = backend::media_file_watcher::MediaFileWatcher::new(fs_watch_pool.clone(), broker.clone());

    // Watches folders open in Files panes (`fs.watch`), publishing a
    // per-block "re-list this folder" signal. See
    // SPEC_FILE_BROWSER_PANE_2026_10_01.md §6.3.
    let files_watcher = backend::files_watcher::FilesWatcher::new(fs_watch_pool.clone(), broker.clone());

    deploy_shell_integration();

    let config_watcher = start_config_watchers(&fs_watch_pool, &event_bus, &broker);
    move_voice_key_into_vault(identity_store);

    spawn_sampling_loops(mstore, filestore, work_store, &event_bus, &broker, &config_watcher);

    let (reactive_handler, poller) = set_up_reactive_handler(mstore);
    crate::server::reactive::replay::attach_store(Arc::clone(mstore), &broker);
    crate::backend::jekt_dedup::attach_store(Arc::clone(mstore));
    crate::backend::jekt_outbox::attach_store(Arc::clone(mstore));
    crate::muxbus::relay_watch::set_delivery_check(crate::server::jekt_receipt_out::delivered_at_relay);
    crate::muxbus::relay_watch::attach_store(Arc::clone(mstore), reactive_handler);

    start_cloud_services(mstore, id_store, &event_bus, &broker, &config_watcher);

    super::messaging_bridges::start_messaging_bridges(&config_watcher);

    // Set up docsite directory
    if let Some(app_path) = base::get_mux_app_path() {
        let docsite_dir = app_path.join("docsite");
        docsite::set_docsite_dir(docsite_dir);
    }

    // Local MessageBus for inter-agent communication
    let messagebus = Arc::new(backend::messagebus::MessageBus::new());

    let subagent_watcher = start_subagent_watcher(mstore, id_store, identity_store, &broker, &event_bus);

    // History service — discovers and indexes past CLI agent conversations
    let history_service = Arc::new(backend::history::HistoryService::new());
    history_service.warm_in_background();

    warm_agent_clis(mstore);

    start_archive_keeping(mstore, filestore);

    start_provider_session_sweep(mstore, &config_watcher);
    start_provider_session_report(&config_watcher);
    start_history_compact_migration(&config_watcher, mstore, filestore);

    BackgroundSubsystems {
        event_bus,
        broker,
        editor_file_watcher,
        media_file_watcher,
        files_watcher,
        fs_watch_pool,
        config_watcher,
        reactive_handler,
        poller,
        messagebus,
        subagent_watcher,
        history_service,
    }
}


/// What is installed once for the whole process, before anything that may use it: the build slot, and the stores
/// that writing a config file outside AgentMux's folders reads (`outside_files.rs`).
fn install_process_wide(mstore: &Arc<Store>, id_store: &Arc<Store>, identity_store: &Arc<Store>) {
    install_build_slot();
    crate::server::outside_files::install(mstore.clone(), id_store.clone(), identity_store.clone());
}

/// Agents' cargo waits for the host-wide build slot (build_slot.rs).
fn install_build_slot() {
    std::thread::spawn(|| match agentmux_common::build_slot::install_for_current_user() {
        Ok(done) if !done.foreign.is_empty() => tracing::warn!(files = ?done.foreign, "build slot: left a cargo that is not ours in place"),
        Ok(done) if !done.written.is_empty() => tracing::info!(files = ?done.written, "build slot installed"),
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "build slot: not installed"),
    });
    // A holder that has used no CPU for 10 minutes is shown as idle and its agent told once.
    backend::build_slot_idle::install();
}

/// The watches that tell the person of trouble nobody asked about: a panic, or a system update under the running app.
fn start_watches(broker: &Arc<Broker>) {
    backend::panic_watch::start_reporter(broker.clone());
    backend::update::replaced::watch(broker.clone());
}

/// Deploys the shell integration scripts at startup, whichever pane is opened first.
fn deploy_shell_integration() {
    // Deploy shell integration scripts (muxlog.mjs/muxspect.mjs + rcfiles)
    // unconditionally at startup, not opportunistically from a specific
    // controller's spawn path. Previously the only call site was
    // `ShellController::start`'s interactive (empty-command) branch
    // (`blockcontroller/shell/lifecycle.rs`) — a user whose first-ever pane
    // in a fresh data dir is an Agent pane (persistent/subprocess/acp, which
    // never hits that branch) would never get the scripts deployed at all,
    // so even muxspect's own documented `node ~/.agentmux/shell/muxspect.mjs`
    // direct-path fallback would ENOENT (codex P1 on PR #2380 — a latent gap
    // in muxlog's identical deployment mechanism that PR newly depends on).
    // `deploy_scripts` is idempotent (skips if its version marker already
    // matches), so calling it here in addition to the existing call site is
    // safe, not a double-write race.
    // Two roots, deliberately:
    //   * the per-instance root the shells actually source (isolation, I6), and
    //   * the stable `~/.agentmux/shell` path docs/MUXSPECT.md and docs/MUXSH.md
    //     tell users to invoke directly, which must stay predictable.
    let base = backend::shellintegration::integration_base();
    backend::shellintegration::deploy_scripts(&base);
    backend::shellintegration_prune::stamp_instance(&base, &backend::base::get_mux_data_dir());
    backend::shellintegration::deploy_scripts(&backend::shellintegration::documented_shell_root());
    prune_stale_shell_integration(base);
}

/// Removes the `~/.agentmux/shell/<hash>` folders of instances whose data dir is gone. In the
/// background: it reads every instance's folder listing. See `shellintegration_prune`.
fn prune_stale_shell_integration(current_base: std::path::PathBuf) {
    let home_override = std::env::var_os("AGENTMUX_HOME_OVERRIDE");
    if !backend::shellintegration_prune::may_tidy_the_persons_home(home_override.as_deref()) {
        return;
    }
    std::thread::spawn(move || {
        let user_home = backend::base::get_home_dir();
        let home = user_home.join(".agentmux");
        let live = backend::shellintegration_prune::live_instance_data_dirs(&home);
        let history = user_home.join(".zsh_history");
        let report = backend::shellintegration_prune::prune_stale_integration_dirs(&home.join("shell"), &current_base, &live, &history);
        if report != backend::shellintegration_prune::PruneReport::default() {
            tracing::info!(
                removed = report.removed,
                stamped = report.stamped,
                unattributed = report.unattributed,
                "shell integration folders of instances that are gone"
            );
        }
    });
}

/// A Groq key left in settings.json as plain text goes into the Vault, and the setting becomes a `vault:<id>`
/// reference (#47636). Decided from the value alone each start, so it runs once in practice and never leaves a
/// marker. In the background: the Vault's seal key may need the OS keychain.
pub(crate) fn move_voice_key_into_vault(identity_store: &Arc<Store>) {
    let store = identity_store.clone();
    std::thread::spawn(move || {
        let path = backend::config_watcher_fs::resolve_settings_dir().join("settings.json");
        let current = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| agentmux_common::settings_jsonc::parse_jsonc(&text))
            .and_then(|v| v.get("voice:groqApiKey").and_then(|k| k.as_str()).map(str::to_string));
        match backend::vault::setting_key::move_setting(&store, "voice:groqApiKey", "Groq key (voice input)", current.as_deref(), backend::config_watcher_fs::merge_settings_to_disk) {
            Ok(Some(_)) => {
                // The last-good copy of the file held the plain key too: refreshed now, not at the next reload.
                backend::config_watcher_fs::refresh_last_good();
                tracing::info!("the Groq key in settings.json was moved into the Vault");
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "the Groq key in settings.json could not be moved into the Vault; it stays where it is"),
        }
    });
}

/// Creates the config state and starts the watchers for settings, widgets and the start page.
fn start_config_watchers(
    fs_watch_pool: &Arc<backend::fs_watch::FsWatchPool>,
    event_bus: &Arc<EventBus>,
    broker: &Arc<Broker>,
) -> Arc<wconfig::ConfigState> {
    // Config watcher (created before sysinfo loop so it can read telemetry:interval)
    let config_watcher = Arc::new(wconfig::ConfigState::with_config(wconfig::build_default_config()));

    // Load user's settings.json from disk (merges with defaults)
    backend::config_watcher_fs::load_settings_from_disk(&config_watcher);
    // The AgentMux Cloud gateway (`cloud:gateway`) for this run, before anything talks to the cloud.
    crate::muxbus::gateway::init(config_watcher.extra_str(crate::muxbus::gateway::SETTING_KEY).as_deref());

    // Watch settings.json for changes and broadcast to WebSocket clients
    backend::config_watcher_fs::spawn_settings_watcher(
        fs_watch_pool.clone(),
        config_watcher.clone(),
        event_bus.clone(),
    );

    // The user's own widgets.json beside settings.json, merged over the
    // built-in widgets (Pane Tab contract Phase 6: where an `ext:` widget is
    // added). Same load-then-watch shape, same pool.
    backend::user_widgets::load_user_widgets_from_disk(&config_watcher);
    backend::user_widgets::spawn_user_widgets_watcher(
        fs_watch_pool.clone(),
        config_watcher.clone(),
        event_bus.clone(),
        broker.clone(),
    );

    // Browser pane start page — same load-then-watch shape as settings.json
    // above, on the SAME fs_watch_pool instance, so it rides the existing
    // GetFullConfig/live-broadcast pipeline instead of a parallel one. See
    // docs/specs/SPEC_BROWSER_PANE_START_PAGE_2026_09_16.md §3.2.
    backend::browser_start_page::load_start_page_from_disk(&config_watcher);
    backend::browser_start_page::spawn_start_page_watcher(
        fs_watch_pool.clone(),
        config_watcher.clone(),
        event_bus.clone(),
    );
    config_watcher
}

/// A prompt a harness has answered with nothing for two minutes gets a "No answer yet" row instead of an endless "Working…"
/// (`first_answer_watch`).
fn spawn_first_answer_watch(mstore: &Arc<Store>, event_bus: &Arc<EventBus>) {
    let (store, bus) = (Arc::clone(mstore), Arc::clone(event_bus));
    tokio::spawn(async move {
        backend::blockcontroller::first_answer_watch::run(store, bus).await;
    });
}

/// Starts the sampling and watching loops that need no app state.
fn spawn_sampling_loops(
    mstore: &Arc<Store>,
    filestore: &Arc<FileStore>,
    work_store: &Arc<Store>,
    event_bus: &Arc<EventBus>,
    broker: &Arc<Broker>,
    config_watcher: &Arc<wconfig::ConfigState>,
) {
    // Say in the log when the runtime stops running tasks, and for how long.
    backend::stall_watch::start();

    // Start sysinfo collection loop (interval configurable via telemetry:interval)
    let sysinfo_broker = broker.clone();
    let sysinfo_config = config_watcher.clone();
    let label_store = Arc::clone(mstore);
    let pane_sampler = backend::sampler::panes::tower_sampler(move |id| {
        backend::tower::sampler::block_label(&label_store, id)
    });
    // On its own thread, not a task: the tick must not wait for the runtime it measures.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Err(e) = backend::sampler::thread::spawn(sysinfo_broker, sysinfo_config, "local".to_string(), pane_sampler, stop) {
        tracing::error!(error = %e, "sysinfo: the sampler thread did not start; no CPU, memory or network samples");
    }

    // Start agent process watchdog (kills panes that exceed max-runtime or idle-output limits)
    let watchdog_config = config_watcher.clone();
    let watchdog_store = Arc::clone(mstore);
    // The work queue's store (`AppState::work_store`): a stopped agent's claims are released there.
    let watchdog_work_store = Arc::clone(work_store);
    let watchdog_broker = broker.clone();
    tokio::spawn(async move {
        backend::blockcontroller::watchdog::run_watchdog_loop(watchdog_config, watchdog_store, watchdog_work_store, watchdog_broker).await;
    });

    spawn_first_answer_watch(mstore, event_bus);

    // Recover a missing session title for a running agent (the Swarm row and
    // pane header read it); see activity_watcher.rs —
    // reads reactive::get_global_handler() as its registry, so it needs no
    // AppState and can start before AppState is built (matches sysinfo/watchdog above).
    let activity_mstore = Arc::clone(mstore);
    let activity_filestore = Arc::clone(filestore);
    let activity_event_bus = event_bus.clone();
    // Every ambient call's spend goes to the status bar's totals (ambient/spend.rs).
    crate::ambient::spend::publish_on(event_bus.clone());
    tokio::spawn(async move {
        backend::reactive::activity_watcher::run_agent_summary_loop(
            activity_mstore, activity_filestore, activity_event_bus,
        ).await;
    });

    // The Swarm Supervisor: judges supervised agents' turns as they end and
    // keeps them going (backend/supervisor). Watches the broker's turn ledger,
    // so it needs no AppState either.
    backend::supervisor::watcher::start(
        Arc::clone(mstore),
        Arc::clone(filestore),
        event_bus.clone(),
        broker.clone(),
    );

    // Push each agent's todo checklist + in-flight tool (swarm rows under the
    // agent name). Separate loop from the summary above deliberately: this one
    // is a tail-read + JSON parse with no model call, so it sweeps every 3s
    // instead of 20s — a checklist that lags is worse than none. Same
    // registry, same no-AppState property.
    let progress_filestore = Arc::clone(filestore);
    let progress_mstore = Arc::clone(mstore);
    let progress_broker = broker.clone();
    tokio::spawn(async move {
        backend::reactive::progress_watcher::run_agent_progress_loop(
            progress_filestore, progress_mstore, progress_broker,
        ).await;
    });

    // Keep each agent's repository, branch and uncommitted files fresh for
    // WhoIsWorkingOn and ListConversations (backend/work_facts/git.rs): git
    // runs here, never on a request.
    // The folders a container agent can write are read from this store. Named here, before anything that asks
    // about a folder can run (the loop below names it too, once its task starts).
    backend::fs_ops::container_folders::install(mstore);
    let work_facts_mstore = Arc::clone(mstore);
    tokio::spawn(async move {
        backend::work_facts::git::run_git_refresh_loop(work_facts_mstore).await;
    });

    // The AWS grants file for container agents: a change to it is compared with the record and recorded when it is
    // made, not only when the next container asks (identity::aws_broker::record).
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(15));
        loop {
            tick.tick().await;
            let _ = tokio::task::spawn_blocking(crate::identity::aws_broker::policy::current).await;
        }
    });
}

/// Wires the global reactive handler to the controllers and creates its poller.
fn set_up_reactive_handler(mstore: &Arc<Store>) -> (&'static reactive::ReactiveHandler, Arc<Poller>) {
    // Reactive handler (global singleton) + poller
    // Before the handler records anything: every jekt audit entry is also kept in a file.
    backend::reactive::audit_store::install_for_this_srv();
    let reactive_handler = reactive::get_global_handler();
    keep_reserved_agent_names(mstore, reactive_handler);
    reactive_handler.set_input_sender(Arc::new(|block_id: &str, data: &[u8]| {
        backend::blockcontroller::send_input(
            block_id,
            backend::blockcontroller::BlockInputUnion::data(data.to_vec()),
            None,
        )
    }));
    // Controller-aware delivery (SPEC_AGENT_CONTROL_PROTOCOL §6 / Phase 3): persistent
    // stream-json and ACP agents have no PTY, so muxbus Tier-1 keystroke injection
    // silently misses them. Route those through their structured channel (live stdin /
    // session/prompt) — which also steers the agent mid-turn — and fall back to PTY
    // keystrokes only for terminal-based agents.
    reactive_handler.set_message_sender(Arc::new(|block_id: &str, message: &str, inline: &[serde_json::Value], from: &backend::message_origin::MessageOrigin, expires_at_ms: Option<i64>| {
        match backend::blockcontroller::deliver_agent_message_from(block_id, message, None, from.clone(), inline, expires_at_ms) {
            Ok(backend::blockcontroller::AgentDelivery::Structured) => Ok(reactive::SenderDelivery::Delivered),
            Ok(backend::blockcontroller::AgentDelivery::StructuredDeferred) => Ok(reactive::SenderDelivery::Deferred),
            Ok(backend::blockcontroller::AgentDelivery::Pty) => Ok(reactive::SenderDelivery::Pty),
            Err(e) => Err(e),
        }
    }));
    // Recipient-identity check (issue #2695): before delivering, compare the
    // resolved target's own live, spawn-time-captured identity (queried from
    // the actual controller, independent of reactive_handler's own
    // name/UID-to-block maps) against who the jekt was addressed to. See
    // Controller::agent_id's doc comment for why this can't be derived from
    // reactive_handler's own state.
    reactive_handler.set_agent_identity_confirmer(Arc::new(|block_id: &str| {
        backend::blockcontroller::get_controller(block_id).and_then(|c| c.agent_id())
    }));
    // Stable counterpart to the above (`AGENTMUX_AGENT_ID`, frozen at spawn)
    // — see `Controller::stable_agent_id`'s and `NameBindings::stable`'s
    // doc comments for why a jekt tagged with the stable ID needs its own,
    // independently-sourced confirmer instead of reusing the live one.
    reactive_handler.set_stable_agent_identity_confirmer(Arc::new(|block_id: &str| {
        backend::blockcontroller::get_controller(block_id).and_then(|c| c.stable_agent_id())
    }));
    // The display name the pane's agent has now, from its record by the pane's UID: the controller's live id
    // is the spawn env's slug until a registration or a turn refreshes it, so a renamed agent that respawned
    // and sits idle would refuse a message to its current name, and that refusal starts no turn to refresh it.
    let display_identity_store = Arc::clone(mstore);
    reactive_handler.set_display_identity_confirmer(Arc::new(move |block_id: &str| {
        let uid = backend::blockcontroller::get_controller(block_id).and_then(|c| c.stable_agent_uid())?;
        backend::reactive::sanitize::route_name(&display_identity_store.current_title_of(&uid)?)
    }));
    // Identity M2: the UID confirmer, consulted only for targets that
    // resolved by UID — see `Handler::uid_identity_confirmer` for why it is
    // a separate check and why `None` must mean "unverifiable".
    reactive_handler.set_uid_identity_confirmer(Arc::new(|block_id: &str| {
        backend::blockcontroller::get_controller(block_id).and_then(|c| c.stable_agent_uid())
    }));
    // Identity M2: liveness — the garbage collector that replaces
    // eviction-by-name (spec §4.4.4 Q9). A block with no controller is dead
    // and is swept when a name it held is resolved.
    reactive_handler.set_block_liveness(Arc::new(|block_id: &str| {
        backend::blockcontroller::get_controller(block_id).is_some()
    }));
    // A slug or display name an agent was renamed from still reaches it, once
    // no live name or current one has (SPEC_FORK_SLUG_MIGRATION_2026_10_22.md
    // Phase 1; `former_names` for display names).
    let former_slug_store = Arc::clone(mstore);
    reactive_handler.set_former_slug_resolver(Arc::new(move |name: &str| {
        former_slug_store.former_name_owner(name).ok().flatten().map(|owner| owner.uid)
    }));
    // And the route form of an agent's current display name ("Naki-2" for
    // "Naki #2"), which only a pane that had a typed turn is registered
    // under: delivery only, before former names (#1459).
    let display_route_store = Arc::clone(mstore);
    reactive_handler.set_display_route_resolver(Arc::new(move |name: &str| {
        display_route_store.display_route_owner(name).ok().flatten().map(|owner| owner.uid)
    }));
    let poller = Arc::new(Poller::new(
        PollerConfig {
            muxbus_url: None,
            muxbus_token: None,
            poll_interval_secs: reactive::DEFAULT_POLL_INTERVAL_SECS,
        },
        reactive_handler,
    ));
    (reactive_handler, poller)
}

/// Starts cloud delivery and the services that follow the account.
fn start_cloud_services(
    mstore: &Arc<Store>,
    id_store: &Arc<Store>,
    event_bus: &Arc<EventBus>,
    broker: &Arc<Broker>,
    config_watcher: &Arc<wconfig::ConfigState>,
) {
    // Cloud delivery's state for the UI, the sign-in notification and the
    // agents' pause/resume notes. Reads nothing from the keychain itself.
    crate::muxbus::delivery_status::install(event_bus.clone(), broker.clone());
    // Each service's reachability for the status bar, and its probes.
    crate::connectivity::install(event_bus.clone());
    // Cloud push subscriber — single WS connection per sidecar that the cloud
    // uses to push reactive injections instead of polling. The WS connection
    // itself is a no-op until the user connects via muxbus.login, but
    // `init_global` registers the muxbus credential with the broker
    // scheduler unconditionally, which calls `Store::muxbus_is_fresh()` —
    // a real, synchronous OS-keychain read — almost immediately. That read
    // is the automatic (non-user-triggered) keychain touch
    // docs/retro/retro-macos-muxbus-keychain-prompt-storm-2026-08-19.md
    // investigates; skipping `init_global` entirely is not a no-op the way
    // the comment above might suggest.
    //
    // `AGENTMUX_DISABLE_CLOUD_SUBSCRIBER` exists so `crates/srv/tests/
    // integration_test.rs` can spawn the real binary without that read
    // firing. Those tests spawn an ad-hoc/dev-signed `target/debug`
    // binary, which is never on the Keychain ACL's trusted-signature list
    // (only specific notarized, Developer-ID-signed installs are) — so
    // every spawned test process gets its own interactive consent prompt
    // for the SAME real credential, on whatever macOS account happens to
    // be running the test. Confirmed live: a `cargo test -p agentmux-srv`
    // run produced 4 near-simultaneous prompts, one per spawned subprocess,
    // on a shared dev machine. Off by default — the shipped app and `task
    // dev` must keep muxbus reconnect-on-launch working exactly as before.
    //
    // `isolated_muxbus_reconnect_enabled()` closes a second, broader gap
    // the env-var flag above doesn't (see
    // docs/retro/retro-macos-0560-stale-cef-cache-launch-crash-2026-09-16.md):
    // every local `task package`/`task package:macos`/`task package:linux`
    // build bakes a brand-new, randomized per-build channel (and, on
    // macOS, a bundle identifier derived from it) into the binary, so it
    // is a never-before-seen code signature to the Keychain every single
    // time — the SAME already-`Always Allow`'d muxbus credential prompts
    // again on every fresh local build, indefinitely. Only on macOS: Windows
    // and Linux read the stored sign-in without a prompt, so there a local
    // channel reconnects at launch like any other. Unlike
    // `isolated_settings_enabled` (which also
    // isolates `task dev`'s `dev-<branch>` channel), this flag deliberately
    // exempts `dev-*` — see its own doc comment for why a per-branch-stable
    // dev channel doesn't have the per-build-random-identity problem this
    // one exists to solve. Skipping this eager call is also NOT permanent
    // for the process's lifetime on an isolated channel: `muxbus.login`
    // lazily initializes the subscriber the moment the user explicitly
    // logs in (see `muxbus_handlers.rs`), and `muxbus.status` gates on
    // subscriber presence rather than re-deriving this same channel check,
    // so it starts working immediately after that login with no restart
    // required.
    let muxbus_reason = agentmux_common::isolated_muxbus_reconnect_reason();
    // A SQL read of this channel's own row: it never touches the keychain.
    let own_sign_in = id_store.muxbus_has_own_sign_in();
    if !crate::muxbus::person_account_relay_allowed() {
        tracing::info!("cloud_subscriber: init_global skipped (person account relay is not offered)");
    } else if cloud_subscriber_disabled_from_env() {
        tracing::info!("cloud_subscriber: init_global skipped (AGENTMUX_DISABLE_CLOUD_SUBSCRIBER)");
    } else if skip_cloud_subscriber(muxbus_reason, own_sign_in) {
        tracing::info!(
            reason = muxbus_reason.as_str(),
            "cloud_subscriber: init_global skipped (ISOLATED — channel-scoped, no automatic MuxBus reconnect)"
        );
    } else {
        if muxbus_reason.is_isolated() {
            tracing::info!("cloud_subscriber: reconnecting this channel's own MuxBus sign-in");
        }
        crate::muxbus::cloud_subscriber::CloudSubscriber::init_global(id_store.clone());
    }
    // W3-S D1b: publish each agent's instance-certified WAN key to the
    // account's cloud directory. Not gated on the subscriber: a logged-out
    // or isolated channel simply finds no token and publishes nothing.
    if crate::muxbus::person_account_relay_allowed() {
        crate::muxbus::wan_publish::spawn(mstore.clone(), id_store.clone());
    }
    // What a restart into a new version would lose, before one can start.
    crate::backend::update::unsaved_files::init(mstore.clone(), crate::server::operator_proof::window_open_now);
    // Whether a newer release exists: checked and staged in the background, and when asked
    // (SPEC_BACKGROUND_UPDATES_ONE_CLICK_RESTART).
    crate::backend::update::init(event_bus.clone(), config_watcher.clone());
    // Provider CLI versions published between releases. Does nothing while this build trusts no key for them.
    crate::backend::toolchain::spawn(config_watcher.clone());
    // Whether this start is an upgrade, for the note resumed agents get.
    crate::backend::upgrade_notice::init(mstore.clone());
    // The sensitive requests the last run left open are settled here: a few are asked again, the rest end and who has to know
    // is told.
    crate::backend::sensitive_restart::start(mstore.clone(), broker.clone());
    // What the last quit stopped of the agents' background work, to tell them.
    crate::backend::background_work::init();
}

/// Starts the watcher for subagents spawned by Claude Code sessions.
fn start_subagent_watcher(
    mstore: &Arc<Store>,
    id_store: &Arc<Store>,
    identity_store: &Arc<Store>,
    broker: &Arc<Broker>,
    event_bus: &Arc<EventBus>,
) -> Arc<backend::subagent_watcher::SubagentWatcher> {
    // Subagent watcher — monitors Claude Code session dirs for spawned subagents
    let subagent_watcher = backend::subagent_watcher::SubagentWatcher::spawn(
        event_bus.clone(),
        mstore.clone(),
        id_store.clone(),
        identity_store.clone(),
    );
    // Wires `subagent:backfill_status` (scoped, persisted MPS event) — see
    // `SubagentWatcher`'s `broker` field doc comment for why this is a
    // post-construction setter rather than a constructor parameter.
    subagent_watcher.set_broker(broker.clone());
    // Registered as a global so blockcontroller/persistent/stdout_reader.rs's turn-end
    // reconciliation hook (SPEC_SUBAGENT_LIVE_RECONCILIATION_AND_RETIRE_
    // 2026_07_20 Phase A) can reach it without threading an Arc through
    // PersistentSubprocessController::new and every one of its callers.
    backend::subagent_watcher::set_global(subagent_watcher.clone());
    subagent_watcher
}

/// Installs the pinned CLI of every provider the user's agents use, in the background.
fn warm_agent_clis(mstore: &Arc<Store>) {
    // Install the pinned CLI of every provider the user's own agents use, in
    // the background, so the first open after a pin bump doesn't wait on npm
    // (SPEC_AGENT_OPEN_LATENCY_2026_09_27.md §4.1). Templates don't count:
    // they span every provider. AGENTMUX_NO_CLI_WARM=1 turns it off.
    if std::env::var("AGENTMUX_NO_CLI_WARM").map_or(true, |v| v != "1") {
        match (
            agentmux_common::DataPaths::from_env(),
            mstore.agent_def_list(),
        ) {
            (Some(paths), Ok(defs)) => {
                let providers: Vec<String> = defs
                    .into_iter()
                    .filter(|d| d.is_seeded != 1)
                    .map(|d| d.provider)
                    .collect();
                backend::cli_install::warm_used_providers(paths, providers);
            }
            (_, Err(e)) => {
                tracing::warn!(error = %e, "cli warm-up: cannot list agent definitions; skipped")
            }
            (None, _) => tracing::warn!("cli warm-up: no data paths; skipped"),
        }
    }
}

/// Ends the provider sessions an agent has left or let go idle: proves the history holds what their files hold, then
/// removes the files by session id. It reads the switch and the idle limit each time and does nothing while the
/// switch is off (`history:sessionfilesweep`, on unless set to false).
fn start_provider_session_sweep(mstore: &Arc<Store>, config: &Arc<wconfig::ConfigState>) {
    let (mstore, config) = (Arc::clone(mstore), Arc::clone(config));
    let flag = Arc::clone(&config);
    tokio::spawn(run_flagged_sweeps(move || backend::provider_sessions::Policy::from_extra(&flag.get_settings().extra).enabled, move || {
        let (mstore, config) = (Arc::clone(&mstore), Arc::clone(&config));
        async move {
            let policy = backend::provider_sessions::Policy::from_extra(&config.get_settings().extra);
            if !policy.enabled {
                return;
            }
            let registry = mstore.shared_agent_registry();
            let swept = tokio::task::spawn_blocking(move || {
                backend::provider_sessions::sweep_global(&backend::provider_sessions::Roots::from_env(), &policy, agentmux_common::time::now_ms(), registry)
            })
            .await;
            match swept {
                Ok(Some(report)) => tracing::info!(?report, "provider session sweep complete"),
                Ok(None) => tracing::debug!("provider session sweep skipped: no global transcript store or no lease store"),
                Err(e) => tracing::warn!(error = %e, "provider session sweep failed"),
            }
        }
    }));
}

/// The report-only pass over the provider session files no segment log names (`history:sessionfilereport`, off
/// unless set): the sweep's own owner test and proof, a table of sessions beside the store and one totals line in the
/// log. It removes, imports and locks nothing, and does nothing while the setting is off.
fn start_provider_session_report(config: &Arc<wconfig::ConfigState>) {
    let config = Arc::clone(config);
    let flag = Arc::clone(&config);
    tokio::spawn(run_flagged_sweeps(move || backend::provider_sessions::report_enabled(&flag.get_settings().extra), move || {
        let config = Arc::clone(&config);
        async move {
            let extra = config.get_settings().extra.clone();
            if !backend::provider_sessions::report_enabled(&extra) {
                return;
            }
            let idle_days = backend::provider_sessions::Policy::from_extra(&extra).idle_days;
            let done = tokio::task::spawn_blocking(move || {
                backend::provider_sessions::report_global(&backend::provider_sessions::Roots::from_env(), idle_days, agentmux_common::time::now_ms())
            })
            .await;
            match done {
                Ok(Some(Ok(totals))) => tracing::info!(
                    sessions = totals.sessions,
                    bytes = totals.bytes,
                    removable_bytes = totals.removable_bytes(),
                    by_why = ?totals.by_why,
                    "provider session report complete"
                ),
                Ok(Some(Err(why))) => tracing::warn!(why, "provider session report skipped"),
                Ok(None) => tracing::debug!("provider session report skipped: no global transcript store"),
                Err(e) => tracing::warn!(error = %e, "provider session report failed"),
            }
        }
    }));
}

/// The reduce pass of the compact-form upgrade (spec section 9): a minute after start, then every ten minutes, and at once
/// (within a minute) when `history:compactmigrate` or its dry run is turned on. Each zone is rewritten beside its old file and
/// swapped in one transaction; a zone that fails a check is left as it was.
fn start_history_compact_migration(config: &Arc<wconfig::ConfigState>, mstore: &Arc<Store>, filestore: &Arc<FileStore>) {
    let config = Arc::clone(config);
    let (mstore, filestore) = (Arc::clone(mstore), Arc::clone(filestore));
    let flag = Arc::clone(&config);
    tokio::spawn(run_flagged_sweeps_every(HISTORY_PASS_EVERY, move || backend::transcript::migrate_run::Policy::from_extra(&flag.get_settings().extra).enabled, move || {
        let config = Arc::clone(&config);
        let (mstore, filestore) = (Arc::clone(&mstore), Arc::clone(&filestore));
        async move {
            let policy = backend::transcript::migrate_run::Policy::from_extra(&config.get_settings().extra);
            if !policy.enabled {
                return;
            }
            // The pass stops between windows when the setting is turned off while it runs. (A quit ends
            // the process; a swap is one transaction, so a pass cut off there leaves the old file.)
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let watcher = {
                let (config, stop) = (Arc::clone(&config), Arc::clone(&stop));
                tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                        if !backend::transcript::migrate_run::Policy::from_extra(&config.get_settings().extra).enabled {
                            stop.store(true, std::sync::atomic::Ordering::Relaxed);
                            return;
                        }
                    }
                })
            };
            let ran = tokio::task::spawn_blocking(move || {
                use backend::transcript::migrate_run::{pass_copies, pass_global};
                let reduced = pass_global(&policy, &stop);
                // Then the per-channel copies, each checked against the store the pass just reduced.
                (reduced, pass_copies(&policy, &stop, &filestore, &mstore))
            })
            .await;
            watcher.abort();
            match ran {
                Ok((Some(summary), copies)) => {
                    // A pass that settled every zone is what lets Claude's own retention be lowered (providers.rs).
                    backend::transcript::migrate_run::record_pass(&summary, copies.as_ref());
                    tracing::info!(?summary, "history compact migration pass complete");
                    if let Some(copies) = copies {
                        tracing::info!(?copies, "history per-channel copies pass complete");
                    }
                }
                Ok((None, _)) => tracing::debug!("history compact migration skipped: no global transcript store"),
                Err(e) => tracing::warn!(error = %e, "history compact migration pass failed"),
            }
        }
    }));
}

/// What is done with archives from the start on: inactive sessions are archived, and finished moves' archives removed.
fn start_archive_keeping(mstore: &Arc<Store>, filestore: &Arc<FileStore>) {
    start_session_archiver(mstore, filestore);
    start_move_archive_sweep(mstore);
}

/// At a start, removes the archives of moves that no move needs any more (a move brought back, declined or given up, or one that
/// stopped before it was kept): they hold an agent's memory and conversation as they are.
fn start_move_archive_sweep(mstore: &Arc<Store>) {
    let mstore = Arc::clone(mstore);
    tokio::task::spawn_blocking(move || {
        let removed = crate::server::app_api::agent_move::sweep_unneeded(&mstore);
        if removed > 0 {
            tracing::info!(removed, "removed the archives and journals of moves that are over");
        }
    });
}

/// Starts the sweeps that archive sessions inactive for a week.
fn start_session_archiver(mstore: &Arc<Store>, filestore: &Arc<FileStore>) {
    // Session archiver — auto-archive sessions inactive for >7 days. Archives are kept forever.
    // Skip if home directory can't be determined (would otherwise fall back to a
    // relative path and create archives under the current working directory).
    if let Some(archive_dir) = backend::session_archive::default_archive_dir() {
        let archiver = Arc::new(backend::session_archive::SessionArchiver::new(
            mstore.clone(),
            filestore.clone(),
            backend::session_archive::INACTIVE_DAYS,
            archive_dir,
        ));
        tokio::spawn(run_archive_sweeps(move || {
            let archiver = Arc::clone(&archiver);
            async move {
                match archiver.sweep().await {
                    Ok(stats) => tracing::info!(?stats, "session archiver sweep complete"),
                    Err(e) => tracing::warn!(error = %e, "session archiver sweep failed"),
                }
            }
        }));
    } else {
        tracing::warn!("session archiver: home dir unavailable, archiver disabled");
    }
}


/// Should `CloudSubscriber::init_global` be skipped this run?
///
/// Presence-based, matching the `AGENTMUX_DEV`/`AGENTMUX_TRAY` idiom
/// elsewhere in this codebase. See the call site's doc comment for why
/// skipping this matters: `init_global` triggers a real, synchronous
/// OS-keychain read almost immediately, which macOS gates behind an
/// interactive consent prompt for any process whose code signature isn't
/// on the target credential's trusted-signer ACL — exactly the case for an
/// ad-hoc/dev-signed `target/debug` binary spawned by an integration test.
fn cloud_subscriber_disabled_from_env() -> bool {
    std::env::var("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER").is_ok()
}

/// Should the boot-time MuxBus reconnect be skipped on this channel?
///
/// The macOS default isolation (`ChannelDefaultIsolated`) exists so a never-before-seen local
/// build doesn't read a keychain entry that prompts for its signature. A channel signs in to
/// MuxBus on its own (`muxbus:channel:<ch>`, never the host-wide set), so a channel with no
/// sign-in of its own has nothing to read and stays skipped; one that has its own reconnects, as
/// on Windows and Linux. Otherwise an in-app upgrade (the same channel, a new version) came back
/// signed out on every version (stockroom, 0.60.6). An explicit `AGENTMUX_ISOLATED_MUXBUS=1`
/// still skips.
fn skip_cloud_subscriber(reason: agentmux_common::IsolatedMuxbusReconnectReason, own_sign_in: bool) -> bool {
    use agentmux_common::IsolatedMuxbusReconnectReason as Reason;
    match reason {
        Reason::ExplicitOptIn => true,
        Reason::ChannelDefaultIsolated => !own_sign_in,
        Reason::ExplicitOptOut | Reason::LocalChannelNoPrompt | Reason::ChannelDefaultGlobal => false,
    }
}

/// The session archiver sweeps a minute after srv starts, then hourly. Waiting
/// the full hour first meant an srv restarted more often than hourly never
/// archived anything.
const ARCHIVE_FIRST_SWEEP: std::time::Duration = std::time::Duration::from_secs(60);
const ARCHIVE_SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(3600);
/// The history reduce pass runs more often than the hourly sweeps: it rewrites only what was appended since its last
/// boundary, so a pass every ten minutes has a tenth of the lines to join and the rewrite stays far below its cap.
const HISTORY_PASS_EVERY: std::time::Duration = std::time::Duration::from_secs(600);

/// How often a flagged pass looks at its flag.
const FLAG_LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Run `sweep` on the archiver's schedule (a minute after start, then hourly) while `flag_on` says it is on, and also as soon
/// as the flag is turned on: it is looked at every minute (the settings are in memory), and a flag that has gone from off to
/// on since the last look runs the pass then, and the hourly wait starts again from it. A pass whose flag is off is not run;
/// one whose flag stays on is not run twice inside the hour. A pass that is running is not interrupted by a look. Never returns.
async fn run_flagged_sweeps<F, Fut>(flag_on: impl Fn() -> bool, sweep: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    run_flagged_sweeps_every(ARCHIVE_SWEEP_EVERY, flag_on, sweep).await
}

/// [`run_flagged_sweeps`] with its own period between passes.
async fn run_flagged_sweeps_every<F, Fut>(every: std::time::Duration, flag_on: impl Fn() -> bool, mut sweep: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let mut looks = tokio::time::interval_at(tokio::time::Instant::now() + ARCHIVE_FIRST_SWEEP, FLAG_LOOK_EVERY);
    looks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut was_on = flag_on();
    let mut next_sweep = tokio::time::Instant::now() + ARCHIVE_FIRST_SWEEP;
    loop {
        looks.tick().await;
        let on = flag_on();
        let turned_on = on && !was_on;
        was_on = on;
        if on && (turned_on || tokio::time::Instant::now() >= next_sweep) {
            sweep().await;
            next_sweep = tokio::time::Instant::now() + every;
        } else if tokio::time::Instant::now() >= next_sweep {
            // Due while the flag is off: nothing to run, and the next try is an hour on (or the moment the flag is turned on).
            next_sweep = tokio::time::Instant::now() + every;
        }
    }
}

/// Run `sweep` on the session archiver's schedule. Never returns.
async fn run_archive_sweeps<F, Fut>(mut sweep: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    tokio::time::sleep(ARCHIVE_FIRST_SWEEP).await;
    loop {
        sweep().await;
        tokio::time::sleep(ARCHIVE_SWEEP_EVERY).await;
    }
}

#[cfg(test)]
mod archive_schedule_tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn the_archiver_sweeps_a_minute_after_start_then_hourly() {
        let sweeps = Arc::new(AtomicU32::new(0));
        let counter = Arc::clone(&sweeps);
        let task = tokio::spawn(run_archive_sweeps(move || {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        }));
        tokio::time::sleep(Duration::from_secs(59)).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 0);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 1, "the first sweep comes after a minute, not an hour");
        tokio::time::sleep(Duration::from_secs(3600)).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 2, "then hourly");
        task.abort();
    }
}

#[cfg(test)]
mod flagged_sweep_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::Duration;

    fn spawn(on: &Arc<AtomicBool>) -> (Arc<AtomicU32>, tokio::task::JoinHandle<()>) {
        let sweeps = Arc::new(AtomicU32::new(0));
        let (counter, flag) = (Arc::clone(&sweeps), Arc::clone(on));
        let task = tokio::spawn(run_flagged_sweeps(
            move || flag.load(Ordering::SeqCst),
            move || {
                let counter = Arc::clone(&counter);
                async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                }
            },
        ));
        (sweeps, task)
    }

    async fn pass(secs: u64) {
        tokio::time::sleep(Duration::from_secs(secs)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_flag_that_stays_off_never_runs_the_pass() {
        let on = Arc::new(AtomicBool::new(false));
        let (sweeps, task) = spawn(&on);
        pass(3 * 3600 + 5).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 0);
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_flag_that_is_turned_on_runs_one_pass_within_a_minute() {
        let on = Arc::new(AtomicBool::new(false));
        let (sweeps, task) = spawn(&on);
        pass(10 * 60).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 0, "off: nothing ran, at the first sweep's minute or after");
        on.store(true, Ordering::SeqCst);
        pass(61).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 1, "turned on: it ran without waiting for the hour");
        pass(30 * 60).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 1, "and not again while the flag stays on");
        pass(31 * 60).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 2, "then hourly from the run it was turned on for");
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_flag_that_stays_on_runs_a_minute_after_start_then_hourly_and_never_twice_in_a_minute() {
        let on = Arc::new(AtomicBool::new(true));
        let (sweeps, task) = spawn(&on);
        pass(59).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 0);
        pass(2).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 1, "the first pass comes after a minute");
        pass(59 * 60 - 5).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 1, "looking every minute does not run it again");
        pass(66).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 2, "the hourly pass");
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn the_history_pass_runs_every_ten_minutes_while_its_flag_is_on() {
        let sweeps = Arc::new(AtomicU32::new(0));
        let counter = Arc::clone(&sweeps);
        let task = tokio::spawn(run_flagged_sweeps_every(HISTORY_PASS_EVERY, || true, move || {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        }));
        pass(61).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 1, "the first pass comes after a minute");
        pass(9 * 60).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 1, "not before ten minutes have passed");
        pass(61).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 2, "then every ten minutes");
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_flag_turned_off_and_on_again_runs_again_and_one_turned_off_stops_the_hourly_pass() {
        let on = Arc::new(AtomicBool::new(true));
        let (sweeps, task) = spawn(&on);
        pass(61).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 1);
        on.store(false, Ordering::SeqCst);
        pass(2 * 3600).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 1, "off: the hourly pass does not run");
        on.store(true, Ordering::SeqCst);
        pass(61).await;
        assert_eq!(sweeps.load(Ordering::SeqCst), 2, "on again: it runs at once");
        task.abort();
    }
}

#[cfg(test)]
mod cloud_subscriber_gate_tests {
    use super::*;
    use std::sync::Mutex;

    // Serialize: both tests mutate the same process-global env var, and
    // `cargo test` runs tests in parallel by default within one binary.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn defaults_to_enabled_so_shipped_and_dev_behavior_is_unchanged() {
        let _guard = lock();
        std::env::remove_var("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER");
        assert!(
            !cloud_subscriber_disabled_from_env(),
            "must default to false — the shipped app and `task dev` need the \
             real muxbus reconnect-on-launch behavior with no opt-out set"
        );
    }

    #[test]
    fn is_disabled_when_the_var_is_present_regardless_of_value() {
        let _guard = lock();
        // Presence-based, not value-based — matches AGENTMUX_DEV/AGENTMUX_TRAY.
        // An empty value must still disable it; a caller setting the var to
        // "" to mean "off" would otherwise silently get the opposite of
        // what every other flag in this idiom does.
        std::env::set_var("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER", "");
        assert!(cloud_subscriber_disabled_from_env());
        std::env::set_var("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER", "1");
        assert!(cloud_subscriber_disabled_from_env());
        std::env::remove_var("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER");
    }
}

#[cfg(test)]
mod boot_reconnect_tests {
    use super::*;
    use agentmux_common::IsolatedMuxbusReconnectReason as Reason;

    /// stockroom (macOS, a `local-…` channel kept current by in-app upgrades) came back signed out
    /// on every version: the default isolation skipped the reconnect even though the channel had
    /// signed in on its own. A channel with its own sign-in reconnects.
    #[test]
    fn a_channel_with_its_own_sign_in_reconnects_at_boot() {
        assert!(!skip_cloud_subscriber(Reason::ChannelDefaultIsolated, true));
    }

    /// A fresh local build (a new random channel, nothing stored) is still left alone, so the
    /// keychain isn't read for a signature it has never seen.
    #[test]
    fn a_channel_with_no_sign_in_of_its_own_stays_skipped() {
        assert!(skip_cloud_subscriber(Reason::ChannelDefaultIsolated, false));
    }

    #[test]
    fn an_explicit_isolation_still_wins() {
        assert!(skip_cloud_subscriber(Reason::ExplicitOptIn, true));
        assert!(skip_cloud_subscriber(Reason::ExplicitOptIn, false));
    }

    #[test]
    fn every_other_channel_reconnects_as_before() {
        for reason in [Reason::ExplicitOptOut, Reason::LocalChannelNoPrompt, Reason::ChannelDefaultGlobal] {
            assert!(!skip_cloud_subscriber(reason, false), "{reason:?}");
            assert!(!skip_cloud_subscriber(reason, true), "{reason:?}");
        }
    }
}

/// An agent that already has a name the registry now reserves keeps it, and a registration under one is refused otherwise.
/// The stored agents that have one are logged, so each host shows who is affected.
fn keep_reserved_agent_names(mstore: &Arc<Store>, reactive_handler: &reactive::ReactiveHandler) {
    let defs = mstore.agent_def_list().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "reserved names: the stored agents could not be read; none is kept");
        Vec::new()
    });
    let kept: std::collections::HashMap<String, Vec<String>> = defs
        .iter()
        .map(|d| (d.id.clone(), backend::reserved_names::kept_names(&d.slug, &d.name)))
        .filter(|(_, names)| !names.is_empty())
        .collect();
    if !kept.is_empty() {
        tracing::warn!(agents = ?kept.values().flatten().collect::<Vec<_>>(), "stored agents with a reserved name keep it; rename them, no new agent can take one");
    }
    reactive_handler.set_reserved_kept(kept);
}
