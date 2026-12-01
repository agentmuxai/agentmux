// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The HTTP route table and frontend fallback.
//! Split out of server/mod.rs unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.1).

use super::*;
use super::agent_only;
use agentmux_common::AUTH_KEY_HEADER;

/// The two routers srv serves. `full` is every route and is bound on
/// loopback only. `lan` is what `backend::lan::listeners` binds on LAN
/// interfaces when LAN discovery is on: the routes a LAN peer calls (all
/// behind `lan_or_full_auth_middleware`), plus health and the WhatsApp
/// webhook, which authenticate themselves. Nothing that requires the full
/// `auth_key` is served off-host, so a LAN listener has no full-key surface.
pub struct SrvRouters {
    pub full: Router,
    pub lan: Router,
    /// What the Linux container listener serves (`backend::container::listener`): the full
    /// router behind a guard that admits only container tokens, on container routes, from the
    /// agents subnet.
    pub container: Router,
}

/// Build the full router (see [`build_routers`]).
#[cfg(test)]
pub fn build_router(state: AppState) -> Router {
    build_routers(state).full
}

/// Build both routers with all routes, auth middleware, and CORS.
pub fn build_routers(state: AppState) -> SrvRouters {
    build_routers_with(state, crate::headless::frontend_dir())
}

/// [`build_routers`], with the frontend directory passed in (headless
/// `--frontend-dir`, or `None`).
pub(crate) fn build_routers_with(state: AppState, frontend_dir: Option<&std::path::Path>) -> SrvRouters {
    let cors = cors_layer();

    super::remote_ops::receive::mark_started();
    let lan_forward_routes = lan_forward_routes(&state);
    let authed_routes = authed_routes(&state);

    // Health endpoint (no auth). `/health` always; `/` too, except on the
    // full router when headless `--frontend-dir` serves the frontend there
    // (`with_frontend`). The LAN router's health never changes.
    let health = Router::new()
        .route("/", get(health_handler))
        .route("/health", get(health_handler));
    let full_health = if frontend_dir.is_some() {
        Router::new().route("/health", get(health_handler))
    } else {
        health.clone()
    };

    // WhatsApp Cloud API webhook receiver (no auth). Meta's servers call
    // these directly and cannot supply the X-AuthKey header auth_middleware
    // requires, so — like `health` — these must be merged at the top level,
    // outside `authed_routes`'s `route_layer(auth_middleware)`, not added to
    // that router. The GET handshake and POST delivery are authenticated by
    // a different mechanism suited to a third party AgentMux doesn't
    // control the request format of: hub.verify_token comparison on GET,
    // and HMAC-SHA256(app_secret, raw_body) signature validation on every
    // POST (see messaging/whatsapp/webhook.rs). See
    // docs/specs/SPEC_MESSAGING_INTEGRATION_WHATSAPP_2026_07_07.md §8.2.
    let whatsapp_webhooks = whatsapp_webhooks();

    // Ext 5 of docs/reports/REPORT_MUXSPECT_MUXLOG_CROSS_CHANNEL_INSPECTION_2026_08_22.md:
    // stamp every response with this instance's own version, so a stale-
    // build 404 (this session hit exactly this: `muxspect conversations`
    // 404ing because the running srv predated that route, with nothing
    // saying so) is self-diagnosing instead of a bare, unexplained 404.
    // Captured by value (not via AppState extraction) so this applies to
    // EVERY route uniformly, including the unauthenticated health/webhook
    // ones, without needing `AppState: Clone`.
    let version_for_header = state.version.clone();
    let version_header = axum::middleware::from_fn(move |req: axum::extract::Request, next: axum::middleware::Next| {
        let version = version_for_header.clone();
        async move {
            let mut response = next.run(req).await;
            if let Ok(value) = axum::http::HeaderValue::from_str(&version) {
                response.headers_mut().insert("x-agentmux-srv-version", value);
            }
            response
        }
    });

    let lan = Router::new()
        .merge(health.clone())
        .merge(whatsapp_webhooks.clone())
        .merge(lan_forward_routes.clone())
        .layer(version_header.clone())
        .layer(cors.clone())
        .with_state(state.clone());

    // An approved widget's files (SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md
    // §5.2). No auth key: a widget's iframe loads them, and the URL's key
    // segment is what keeps other pages out. Full router only, never the LAN.
    let widget_files = widget_files_routes();

    // The model gateway: an agent's harness calls it with its gateway token, which the handler checks
    // itself. Full router only; a container reaches it through the container listener.
    let model_gateway = Router::new().route("/api/v1/model/:route/*tail", axum::routing::any(super::model_gateway_handlers::handle_model_gateway));

    // A headless srv serving its own UI also serves the browser sign-in (`local_session_routes`).
    let sign_in = if super::local_session_routes::enabled() { super::local_session_routes::routes() } else { Router::new() };

    // A script on this computer starts an event job's run (`server::hook_handlers`): full router only, never the
    // LAN, and the job's own secret is its key.
    let local_hook = Router::new().route(
        "/agentmux/hook/:job",
        post(super::hook_handlers::handle_hook).layer(axum::extract::DefaultBodyLimit::max(crate::backend::jobs::webhook_local::MAX_BODY)),
    );

    let full = Router::new()
        .merge(full_health)
        .merge(local_hook)
        .merge(sign_in)
        .merge(widget_files)
        .merge(model_gateway)
        .merge(whatsapp_webhooks)
        .merge(lan_forward_routes)
        .merge(authed_routes);
    // Before the layers: `Router::layer` wraps only the routes and fallback
    // that exist when it's called, so a fallback added afterwards would skip
    // CORS and the version header (ReAgent P1 on #3900).
    let full = match frontend_dir {
        Some(dir) => with_frontend(full, dir),
        None => full,
    };
    let full = full.layer(version_header).layer(cors).with_state(state.clone());
    let container = crate::backend::container::listener::layer_reporting(full.clone(), crate::backend::container::listener::current_subnet, super::model_gateway_key::foreign_use_reporter(state));

    SrvRouters { full, lan, container }
}

/// CORS for both routers: loopback origins only (plus any headless `--allowed-origin`).
fn cors_layer() -> CorsLayer {
    // CORS: reflect only loopback origins, plus any headless `--allowed-origin`.
    //
    // Before the 2026-05-11 security audit (C3) this allowed any origin
    // (matching the historical Go pkg/web/web.go). That made every web
    // page the user happened to have open a potential CSRF source —
    // localhost is not a trust boundary on a developer machine.
    //
    // The legitimate cross-origin callers are:
    //   - The CEF frontend served from `http://127.0.0.1:<host-port>`
    //   - Vite dev server at `http://localhost:5173` (and similar)
    //
    // Both are loopback. The predicate accepts http://127.0.0.1:* and
    // http://localhost:* (any port, http only; https is irrelevant for
    // loopback). External origins are denied, which means a malicious
    // page in the user's browser can't drive the sidecar even if it
    // discovers the port.
    use tower_http::cors::AllowOrigin;
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _req| {
            origin.to_str().is_ok_and(is_allowed_origin)
        }))
        .allow_methods(Any)
        .allow_headers(vec![
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            header::ACCEPT,
            "X-Session-Id".parse().unwrap(),
            AUTH_KEY_HEADER.parse().unwrap(),
            "X-Requested-With".parse().unwrap(),
            "x-vercel-ai-ui-message-stream".parse().unwrap(),
            // A video poster reads a file's first bytes (stream-local-file,
            // SPEC_AGENT_PANE_RICH_OUTPUT_2026_09_27.md §5). The request also
            // carries X-AuthKey, so it's preflighted and Range must be listed.
            header::RANGE,
        ])
        // Custom response headers are invisible to cross-origin `fetch()`
        // callers (Response.headers.get(...) silently returns null) unless
        // explicitly exposed here — a browser CORS default, not an
        // allow_headers concern (that list governs REQUEST headers only).
        // `X-ZoneFileInfo` (files.rs's handle_mux_file) is read by
        // `fetchMuxFile` on every blockfile GET; without this, any 200
        // response is indistinguishable from a malformed one to the
        // frontend ("missing zone file info for ..." — the exact failure
        // mode `TermWrap.loadInitialTerminalData()` hit once terminal
        // scrollback write-through started actually producing real 200s
        // instead of always-404, see
        // SPEC_TERMINAL_SCROLLBACK_PERSISTENCE_2026_07_23.md §2.1's
        // follow-up). Not dev-only — the CEF frontend's own origin is
        // cross-origin from this server in production too (see the
        // allow_origin comment above).
        // `Content-Range` carries a ranged stream-local-file response's
        // total size, which inline video/audio read before play (Codex P2 on
        // #4073).
        // `X-ZoneFileOffset` says where that response's body starts in the
        // file (later than asked once a terminal's output was trimmed);
        // `fetchMuxFile` reads it to resume at the file's absolute end.
        .expose_headers(vec!["X-ZoneFileInfo".parse().unwrap(), "X-ZoneFileOffset".parse().unwrap(), header::CONTENT_RANGE])
}

/// The routes an LAN peer actually calls when forwarding a jekt or
/// looking up which agents this instance hosts
/// (`LanDiscoveryController::find_agent`, `server/reactive.rs`'s Tier-3
/// forward). Kept OUT of `reactive_routes`/`authed_routes` deliberately
/// — merged at the top level with their own `lan_or_full_auth_middleware`
/// instead, so a LAN peer's scoped `lan_key` (see `Config::lan_key`) is
/// accepted here without also being accepted by `authed_routes`'s much
/// broader surface (the general `auth_middleware` there requires the
/// full `auth_key` only). See `lan_or_full_auth_middleware`'s doc
/// comment for why this can't just be nested inside `authed_routes`.
fn lan_forward_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route("/agentmux/reactive/inject", post(reactive::handle_reactive_inject))
        // A typed request from an agent on another machine, which this srv carries out itself
        // (SPEC_AGENTS_OPERATE_OTHER_MACHINES_2026_10_30.md). The signature authorizes it, never the key.
        .route("/agentmux/remote/op", post(super::remote_ops::receive::handle_remote_op))
        // A jekt with its files after it, from another instance or a LAN peer
        // (SPEC_JEKT_FILE_TRANSFER_2026_10_05.md §4). Streamed, never buffered.
        .route("/agentmux/reactive/inject-files", post(super::jekt_files::handle_reactive_inject_files))
        .route("/agentmux/reactive/agent", get(reactive::handle_reactive_agent))
        // Names, kinds and status only — see `handle_reactive_agent_names`' doc comment for why
        // this is deliberately not `/agentmux/reactive/agents` (which stays
        // behind full auth because it serializes internal routing fields).
        .route(
            "/agentmux/reactive/agent-names",
            get(reactive::handle_reactive_agent_names),
        )
        // One live instance per agent, LAN tier (SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24 §4.4).
        .route("/agentmux/agent/holding", get(agent_takeover::handle_agent_holding))
        // The same names, as a versioned snapshot and an SSE stream, so a phone
        // follows changes without polling (SPEC_LAN_FLEET_FEED_2026_10_03.md).
        .route("/agentmux/fleet", get(handle_fleet))
        .route("/agentmux/fleet/events", get(handle_fleet_events))
        // Who did what (`http_action`): inner to the caller layer, which names the caller.
        .route_layer(middleware::from_fn_with_state(state.clone(), super::http_action::record_action))
        // Identity M4a: inner to the auth layer (route_layer order: the
        // last one added runs first), so it sees which key authenticated.
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            caller::caller_middleware,
        ))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            lan_or_full_auth_middleware,
        ))
        // Outermost, so a refusal by the layers above is seen too: a line for a request to a
        // route a peer posts to that is refused, hangs or times out (`lan_watch`).
        .route_layer(middleware::from_fn_with_state(state.clone(), super::lan_watch::watch))
}

/// Reactive routes. Previously registered without auth on the
/// assumption that localhost is a trust boundary; the 2026-05-11
/// security audit (C1 + C2) showed that any local process — or a
/// web page driving 127.0.0.1 via the permissive CORS layer — could
/// drive `/agentmux/reactive/inject` and reconfigure the cloud
/// muxbus poller. These routes are now merged into `authed_routes`
/// below and gated by `auth_middleware`. (`/inject` and `/agent` are
/// NOT here — see `lan_forward_routes` above.)
fn reactive_routes() -> Router<AppState> {
    Router::new()
        .route("/agentmux/reactive/agents", get(reactive::handle_reactive_agents))
        .route("/agentmux/reactive/audit", get(reactive::handle_reactive_audit))
        // What this channel keeps in its own audit file, for another channel on this computer listing every channel
        // (SPEC_AUDIT_LIVE_LOG_OF_EVERY_AGENT_ACTION_2026_11_03.md §3.6 point 5).
        .route("/agentmux/audit/own", post(app_api::audit_query::handle_audit_own))
        .route("/agentmux/reactive/register", post(reactive::handle_reactive_register))
        // Holder side of a takeover — full auth only, never LAN (spec §4.6).
        .route("/agentmux/agent/release", post(agent_takeover::handle_agent_release))
        .route(
            "/agentmux/reactive/unregister",
            post(pane_binding::handle_unregister),
        )
        // Identity M3 (spec §5): the one place a typed agent name is
        // interpreted. Called by agentmux-mcp before WorkEnqueue/CronCreate.
        .route(
            "/agentmux/agents/resolve",
            post(name_resolution::handle_resolve_agent_name),
        )
        .route(
            "/agentmux/reactive/ensure-signing-key",
            post(reactive::handle_reactive_ensure_signing_key),
        )
        .route(
            "/agentmux/reactive/poller/stats",
            get(reactive::handle_reactive_poller_stats),
        )
        .route(
            "/agentmux/reactive/poller/config",
            post(reactive::handle_reactive_poller_config),
        )
        .route(
            "/agentmux/reactive/poller/status",
            get(reactive::handle_reactive_poller_status),
        )
        .route(
            "/agentmux/reactive/transcript",
            get(reactive::handle_reactive_transcript),
        )
        // SPEC_AGENT_HISTORY_SEARCH_2026_09_17.md — search an agent's own past
        // conversations on disk. Distinct from `/transcript`, which is the LIVE
        // session's tail only. Full-auth route (not in the LAN-scoped set):
        // this reads conversation content, which is exactly what the LAN key
        // must not reach.
        .route(
            "/agentmux/reactive/history/search",
            get(reactive::handle_reactive_history_search),
        )
}

/// Routes that act for an agent: each needs the agent's token (`agent_only`).
/// Jobs (SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.1) and the cron scheduler
/// under them (`/agentmux/cron` is kept as an alias for one release), and
/// Muxqueue, the universal agent work queue
/// (docs/reports/REPORT_UNIVERSAL_AGENT_WORK_QUEUE_2026_09_01.md), with the
/// Kanban's holder routes (SPEC_WARDEN_KANBAN_2026_10_20.md) and an agent's
/// hold and unhold (SPEC_KANBAN_AGENTS_HOLD_AND_UNHOLD_2026_10_22.md).
fn agent_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route("/agentmux/jobs", post(cron::handle_cron_create))
        .route("/agentmux/jobs/:id", delete(cron::handle_cron_delete))
        .route("/agentmux/jobs/:id", patch(cron::handle_cron_patch))
        .route("/agentmux/jobs/:id/run", post(cron::handle_cron_run_now))
        .route("/agentmux/jobs/runs/:run_id/report", post(cron::handle_cron_report))
        .route("/agentmux/cron", post(cron::handle_cron_create))
        .route("/agentmux/cron/:id", delete(cron::handle_cron_delete))
        .route("/agentmux/cron/:id", patch(cron::handle_cron_patch))
        .route("/agentmux/cron/:id/run", post(cron::handle_cron_run_now))
        .route("/agentmux/cron/runs/:run_id/report", post(cron::handle_cron_report))
        .route("/agentmux/work", post(work_queue::handle_work_enqueue))
        .route("/agentmux/work/claim", post(bulletin_handlers::handle_work_claim_with_bulletins))
        .route("/agentmux/work/boards", post(work_boards::handle_boards_act))
        .route("/agentmux/work/:id/heartbeat", post(work_queue::handle_work_heartbeat))
        .route("/agentmux/work/:id/complete", post(work_queue::handle_work_complete))
        .route("/agentmux/work/:id/release", post(work_queue::handle_work_release))
        .route("/agentmux/work/:id/update", post(work_tasks::handle_work_update))
        .route("/agentmux/work/:id/ask", post(work_tasks::handle_work_ask))
        .route("/agentmux/work/:id/submit", post(work_tasks::handle_work_submit))
        .route("/agentmux/work/:id/hold", post(work_tasks::handle_work_hold))
        .route("/agentmux/work/:id/unhold", post(work_tasks::handle_work_unhold))
        .route("/agentmux/work/act", post(work_act::handle_work_act))
        // A sensitive operation: the agent asks, the super agent decides, the person can veto
        // (SPEC_SUPER_AGENT_2026_10_25.md).
        .route("/api/v1/sensitive/:action", post(sensitive_handlers::handle_sensitive))
        // The Drone tool: an agent lists and reads the drones here, fires one with a payload and reads its
        // runs; a fire is recorded as that agent (SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11.md §6.5).
        .route("/api/v1/drone/:action", post(drone_agent::handle_drone))
        // The Zoom tool: an agent reads and sets zoom in its own tab and window (SPEC_MUXAPI_ZOOM_2026_11_24.md).
        .route("/api/v1/ui/zoom/:action", post(zoom::handle_zoom))
        // Presence claims and posts to a repository's coordination channel
        // (SPEC_AGENT_COORDINATION_CHANNEL_2026_10_15.md); reading is open.
        .route("/api/v1/work-claims", post(work_claims_handlers::handle_claim_work))
        .route("/api/v1/work-claims/release", post(work_claims_handlers::handle_release_work))
        // Presence status: the agent's own one-line account of what it is doing now.
        .route("/api/v1/agent/status", post(agent_status_handlers::handle_agent_status))
        // An agent asks for a pending workspace stop to be put back (recorded as that agent).
        .route("/api/v1/agent/keep-running", post(app_api::workspace_stop::handle_keep_running))
        .route("/api/v1/coord/posts", post(coord_channel_handlers::handle_post_to_channel))
        .route("/api/v1/bulletin", post(bulletin_handlers::handle_post_bulletin).get(bulletin_handlers::handle_read_bulletin))
        .route("/api/v1/quota-mode", post(quota_mode_handler::handle_set_quota_mode).get(quota_mode_handler::handle_get_quota_mode))
        .route_layer(middleware::from_fn_with_state(state.clone(), agent_only::require_agent_token))
}

/// MessageBus routes (authed, localhost-only).
fn bus_routes() -> Router<AppState> {
    Router::new()
        .route("/api/bus/register", post(messagebus::handle_register))
        .route("/api/bus/send", post(messagebus::handle_send))
        .route("/api/bus/inject", post(messagebus::handle_inject))
        .route("/api/bus/broadcast", post(messagebus::handle_broadcast))
        .route("/api/bus/messages", get(messagebus::handle_read_messages))
        .route("/api/bus/messages/delete", post(messagebus::handle_delete_messages))
        .route("/api/bus/agents", get(messagebus::handle_list_agents))
}

/// A deep link another program handed to AgentMux, sent by the host and proven by its token: the operating system's
/// rules (G4e).
fn os_link_routes() -> Router<AppState> {
    Router::new().route("/api/v1/host/deeplink_open", post(super::deeplink_os::handle_os_open_link))
}

/// Everything behind the full key: the groups below, then the layers that attribute and authenticate.
fn authed_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .merge(service_shell_and_vault_routes())
        .merge(streamed_browser_routes())
        .merge(agent_api_routes())
        .merge(muxspect_routes())
        .merge(memory_and_identity_routes())
        .merge(ui_and_host_routes())
        .merge(agent_self_and_fleet_routes())
        .merge(forward_messaging_and_work_routes())
        .merge(bus_routes())
        .merge(os_link_routes())
        .merge(agent_routes(state))
        .merge(reactive_routes())
        .route_layer(middleware::from_fn_with_state(state.clone(), super::http_action::record_action))
        // Identity M4a: attribute the (already authenticated) request.
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            caller::caller_middleware,
        ))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ))
}

/// The streamed Browser pane of a headless server's web UI; 404 unless switched on.
fn streamed_browser_routes() -> Router<AppState> {
    Router::new().route(
        "/agentmux/streamed-browser",
        get(super::streamed_browser::handle).route_layer(middleware::from_fn(ws_origin_guard)),
    )
}

/// The websocket and service calls, files, shells, widgets, the Vault and Google.
fn service_shell_and_vault_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/ws",
            get(websocket::handle_ws).route_layer(middleware::from_fn(ws_origin_guard)),
        )
        .route("/agentmux/service", post(service::handle_service))
        .route("/agentmux/file", get(files::handle_mux_file))
        .route("/agentmux/stream-file", get(stub_501))
        .route("/agentmux/stream-file/*path", get(stub_501))
        .route("/agentmux/stream-local-file", get(files::handle_stream_local_file))
        .route("/agentmux/file-icon", get(super::file_icons::handle_file_icon))
        .route("/api/post-chat-message", get(stub_501).post(stub_501))
        .route("/docsite/*path", get(files::handle_docsite))
        .route("/schema/*path", get(files::handle_schema))
        .route("/api/lan-instances", get(handle_lan_instances))
        .route("/agentmux/discovery", get(super::live_facts::handler::handle))
        .route("/agentmux/old-versions", get(super::old_versions_handlers::handle_get).post(super::old_versions_handlers::handle_post))
        .route("/agentmux/reactive/availability", get(super::availability_view::handle_availability))
        .route("/agentmux/diag/sagas", get(handle_diag_sagas))
        // Streaming-bash wrapper publish endpoint
        // (SPEC_STREAMING_BASH_RUNNER_2026_05_11.md §4.3). agentmux-bashwrap
        // POSTs `{event, scopes, data}` here while a PreToolUse-rewritten
        // Bash command is running; we forward to the in-process MPS broker.
        // Auth-gated like the other reactive routes (PR #801 pattern).
        .route("/agentmux/wps/publish", post(handle_wps_publish))
        // A container agent's bashwrap: its own pane's `tool_chunk` only (the generic relay above
        // is refused to a container token).
        .route(
            "/api/v1/agent/tool-chunk",
            post(container_tool_chunk::handle_container_tool_chunk)
                .layer(axum::extract::DefaultBodyLimit::max(container_tool_chunk::MAX_BODY_BYTES)),
        )
        // A container agent's PreCompact hook: its own pane's `compaction_started` only.
        .route(
            "/api/v1/agent/compaction-started",
            post(container_compaction_started::handle_container_compaction_started)
                .layer(axum::extract::DefaultBodyLimit::max(container_compaction_started::MAX_BODY_BYTES)),
        )
        // Persistent shell launch endpoint
        // (SPEC_PERSISTENT_SHELL_NODE_2026_06_11.md §5.3). agentmux-mcp's
        // Shell tool POSTs here; we publish shell_node_create + spawn a
        // ShellNodeRunner that streams shell_chunk events to the frontend.
        .route("/api/v1/shell/create", post(handle_shell_create))
        // Stop a persistent shell (Phase 3). agentmux-mcp's `ShellStop` tool
        // POSTs here; tree-kills the shell's process group.
        .route("/api/v1/shell/stop", post(handle_shell_stop))
        // Phase 3b — write to a running shell's stdin (for interactive prompts).
        .route("/api/v1/shell/input", post(handle_shell_input))
        // Phase 3b — query running state, exit code, and line count.
        .route("/api/v1/shell/status", post(handle_shell_status))
        .route("/api/v1/shell/output", post(handle_shell_output))
        // Real PTY-backed shell, for genuinely interactive programs the
        // piped /api/v1/shell/* family above can't drive (see
        // docs/specs/SPEC_AGENT_INTERACTIVE_PTY_SHELL_API_2026_09_10.md).
        // agentmux-mcp's `PtyShell*` tools POST here.
        .route("/api/v1/ptyshell/create", post(handle_pty_shell_create))
        .route("/api/v1/ptyshell/input", post(handle_pty_shell_input))
        .route("/api/v1/ptyshell/resize", post(handle_pty_shell_resize))
        .route("/api/v1/ptyshell/read", post(handle_pty_shell_read))
        .route("/api/v1/ptyshell/status", post(handle_pty_shell_status))
        .route("/api/v1/ptyshell/stop", post(handle_pty_shell_stop))
        // Open a pane (editor/term/browser/…) from an agent tool call.
        // agentmux-mcp's OpenEditor tool POSTs `{view:"editor", file, …}` here;
        // shares the exact pane.open logic with the WebSocket RPC handler
        // (app_api::open_pane). See ANALYSIS_AGENT_APP_API_OPEN_IN_EDITOR_2026_05_30.
        .route("/api/v1/pane/open", post(handle_pane_open))
        // A deep link an agent opens (`Pane` open with `link`): srv's guard, then the window's executor.
        .route("/api/v1/pane/open_link", post(super::deeplink_guard::handle_pane_open_link))
        // Widgets for agents (WidgetList, WidgetInstall): an install waits
        // for the user's answer, which only the host can carry.
        .route("/api/v1/widgets", get(super::widget_agent_handlers::handle_widgets_list))
        .route("/api/v1/widgets/install", post(super::widget_agent_handlers::handle_widgets_install))
        // The Vault for agents: entries' names, asking the person for a new
        // one, and an entry whose value the Vault makes. Never a value back;
        // the person's writes come only from the host, below.
        .route("/api/v1/vault", get(super::vault_handlers::handle_vault_list))
        .route("/api/v1/vault/list", post(super::vault_handlers::handle_vault_list_for))
        .route("/api/v1/vault/generate", post(super::vault_handlers::handle_vault_generate))
        .route("/api/v1/vault/history", post(super::vault_handlers::handle_vault_history))
        .route("/api/v1/vault/import", post(super::vault_import::handle_vault_import))
        .route("/api/v1/vault/import_batch", post(super::vault_import_batch::handle_vault_import_batch))
        .route("/api/v1/vault/check", post(super::vault_source::handle_vault_check))
        .route("/api/v1/vault/share", post(super::vault_inspect::handle_vault_share))
        .route("/api/v1/vault/show", post(super::vault_inspect::handle_vault_show))
        .route("/api/v1/vault/update", post(super::vault_inspect::handle_vault_update))
        .route("/api/v1/vault/verify", post(super::vault_inspect::handle_vault_verify))
        .route("/api/v1/vault/health", post(super::vault_inspect::handle_vault_health))
        .route("/api/v1/vault/rotate", post(super::vault_rotate::handle_vault_rotate))
        .route("/api/v1/vault/request", post(super::vault_handlers::handle_vault_request))
        .route("/api/v1/vault/on_screen", get(super::vault_handlers::handle_vault_on_screen))
        // An agent's `Browser` `fill` with `vault`: the person says where it may go.
        .route("/api/v1/ui/browser/vault_fill", post(super::browser_vault_fill::handle_vault_fill))
        // An agent's `Browser` `signin`: the person says yes, or a grant and a notice.
        .route("/api/v1/ui/browser/signin", post(super::browser_signin::handle_signin))
        // An agent's `Browser` `generate_password`: the person says yes, then a countdown with Stop.
        .route("/api/v1/ui/browser/generate_password", post(super::browser_account::handle_generate_password))
        .route("/api/v1/ui/browser/capture", post(super::browser_capture::handle_capture))
        .merge(google_agent_routes())
}

/// Open, spawn, start, stop and name agents; windows, tabs and layout.
fn agent_api_routes() -> Router<AppState> {
    Router::new()
        // Open (launch) an agent into a pane from an agent tool call —
        // agentmux-mcp's OpenAgent tool POSTs `{agent_id, tab_id?, …}` here.
        // Shares the exact agent.open logic (incl. its AGENT_OPEN_LOCKS
        // TOCTOU serialization) with the WebSocket RPC handler via
        // app_api::open_agent_impl. Until this route existed, automation
        // could STOP an agent (/api/v1/fleet/bulk-stop, cross-channel) but
        // could not START one anywhere — see
        // REPORT_AGENT_OPEN_API_GAP_2026_09_06.md.
        .route("/api/v1/agent/open", post(handle_agent_open))
        // An agent launches a worker, a new agent built from its own
        // definition (not a fork), in a pane next to its own
        // (SPEC_AGENT_WORKERS_2026_10_15.md §3.1).
        .route("/api/v1/agent/spawn", post(app_api::agent_spawn::handle_agent_spawn))
        .route("/api/v1/agent/spawn_many", post(app_api::agent_spawn::handle_agent_spawn_many))
        .route("/api/v1/agent/create", post(app_api::agent_spawn::handle_agent_create))
        .route("/api/v1/agent/import", post(app_api::agent_spawn::handle_agent_import))
        .route("/api/v1/agent/open_many", post(app_api::agent_open_many::handle_agent_open_many))
        // Remove a container agent's container so its next message starts it from the current
        // agent image (`Agents update_container`); only between turns.
        .route("/api/v1/agent/container/update", post(app_api::container_update::handle_update_container))
        // A container agent's CPU and memory limits (`Agents set_container_limits`).
        .route("/api/v1/agent/container/limits", post(app_api::container_limits::handle_container_limits))
        // A container agent's cache volumes: their sizes, and clearing them (`Agents container_caches`).
        .route("/api/v1/agent/container/caches", post(app_api::container_caches::handle_container_caches))
        // A leader's own workers and how each is doing (§3.4).
        .route("/api/v1/agent/workers", post(app_api::agent_spawn::handle_agent_workers))
        .route("/api/v1/agent/routes", post(app_api::agent_routes::handle_agent_routes))
        // Start, stop or detach an agent (`Agents start`, `stop`, `detach`); a stop of another agent waits for the person's override window.
        .route("/api/v1/agent/start", post(app_api::agent_lifecycle::handle_agent_start))
        .route("/api/v1/agent/stop", post(app_api::agent_lifecycle::handle_agent_stop))
        // A leader mutes one of its agents' quiet watch for a stated time.
        .route("/api/v1/agent/mute-quiet", post(app_api::agent_mute_quiet::handle_agent_mute_quiet))
        .route("/api/v1/agent/detach", post(app_api::agent_lifecycle::handle_agent_detach))
        .route("/api/v1/agent/rotate-token", post(app_api::agent_rotate_token::handle_agent_rotate_token))
        // Delete an agent the caller made, once it is stopped (`Agents delete`).
        .route("/api/v1/agent/delete", post(app_api::agent_lifecycle::handle_agent_delete))
        // Replay an agent's recent transcript, then tail it (`Agents watch`).
        .route("/api/v1/agent/watch", post(app_api::agent_watch::handle_agent_watch))
        // One live instance per agent, Phase 2 (SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24 §4.6).
        .route("/api/v1/agent/takeover", post(pane_binding::handle_takeover))
        // Voice speech-to-text: the renderer POSTs mic audio (one
        // silence-bounded utterance per request); we forward to a Whisper
        // backend and return the transcript. Key stays server-side.
        // See SPEC_VOICE_STT_ENGINE_2026_06_20.md and #1591.
        .route("/api/v1/voice/transcribe", post(voice::handle_voice_transcribe))
        .route("/api/v1/voice/status", get(voice::handle_voice_status))
        // Image attachments in the agent composer: serve stored files and
        // accept the paste fallback's streamed upload.
        // SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26.md §6.2, §6.5.
        .route("/api/v1/attachments/upload", post(attachments::handle_attachment_upload))
        .route("/api/v1/attachments/:id/:kind", get(attachments::handle_attachment_file))
        // A screenshot or recording for a Kanban task: streamed and hashed like the attachments upload (the agent-token
        // layer above buffers whole bodies, so it is not behind it); the task call that names the file is.
        // SPEC_KANBAN_TASK_MEDIA_2026_10_25.md §3.1.
        .route("/agentmux/work/media", post(work_media::handle_work_media_upload))
        // First-class agent API (SPEC_AGENT_API_FIRST_CLASS_SURFACE_2026_06_17.md).
        // `GET /api/v1/self?block_id=` resolves the caller's place in the tree;
        // `POST /api/v1/window/name` sets the window display name (taskbar title).
        // agentmux-mcp's `WhoAmI` / `SetWindowName` tools call these.
        .route("/api/v1/self", get(handle_self))
        // The connections an agent's Shell/PtyShell may name (`ConnList` tool,
        // SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md §8.1).
        .route("/api/v1/conn/list", get(app_api::connections::handle_conn_list))
        // ssh's askpass, through agentmux-bashwrap: answered only for a live
        // per-ssh secret (backend::remote::askpass).
        .route("/api/v1/askpass", post(app_api::connections::handle_askpass))
        .route("/api/v1/window/name", post(handle_window_name))
        // Naming verbs (SPEC §4.3): rename the caller's own tab / pane / workspace
        // (or an explicit target). agentmux-mcp's SetTabName / SetPaneTitle /
        // SetWorkspaceName tools POST here.
        .route("/api/v1/tab/name", post(handle_tab_name))
        .route("/api/v1/pane/title", post(handle_pane_title))
        .route("/api/v1/workspace/name", post(handle_workspace_name))
        // A file or folder renamed in its folder, so Editor tabs open on it follow
        // (agentmux-mcp's Pane rename with target "file").
        .route("/api/v1/file/rename", post(handle_file_rename))
        // Introspection verbs (SPEC §4.6): read-only views of the UI tree so an
        // agent can see what's around it. agentmux-mcp's GetLayout / ListWindows
        // / ListWorkspaces / ListTabs tools GET these.
        .route("/api/v1/layout", get(handle_layout))
        .route("/api/v1/windows", get(handle_list_windows))
        .route("/api/v1/workspaces", get(handle_list_workspaces))
        .route("/api/v1/tabs", get(handle_list_tabs))
        // Layout / navigation verbs (SPEC §4.5): switch the active tab, open a
        // new tab, focus a window. agentmux-mcp's SetActiveTab / NewTab /
        // FocusWindow tools POST here.
        .route("/api/v1/tab/activate", post(handle_tab_activate))
        .route("/api/v1/tab/new", post(handle_tab_new))
        .route("/api/v1/window/focus", post(handle_window_focus))
        // An agent places a floating pane it opened (`Pane` resize, move, place): srv checks the opener, the pane's window answers.
        .route("/api/v1/pane/place", post(super::pane_place::handle_pane_place))
}

/// `muxspect`, work facts and the coordination channel.
fn muxspect_routes() -> Router<AppState> {
    Router::new()
        .merge(forwardable_muxspect_routes())
        // The live AgentMux instances on this machine, for `muxspect instances` and `--channel`
        // (SPEC_MUXSPECT_CROSS_TIER_INSTANCE_INSPECTION_2026_09_02.md, Phase 2a). Read-only.
        .route("/api/v1/muxspect/instances", get(muxspect_instances::handle_muxspect_instances))
        // Cross-instance lookup — Ext 4 of
        // docs/reports/REPORT_MUXSPECT_MUXLOG_CROSS_CHANNEL_INSPECTION_2026_08_22.md.
        // Checks this instance first, then every other channel via the shared
        // reactive registry (same mechanism `conversations` below already
        // uses) — see the handler's own doc comment.
        .route("/api/v1/muxspect/find", get(muxspect_handlers::handle_muxspect_find))
        // `dock/clear` is this module's one mutating route (narrowly scoped; see the handler's own
        // doc comment) and is deliberately not behind the `?channel=` forward.
        .route("/api/v1/muxspect/dock/clear", post(muxspect_handlers::handle_muxspect_dock_clear))
        // Migration doctor — `migrate --verify`'s report from inside a live
        // instance (SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03.md Phase 1c).
        // Read-only; see the handler's own doc comment.
        .route(
            "/api/v1/muxspect/migrations",
            get(muxspect_handlers::handle_muxspect_migrations),
        )
        // All-tier conversation glance (host/cross-channel previews, LAN/WAN
        // liveness) — see the handler's own doc comment
        // (SPEC_MUXSPECT_CROSS_TIER_CONVERSATION_VISIBILITY_2026_08_21.md Phase A).
        .route(
            "/api/v1/muxspect/conversations",
            get(muxspect_handlers::handle_muxspect_conversations),
        )
        // Agents' work facts, and WhoIsWorkingOn over them
        // (SPEC_AGENT_OVERLAP_AWARENESS_2026_10_10.md §3.1, §3.2). Read-only.
        .route("/api/v1/work-facts", get(work_facts_handlers::handle_work_facts))
        .route("/api/v1/work-facts/who", get(work_facts_handlers::handle_who_is_working_on))
        // What messages cost per agent per day (SPEC_CHEAPER_FLEET_MESSAGING_2026_10_30.md section 7). Read-only.
        .route("/api/v1/message-stats", get(message_stats_handler::handle_message_stats))
        // The recent messages between agents, ids and times only, for the Atlas map on open (`backend::message_flow`). Read-only.
        .route("/api/v1/message-flow", get(message_flow_handler::handle_message_flow))
        // This machine's agent containers and the container runtime's state, names and states only (`backend::container_status`). Read-only.
        .route("/api/v1/containers", get(containers_handler::handle_containers))
        // The recent task filings and hand-overs on the boards the caller sees, names and numbers only (`backend::task_flow`). Read-only.
        .route("/api/v1/task-flow", get(task_flow_handler::handle_task_flow))
        // The recent reviews, check results and merges of agents' PRs, ids, states and times only, for the Atlas map's review bot and
        // CI nodes on open (`backend::pr_flow`). Read-only.
        .route("/api/v1/pr-flow", get(pr_flow_handler::handle_pr_flow))
        // Every PR a task names, with its review, checks and merge state and what it waits on (`backend::reviews`). Read-only.
        .route("/api/v1/reviews", get(reviews_handler::handle_reviews))
        // ClaimWork / ReleaseWork (same spec, §3.4): informational claims,
        // never a lock.
        // PostToChannel / ReadChannel: a repository's coordination channel
        // (SPEC_AGENT_COORDINATION_CHANNEL_2026_10_15.md).
        .route("/api/v1/coord/posts", get(coord_channel_handlers::handle_read_channel))
}

/// The muxspect reads that can be asked of another instance on this machine with `?channel=<name>`
/// (Phase 2a of SPEC_MUXSPECT_CROSS_TIER_INSTANCE_INSPECTION_2026_09_02.md §2.4). Every route here
/// is a read; `dock/clear`, the one write, is deliberately not, and `find` and `conversations`
/// already look across channels themselves.
fn forwardable_muxspect_routes() -> Router<AppState> {
    Router::new()
        // Live-state introspection for the `muxspect` CLI (Phase 1 of
        // docs/specs/SPEC_MUXSPECT_LIVE_INTROSPECTION_TOOL_2026_08_01.md): read-only, diagnostic-only,
        // reached like every other /api/v1/* route (X-AuthKey from the caller's own environment).
        .route("/api/v1/muxspect/list", get(muxspect_handlers::handle_muxspect_list))
        .route("/api/v1/muxspect/layout", get(muxspect_handlers::handle_muxspect_layout))
        .route("/api/v1/muxspect/describe", get(muxspect_handlers::handle_muxspect_describe))
        // Which page each renderer draws, with CPU and what the page is doing (SPEC_RELEASE_BUILD_BROWSER_PAGE_DIAGNOSTIC_2026_11_13.md).
        .route("/api/v1/muxspect/browsers", get(muxspect_browsers::handle_muxspect_browsers))
        // Dock: the cached ToolNode status snapshot (2026-08-06 dock diagnosis spec).
        .route("/api/v1/muxspect/dock", get(muxspect_handlers::handle_muxspect_dock))
        // Durable declared-background task registry (see the handler for why it is not the dock).
        .route(
            "/api/v1/muxspect/background-tasks",
            get(muxspect_handlers::handle_muxspect_background_tasks),
        )
        // Sender-liveness verdict for a jekt's claimed FROM (SPEC_MUXSPECT_VERIFY_SENDER_2026_08_21.md).
        .route(
            "/api/v1/muxspect/verify-sender",
            get(muxspect_handlers::handle_muxspect_verify_sender),
        )
        .route_layer(axum::middleware::from_fn(muxspect_instances::forward_to_channel))
}

/// MuxAPI memory, Global Memory, presets, identity and skills.
fn memory_and_identity_routes() -> Router<AppState> {
    Router::new()
        // MuxAPI — identity / preset / memory namespaces, the MCP-facing
        // slice of the app-API RPC surface (SPEC_AGENT_APP_API_MCP_BINDINGS_2026_06_28).
        // The agent identity (`agent_id`) is supplied by agentmux-mcp from its
        // AGENTMUX_AGENT_ID env. Host agents do hold the instance key, so the
        // owner comes from the caller's token where there is one
        // (`SelfOwner::of`); a container token is always pinned to its own
        // agent (backend::container::credential). Each handler calls the
        // same `app_api::*_impl` the WebSocket RPC handlers use.
        .route("/api/v1/agent/memory/list", get(handle_agent_memory_list))
        .route("/api/v1/agent/memory/read", get(handle_agent_memory_read))
        .route("/api/v1/agent/memory/write", post(handle_agent_memory_write))
        .route("/api/v1/agent/memory/history", get(handle_agent_memory_history))
        .route("/api/v1/agent/memory/diff", get(handle_agent_memory_diff))
        .route("/api/v1/agent/memory/revert", post(handle_agent_memory_revert))
        // Global Memory (agent-facing) — SPEC_AGENT_FACING_GLOBAL_MEMORY_
        // API_2026_09_15.md. Unlike the agent/memory/* routes above (each
        // agent's own private native memory), these touch a single,
        // shared, workspace-wide list every agent inherits at launch. Same
        // trust model as every other route in this block: `agent_id` comes
        // from agentmux-mcp's trusted env, never forgeable from an agent's
        // own PTY. Never exposes or accepts a system-tier (`is_system`)
        // entry — see `global_memory_write_impl`'s own doc comment.
        .route("/api/v1/agent/globalmemory/write", post(handle_agent_globalmemory_write))
        .route("/api/v1/agent/globalmemory/list", get(handle_agent_globalmemory_list))
        .route("/api/v1/agent/globalmemory/read", get(handle_agent_globalmemory_read))
        .route("/api/v1/agent/globalmemory/remove", post(handle_agent_globalmemory_remove))
        .route("/api/v1/agent/globalmemory/reach", post(handle_agent_globalmemory_reach))
        // Global Memory audit trail (read side) — SPEC_AGENT_FACING_GLOBAL_
        // MEMORY_API_2026_09_15.md Phase 3 follow-up: `bundle_version_list`/
        // `bundle_version_get` (`bundle_versions.rs`) already existed and were
        // tested, but nothing exposed them via MCP/REST until now. Same trust
        // model and same system-tier exclusion as the four routes above.
        .route("/api/v1/agent/globalmemory/history", get(handle_agent_globalmemory_history))
        .route("/api/v1/agent/globalmemory/diff", get(handle_agent_globalmemory_diff))
        .route("/api/v1/agent/globalmemory/revert", post(handle_agent_globalmemory_revert))
        // An agent's memory delivered through Claude Code's `SessionStart`
        // hook, one part per hook command, then an acknowledgement per part —
        // SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md §7 P2. Called by
        // `agentmux-bashwrap sessionstart`, whose `X-Agent-Token` names the
        // agent whose Personal Memory is delivered.
        .route(
            "/api/v1/agent/memory/session-start/part",
            post(memory_delivery_handlers::handle_session_start_part),
        )
        .route(
            "/api/v1/agent/memory/session-start/ack",
            post(memory_delivery_handlers::handle_session_start_ack),
        )
        .route("/api/v1/agent/preset/list", get(handle_agent_preset_list))
        .route("/api/v1/agent/preset/get", get(handle_agent_preset_get))
        .route("/api/v1/agent/identity/accounts", get(handle_agent_identity_accounts))
        .route("/api/v1/agent/identity/validate", post(handle_agent_identity_validate))
        .route("/api/v1/agent/identity/switch", post(handle_agent_identity_switch))
        .route("/api/v1/agent/identity/check-limits", post(handle_agent_identity_check_limits))
        .route("/api/v1/agent/identity/signin/notice", post(signin_notice::handle_agent_signin_notice))
        .route("/api/v1/agent/skill", post(handle_agent_skill))
}

/// A headless server's registered external host: it vouches for a connection, and asks what the workspace is doing,
/// for a graceful shutdown and for a stop notice. Every one answers 404 unless a host is registered.
fn external_host_routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/host/external_nonce", post(super::external_host::handle_nonce))
        .route("/api/v1/host/external_attest", post(super::external_host::handle_attest))
        .route("/api/v1/host/external_revoke", post(super::external_host::handle_revoke))
        .route("/api/v1/host/activity", post(super::host_control::handle_activity))
        .route("/api/v1/host/shutdown", post(super::host_control::handle_shutdown))
        .route("/api/v1/host/notice", post(super::host_control::handle_notice))
}

/// UI automation, the browser pane and the host relays.
fn ui_and_host_routes() -> Router<AppState> {
    Router::new()
        // Agent UI automation (SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18.md)
        // — proxies to the paired CEF host's browser_api CDP routes. `block_id`
        // is stamped by agentmux-mcp from AGENTMUX_BLOCKID, same trust model as
        // the agent/memory/preset/identity routes just above.
        .route("/api/v1/ui/screenshot", post(ui_handlers::handle_ui_screenshot))
        // A `UI` window capture reads what each window blacks out, just before and just after its frame.
        .route("/api/v1/ui/capture_mask", post(super::capture_mask_route::handle_capture_mask))
        .route("/api/v1/ui/record", post(ui_record::handle_ui_record))
        .route("/api/v1/ui/click", post(ui_handlers::handle_ui_click))
        .route("/api/v1/ui/query", post(ui_handlers::handle_ui_query))
        // Shortcuts (PLAN_SHORTCUTS_VERIFIED_AND_APP_API_2026_10_10.md §4) —
        // in the window that holds the caller's own pane.
        .route("/api/v1/ui/shortcuts/list", post(ui_shortcuts::handle_ui_shortcuts_list))
        .route("/api/v1/ui/shortcuts/run", post(ui_shortcuts::handle_ui_run_command))
        .route("/api/v1/ui/shortcuts/press", post(ui_shortcuts::handle_ui_press_keys))
        .route("/api/v1/ui/shortcuts/set", post(ui_shortcuts::handle_ui_set_shortcut))
        .route("/api/v1/ui/shortcuts/reset", post(ui_shortcuts::handle_ui_reset_shortcuts))
        // Browser-pane deep control (SPEC_AGENT_BROWSER_PANE_DEEP_CONTROL_2026_09_20.md)
        // — own-pane-only, same identity model as the ui/* routes above.
        // navigate/back/forward/reload/eval additionally require the
        // caller's own pane to be a dedicated browser pane (checked
        // host-side in browser_api::routes::reject_if_shared_target).
        .route("/api/v1/ui/browser/open", post(ui_handlers::handle_ui_browser_open))
        .route("/api/v1/ui/browser/snapshot", post(ui_handlers::handle_ui_browser_snapshot))
        .route("/api/v1/ui/browser/find", post(crate::server::browser_find::handle_ui_browser_find))
        .route("/api/v1/ui/browser/locate", post(crate::server::browser_locate::handle_ui_browser_locate))
        .route("/api/v1/ui/browser/act", post(ui_handlers::handle_ui_browser_act))
        .route("/api/v1/ui/browser/set_files", post(ui_handlers::handle_ui_browser_set_files))
        .route("/api/v1/ui/browser/wait_for", post(ui_handlers::handle_ui_browser_wait_for))
        .merge(browser_control_routes())
        .route("/api/v1/host/browser_attention", post(ui_handlers::handle_host_browser_attention))
        .route("/api/v1/ui/browser/request_bypass", post(crate::server::browser_bypass_routes::handle_ui_browser_request_bypass))
        .route("/api/v1/ui/browser/end_bypass", post(crate::server::browser_bypass_routes::handle_ui_browser_end_bypass))
        .route("/api/v1/ui/browser/close", post(crate::server::browser_close_route::handle_ui_browser_close))
        .route("/api/v1/ui/browser/terminal", post(crate::server::browser_terminal::handle_ui_browser_terminal))
        .route("/api/v1/host/browser_bypass", post(crate::server::browser_bypass_routes::handle_host_browser_bypass))
        // The pane's action log (Browser's log) and the person's Pause / Resume.
        .route("/api/v1/ui/browser/actions", post(crate::server::browser_actions::handle_ui_browser_actions))
        .route("/api/v1/host/browser_pause", post(crate::server::browser_actions::handle_host_browser_pause))
        .route("/api/v1/host/widget_approval", post(super::widget_handlers::handle_host_widget_approval))
        .route("/api/v1/host/job_templates", post(super::job_template_handlers::handle_host_job_templates))
        .route("/api/v1/host/jobs", post(super::cron::handle_host_jobs))
        // Everything the Vault pane does, relayed by the host.
        .route("/api/v1/host/vault", post(super::vault_handlers::handle_host_vault))
        // The Google account panel (who may use which service), relayed by the host.
        .route("/api/v1/host/google", post(super::google_handlers::handle_host_google))
        // The user's clicks in the version panel (Download, Upgrade & restart,
        // Cancel), and their answer to an agent's upgrade request, relayed by the host.
        .route("/api/v1/host/app_update", post(app_api::app_update::handle_host_app_update))
        .route("/api/v1/host/upgrade_request", post(app_api::app_update::handle_host_upgrade_request))
        // The user's answer to an agent's request to drive a native app, and
        // their Stop (SPEC_DESKTOP_DRIVING_2026_10_20.md §5.4, §5.6).
        .route("/api/v1/host/desktop_request", post(app_api::desktop::handle_host_request))
        .route("/api/v1/host/desktop_stop", post(app_api::desktop::handle_host_stop))
        // The host vouches for the AgentMux window's websocket connection.
        .route("/api/v1/host/operator_attest", post(super::operator_proof::handle_host_attest))
        .merge(external_host_routes())
        .route("/api/v1/host/browser_navigation", post(crate::server::browser_allowlist::handle_host_browser_navigation))
        .route("/api/v1/host/browser_dialog", post(crate::server::browser_dialog::handle_host_browser_dialog))
        .route("/api/v1/host/browser_permission", post(crate::server::browser_permission::handle_host_browser_permission))
        .route("/api/v1/ui/browser/dialogs", post(crate::server::browser_dialog::handle_ui_browser_dialogs))
        .route("/api/v1/ui/browser/zoom", post(crate::server::browser_zoom::handle_ui_browser_zoom))
        .route("/api/v1/ui/browser/list", post(crate::server::browser_sessions::handle_ui_browser_list))
        .route("/api/v1/ui/browser/show", post(crate::server::browser_sessions::handle_ui_browser_show))
        .route("/api/v1/ui/browser/hide", post(crate::server::browser_sessions::handle_ui_browser_hide))
        .route("/api/v1/host/browser_popup", post(ui_handlers::handle_host_browser_popup))
        .route("/api/v1/host/browser_popup_window", post(ui_handlers::handle_host_browser_popup_window))
        .route("/api/v1/ui/browser/navigate", post(ui_handlers::handle_ui_browser_navigate))
        .route("/api/v1/ui/browser/back", post(ui_handlers::handle_ui_browser_back))
        .route("/api/v1/ui/browser/forward", post(ui_handlers::handle_ui_browser_forward))
        .route("/api/v1/ui/browser/reload", post(ui_handlers::handle_ui_browser_reload))
        .route("/api/v1/ui/browser/eval", post(ui_handlers::handle_ui_browser_eval))
        .route("/api/v1/ui/browser/dispatch_key", post(ui_handlers::handle_ui_browser_dispatch_key))
        .route("/api/v1/ui/browser/focus_element", post(ui_handlers::handle_ui_browser_focus_element))
        .route("/api/v1/ui/browser/focus_info", post(ui_handlers::handle_ui_browser_focus_info))
        // Pane lifecycle (SPEC_AGENT_PANE_LIFECYCLE_CONTROL_2026_09_10.md) —
        // `ClosePane`. Own-pane identity is verified the same way as the
        // ui/* routes above (`verified_block_id`); the target pane, when
        // acting on another agent's pane, is fleet-tier (see the
        // fleet/bulk-stop comment below) — no ownership check on the
        // target, but the caller is never anonymous in the audit log the
        // way `FleetBulkStop`'s calls are today.
        .route("/api/v1/agent/pane/close", post(app_api::pane::handle_close_pane))
        .route("/api/v1/agent/self/quit", post(app_api::pane::handle_quit_self))
        // The App tool: what AgentMux runs and whether a newer release is out,
        // and asking to upgrade (SPEC_UPGRADE_FOR_USERS_AND_AGENTS §5.1).
        .route("/api/v1/app/update-status", get(app_api::app_update::handle_update_status))
        // An agent asks this srv to run an operation on another machine (the `host` argument).
        .route("/api/v1/agent/remote/op", post(super::remote_ops::send::handle_agent_remote_op))
        .route("/api/v1/app/connectivity", get(app_api::connectivity::handle_status))
        .route("/api/v1/app/health", get(super::remote_ops::app_ops::handle_health))
        // This workspace's pending stop, for any agent to read.
        .route("/api/v1/app/workspace", get(app_api::workspace_stop::handle_workspace))
        .route("/api/v1/app/logs", get(super::remote_ops::log_ops::handle_local_logs))
        // The record of AgentMux's own size over weeks (SPEC_LONG_RUNNING_ZERO_DEGRADATION §6).
        .route("/api/v1/app/record", get(app_api::record_read::handle_record))
        .route("/api/v1/agent/self/upgrade", post(app_api::app_update::handle_request_upgrade))
}

/// An agent acting on itself, and fleet control.
fn agent_self_and_fleet_routes() -> Router<AppState> {
    Router::new()
        // The Desktop tool: the gate in front of looking at and controlling a
        // native app (SPEC_DESKTOP_DRIVING_2026_10_20.md §6).
        .route("/api/v1/agent/desktop/policy", post(app_api::desktop::handle_policy))
        .route("/api/v1/agent/desktop/authorize", post(app_api::desktop::handle_authorize))
        .route("/api/v1/agent/desktop/record", post(app_api::desktop::handle_record))
        .route("/api/v1/agent/desktop/release", post(app_api::desktop::handle_release))
        // `agentmux-mcp doctor`, from the agent's shell: its own pane by token.
        .route("/api/v1/agent/self/mcp-health", post(app_api::mcp_health::handle_mcp_health))
        .route("/api/v1/agent/self/mcp-heal", post(app_api::mcp_health::handle_mcp_heal))
        .route("/api/v1/agent/self/mcp-beat", post(app_api::mcp_health::handle_mcp_beat))
        // An agent's own context, and compacting itself (SPEC_AGENT_SELF_COMPACTION §3.3).
        .route("/api/v1/agent/self/context", post(app_api::agent_context::handle_context_self))
        .route("/api/v1/agent/self/compact", post(app_api::agent_context::handle_compact_self))
        .route("/api/v1/agent/self/fresh", post(app_api::agent_context::handle_fresh_self))
        // An agent answering the window a user action gave it to prepare (SPEC_AGENT_PREP_BEFORE_SESSION_RESTART).
        .route("/api/v1/agent/self/ready", post(crate::server::prep::handle_ready_self))
        // An agent reading and editing a definition's extra environment variables.
        .route("/api/v1/agent/env", post(app_api::agent_env::handle_agent_env))
        // The GitHub App's installation token for an agent's git and gh, through
        // agentmux-bashwrap (identity::github_tokens).
        .route("/api/v1/github/token", post(app_api::github_token::handle_github_token))
        // A container agent's push, judged as data by the host's publish guard (a container's pre-push hook).
        .route(
            "/api/v1/github/push-scan",
            post(app_api::push_scan::handle_push_scan).layer(axum::extract::DefaultBodyLimit::max(app_api::push_scan::MAX_BODY_BYTES)),
        )
        // A container agent's `gh pr merge`, run by the host's gh-agent: the container's own token cannot write contents.
        .route("/api/v1/github/pr-merge", post(app_api::pr_merge::handle_pr_merge))
        .route("/api/v1/aws/credentials", post(app_api::aws_credentials::handle_aws_credentials))
        // The grants a host shares with its container agents: which are in force, and the answer to a new or wider one.
        .route("/api/v1/aws/grants", get(app_api::aws_grants::handle_aws_grants))
        .route("/api/v1/aws/grants/decide", post(app_api::aws_grants::handle_aws_grant_decide))
        // An agent sets or clears seats, several at once; recorded under its name.
        .merge(agent_definition_routes())
        // An agent asks for the shared pane-history store's free space to be given back at the next
        // start, withdraws that, or reads where it stands (`App history_reclaim`).
        .route(
            "/api/v1/agent/history/reclaim",
            post(app_api::agent_history_reclaim::handle_history_reclaim).get(app_api::agent_history_reclaim::handle_history_reclaim_status),
        )
        // The outcome of a shutdown waiting on the user's override (§6.5):
        // the MCP tools poll it after their 202.
        // axum 0.7: a path parameter is `:name`; `{name}` would be a literal.
        .route("/api/v1/agent/shutdown/:request_id", get(app_api::pane::handle_shutdown_status))
        // Native dev-proxy registration (SPEC_NATIVE_CONTAINER_DEV_PROXY_2026_09_19.md)
        // — `RegisterDevServer`. Same `verified_block_id` identity model as
        // the ui/* and pane/close routes above; the backend address it
        // actually stores is resolved server-side from the CALLER's own
        // container, never taken from the request body.
        .route("/api/v1/agent/dev_server/register", post(app_api::dev_server::handle_register_dev_server))
        // Fleet control (SPEC_MULTI_AGENT_FLEET_CONTROL_2026_08_20.md) —
        // bulk-stop is the one fleet action exposed to agentmux-mcp (see
        // `FleetBulkStop`): stopping a controller involves no jekt signing,
        // unlike broadcast (which an agent instead sends by looping the
        // existing single-target signed SendMessage path client-side —
        // see `server/app_api/fleet.rs`'s module doc comment for why no
        // `/api/v1/fleet/broadcast` route exists). Same MCP-facing App-API
        // trust model as the routes above: gated by the general X-AuthKey
        // middleware wrapping this whole router, no additional per-agent
        // scoping — fleet actions target OTHER agents' panes by design, so
        // "own pane only" doesn't apply here the way it does to `ui/*`.
        .route("/api/v1/fleet/bulk-stop", post(handle_fleet_bulk_stop))
        // Cross-channel bulk-stop forward target
        // (SPEC_FLEET_BULK_STOP_CROSS_CHANNEL_2026_08_22.md): when
        // `fleet_bulk_stop_impl` can't find a target block_id in ITS OWN
        // in-process controller registry, it checks the shared
        // cross-channel registry and forwards here — same trust model as
        // `/agentmux/reactive/inject`'s own cross-channel forward (same
        // host, same user, the target channel's own auth_key from the
        // shared registry). Loopback-only by construction: the caller only
        // ever forwards to a `local_url` it already verified is loopback.
        .route("/agentmux/agent/stop", post(handle_agent_stop_forward))
}

/// The forwards other instances call, messaging, job reads and the Kanban.
fn forward_messaging_and_work_routes() -> Router<AppState> {
    Router::new()
        // A Job run's timeout or cancel, forwarded to the AgentMux that follows it
        // (same trust model as the stop forward above).
        .route(super::jobs_remote_stop::STOP_RUN_PATH, post(super::jobs_remote_stop::handle_jobs_stop_run))
        // A Swarm broadcast's cross-channel forward target
        // (SPEC_SWARM_REMOTE_AGENTS_PLATFORM_TAG_AND_SELECTION_2026_10_03.md §5.2):
        // same trust model as the stop forward above. The caller sends only the
        // body; this instance writes the header.
        .route("/agentmux/agent/broadcast", post(handle_agent_broadcast_forward))
        // The receiving instance asks the sending one whether it sent the forward from the operator's window.
        .route("/agentmux/agent/broadcast/confirm", post(handle_agent_broadcast_confirm))
        // The same forward, for an agent's FleetBulkStop: this instance's
        // user gets the 30 s override window (SPEC_AGENT_SELF_QUIT §6.5).
        .route("/agentmux/agent/stop-pending", post(handle_agent_stop_pending_forward))
        .route("/api/messaging/status", get(messaging_handlers::handle_status))
        .route("/api/messaging/discord/send", post(messaging_handlers::handle_discord_send))
        .route("/api/messaging/telegram/send", post(messaging_handlers::handle_telegram_send))
        .route("/api/messaging/slack/send", post(messaging_handlers::handle_slack_send))
        .route("/api/messaging/whatsapp/send", post(messaging_handlers::handle_whatsapp_send))
        // Reading jobs; changing them is in `agent_routes`. Auth-gated like reactive routes.
        .route("/agentmux/jobs", get(cron::handle_cron_list))
        .route("/agentmux/jobs/:id/runs", get(cron::handle_cron_runs))
        .route("/agentmux/cron", get(cron::handle_cron_list))
        .route("/agentmux/cron/:id/runs", get(cron::handle_cron_runs))
        .route(
            "/agentmux/identity/fallbacks",
            get(caller::handle_identity_fallbacks),
        )
        .route(
            "/agentmux/agents/self/keys",
            get(agent_self_keys::handle_agent_self_keys),
        )
        // What the launcher asks before the tray's Quit.
        .route("/agentmux/quit-question", get(super::quit_question::handle_quit_question))
        .route("/agentmux/work", get(work_queue::handle_work_list))
        .route("/agentmux/work/boards", get(work_boards::handle_boards_list))
        .route("/agentmux/work/:id", get(work_tasks::handle_work_get))
        .route("/agentmux/work/:id/tokens", get(work_tasks::handle_work_tokens))
        // Kanban: an agent's decision on a task in review (signed, not a token).
        .route("/agentmux/work/:id/accept", post(work_delegate::handle_work_accept))
        .route("/agentmux/work/:id/send_back", post(work_delegate::handle_work_send_back))
}

/// WhatsApp Cloud API webhook receiver (no auth). Meta's servers call it directly and cannot supply the
/// X-AuthKey header `auth_middleware` requires, so it is merged outside `authed_routes`.
fn whatsapp_webhooks() -> Router<AppState> {
    Router::new().route(
        "/webhook/whatsapp",
        get(crate::messaging::whatsapp::handle_verify)
            .post(crate::messaging::whatsapp::handle_inbound),
    )
}

/// An approved widget's files and the SDK. Full router only, never the LAN.
fn widget_files_routes() -> Router<AppState> {
    Router::new()
        .route("/agentmux/widget-files/:id/:hash/:key/*path", get(super::widget_handlers::handle_widget_file))
        .route("/agentmux/widget-sdk/:file", get(super::widget_handlers::handle_widget_sdk))
}

/// Who drives a browser pane: the hand-off to the person, what became of it, and taking back a pane the person took over.
fn browser_control_routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/ui/browser/handoff", post(ui_handlers::handle_ui_browser_handoff))
        .route("/api/v1/ui/browser/handoff_status", post(crate::server::browser_retake::handle_ui_browser_handoff_status))
        .route("/api/v1/ui/browser/request", post(crate::server::browser_waiting::handle_ui_browser_request))
        .route("/api/v1/ui/browser/retake", post(crate::server::browser_retake::handle_ui_browser_retake))
        .route("/api/v1/ui/browser/take_control", post(crate::server::browser_control::handle_ui_browser_take_control))
        .route("/api/v1/ui/browser/release", post(crate::server::browser_control::handle_ui_browser_release))
}

/// What an agent changes about the agents themselves: their seats and names. Each acts as the agent its token
/// names and is recorded under it.
fn agent_definition_routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/agent/seats", post(app_api::agent_seats::handle_agent_seats))
        .route("/api/v1/agent/folder-overlap-ask", post(app_api::folder_overlap_ask::handle_folder_overlap_ask))
        .route("/api/v1/agent/pin-ask", post(app_api::pin_ask::handle_pin_ask))
        .route("/api/v1/agent/migrate-ids", post(app_api::agent_migrate_ids::handle_agent_migrate_ids))
        .route("/api/v1/agent/rename", post(app_api::agent_rename::handle_agent_rename))
        .route("/api/v1/agent/export", post(app_api::agent_export::handle_agent_export))
        .route("/api/v1/agent/bring_back", post(app_api::agent_handover::handle_agent_bring_back))
        .route("/api/v1/agent/move", post(app_api::agent_move::handle_agent_move))
        .route("/api/v1/agent/move_status", post(app_api::agent_handover::handle_agent_move_status))
        .route("/api/v1/agent/update", post(app_api::agent_definition::handle_agent_update))
        .route("/api/v1/agent/bundles", post(app_api::agent_definition::handle_agent_bundles))
        .route("/api/v1/agent/hide", post(app_api::agent_definition::handle_agent_hide))
        .route("/api/v1/agent/unhide", post(app_api::agent_definition::handle_agent_unhide))
}

/// Google connectors for agents: srv makes the call with the account's token, for an agent with a
/// grant (Calendar, Drive and Gmail), and agents turn services on and off themselves.
fn google_agent_routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/google/self/services", get(super::google_handlers::handle_google_self_services))
        .route("/api/v1/google/status", get(super::google_handlers::handle_google_status))
        .route("/api/v1/google/grant", post(super::google_handlers::handle_google_grant))
        .route("/api/v1/google/disconnect", post(super::google_handlers::handle_google_disconnect))
        .route("/api/v1/google/connect", post(super::google_handlers::connect::handle_google_connect))
        .route("/api/v1/google/connect/status", post(super::google_handlers::connect::handle_google_connect_status))
        .route("/api/v1/google/connect/cancel", post(super::google_handlers::connect::handle_google_connect_cancel))
        .route("/api/v1/google/calendar", post(super::google_handlers::handle_google_calendar))
        .route("/api/v1/google/drive", post(super::google_handlers::handle_google_drive))
        .route("/api/v1/google/gmail", post(super::google_handlers::handle_google_gmail))
}

/// Serve the built frontend in `dir` for every path no route claims, `/`
/// included. Unauthenticated, like the CEF host's static server: the bundle
/// holds no secrets, and srv's key still guards every API route. Unknown
/// paths get `index.html`. Full router only; the LAN router never serves it.
pub(super) fn with_frontend(router: Router<AppState>, dir: &std::path::Path) -> Router<AppState> {
    use tower_http::services::{ServeDir, ServeFile};
    let index = ServeFile::new(dir.join("index.html"));
    // The UI's files carry the sign-in's policy (CSP, framing) when srv signs a browser in.
    let files = Router::new()
        .fallback_service(ServeDir::new(dir).fallback(index))
        // How a browser caches them: the page and the files without a hash are revalidated (ui_cache.rs).
        .layer(middleware::from_fn(super::ui_cache::ui_cache))
        .layer(middleware::from_fn(super::local_session_routes::ui_headers));
    router.fallback_service(files)
}

#[cfg(test)]
#[path = "tests/routes_shape_tests.rs"]
mod routes_shape_tests;
