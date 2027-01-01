// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Split out of the single-file bootstrap module unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.3).

use super::*;

/// Output of [`bind_listeners_and_network`].
pub struct NetworkBundle {
    pub web_listener: TcpListener,
    pub ws_listener: TcpListener,
    pub web_addr: std::net::SocketAddr,
    pub ws_addr: std::net::SocketAddr,
    pub local_web_url: String,
    /// OS hostname, resolved once here because LAN discovery needs it for its
    /// mDNS TXT records. Carried on the bundle so `build_app_state` can put it
    /// on `AppState` too, rather than resolving it a second time.
    pub hostname: String,
    pub lan_discovery: Arc<backend::lan::discovery::LanDiscoveryController>,
    /// Owns the LAN-facing listeners so `network:lan_discovery` takes effect
    /// live, instead of only at the next startup — see
    /// `backend::lan::listeners`. Needs its router handed to it by `main.rs`
    /// after `build_router`.
    pub lan_listeners: Arc<backend::lan::listeners::LanListenerSupervisor>,
    pub lsp_supervisor: Arc<backend::lsp::LspSupervisor>,
    pub process_tracker: Arc<backend::process_tracker::registry::AgentProcessRegistry>,
    pub process_broker: Arc<crate::broker::ProcessBroker>,
}

/// Step 5: Bind 2 TCP listeners (web + ws — separate ports matching Go), then
/// bring up LAN discovery (mDNS), the LSP supervisor, stale registry cleanup,
/// and the process tracker/broker.
pub async fn bind_listeners_and_network(
    config: &config::Config,
    event_bus: &Arc<EventBus>,
    broker: &Arc<Broker>,
    version: &str,
) -> NetworkBundle {
    let (web_listener, ws_listener) = bind_startup_listeners().await;
    let web_addr = web_listener.local_addr().unwrap();
    let ws_addr = ws_listener.local_addr().unwrap();
    // Always use 127.0.0.1 for the local URL regardless of bind address.
    // When bound to 0.0.0.0, local_addr() returns 0.0.0.0:PORT which is not a
    // valid connect destination (fails on Windows and some Linux configs).
    let local_web_url = format!("http://127.0.0.1:{}", web_addr.port());

    // Make local backend URL available to child processes (PTY shells).
    // the muxbus client (agentbus-client package) reads AGENTMUX_LOCAL_URL for local PTY delivery
    // instead of routing through the cloud muxbus relay.
    std::env::set_var("AGENTMUX_LOCAL_URL", &local_web_url);

    let (hostname, lan_discovery, lan_listeners) =
        start_lan_services(config, event_bus, version, web_addr.port(), ws_addr.port());

    // LSP supervisor — owns LSP server child processes. Nothing spawned
    // until the editor pane calls `lspstart`. Spec:
    // docs/specs/SPEC_EDITOR_LSP_AND_THEMES_2026-05-26.md
    let lsp_supervisor = Arc::new(backend::lsp::LspSupervisor::new(event_bus.clone()));
    lsp_supervisor.spawn_recheck();

    sweep_stale_registry_entries();
    spawn_registry_heartbeat(local_web_url.clone());
    let (process_tracker, process_broker) = start_process_services(broker).await;

    NetworkBundle {
        web_listener,
        ws_listener,
        web_addr,
        ws_addr,
        local_web_url,
        hostname,
        lan_discovery,
        lan_listeners,
        lsp_supervisor,
        process_tracker,
        process_broker,
    }
}

/// The web and ws listeners.
///
/// Startup listeners are ALWAYS loopback-only, regardless of the `network:lan_discovery` setting.
/// LAN reachability is owned entirely by `backend::lan::listeners::LanListenerSupervisor`, which
/// binds one extra socket per non-loopback interface address on these same ports and tears them
/// down when the setting flips off. `main.rs` calls `apply()` with the current setting immediately
/// after the router exists, so a user who already had LAN enabled is reachable from boot, just via
/// the supervisor's sockets rather than a wildcard one here.
///
/// Do NOT reintroduce a conditional `0.0.0.0:0` bind. A wildcard socket holding the port makes the
/// supervisor's per-address binds fail with EADDRINUSE on Linux/macOS (they succeed on Windows,
/// which lacks SO_EXCLUSIVEADDRUSE by default, so the bug reproduces on only two of three
/// platforms). On Linux/macOS that leaves `active` empty, which drives `sync_advertising` to
/// `discovery.apply(false)` and silently switches off the mDNS advertising the user had enabled:
/// an ON→OFF regression on every restart for exactly the users who already opted in. On Windows it
/// instead leaves two sockets on one port with ambiguous accept. Keeping startup strictly loopback
/// makes the supervisor the single owner of every LAN socket on both counts (#3021).
///
/// The scoped `lan_key` (X-AuthKey header, broadcast in the mDNS TXT record) gates only the three
/// LAN-forwarding routes (`lan_or_full_auth_middleware`), not the full auth_key previously
/// broadcast here, which gated the entire API surface (see Config::lan_key's doc comment).
///
/// Loopback, OS-chosen ports — or, headless only, the fixed ports it was given (`--web-port` /
/// `--ws-port`, SPEC_SRV_HEADLESS_MODE_2026_09_26.md). Not headless: the next two free ports of
/// `lan::ports::LAN_PORT_RANGE`, so one firewall rule on that range covers every build and update
/// (SPEC_LAN_FIREWALL_SETUP_2026_10_01 §4.1); OS-chosen only if the range is exhausted.
async fn bind_startup_listeners() -> (TcpListener, TcpListener) {
    if agentmux_common::server_kind::caps().listen_shape != agentmux_common::server_kind::ListenShape::LanPortRange {
        let web_bind = crate::headless::startup_bind_addr(crate::headless::Listener::Web);
        let ws_bind = crate::headless::startup_bind_addr(crate::headless::Listener::Ws);
        let web = crate::headless::bind_exclusive(&web_bind)
            .await
            .unwrap_or_else(|e| panic!("failed to bind web listener on {web_bind}: {e}"));
        let ws = crate::headless::bind_exclusive(&ws_bind)
            .await
            .unwrap_or_else(|e| panic!("failed to bind ws listener on {ws_bind}: {e}"));
        (web, ws)
    } else {
        let bound = backend::lan::ports::bind_startup_listeners().await;
        if !bound.in_range {
            tracing::warn!(
                range = ?backend::lan::ports::LAN_PORT_RANGE,
                "LAN port range exhausted: listening on OS-chosen ports, which a firewall rule on the range does not cover"
            );
        }
        (bound.web, bound.ws)
    }
}

/// LAN discovery (mDNS) and the LAN listener supervisor; returns the host name, resolved once
/// because discovery needs it for its mDNS TXT records.
///
/// Discovery is opt-in to avoid the Windows Firewall prompt: mDNS binds 0.0.0.0:5353 UDP. The
/// setting defaults to false; users opt in via the HostPopover toggle (or by editing
/// settings.json), and the controller supports live start/stop so flipping it needs no restart
/// (docs/specs/lan-discovery-toggle.md).
///
/// Discovery is deliberately NOT applied here. The supervisor is the single driver of
/// `lan_discovery.apply`, so mDNS can never advertise an endpoint before (or without) a socket
/// actually listening on it. `main.rs` reads the setting and calls `lan_listeners.apply(..)` as
/// soon as the router exists (the router it needs to serve), which reconciles listeners and then
/// gates advertising on the result.
fn start_lan_services(
    config: &config::Config,
    event_bus: &Arc<EventBus>,
    version: &str,
    web_port: u16,
    ws_port: u16,
) -> (
    String,
    Arc<backend::lan::discovery::LanDiscoveryController>,
    Arc<backend::lan::listeners::LanListenerSupervisor>,
) {
    let hostname = whoami::fallible::hostname().unwrap_or_else(|_| "unknown".to_string());
    let lan_discovery = Arc::new(backend::lan::discovery::LanDiscoveryController::new(
        config.instance_id.clone(),
        hostname.clone(),
        version.to_string(),
        web_port,
        event_bus.clone(),
        config.lan_key.clone(),
    ));
    // The LAN tier of one-live-instance-per-agent asks these peers.
    backend::agent_admission::set_lan_discovery(lan_discovery.clone());
    // Notices an instance that hears peers but cannot be heard (no IPv4 mDNS
    // socket: `lan::mdns_health`), rebuilds the daemon, and tells the indicator.
    // Idle while LAN discovery is off.
    lan_discovery.clone().spawn_health_watchdog();

    // Startup bound loopback only (always); this supervisor adds/removes the LAN-facing listeners
    // on the SAME ports so the setting takes effect live rather than at the next restart.
    let lan_listeners = Arc::new(backend::lan::listeners::LanListenerSupervisor::new(web_port, ws_port));
    // The supervisor owns the advertise/reachable pairing: it re-gates mDNS on every reconcile so
    // we never advertise an address nothing is listening on, and it performs the boot-time setting
    // read too (via `main.rs`).
    lan_listeners.set_discovery(lan_discovery.clone());
    // The firewall gate (spec 4.2): LAN listeners bind only on adapters the OS
    // firewall covers. It starts empty (fail closed) and the watcher fills it on
    // the first enable; a verdict change wakes the supervisor at once.
    let firewall_gate = std::sync::Arc::new(backend::lan::firewall::FirewallGate::new());
    if cfg!(windows) {
        lan_listeners.set_firewall_gate(firewall_gate.clone());
    }
    // AgentMux Headless serves outside the desktop's range: the firewall setup has to open these ports too.
    if agentmux_common::server_kind::caps().listen_shape == agentmux_common::server_kind::ListenShape::FixedLoopback {
        backend::lan::firewall_setup::set_server_ports(&[web_port, ws_port]);
    }
    // Tells the status bar whether the OS firewall would let LAN peers in
    // (Windows only for now), and fills the same gate the listeners use.
    backend::lan::firewall::spawn_watcher(
        lan_listeners.clone(),
        web_port,
        ws_port,
        event_bus.clone(),
        firewall_gate,
        config.data_home.join("lan-firewall-last-good.json"),
    );
    (hostname, lan_discovery, lan_listeners)
}

/// Clean up stale cross-instance agent registry entries (older than 4h), and the same for the
/// host-global shared registry (Tier 2b, #1916), which additionally drops entries whose owning PID
/// no longer exists on this host: a channel that crashed without a clean unregister can leave an
/// entry behind indefinitely otherwise, since no other channel's startup would revisit it.
fn sweep_stale_registry_entries() {
    backend::reactive::registry::cleanup_stale(&base::get_mux_data_dir(), 4 * 60 * 60 * 1000);
    if let Some(shared_dir) = registry::resolve_shared_reactive_dir() {
        backend::reactive::registry::cleanup_stale_shared(&shared_dir, 4 * 60 * 60 * 1000);
    }
}

/// Periodic re-registration heartbeat for every LOCALLY-registered agent's Tier 2 (per-channel)
/// and Tier 2b (host-global shared) registry entries. Without it an entry's `updated_at` is
/// stamped once at registration and never refreshed, so `should_evict_on_forward_failure`
/// (registry.rs)'s grace-period check is only ever true in the ~60s right after an agent
/// registers, useless for any steady-state agent. The heartbeat keeps a live agent's on-disk
/// entries fresh indefinitely; a genuinely-dead agent simply stops appearing in the in-memory
/// Tier-1 registry (`reactive::get_global_handler().list_agents()`, updated synchronously on every
/// register/unregister), so its entries age past the grace period and become evictable again
/// within one heartbeat interval. The interval is well under `FORWARD_FAILURE_GRACE_MS` so a live
/// entry's age never approaches the grace threshold between heartbeats. See
/// docs/retro/retro-cross-channel-jekt-eviction-2026-08-17.md (#2640).
fn spawn_registry_heartbeat(local_web_url: String) {
    tokio::spawn(async move {
        const HEARTBEAT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(20);
        let mut interval = tokio::time::interval(HEARTBEAT_INTERVAL);
        loop {
            interval.tick().await;
            let data_dir = base::get_mux_data_dir();
            for reg in reactive::get_global_handler().list_agents() {
                // _with_nonce, not the plain write/write_shared_from_env: those hardcode
                // registration_nonce: 0, which would silently break remove_if_nonce/
                // remove_shared_from_env_if_nonce's compare-and-remove on this agent's own
                // clean-exit cleanup (every 20s tick would zero out the real nonce already
                // recorded in `reg.registration_nonce`).
                backend::reactive::registry::write_with_nonce(
                    &data_dir,
                    &reg.agent_id,
                    &local_web_url,
                    &reg.block_id,
                    reg.registration_nonce,
                );
                backend::reactive::registry::write_shared_from_env_with_nonce(
                    &reg.agent_id,
                    &local_web_url,
                    &reg.block_id,
                    reg.registration_nonce,
                );
            }
        }
    });
}

/// The agent process tracker and the process broker, both also set as process globals.
async fn start_process_services(
    broker: &Arc<Broker>,
) -> (Arc<backend::process_tracker::registry::AgentProcessRegistry>, Arc<crate::broker::ProcessBroker>) {
    // Linux: join a delegated systemd user scope first, so each agent gets a
    // cgroup holding everything it starts (process_tracker::cgroup_linux).
    // Before the registry exists, so no agent can spawn outside it.
    #[cfg(target_os = "linux")]
    backend::process_tracker::cgroup_linux::init().await;

    // Tracks agent-spawned OS processes per block. Registered trackers
    // live as long as their agent pane; the background poller emits
    // delta events (`agent:process-added`/`-exited`) to the frontend.
    let process_tracker = Arc::new(backend::process_tracker::registry::AgentProcessRegistry::new(Some(broker.clone())));
    backend::process_tracker::registry::set_global(process_tracker.clone());
    // Both taken out of the environment here, before any agent or terminal is started: none of them is to write the list,
    // or to join what stays after a quit.
    agentmux_common::left_running::hold_job_name();
    if let Some(list) = std::env::var_os(agentmux_common::left_running::LIST_ENV) {
        std::env::remove_var(agentmux_common::left_running::LIST_ENV);
        process_tracker.write_left_running_to(list.into());
    }
    backend::process_tracker::registry::spawn_poller(process_tracker.clone());

    // Process Broker (Phase A) — unified read path over blockcontroller +
    // process_tracker. See docs/specs/REPORT_PROCESS_ARCHITECTURE_STATE_AND_RETHINK_2026_07_22.md.
    let process_broker = Arc::new(crate::broker::ProcessBroker::new(Some(broker.clone())));
    crate::broker::process::set_global(process_broker.clone());
    (process_tracker, process_broker)
}

#[cfg(test)]
#[path = "network_tests.rs"]
mod tests;

/// Whether the LAN setting changed since `last` was read: the value to apply, and `last` moved on to it.
pub(crate) fn setting_change(last: &mut bool, now: bool) -> Option<bool> {
    if *last == now {
        return None;
    }
    *last = now;
    Some(now)
}

/// Applies a change of `network:lan_discovery` to the LAN listeners whichever way it was made: the settings call applies it at once, and an edit of
/// the settings file (which only reloads the setting) is picked up here, so it does not wait for a restart.
pub fn follow_lan_setting(config: Arc<backend::wconfig::ConfigState>, listeners: Arc<backend::lan::listeners::LanListenerSupervisor>) {
    tokio::spawn(async move {
        let mut last = config.get_settings().network_lan_discovery;
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if let Some(on) = setting_change(&mut last, config.get_settings().network_lan_discovery) {
                listeners.apply(on);
            }
        }
    });
}
