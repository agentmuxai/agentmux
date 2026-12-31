// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The HTTP route table and frontend fallback.
//! Split out of server/mod.rs unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.1).

use super::*;
use super::agent_only;
use super::route_table::declared_routes;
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
    let health = root_health_route().merge(health_route());
    let full_health = if frontend_dir.is_some() { health_route() } else { health.clone() };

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
    let model_gateway = model_gateway_route();

    // A headless srv serving its own UI also serves the browser sign-in (`local_session_routes`).
    let sign_in = if super::local_session_routes::enabled() { super::local_session_routes::routes() } else { Router::new() };

    // A script on this computer starts an event job's run (`server::hook_handlers`): full router only, never the
    // LAN, and the job's own secret is its key.
    let local_hook = local_hook_route();

    let full = Router::new()
        .merge(full_health)
        .merge(favicon_routes())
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
    let container = crate::backend::container::listener::layer_reporting(
        full.clone(),
        crate::backend::container::listener::current_subnet,
        super::model_gateway_key::foreign_use_reporter(state),
        super::route_table::serves,
    );

    SrvRouters { full, lan, container }
}

declared_routes! {
    /// The health check at `/`, where no frontend is served there.
    fn root_health_route, ROOT_HEALTH_ROUTE;
    GET "/" => health_handler;
}

declared_routes! {
    /// The web UI's tab icon: the current app icon, embedded in the server (see `favicon.rs`).
    pub(super) fn favicon_routes, FAVICON_ROUTES;
    GET "/favicon.ico" => super::favicon::favicon_ico;
    GET "/favicon.svg" => super::favicon::favicon_svg;
    GET "/favicon-32.png" => super::favicon::favicon_32;
    GET "/favicon-32-dark-mode.png" => super::favicon::favicon_32_dark;
    GET "/apple-touch-icon-180.png" => super::favicon::apple_touch_180;
}

declared_routes! {
    /// The health check (no auth), on both routers.
    fn health_route, HEALTH_ROUTE;
    GET "/health" => health_handler;
}

declared_routes! {
    /// The model gateway: every method goes on to the provider, and the handler checks the caller's gateway token.
    fn model_gateway_route, MODEL_GATEWAY_ROUTE;
    ANY "/api/v1/model/:route/*tail" => super::model_gateway_handlers::handle_model_gateway;
}

declared_routes! {
    /// A job's local hook, with the body limit of a hook call.
    fn local_hook_route, LOCAL_HOOK_ROUTE;
    POST "/agentmux/hook/:job", Always => super::hook_handlers::handle_hook, layer(axum::extract::DefaultBodyLimit::max(crate::backend::jobs::webhook_local::MAX_BODY));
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
            // The Markdown preview revalidates a cached image with the validator
            // stream-local-file sent (local-media.ts). Also preflighted (X-AuthKey),
            // so the conditional request's header must be listed too.
            header::IF_NONE_MATCH,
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
        // `ETag` is stream-local-file's validator: the Markdown preview keeps a
        // cached image's bytes and revalidates them with it, which needs the
        // header readable here (and `If-None-Match` allowed above).
        .expose_headers(vec![
            "X-ZoneFileInfo".parse().unwrap(),
            "X-ZoneFileOffset".parse().unwrap(),
            header::CONTENT_RANGE,
            header::ETAG,
        ])
}

declared_routes! {
    /// The routes of `lan_forward_routes`, each with what is decided about it.
    fn lan_forward_routes_declared, LAN_FORWARD_ROUTES;
    POST "/agentmux/reactive/inject", Handler => reactive::handle_reactive_inject;
    // A typed request from an agent on another machine, which this srv carries out itself
    // (SPEC_AGENTS_OPERATE_OTHER_MACHINES_2026_10_30.md). The signature authorizes it, never the key.
    POST "/agentmux/remote/op", Always => super::remote_ops::receive::handle_remote_op;
    // A jekt with its files after it, from another instance or a LAN peer
    // (SPEC_JEKT_FILE_TRANSFER_2026_10_05.md §4). Streamed, never buffered.
    POST "/agentmux/reactive/inject-files", Handler => super::jekt_files::handle_reactive_inject_files;
    GET "/agentmux/reactive/agent" => reactive::handle_reactive_agent;
    // Names, kinds and status only — see `handle_reactive_agent_names`' doc comment for why
    // this is deliberately not `/agentmux/reactive/agents` (which stays
    // behind full auth because it serializes internal routing fields).
    GET "/agentmux/reactive/agent-names" => reactive::handle_reactive_agent_names;
    // One live instance per agent, LAN tier (SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24 §4.4).
    GET "/agentmux/agent/holding" => agent_takeover::handle_agent_holding;
    // The same names, as a versioned snapshot and an SSE stream, so a phone
    // follows changes without polling (SPEC_LAN_FLEET_FEED_2026_10_03.md).
    GET "/agentmux/fleet" => handle_fleet;
    GET "/agentmux/fleet/events" => handle_fleet_events;
    // Pairing with another machine (SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md section 4): each body is one message signed by the
    // sender's install key, so the LAN key is not what these rest on. The person's own side is `/api/v1/host/lan_pairing`.
    POST "/agentmux/lan/pair/hello", Handler => super::lan_pairing::peer::handle_hello;
    POST "/agentmux/lan/pair/accept", Handler => super::lan_pairing::peer::handle_accept;
    POST "/agentmux/lan/pair/reveal", Handler => super::lan_pairing::peer::handle_reveal;
    POST "/agentmux/lan/pair/answer", Handler => super::lan_pairing::peer::handle_answer;
    POST "/agentmux/lan/pair/seal", Handler => super::lan_pairing::peer::handle_seal;
    POST "/agentmux/lan/pair/abort", Handler => super::lan_pairing::peer::handle_abort;
    POST "/agentmux/lan/pair/status", Handler => super::lan_pairing::peer::handle_status;
    POST "/agentmux/lan/pair/unpair", Handler => super::lan_pairing::peer::handle_unpair;
    POST "/agentmux/lan/pair/share", Handler => super::lan_pairing::peer::handle_share;
    // A conversation shared with a person of another machine (SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 3.4.4): one sealed message from a paired machine.
    POST "/agentmux/chat/lan", Handler => super::chat_lan::handle_chat_lan;
    // One of my computers offers to be watched, or withdraws it (SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md section 5),
    // signed by its install key.
    POST "/agentmux/lan/viewer-offer", Handler => super::lan_viewer_offer::handle_viewer_offer;
    // A computer of mine asks for that offer again; it is given only what this computer's list already says.
    POST "/agentmux/lan/viewer-offer/ask", Handler => super::lan_viewer_offer::handle_viewer_ask;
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
    lan_forward_routes_declared()
        // A request with the full key and no token that acts for an agent: refused from an agent's own tree. Inner to the caller layer.
        .route_layer(middleware::from_fn_with_state(state.clone(), super::agent_acting_guard::refuse_untokened_from_an_agent_tree))
        // Who did what (`http_action`): inner to the caller layer, which names the caller.
        .route_layer(middleware::from_fn_with_state(state.clone(), super::http_action::record_action))
        // Identity M4a: inner to the auth layer (route_layer order: the
        // last one added runs first), so it sees which key authenticated.
        .route_layer(middleware::from_fn_with_state(state.clone(), caller::caller_middleware))
        // Which install sent it, and whether this machine talks to that install at all (`lan_gate`): inner to the auth layer,
        // which says whether the LAN key is what let the request in.
        .route_layer(middleware::from_fn_with_state(state.clone(), super::lan_gate::layer::gate))
        .route_layer(middleware::from_fn_with_state(state.clone(), lan_or_full_auth_middleware))
        // Outermost, so a refusal by the layers above is seen too: a line for a request to a
        // route a peer posts to that is refused, hangs or times out (`lan_watch`).
        .route_layer(middleware::from_fn_with_state(state.clone(), super::lan_watch::watch))
}

declared_routes! {
    /// Reactive routes. Previously registered without auth on the
    /// assumption that localhost is a trust boundary; the 2026-05-11
    /// security audit (C1 + C2) showed that any local process — or a
    /// web page driving 127.0.0.1 via the permissive CORS layer — could
    /// drive `/agentmux/reactive/inject` and reconfigure the cloud
    /// muxbus poller. These routes are now merged into `authed_routes`
    /// below and gated by `auth_middleware`. (`/inject` and `/agent` are
    /// NOT here — see `lan_forward_routes` above.)
    fn reactive_routes, REACTIVE_ROUTES;
    GET "/agentmux/reactive/agents" => reactive::handle_reactive_agents;
    GET "/agentmux/reactive/audit" => reactive::handle_reactive_audit;
    // What this channel keeps in its own audit file, for another channel on this computer listing every channel
    // (SPEC_AUDIT_LIVE_LOG_OF_EVERY_AGENT_ACTION_2026_11_03.md §3.6 point 5).
    // Not recorded: the Audit's read of another channel's own rows, every ten seconds while it is listed. A record of
    // each would be rows in the Audit it reads.
    POST "/agentmux/audit/own", Never => app_api::audit_query::handle_audit_own;
    // A script the person runs notifies an agent here as a service (Jekt v2 part 4): full key only, never LAN, and an agent's
    // token is refused (`app_api::service_notice`).
    POST "/agentmux/service/notice", Always => app_api::service_notice::handle_service_notice;
    POST "/agentmux/reactive/register", Always => reactive::handle_reactive_register;
    // Holder side of a takeover — full auth only, never LAN (spec §4.6).
    POST "/agentmux/agent/release", Always => agent_takeover::handle_agent_release;
    POST "/agentmux/reactive/unregister", Always => pane_binding::handle_unregister;
    // Identity M3 (spec §5): the one place a typed agent name is
    // interpreted. Called by agentmux-mcp before WorkEnqueue/CronCreate.
    POST "/agentmux/agents/resolve", Never => name_resolution::handle_resolve_agent_name;
    POST "/agentmux/reactive/ensure-signing-key", Always => reactive::handle_reactive_ensure_signing_key;
    GET "/agentmux/reactive/poller/stats" => reactive::handle_reactive_poller_stats;
    POST "/agentmux/reactive/poller/config", Always => reactive::handle_reactive_poller_config;
    GET "/agentmux/reactive/poller/status" => reactive::handle_reactive_poller_status;
    GET "/agentmux/reactive/transcript" => reactive::handle_reactive_transcript;
    // SPEC_AGENT_HISTORY_SEARCH_2026_09_17.md — search recorded conversations
    // on disk. The caller reads its own. A seat lead, or the super seat, may
    // name another agent on this machine. Distinct from `/transcript`, which
    // is the live session's tail only. Full-auth route (not in the LAN-scoped
    // set): this reads conversation content, which is exactly what the LAN key
    // must not reach.
    GET "/agentmux/reactive/history/search" => history_search::handle_reactive_history_search;
}

declared_routes! {
    /// The routes of `agent_routes`, each with what is decided about it.
    fn agent_routes_declared, AGENT_ROUTES;
    // An agent's own waiting messages, pulled instead of typed into a pane (SPEC_TMUX_SUPPORT §7.2).
    // `inbox` reads unread messages and marks nothing; `ack` marks what the reader has.
    POST "/agentmux/reactive/inbox", Always => jekt_inbox::handle_inbox;
    POST "/agentmux/reactive/inbox/ack", Always => jekt_inbox::handle_ack;
    // The lead of an agent a message waits on answers it (SPEC_SENSITIVE_CONFIRM_TO_LEADER): srv's own record, then confirm, dismiss or raise.
    POST "/agentmux/reactive/waiting/verify", Always => jekt_waiting_route::handle_verify;
    POST "/agentmux/reactive/waiting/confirm", Always => jekt_waiting_route::handle_confirm;
    POST "/agentmux/reactive/waiting/dismiss", Always => jekt_waiting_route::handle_dismiss;
    POST "/agentmux/reactive/waiting/raise", Always => jekt_waiting_route::handle_raise;
    POST "/agentmux/jobs", Always => cron::handle_cron_create;
    DELETE "/agentmux/jobs/:id", Always => cron::handle_cron_delete;
    PATCH "/agentmux/jobs/:id", Always => cron::handle_cron_patch;
    POST "/agentmux/jobs/:id/run", Always => cron::handle_cron_run_now;
    POST "/agentmux/jobs/runs/:run_id/report", Always => cron::handle_cron_report;
    POST "/agentmux/cron", Always => cron::handle_cron_create;
    DELETE "/agentmux/cron/:id", Always => cron::handle_cron_delete;
    PATCH "/agentmux/cron/:id", Always => cron::handle_cron_patch;
    POST "/agentmux/cron/:id/run", Always => cron::handle_cron_run_now;
    POST "/agentmux/cron/runs/:run_id/report", Always => cron::handle_cron_report;
    POST "/agentmux/work", Always => work_queue::handle_work_enqueue;
    POST "/agentmux/work/claim", Always => bulletin_handlers::handle_work_claim_with_bulletins;
    POST "/agentmux/work/boards", Always => work_boards::handle_boards_act;
    POST "/agentmux/work/:id/heartbeat", Always => work_queue::handle_work_heartbeat;
    POST "/agentmux/work/:id/complete", Always => work_queue::handle_work_complete;
    POST "/agentmux/work/:id/release", Always => work_queue::handle_work_release;
    POST "/agentmux/work/:id/update", Always => work_tasks::handle_work_update;
    POST "/agentmux/work/:id/ask", Always => work_tasks::handle_work_ask;
    POST "/agentmux/work/:id/submit", Always => work_tasks::handle_work_submit;
    POST "/agentmux/work/:id/hold", Always => work_tasks::handle_work_hold;
    POST "/agentmux/work/:id/unhold", Always => work_tasks::handle_work_unhold;
    POST "/agentmux/work/act", Always => work_act::handle_work_act;
    // A sensitive operation: the agent asks, the super agent decides, the person can veto
    // (SPEC_SUPER_AGENT_2026_10_25.md).
    POST "/api/v1/sensitive/:action", Always => sensitive_handlers::handle_sensitive;
    // The Drone tool: an agent lists and reads the drones here, fires one with a payload and reads its
    // runs; a fire is recorded as that agent (SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11.md §6.5).
    POST "/api/v1/drone/:action", Always => drone_agent::handle_drone;
    // The Factory tool: an agent marks and clears the gates of the Factory's flow and watches them, as the agent its token names
    // (the Factory MuxAPI spec). `factory_agent.rs`.
    POST "/api/v1/factory/:action", Always => factory_agent::handle_factory;
    // The Chat tool: an agent lists, reads, posts to and reacts in the conversations it is a member of, as the agent its token
    // names (SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.2). `chat_agent.rs`.
    POST "/api/v1/chat/:action", Always => chat_agent::handle_chat;
    // The Assistants tool: an agent lists the connected assistants and narrows, pauses or ends one, or asks for more for it;
    // giving one more is the person's alone (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md D7). `assistant_agent.rs`.
    POST "/api/v1/assistants/:action", Always => assistant_agent::handle_assistants;
    // The Zoom tool: an agent reads and sets zoom in its own tab and window (SPEC_MUXAPI_ZOOM_2026_11_24.md).
    POST "/api/v1/ui/zoom/:action", Always => zoom::handle_zoom;
    // The Debug tool: an agent attaches read-only to this instance and reads its timings, re-run counts, stalls and load; the person's
    // chip reads the state and its Stop ends every attach (SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md). `debug_attach.rs`.
    POST "/api/v1/debug/:action", Always => debug_attach::handle_debug;
    GET "/api/v1/debug-attach/state" => debug_attach::handle_state;
    POST "/api/v1/debug-attach/stop", Always => debug_attach::handle_stop;
    // The Notify tool: an agent sends a note to the person's phone, sealed to it (`muxbus::push_notify`).
    POST "/agentmux/notify", Always => agent_notify::handle_notify;
    // Presence claims and posts to a repository's coordination channel
    // (SPEC_AGENT_COORDINATION_CHANNEL_2026_10_15.md); reading is open.
    POST "/api/v1/work-claims", Always => work_claims_handlers::handle_claim_work;
    POST "/api/v1/work-claims/release", Always => work_claims_handlers::handle_release_work;
    // Presence status: the agent's own one-line account of what it is doing now.
    POST "/api/v1/agent/status", Always => agent_status_handlers::handle_agent_status;
    // An agent asks for a pending workspace stop to be put back (recorded as that agent).
    POST "/api/v1/agent/keep-running", Always => app_api::workspace_stop::handle_keep_running;
    POST "/api/v1/coord/posts", Always => coord_channel_handlers::handle_post_to_channel;
    POST "/api/v1/bulletin", Always => bulletin_handlers::handle_post_bulletin;
    GET "/api/v1/bulletin" => bulletin_handlers::handle_read_bulletin;
    POST "/api/v1/quota-mode", Always => quota_mode_handler::handle_set_quota_mode;
    GET "/api/v1/quota-mode" => quota_mode_handler::handle_get_quota_mode;
}

/// Routes that act for an agent: each needs the agent's token (`agent_only`).
/// Jobs (SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.1) and the cron scheduler
/// under them (`/agentmux/cron` is kept as an alias for one release), and
/// Muxqueue, the universal agent work queue
/// (docs/reports/REPORT_UNIVERSAL_AGENT_WORK_QUEUE_2026_09_01.md), with the
/// Kanban's holder routes (SPEC_WARDEN_KANBAN_2026_10_20.md) and an agent's
/// hold and unhold (SPEC_KANBAN_AGENTS_HOLD_AND_UNHOLD_2026_10_22.md).
fn agent_routes(state: &AppState) -> Router<AppState> {
    agent_routes_declared()
        .route_layer(middleware::from_fn_with_state(state.clone(), agent_only::require_agent_token))
}

declared_routes! {
    /// MessageBus routes (authed, localhost-only).
    fn bus_routes, BUS_ROUTES;
    POST "/api/bus/register", Always => messagebus::handle_register;
    POST "/api/bus/send", Always => messagebus::handle_send;
    POST "/api/bus/inject", Always => messagebus::handle_inject;
    POST "/api/bus/broadcast", Always => messagebus::handle_broadcast;
    GET "/api/bus/messages" => messagebus::handle_read_messages;
    POST "/api/bus/messages/delete", Always => messagebus::handle_delete_messages;
    GET "/api/bus/agents" => messagebus::handle_list_agents;
}

declared_routes! {
    /// A deep link another program handed to AgentMux, sent by the host and proven by its token: the operating system's
    /// rules (G4e).
    fn os_link_routes, OS_LINK_ROUTES;
    // Records itself, with the link's source (`deeplink_os::record`).
    POST "/api/v1/host/deeplink_open", Handler => super::deeplink_os::handle_os_open_link;
}

/// Everything behind the full key: the groups below, then the layers that attribute and authenticate.
fn authed_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .merge(service_shell_and_vault_routes())
        .merge(super::move_in_routes::move_in_routes().route_layer(middleware::from_fn(super::move_in_routes::panel_only)))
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
        .merge(widget_call_routes())
        .merge(reactive_routes())
        // Inside `caller_middleware`: a call of an agent that a message needing the person marked, to a dangerous route (`turn_gate`).
        .route_layer(middleware::from_fn_with_state(state.clone(), super::turn_gate_layer::gate))
        // Inside `caller_middleware`: a request with no token that acts for an agent is refused from an agent's own tree.
        .route_layer(middleware::from_fn_with_state(state.clone(), super::agent_acting_guard::refuse_untokened_from_an_agent_tree))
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

declared_routes! {
    /// The streamed Browser pane of a headless server's web UI; 404 unless switched on.
    fn streamed_browser_routes, STREAMED_BROWSER_ROUTES;
    GET "/agentmux/streamed-browser" => super::streamed_browser::handle, route_layer(middleware::from_fn(ws_origin_guard));
}

declared_routes! {
    /// The routes of `service_shell_and_vault_routes`, each with what is decided about it.
    fn service_shell_and_vault_routes_declared, SERVICE_SHELL_AND_VAULT_ROUTES;
    GET "/ws" => websocket::handle_ws, route_layer(middleware::from_fn(ws_origin_guard));
    POST "/agentmux/service", Plumbing => service::handle_service;
    GET "/agentmux/file" => files::handle_mux_file;
    GET "/agentmux/stream-file" => stub_501;
    GET "/agentmux/stream-file/*path" => stub_501;
    GET "/agentmux/stream-local-file" => files::handle_stream_local_file;
    GET "/agentmux/file-icon" => super::file_icons::handle_file_icon;
    GET "/api/post-chat-message" => stub_501;
    POST "/api/post-chat-message", Never => stub_501;
    GET "/docsite/*path" => files::handle_docsite;
    GET "/schema/*path" => files::handle_schema;
    GET "/api/lan-instances" => handle_lan_instances;
    GET "/agentmux/discovery" => super::live_facts::handler::handle;
    GET "/agentmux/old-versions" => super::old_versions_handlers::handle_get;
    POST "/agentmux/old-versions", Always => super::old_versions_handlers::handle_post;
    GET "/agentmux/reactive/availability" => super::availability_view::handle_availability;
    GET "/agentmux/diag/sagas" => handle_diag_sagas;
    // Streaming-bash wrapper publish endpoint
    // (SPEC_STREAMING_BASH_RUNNER_2026_05_11.md §4.3). agentmux-bashwrap
    // POSTs `{event, scopes, data}` here while a PreToolUse-rewritten
    // Bash command is running; we forward to the in-process MPS broker.
    // Auth-gated like the other reactive routes (PR #801 pattern).
    POST "/agentmux/wps/publish", Never => handle_wps_publish;
    // A container agent's bashwrap: its own pane's `tool_chunk` only (the generic relay above
    // is refused to a container token).
    POST "/api/v1/agent/tool-chunk", Never => container_tool_chunk::handle_container_tool_chunk, layer(axum::extract::DefaultBodyLimit::max(container_tool_chunk::MAX_BODY_BYTES));
    // A container agent's PreCompact hook: its own pane's `compaction_started` only.
    POST "/api/v1/agent/compaction-started", Never => container_compaction_started::handle_container_compaction_started, layer(axum::extract::DefaultBodyLimit::max(container_compaction_started::MAX_BODY_BYTES));
    // Persistent shell launch endpoint
    // (SPEC_PERSISTENT_SHELL_NODE_2026_06_11.md §5.3). agentmux-mcp's
    // Shell tool POSTs here; we publish shell_node_create + spawn a
    // ShellNodeRunner that streams shell_chunk events to the frontend.
    POST "/api/v1/shell/create", Always => handle_shell_create;
    // Stop a persistent shell (Phase 3). agentmux-mcp's `ShellStop` tool
    // POSTs here; tree-kills the shell's process group.
    POST "/api/v1/shell/stop", Always => handle_shell_stop;
    // Phase 3b — write to a running shell's stdin (for interactive prompts).
    POST "/api/v1/shell/input", Always => handle_shell_input;
    // Phase 3b — query running state, exit code, and line count.
    POST "/api/v1/shell/status", Never => handle_shell_status;
    POST "/api/v1/shell/output", Never => handle_shell_output;
    // Real PTY-backed shell, for genuinely interactive programs the
    // piped /api/v1/shell/* family above can't drive (see
    // docs/specs/SPEC_AGENT_INTERACTIVE_PTY_SHELL_API_2026_09_10.md).
    // agentmux-mcp's `PtyShell*` tools POST here.
    POST "/api/v1/ptyshell/create", Always => handle_pty_shell_create;
    POST "/api/v1/ptyshell/input", Always => handle_pty_shell_input;
    POST "/api/v1/ptyshell/resize", Always => handle_pty_shell_resize;
    POST "/api/v1/ptyshell/read", Never => handle_pty_shell_read;
    POST "/api/v1/ptyshell/status", Never => handle_pty_shell_status;
    POST "/api/v1/ptyshell/stop", Always => handle_pty_shell_stop;
    // Open a pane (editor/term/browser/…) from an agent tool call.
    // agentmux-mcp's OpenEditor tool POSTs `{view:"editor", file, …}` here;
    // shares the exact pane.open logic with the WebSocket RPC handler
    // (app_api::open_pane). See ANALYSIS_AGENT_APP_API_OPEN_IN_EDITOR_2026_05_30.
    POST "/api/v1/pane/open", Always => handle_pane_open;
    // A deep link an agent opens (`Pane` open with `link`): srv's guard, then the window's executor.
    // Records itself: every open it decides, refused and queued ones too, with the link and the reason
    // (`deeplink_guard::record`, G9).
    // For container agents too: srv's guard refuses a path a container agent's snapshot rule would not open.
    POST "/api/v1/pane/open_link", Handler => super::deeplink_guard::handle_pane_open_link;
    // Widgets for agents (WidgetList, WidgetInstall): an install waits
    // for the user's answer, which only the host can carry.
    GET "/api/v1/widgets" => super::widget_agent_handlers::handle_widgets_list;
    POST "/api/v1/widgets/install", Always => super::widget_agent_handlers::handle_widgets_install;
    // An agent's `Browser` `fill` with `vault`: the person says where it may go.
    POST "/api/v1/ui/browser/vault_fill", Always => super::browser_vault_fill::handle_vault_fill;
    // An agent's `Browser` `signin`: the person says yes, or a grant and a notice.
    POST "/api/v1/ui/browser/signin", Always => super::browser_signin::handle_signin;
    // An agent's `Browser` `passkey`: a saved passkey is held in the pane's authenticator for one step, or a new one is kept.
    POST "/api/v1/ui/browser/passkey", Always => super::browser_passkey::handle_passkey;
    // An agent's `Browser` `generate_password`: the person says yes, then a countdown with Stop.
    POST "/api/v1/ui/browser/generate_password", Always => super::browser_account::handle_generate_password;
    POST "/api/v1/ui/browser/capture", Always => super::browser_capture::handle_capture;
}

/// The websocket and service calls, files, shells, widgets, the Vault and Google.
fn service_shell_and_vault_routes() -> Router<AppState> {
    service_shell_and_vault_routes_declared()
        // The Vault for agents, declared with its policies in `vault_routes.rs`.
        .merge(super::vault_routes::vault_routes())
        .merge(google_agent_routes())
}

declared_routes! {
    /// Open, spawn, start, stop and name agents; windows, tabs and layout.
    fn agent_api_routes, AGENT_API_ROUTES;
    // Open (launch) an agent into a pane from an agent tool call —
    // agentmux-mcp's OpenAgent tool POSTs `{agent_id, tab_id?, …}` here.
    // Shares the exact agent.open logic (incl. its AGENT_OPEN_LOCKS
    // TOCTOU serialization) with the WebSocket RPC handler via
    // app_api::open_agent_impl. Until this route existed, automation
    // could STOP an agent (/api/v1/fleet/bulk-stop, cross-channel) but
    // could not START one anywhere — see
    // REPORT_AGENT_OPEN_API_GAP_2026_09_06.md.
    POST "/api/v1/agent/open", Always => handle_agent_open;
    // Agents open with host and view: a watching pane over a paired computer's agent, on the caller's window.
    POST "/api/v1/agent/open_view", Always => app_api::remote_pane_view::handle_agent_open_view;
    // An agent launches a worker, a new agent built from its own
    // definition (not a fork), in a pane next to its own
    // (SPEC_AGENT_WORKERS_2026_10_15.md §3.1).
    POST "/api/v1/agent/spawn", Always => app_api::agent_spawn::handle_agent_spawn;
    POST "/api/v1/agent/spawn_many", Always => app_api::agent_spawn::handle_agent_spawn_many;
    POST "/api/v1/agent/create", Always => app_api::agent_spawn::handle_agent_create;
    POST "/api/v1/agent/import", Handler => app_api::agent_spawn::handle_agent_import;
    POST "/api/v1/agent/open_many", Always => app_api::agent_open_many::handle_agent_open_many;
    // Remove a container agent's container so its next message starts it from the current
    // agent image (`Agents update_container`); only between turns.
    POST "/api/v1/agent/container/update", Always => app_api::container_update::handle_update_container;
    // A container agent's CPU and memory limits (`Agents set_container_limits`).
    POST "/api/v1/agent/container/limits", Always => app_api::container_limits::handle_container_limits;
    // A container agent's cache volumes: their sizes, and clearing them (`Agents container_caches`).
    POST "/api/v1/agent/container/caches", Always => app_api::container_caches::handle_container_caches;
    // A leader's own workers and how each is doing (§3.4).
    POST "/api/v1/agent/workers", Never => app_api::agent_spawn::handle_agent_workers;
    POST "/api/v1/agent/routes", Never => app_api::agent_routes::handle_agent_routes;
    // Start, stop or detach an agent (`Agents start`, `stop`, `detach`); a stop of another agent waits for the person's override window.
    POST "/api/v1/agent/start", Always => app_api::agent_lifecycle::handle_agent_start;
    POST "/api/v1/agent/stop", Always => app_api::agent_lifecycle::handle_agent_stop;
    // A leader mutes one of its agents' quiet watch for a stated time.
    POST "/api/v1/agent/mute-quiet", Always => app_api::agent_mute_quiet::handle_agent_mute_quiet;
    // The Supervisor tool: an agent reads and sets the Supervisor for itself and for the agents it leads, as the agent its token
    // names (SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md section 6).
    POST "/api/v1/agent/supervisor", Always => app_api::agent_supervisor::handle_agent_supervisor;
    POST "/api/v1/agent/detach", Always => app_api::agent_lifecycle::handle_agent_detach;
    POST "/api/v1/agent/rotate-token", Always => app_api::agent_rotate_token::handle_agent_rotate_token;
    // Delete an agent the caller made, once it is stopped (`Agents delete`).
    POST "/api/v1/agent/delete", Always => app_api::agent_lifecycle::handle_agent_delete;
    // Replay an agent's recent transcript, then tail it (`Agents watch`).
    POST "/api/v1/agent/watch", Never => app_api::agent_watch::handle_agent_watch;
    // One live instance per agent, Phase 2 (SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24 §4.6).
    POST "/api/v1/agent/takeover", Always => pane_binding::handle_takeover;
    // Voice speech-to-text: the renderer POSTs mic audio (one
    // silence-bounded utterance per request); we forward to a Whisper
    // backend and return the transcript. Key stays server-side.
    // See SPEC_VOICE_STT_ENGINE_2026_06_20.md and #1591.
    POST "/api/v1/voice/transcribe", Plumbing => voice::handle_voice_transcribe;
    GET "/api/v1/voice/status" => voice::handle_voice_status;
    // Image attachments in the agent composer: serve stored files and
    // accept the paste fallback's streamed upload.
    // SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26.md §6.2, §6.5.
    POST "/api/v1/attachments/upload", Plumbing => attachments::handle_attachment_upload;
    GET "/api/v1/attachments/:id/:kind" => attachments::handle_attachment_file;
    // A screenshot or recording for a Kanban task: streamed and hashed like the attachments upload (the agent-token
    // layer above buffers whole bodies, so it is not behind it); the task call that names the file is.
    // SPEC_KANBAN_TASK_MEDIA_2026_10_25.md §3.1.
    POST "/agentmux/work/media", Always => work_media::handle_work_media_upload;
    // First-class agent API (SPEC_AGENT_API_FIRST_CLASS_SURFACE_2026_06_17.md).
    // `GET /api/v1/self?block_id=` resolves the caller's place in the tree;
    // `POST /api/v1/window/name` sets the window display name (taskbar title).
    // agentmux-mcp's `WhoAmI` / `SetWindowName` tools call these.
    GET "/api/v1/self" => handle_self;
    // The connections an agent's Shell/PtyShell may name (`ConnList` tool,
    // SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md §8.1).
    GET "/api/v1/conn/list" => app_api::connections::handle_conn_list;
    // ssh's askpass, through agentmux-bashwrap: answered only for a live
    // per-ssh secret (backend::remote::askpass).
    POST "/api/v1/askpass", Never => app_api::connections::handle_askpass;
    POST "/api/v1/window/name", Always => handle_window_name;
    // Naming verbs (SPEC §4.3): rename the caller's own tab / pane / workspace
    // (or an explicit target). agentmux-mcp's SetTabName / SetPaneTitle /
    // SetWorkspaceName tools POST here.
    POST "/api/v1/tab/name", Always => handle_tab_name;
    POST "/api/v1/pane/title", Always => handle_pane_title;
    POST "/api/v1/workspace/name", Always => handle_workspace_name;
    // A file or folder renamed in its folder, so Editor tabs open on it follow
    // (agentmux-mcp's Pane rename with target "file").
    POST "/api/v1/file/rename", Always => handle_file_rename;
    // Introspection verbs (SPEC §4.6): read-only views of the UI tree so an
    // agent can see what's around it. agentmux-mcp's GetLayout / ListWindows
    // / ListWorkspaces / ListTabs tools GET these.
    GET "/api/v1/layout" => handle_layout;
    GET "/api/v1/windows" => handle_list_windows;
    GET "/api/v1/workspaces" => handle_list_workspaces;
    GET "/api/v1/tabs" => handle_list_tabs;
    // Layout / navigation verbs (SPEC §4.5): switch the active tab, open a
    // new tab, focus a window. agentmux-mcp's SetActiveTab / NewTab /
    // FocusWindow tools POST here.
    POST "/api/v1/tab/activate", Always => handle_tab_activate;
    POST "/api/v1/tab/new", Always => handle_tab_new;
    POST "/api/v1/window/focus", Always => handle_window_focus;
    // An agent places a floating pane it opened (`Pane` resize, move, place): srv checks the opener, the pane's window answers.
    // For container agents too: a window call, with no host execution by the agent.
    POST "/api/v1/pane/place", Always => super::pane_place::handle_pane_place;
}

declared_routes! {
    /// The routes of `muxspect_routes`, each with what is decided about it.
    fn muxspect_routes_declared, MUXSPECT_ROUTES;
    // The live AgentMux instances on this machine, for `muxspect instances` and `--channel`
    // (SPEC_MUXSPECT_CROSS_TIER_INSTANCE_INSPECTION_2026_09_02.md, Phase 2a). Read-only.
    GET "/api/v1/muxspect/instances" => muxspect_instances::handle_muxspect_instances;
    // Cross-instance lookup — Ext 4 of
    // docs/reports/REPORT_MUXSPECT_MUXLOG_CROSS_CHANNEL_INSPECTION_2026_08_22.md.
    // Checks this instance first, then every other channel via the shared
    // reactive registry (same mechanism `conversations` below already
    // uses) — see the handler's own doc comment.
    GET "/api/v1/muxspect/find" => muxspect_handlers::handle_muxspect_find;
    // `dock/clear` is this module's one mutating route (narrowly scoped; see the handler's own
    // doc comment) and is deliberately not behind the `?channel=` forward.
    POST "/api/v1/muxspect/dock/clear", Always => muxspect_handlers::handle_muxspect_dock_clear;
    // Migration doctor — `migrate --verify`'s report from inside a live
    // instance (SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03.md Phase 1c).
    // Read-only; see the handler's own doc comment.
    GET "/api/v1/muxspect/migrations" => muxspect_handlers::handle_muxspect_migrations;
    // srv's own memory and what holds it (`backend::mem_census`). Read-only, and about this
    // process, so it is not behind the `?channel=` forward.
    GET "/api/v1/muxspect/memory" => super::muxspect_memory::handle_muxspect_memory;
    // All-tier conversation glance (host/cross-channel previews, LAN/WAN
    // liveness) — see the handler's own doc comment
    // (SPEC_MUXSPECT_CROSS_TIER_CONVERSATION_VISIBILITY_2026_08_21.md Phase A).
    GET "/api/v1/muxspect/conversations" => muxspect_handlers::handle_muxspect_conversations;
    // Agents' work facts, and WhoIsWorkingOn over them
    // (SPEC_AGENT_OVERLAP_AWARENESS_2026_10_10.md §3.1, §3.2). Read-only.
    GET "/api/v1/work-facts" => work_facts_handlers::handle_work_facts;
    GET "/api/v1/work-facts/who" => work_facts_handlers::handle_who_is_working_on;
    // What messages cost per agent per day (SPEC_CHEAPER_FLEET_MESSAGING_2026_10_30.md section 7). Read-only.
    GET "/api/v1/message-stats" => message_stats_handler::handle_message_stats;
    // The recent messages between agents, ids and times only, for the Atlas map on open (`backend::message_flow`). Read-only.
    GET "/api/v1/message-flow" => message_flow_handler::handle_message_flow;
    // This machine's agent containers and the container runtime's state, names and states only (`backend::container_status`). Read-only.
    GET "/api/v1/containers" => containers_handler::handle_containers;
    // The recent task filings and hand-overs on the boards the caller sees, names and numbers only (`backend::task_flow`). Read-only.
    GET "/api/v1/task-flow" => task_flow_handler::handle_task_flow;
    // The tasks of the agents on the person's other computers, numbers, titles and columns only, for the Atlas map while it is
    // open (`remote_ops::peer_tasks`). The app's own windows only. Read-only.
    GET "/api/v1/peer-tasks" => super::remote_ops::peer_tasks::handle;
    // The recent reviews, check results and merges of agents' PRs, ids, states and times only, for the Atlas map's review bot and
    // CI nodes on open (`backend::pr_flow`). Read-only.
    GET "/api/v1/pr-flow" => pr_flow_handler::handle_pr_flow;
    // Every PR a task names, with its review, checks and merge state and what it waits on (`backend::reviews`). Read-only.
    GET "/api/v1/reviews" => reviews_handler::handle_reviews;
    // ClaimWork / ReleaseWork (same spec, §3.4): informational claims,
    // never a lock.
    // PostToChannel / ReadChannel: a repository's coordination channel
    // (SPEC_AGENT_COORDINATION_CHANNEL_2026_10_15.md).
    GET "/api/v1/coord/posts" => coord_channel_handlers::handle_read_channel;
}

/// `muxspect`, work facts and the coordination channel.
fn muxspect_routes() -> Router<AppState> {
    muxspect_routes_declared()
        .merge(forwardable_muxspect_routes())
}

declared_routes! {
    /// The routes of `forwardable_muxspect_routes`, each with what is decided about it.
    fn forwardable_muxspect_routes_declared, FORWARDABLE_MUXSPECT_ROUTES;
    // Live-state introspection for the `muxspect` CLI (Phase 1 of
    // docs/specs/SPEC_MUXSPECT_LIVE_INTROSPECTION_TOOL_2026_08_01.md): read-only, diagnostic-only,
    // reached like every other /api/v1/* route (X-AuthKey from the caller's own environment).
    GET "/api/v1/muxspect/list" => muxspect_handlers::handle_muxspect_list;
    GET "/api/v1/muxspect/layout" => muxspect_handlers::handle_muxspect_layout;
    GET "/api/v1/muxspect/describe" => muxspect_handlers::handle_muxspect_describe;
    // Which page each renderer draws, with CPU and what the page is doing (SPEC_RELEASE_BUILD_BROWSER_PAGE_DIAGNOSTIC_2026_11_13.md).
    GET "/api/v1/muxspect/browsers" => muxspect_browsers::handle_muxspect_browsers;
    // Dock: the cached ToolNode status snapshot (2026-08-06 dock diagnosis spec).
    GET "/api/v1/muxspect/dock" => muxspect_handlers::handle_muxspect_dock;
    // Durable declared-background task registry (see the handler for why it is not the dock).
    GET "/api/v1/muxspect/background-tasks" => muxspect_handlers::handle_muxspect_background_tasks;
    // Sender-liveness verdict for a jekt's claimed FROM (SPEC_MUXSPECT_VERIFY_SENDER_2026_08_21.md).
    GET "/api/v1/muxspect/verify-sender" => muxspect_handlers::handle_muxspect_verify_sender;
}

/// The muxspect reads that can be asked of another instance on this machine with `?channel=<name>`
/// (Phase 2a of SPEC_MUXSPECT_CROSS_TIER_INSTANCE_INSPECTION_2026_09_02.md §2.4). Every route here
/// is a read; `dock/clear`, the one write, is deliberately not, and `find` and `conversations`
/// already look across channels themselves.
fn forwardable_muxspect_routes() -> Router<AppState> {
    forwardable_muxspect_routes_declared()
        .route_layer(axum::middleware::from_fn(muxspect_instances::forward_to_channel))
}

declared_routes! {
    /// MuxAPI memory, Global Memory, presets, identity and skills.
    fn memory_and_identity_routes, MEMORY_AND_IDENTITY_ROUTES;
    // MuxAPI — identity / preset / memory namespaces, the MCP-facing
    // slice of the app-API RPC surface (SPEC_AGENT_APP_API_MCP_BINDINGS_2026_06_28).
    // The agent identity (`agent_id`) is supplied by agentmux-mcp from its
    // AGENTMUX_AGENT_ID env. Host agents do hold the instance key, so the
    // owner comes from the caller's token where there is one
    // (`SelfOwner::of`); a container token is always pinned to its own
    // agent (backend::container::credential). Each handler calls the
    // same `app_api::*_impl` the WebSocket RPC handlers use.
    GET "/api/v1/agent/memory/list" => handle_agent_memory_list;
    GET "/api/v1/agent/memory/read" => handle_agent_memory_read;
    POST "/api/v1/agent/memory/write", Always => handle_agent_memory_write;
    GET "/api/v1/agent/memory/history" => handle_agent_memory_history;
    GET "/api/v1/agent/memory/history/search" => handle_agent_memory_history_search;
    POST "/api/v1/agent/memory/dream-all", Always => handle_agent_memory_dream_all;
    GET "/api/v1/agent/memory/diff" => handle_agent_memory_diff;
    POST "/api/v1/agent/memory/revert", Always => handle_agent_memory_revert;
    // Global Memory (agent-facing) — SPEC_AGENT_FACING_GLOBAL_MEMORY_
    // API_2026_09_15.md. Unlike the agent/memory/* routes above (each
    // agent's own private native memory), these touch a single,
    // shared, workspace-wide list every agent inherits at launch. Same
    // trust model as every other route in this block: `agent_id` comes
    // from agentmux-mcp's trusted env, never forgeable from an agent's
    // own PTY. Never exposes or accepts a system-tier (`is_system`)
    // entry — see `global_memory_write_impl`'s own doc comment.
    POST "/api/v1/agent/globalmemory/write", Always => handle_agent_globalmemory_write;
    GET "/api/v1/agent/globalmemory/list" => handle_agent_globalmemory_list;
    GET "/api/v1/agent/globalmemory/read" => handle_agent_globalmemory_read;
    POST "/api/v1/agent/globalmemory/remove", Always => handle_agent_globalmemory_remove;
    POST "/api/v1/agent/globalmemory/reach", Always => handle_agent_globalmemory_reach;
    // Global Memory audit trail (read side) — SPEC_AGENT_FACING_GLOBAL_
    // MEMORY_API_2026_09_15.md Phase 3 follow-up: `bundle_version_list`/
    // `bundle_version_get` (`bundle_versions.rs`) already existed and were
    // tested, but nothing exposed them via MCP/REST until now. Same trust
    // model and same system-tier exclusion as the four routes above.
    GET "/api/v1/agent/globalmemory/history" => handle_agent_globalmemory_history;
    GET "/api/v1/agent/globalmemory/diff" => handle_agent_globalmemory_diff;
    POST "/api/v1/agent/globalmemory/revert", Always => handle_agent_globalmemory_revert;
    // An agent's memory delivered through Claude Code's `SessionStart`
    // hook, one part per hook command, then an acknowledgement per part —
    // SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md §7 P2. Called by
    // `agentmux-bashwrap sessionstart`, whose `X-Agent-Token` names the
    // agent whose Personal Memory is delivered.
    POST "/api/v1/agent/memory/session-start/part", Never => memory_delivery_handlers::handle_session_start_part;
    POST "/api/v1/agent/memory/session-start/ack", Never => memory_delivery_handlers::handle_session_start_ack;
    // An agent's own tools (a shell, a write, a fetch) ask the turn gate before they run: called by `agentmux-bashwrap gate`.
    POST "/api/v1/agent/turn-gate/check", Never => super::turn_gate_layer::handle_check;
    GET "/api/v1/agent/preset/list" => handle_agent_preset_list;
    GET "/api/v1/agent/preset/get" => handle_agent_preset_get;
    GET "/api/v1/agent/identity/accounts" => handle_agent_identity_accounts;
    GET "/api/v1/agent/identity/install-card" => jekt_install_card::handle_agent_identity_install_card;
    POST "/api/v1/agent/identity/validate", Always => handle_agent_identity_validate;
    POST "/api/v1/agent/identity/switch", Always => handle_agent_identity_switch;
    POST "/api/v1/agent/identity/check-limits", Always => handle_agent_identity_check_limits;
    POST "/api/v1/agent/identity/signin/notice", Always => signin_notice::handle_agent_signin_notice;
    POST "/api/v1/agent/skill", Always => handle_agent_skill;
}

declared_routes! {
    /// A headless server's registered external host: it vouches for a connection, and asks what the workspace is doing,
    /// for a graceful shutdown and for a stop notice. Every one answers 404 unless a host is registered.
    fn external_host_routes, EXTERNAL_HOST_ROUTES;
    POST "/api/v1/host/external_nonce", Plumbing => super::external_host::handle_nonce;
    POST "/api/v1/host/external_attest", Plumbing => super::external_host::handle_attest;
    POST "/api/v1/host/external_revoke", Plumbing => super::external_host::handle_revoke;
    POST "/api/v1/host/activity", Plumbing => super::host_control::handle_activity;
    POST "/api/v1/host/shutdown", Plumbing => super::host_control::handle_shutdown;
    POST "/api/v1/host/notice", Plumbing => super::host_control::handle_notice;
}

declared_routes! {
    /// The routes of `ui_and_host_routes`, each with what is decided about it.
    fn ui_and_host_routes_declared, UI_AND_HOST_ROUTES;
    // Agent UI automation (SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18.md)
    // — proxies to the paired CEF host's browser_api CDP routes. `block_id`
    // is stamped by agentmux-mcp from AGENTMUX_BLOCKID, same trust model as
    // the agent/memory/preset/identity routes just above.
    POST "/api/v1/ui/screenshot", Never => ui_handlers::handle_ui_screenshot;
    // A `UI` window capture reads what each window blacks out, just before and just after its frame.
    // Not recorded: it asks the windows what a window capture blacks out; the capture itself is recorded by the
    // agent's MCP.
    // For container agents too: the route itself tells a container agent what to use instead.
    POST "/api/v1/ui/capture_mask", Never => super::capture_mask_route::handle_capture_mask;
    POST "/api/v1/ui/record", Never => ui_record::handle_ui_record;
    POST "/api/v1/ui/click", Always => ui_handlers::handle_ui_click;
    POST "/api/v1/ui/query", Never => ui_handlers::handle_ui_query;
    // Shortcuts (PLAN_SHORTCUTS_VERIFIED_AND_APP_API_2026_10_10.md §4) —
    // in the window that holds the caller's own pane.
    POST "/api/v1/ui/shortcuts/list", Never => ui_shortcuts::handle_ui_shortcuts_list;
    POST "/api/v1/ui/shortcuts/run", Always => ui_shortcuts::handle_ui_run_command;
    POST "/api/v1/ui/shortcuts/press", Always => ui_shortcuts::handle_ui_press_keys;
    POST "/api/v1/ui/shortcuts/set", Always => ui_shortcuts::handle_ui_set_shortcut;
    POST "/api/v1/ui/shortcuts/reset", Always => ui_shortcuts::handle_ui_reset_shortcuts;
    // Browser-pane deep control (SPEC_AGENT_BROWSER_PANE_DEEP_CONTROL_2026_09_20.md)
    // — own-pane-only, same identity model as the ui/* routes above.
    // navigate/back/forward/reload/eval additionally require the
    // caller's own pane to be a dedicated browser pane (checked
    // host-side in browser_api::routes::reject_if_shared_target).
    POST "/api/v1/ui/browser/open", Always => ui_handlers::handle_ui_browser_open;
    POST "/api/v1/ui/browser/snapshot", Never => ui_handlers::handle_ui_browser_snapshot;
    POST "/api/v1/ui/browser/find", Never => crate::server::browser_find::handle_ui_browser_find;
    POST "/api/v1/ui/browser/locate", Never => crate::server::browser_locate::handle_ui_browser_locate;
    POST "/api/v1/ui/browser/act", Always => ui_handlers::handle_ui_browser_act;
    POST "/api/v1/ui/browser/set_files", Always => ui_handlers::handle_ui_browser_set_files;
    POST "/api/v1/ui/browser/wait_for", Never => ui_handlers::handle_ui_browser_wait_for;
    POST "/api/v1/host/browser_attention", Plumbing => ui_handoff_handlers::handle_host_browser_attention;
    POST "/api/v1/ui/browser/request_bypass", Always => crate::server::browser_bypass_routes::handle_ui_browser_request_bypass;
    POST "/api/v1/ui/browser/end_bypass", Always => crate::server::browser_bypass_routes::handle_ui_browser_end_bypass;
    POST "/api/v1/ui/browser/close", Always => crate::server::browser_close_route::handle_ui_browser_close;
    POST "/api/v1/ui/browser/terminal", Always => crate::server::browser_terminal::handle_ui_browser_terminal;
    POST "/api/v1/host/browser_bypass", Plumbing => crate::server::browser_bypass_routes::handle_host_browser_bypass;
    // The pane's action log (Browser's log) and the person's Pause / Resume.
    POST "/api/v1/ui/browser/actions", Never => crate::server::browser_actions::handle_ui_browser_actions;
    POST "/api/v1/host/browser_pause", Plumbing => crate::server::browser_actions::handle_host_browser_pause;
    POST "/api/v1/host/widget_approval", Plumbing => super::widget_handlers::handle_host_widget_approval;
    POST "/api/v1/host/pack_approval", Plumbing => super::pack_handlers::handle_host_pack_approval;
    POST "/api/v1/host/job_templates", Plumbing => super::job_template_handlers::handle_host_job_templates;
    POST "/api/v1/host/jobs", Plumbing => super::cron::handle_host_jobs;
    // Everything the Vault pane does, relayed by the host.
    POST "/api/v1/host/vault", Plumbing => super::vault_handlers::handle_host_vault;
    // The Google account panel (who may use which service), relayed by the host.
    POST "/api/v1/host/google", Plumbing => super::google_handlers::handle_host_google;
    // The user's clicks in the version panel (Download, Upgrade & restart,
    // Cancel), and their answer to an agent's upgrade request, relayed by the host.
    POST "/api/v1/host/app_update", Plumbing => app_api::app_update::handle_host_app_update;
    POST "/api/v1/host/upgrade_request", Plumbing => app_api::app_update::handle_host_upgrade_request;
    // The same, from the person's own confirmed browser on a Headless instance, which has no host.
    POST "/api/v1/person/app_update", Plumbing => app_api::app_update::handle_person_app_update;
    POST "/api/v1/person/upgrade_request", Plumbing => app_api::app_update::handle_person_upgrade_request;
    // Pairing this machine with another one: the person's own steps (SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md section 4.4), relayed by the host, or from the
    // confirmed browser of a Headless instance. The instance key is not enough for either.
    POST "/api/v1/host/lan_pairing", Plumbing => super::lan_pairing::person::handle_host_lan_pairing;
    POST "/api/v1/person/lan_pairing", Plumbing => super::lan_pairing::person::handle_person_lan_pairing;
    // The DeepSeek key, from the person's own confirmed browser on a Headless instance, which has no host: the one Vault
    // write a page without the host may make. It creates the DeepSeek API key's entry only, answers or declines the
    // agent's request for it, and nothing else (task #49948).
    POST "/api/v1/person/vault_key", Plumbing => super::vault_person_key::handle_person_vault_key;
    // The user's answer to an agent's request to drive a native app, and
    // their Stop (SPEC_DESKTOP_DRIVING_2026_10_20.md §5.4, §5.6).
    POST "/api/v1/host/desktop_request", Plumbing => app_api::desktop::handle_host_request;
    POST "/api/v1/host/desktop_stop", Plumbing => app_api::desktop::handle_host_stop;
    // The host vouches for the AgentMux window's websocket connection.
    POST "/api/v1/host/operator_attest", Plumbing => super::operator_proof::handle_host_attest;
    POST "/api/v1/host/browser_navigation", Plumbing => crate::server::browser_allowlist::handle_host_browser_navigation;
    POST "/api/v1/host/browser_dialog", Plumbing => crate::server::browser_dialog::handle_host_browser_dialog;
    POST "/api/v1/host/browser_permission", Plumbing => crate::server::browser_permission::handle_host_browser_permission;
    POST "/api/v1/ui/browser/dialogs", Never => crate::server::browser_dialog::handle_ui_browser_dialogs;
    POST "/api/v1/ui/browser/zoom", Always => crate::server::browser_zoom::handle_ui_browser_zoom;
    POST "/api/v1/ui/browser/scroll", Always => crate::server::browser_scroll::handle_ui_browser_scroll;
    POST "/api/v1/ui/browser/list", Never => crate::server::browser_sessions::handle_ui_browser_list;
    POST "/api/v1/ui/browser/show", Always => crate::server::browser_sessions::handle_ui_browser_show;
    POST "/api/v1/ui/browser/hide", Always => crate::server::browser_sessions::handle_ui_browser_hide;
    POST "/api/v1/host/browser_popup", Plumbing => ui_popup_handlers::handle_host_browser_popup;
    POST "/api/v1/host/browser_popup_window", Plumbing => ui_handoff_handlers::handle_host_browser_popup_window;
    POST "/api/v1/ui/browser/navigate", Always => ui_handlers::handle_ui_browser_navigate;
    POST "/api/v1/ui/browser/back", Always => ui_handlers::handle_ui_browser_back;
    POST "/api/v1/ui/browser/forward", Always => ui_handlers::handle_ui_browser_forward;
    POST "/api/v1/ui/browser/reload", Always => ui_handlers::handle_ui_browser_reload;
    POST "/api/v1/ui/browser/eval", Always => crate::server::browser_look::handle_ui_browser_eval;
    POST "/api/v1/ui/browser/watch", Always => crate::server::browser_look::handle_ui_browser_watch;
    POST "/api/v1/ui/browser/dispatch_key", Always => ui_handlers::handle_ui_browser_dispatch_key;
    POST "/api/v1/ui/browser/focus_element", Always => ui_handlers::handle_ui_browser_focus_element;
    POST "/api/v1/ui/browser/focus_info", Never => ui_handlers::handle_ui_browser_focus_info;
    // Pane lifecycle (SPEC_AGENT_PANE_LIFECYCLE_CONTROL_2026_09_10.md) —
    // `ClosePane`. Own-pane identity is verified the same way as the
    // ui/* routes above (`verified_block_id`); the target pane, when
    // acting on another agent's pane, is fleet-tier (see the
    // fleet/bulk-stop comment below) — no ownership check on the
    // target, but the caller is never anonymous in the audit log the
    // way `FleetBulkStop`'s calls are today.
    POST "/api/v1/agent/pane/close", Always => app_api::pane::handle_close_pane;
    POST "/api/v1/agent/self/quit", Always => app_api::pane::handle_quit_self;
    // The App tool: what AgentMux runs and whether a newer release is out,
    // and asking to upgrade (SPEC_UPGRADE_FOR_USERS_AND_AGENTS §5.1).
    GET "/api/v1/app/update-status" => app_api::app_update::handle_update_status;
    // An agent asks this srv to run an operation on another machine (the `host` argument).
    POST "/api/v1/agent/remote/op", Always => super::remote_ops::send::handle_agent_remote_op;
    GET "/api/v1/app/connectivity" => app_api::connectivity::handle_status;
    GET "/api/v1/app/health" => super::remote_ops::app_ops::handle_health;
    // Whether the disk holding this machine's data is encrypted, for the settings and Vault notices.
    GET "/api/v1/app/disk-encryption" => super::remote_ops::app_ops::handle_disk_encryption;
    // This workspace's pending stop, for any agent to read.
    GET "/api/v1/app/workspace" => app_api::workspace_stop::handle_workspace;
    GET "/api/v1/app/logs" => super::remote_ops::log_ops::handle_local_logs;
    // The record of AgentMux's own size over weeks (SPEC_LONG_RUNNING_ZERO_DEGRADATION §6).
    GET "/api/v1/app/record" => app_api::record_read::handle_record;
    POST "/api/v1/agent/self/upgrade", Always => app_api::app_update::handle_request_upgrade;
}

/// UI automation, the browser pane and the host relays.
fn ui_and_host_routes() -> Router<AppState> {
    ui_and_host_routes_declared()
        .merge(browser_control_routes())
        .merge(external_host_routes())
}

declared_routes! {
    /// The routes of `agent_self_and_fleet_routes`, each with what is decided about it.
    fn agent_self_and_fleet_routes_declared, AGENT_SELF_AND_FLEET_ROUTES;
    // The Desktop tool: the gate in front of looking at and controlling a
    // native app (SPEC_DESKTOP_DRIVING_2026_10_20.md §6).
    POST "/api/v1/agent/desktop/policy", Always => app_api::desktop::handle_policy;
    POST "/api/v1/agent/desktop/authorize", Always => app_api::desktop::handle_authorize;
    POST "/api/v1/agent/desktop/record", Always => app_api::desktop::handle_record;
    POST "/api/v1/agent/desktop/release", Always => app_api::desktop::handle_release;
    POST "/api/v1/agent/desktop/takeover", Always => app_api::takeover::handle_takeover;
    // `agentmux-mcp doctor`, from the agent's shell: its own pane by token.
    POST "/api/v1/agent/self/mcp-health", Never => app_api::mcp_health::handle_mcp_health;
    POST "/api/v1/agent/self/mcp-heal", Always => app_api::mcp_health::handle_mcp_heal;
    POST "/api/v1/agent/self/mcp-beat", Never => app_api::mcp_health::handle_mcp_beat;
    // An agent's own context, and compacting itself (SPEC_AGENT_SELF_COMPACTION §3.3).
    POST "/api/v1/agent/self/context", Never => app_api::agent_context::handle_context_self;
    POST "/api/v1/agent/self/compact", Always => app_api::agent_context::handle_compact_self;
    POST "/api/v1/agent/self/fresh", Always => app_api::agent_context::handle_fresh_self;
    // An agent answering the window a user action gave it to prepare (SPEC_AGENT_PREP_BEFORE_SESSION_RESTART).
    POST "/api/v1/agent/self/ready", Always => crate::server::prep::handle_ready_self;
    // An agent reading and editing a definition's extra environment variables.
    POST "/api/v1/agent/env", Handler => app_api::agent_env::handle_agent_env;
    // The GitHub App's installation token for an agent's git and gh, through
    // agentmux-bashwrap (identity::github_tokens).
    POST "/api/v1/github/token", Always => app_api::github_token::handle_github_token;
    // A container agent's push, judged as data by the host's publish guard (a container's pre-push hook).
    POST "/api/v1/github/push-scan", Always => app_api::push_scan::handle_push_scan, layer(axum::extract::DefaultBodyLimit::max(app_api::push_scan::MAX_BODY_BYTES));
    // A container agent's `gh pr merge`, run by the host's gh-agent: the container's own token cannot write contents.
    POST "/api/v1/github/pr-merge", Always => app_api::pr_merge::handle_pr_merge;
    // A container agent's reasoned, ten-minute ask to push one repository's workflow files (`gh push-workflows`).
    POST "/api/v1/github/workflow-grant", Always => app_api::workflow_grant::handle_workflow_grant;
    // Records itself (`app_api::aws_credentials`): a fresh session and every refusal, but not a cache hit, which the
    // AWS CLI asks for on every command and the layer would record each time.
    POST "/api/v1/aws/credentials", Never => app_api::aws_credentials::handle_aws_credentials;
    // The grants a host shares with its container agents: which are in force, and the answer to a new or wider one.
    GET "/api/v1/aws/grants" => app_api::aws_grants::handle_aws_grants;
    POST "/api/v1/aws/grants/decide", Always => app_api::aws_grants::handle_aws_grant_decide;
    // An agent asks for the shared pane-history store's free space to be given back at the next
    // start, withdraws that, or reads where it stands (`App history_reclaim`).
    POST "/api/v1/agent/history/reclaim", Always => app_api::agent_history_reclaim::handle_history_reclaim;
    GET "/api/v1/agent/history/reclaim" => app_api::agent_history_reclaim::handle_history_reclaim_status;
    // The outcome of a shutdown waiting on the user's override (§6.5):
    // the MCP tools poll it after their 202.
    // axum 0.7: a path parameter is `:name`; `{name}` would be a literal.
    GET "/api/v1/agent/shutdown/:request_id" => app_api::pane::handle_shutdown_status;
    // Native dev-proxy registration (SPEC_NATIVE_CONTAINER_DEV_PROXY_2026_09_19.md)
    // — `RegisterDevServer`. Same `verified_block_id` identity model as
    // the ui/* and pane/close routes above; the backend address it
    // actually stores is resolved server-side from the CALLER's own
    // container, never taken from the request body.
    POST "/api/v1/agent/dev_server/register", Always => app_api::dev_server::handle_register_dev_server;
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
    POST "/api/v1/fleet/bulk-stop", Always => handle_fleet_bulk_stop;
    // Cross-channel bulk-stop forward target
    // (SPEC_FLEET_BULK_STOP_CROSS_CHANNEL_2026_08_22.md): when
    // `fleet_bulk_stop_impl` can't find a target block_id in ITS OWN
    // in-process controller registry, it checks the shared
    // cross-channel registry and forwards here — same trust model as
    // `/agentmux/reactive/inject`'s own cross-channel forward (same
    // host, same user, the target channel's own auth_key from the
    // shared registry). Loopback-only by construction: the caller only
    // ever forwards to a `local_url` it already verified is loopback.
    POST "/agentmux/agent/stop", Always => handle_agent_stop_forward;
}

/// An agent acting on itself, and fleet control.
fn agent_self_and_fleet_routes() -> Router<AppState> {
    agent_self_and_fleet_routes_declared()
        // An agent sets or clears seats, several at once; recorded under its name.
        .merge(agent_definition_routes())
}

declared_routes! {
    /// The forwards other instances call, messaging, job reads and the Kanban.
    fn forward_messaging_and_work_routes, FORWARD_MESSAGING_AND_WORK_ROUTES;
    // A Job run's timeout or cancel, forwarded to the AgentMux that follows it
    // (same trust model as the stop forward above).
    POST super::jobs_remote_stop::STOP_RUN_PATH, Always => super::jobs_remote_stop::handle_jobs_stop_run;
    // A Swarm broadcast's cross-channel forward target
    // (SPEC_SWARM_REMOTE_AGENTS_PLATFORM_TAG_AND_SELECTION_2026_10_03.md §5.2):
    // same trust model as the stop forward above. The caller sends only the
    // body; this instance writes the header.
    POST "/agentmux/agent/broadcast", Always => handle_agent_broadcast_forward;
    // The receiving instance asks the sending one whether it sent the forward from the operator's window. Not
    // refused to a container agent by its audience: the handler refuses any request that carries an agent's token.
    // Not recorded: an instance asking another whether it sent a forwarded broadcast; the forward itself is recorded.
    POST "/agentmux/agent/broadcast/confirm", Never => handle_agent_broadcast_confirm;
    // The same forward, for an agent's FleetBulkStop: this instance's
    // user gets the 10 s override window (SPEC_AGENT_SELF_QUIT §6.5).
    POST "/agentmux/agent/stop-pending", Always => handle_agent_stop_pending_forward;
    GET "/api/messaging/status" => messaging_handlers::handle_status;
    POST "/api/messaging/discord/send", Always => messaging_handlers::handle_discord_send;
    POST "/api/messaging/telegram/send", Always => messaging_handlers::handle_telegram_send;
    POST "/api/messaging/slack/send", Always => messaging_handlers::handle_slack_send;
    POST "/api/messaging/whatsapp/send", Always => messaging_handlers::handle_whatsapp_send;
    // Reading jobs; changing them is in `agent_routes`. Auth-gated like reactive routes.
    GET "/agentmux/jobs" => cron::handle_cron_list;
    GET "/agentmux/jobs/:id/runs" => cron::handle_cron_runs;
    GET "/agentmux/cron" => cron::handle_cron_list;
    GET "/agentmux/cron/:id/runs" => cron::handle_cron_runs;
    GET "/agentmux/identity/fallbacks" => caller::handle_identity_fallbacks;
    GET "/agentmux/agents/self/keys" => agent_self_keys::handle_agent_self_keys;
    // What the launcher asks before the tray's Quit.
    GET "/agentmux/quit-question" => super::quit_question::handle_quit_question;
    GET "/agentmux/work" => work_queue::handle_work_list;
    GET "/agentmux/work/boards" => work_boards::handle_boards_list;
    GET "/agentmux/work/:id" => work_tasks::handle_work_get;
    GET "/agentmux/work/:id/tokens" => work_tasks::handle_work_tokens;
    // Kanban: an agent's decision on a task in review (signed, not a token).
    POST "/agentmux/work/:id/accept", Always => work_delegate::handle_work_accept;
    POST "/agentmux/work/:id/send_back", Always => work_delegate::handle_work_send_back;
}

declared_routes! {
    /// WhatsApp Cloud API webhook receiver (no auth). Meta's servers call it directly and cannot supply the
    /// X-AuthKey header `auth_middleware` requires, so it is merged outside `authed_routes`.
    fn whatsapp_webhooks, WHATSAPP_WEBHOOKS;
    GET "/webhook/whatsapp" => crate::messaging::whatsapp::handle_verify;
    POST "/webhook/whatsapp", Never => crate::messaging::whatsapp::handle_inbound;
}

declared_routes! {
    /// A widget's call that is too big for the window's socket. The widget's session says whose it is, and the handler refuses a
    /// request without one. Full router only, never the LAN.
    fn widget_call_routes, WIDGET_CALL_ROUTES;
    POST "/agentmux/widget/call", Always => super::widget_access_handlers::handle_widget_call, layer(axum::extract::DefaultBodyLimit::max(super::widget_access_handlers::MAX_CALL_BODY));
}

declared_routes! {
    /// An approved widget's files and the SDK. Full router only, never the LAN.
    fn widget_files_routes, WIDGET_FILES_ROUTES;
    GET "/agentmux/widget-files/:id/:hash/:key/*path" => super::widget_handlers::handle_widget_file;
    GET "/agentmux/widget-sdk/:file" => super::widget_handlers::handle_widget_sdk;
}

declared_routes! {
    /// Who drives a browser pane: the hand-off to the person, what became of it, and taking back a pane the person took over.
    fn browser_control_routes, BROWSER_CONTROL_ROUTES;
    POST "/api/v1/ui/browser/handoff", Always => ui_handoff_handlers::handle_ui_browser_handoff;
    POST "/api/v1/ui/browser/handoff_status", Never => crate::server::browser_retake::handle_ui_browser_handoff_status;
    POST "/api/v1/ui/browser/request", Never => crate::server::browser_waiting::handle_ui_browser_request;
    POST "/api/v1/ui/browser/retake", Always => crate::server::browser_retake::handle_ui_browser_retake;
    POST "/api/v1/ui/browser/take_control", Always => crate::server::browser_control::handle_ui_browser_take_control;
    POST "/api/v1/ui/browser/release", Always => crate::server::browser_control::handle_ui_browser_release;
}

declared_routes! {
    /// What an agent changes about the agents themselves: their seats and names. Each acts as the agent its token
    /// names and is recorded under it.
    fn agent_definition_routes, AGENT_DEFINITION_ROUTES;
    POST "/api/v1/agent/seats", Handler => app_api::agent_seats::handle_agent_seats;
    POST "/api/v1/agent/folder-overlap-ask", Handler => app_api::folder_overlap_ask::handle_folder_overlap_ask;
    POST "/api/v1/agent/pin-ask", Handler => app_api::pin_ask::handle_pin_ask;
    POST "/api/v1/agent/service-ask", Handler => app_api::service_ask::handle_service_ask;
    GET "/api/v1/agent/message-receipt" => app_api::message_receipt::handle_message_receipt;
    POST "/api/v1/agent/message-cancel", Always => app_api::message_receipt::handle_message_cancel;
    // What this machine has pinned to agent names, read-only (the `Agents pins` action): fingerprints and refused values,
    // never a key. An agent's token is required; it is the list an agent's own connection may read over RPC.
    GET "/api/v1/agent/pins" => app_api::pins::handle_pins_list;
    POST "/api/v1/agent/migrate-ids", Handler => app_api::agent_migrate_ids::handle_agent_migrate_ids;
    POST "/api/v1/agent/rename", Handler => app_api::agent_rename::handle_agent_rename;
    POST "/api/v1/agent/export", Handler => app_api::agent_export::handle_agent_export;
    POST "/api/v1/agent/retire", Handler => app_api::agent_retire::handle_agent_retire;
    POST "/api/v1/agent/bring_back", Handler => app_api::agent_handover::handle_agent_bring_back;
    POST "/api/v1/agent/move", Handler => app_api::agent_move::handle_agent_move;
    POST "/api/v1/agent/move_status", Handler => app_api::agent_handover::handle_agent_move_status;
    POST "/api/v1/agent/update", Handler => app_api::agent_definition::handle_agent_update;
    POST "/api/v1/agent/bundles", Handler => app_api::agent_definition::handle_agent_bundles;
    POST "/api/v1/agent/hide", Handler => app_api::agent_definition::handle_agent_hide;
    POST "/api/v1/agent/unhide", Handler => app_api::agent_definition::handle_agent_unhide;
}

declared_routes! {
    /// Google connectors for agents: srv makes the call with the account's token, for an agent with a
    /// grant (Calendar, Drive and Gmail), and agents turn services on and off themselves.
    fn google_agent_routes, GOOGLE_AGENT_ROUTES;
    GET "/api/v1/google/self/services" => super::google_handlers::handle_google_self_services;
    GET "/api/v1/google/status" => super::google_handlers::handle_google_status;
    POST "/api/v1/google/grant", Always => super::google_handlers::handle_google_grant;
    POST "/api/v1/google/disconnect", Always => super::google_handlers::handle_google_disconnect;
    POST "/api/v1/google/connect", Always => super::google_handlers::connect::handle_google_connect;
    POST "/api/v1/google/connect/status", Always => super::google_handlers::connect::handle_google_connect_status;
    POST "/api/v1/google/connect/cancel", Always => super::google_handlers::connect::handle_google_connect_cancel;
    POST "/api/v1/google/calendar", Always => super::google_handlers::handle_google_calendar;
    POST "/api/v1/google/drive", Always => super::google_handlers::handle_google_drive;
    POST "/api/v1/google/gmail", Always => super::google_handlers::handle_google_gmail;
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
