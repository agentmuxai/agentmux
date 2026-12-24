// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's background browser sessions: which browser panes it holds, and `show`, which turns a background
//! session into a floating pane the person sees (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §4, §6).
//!
//! A background session is a browser pane in a floating window kept above every display (`app_api::floater_place`,
//! `pane_openers`). It is the agent's, as any pane it opened is: the opener record decides who may list and show it.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::{json, Value};

use crate::backend::obj::Block;
use crate::backend::rpc::action_record::{ActionRecord, Target};
use crate::backend::rpc::actor::Actor;
use crate::backend::rpc_types::CommandPaneOpenData;
use crate::backend::storage::store::Store;
use crate::server::app_api::floater_place;
use crate::server::ui_handlers::{err_response, verified_block_id};
use crate::server::AppState;

/// The agent a request is from: its token's uid, else the signed id (as `floater_place::for_browser` reads it).
fn agent_of(caller: Option<&crate::server::caller::Caller>, auth: &agentmux_common::api_types::UiAutomationAuth) -> String {
    caller.and_then(|c| c.uid()).map_or_else(|| auth.agent_id.clone(), str::to_string)
}

/// The agent's own name, under which browser panes' owners, popup windows' owners and auto-approve grants are recorded
/// ([`agent_of`]'s uid keys only `pane_openers`). With a token the name sent counts only when it is proven to be that
/// agent's; otherwise the uid stands, which owns nothing.
fn name_of(store: &Store, uid: Option<&str>, sent: &str) -> String {
    match uid {
        Some(uid) if crate::server::actor::proven_slug(store, uid, sent).is_none() => uid.to_string(),
        _ => sent.to_string(),
    }
}

/// One pane of `list`: where it is and what it shows.
fn row(block_id: &str, block: &Block, floating: bool, background: bool, agent: &str) -> Value {
    let text = |key: &str| block.meta.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    // The agent's auto-approve on the pane: its sites, and its time left (none for the person's standing grant).
    let auto_approve = crate::server::browser_bypass::active_for(block_id, agent).map(|g| {
        json!({ "sites": g.origins, "minutes_left": g.minutes_left(), "always": g.standing.is_some() })
    });
    let driver = driver_label(block_id, &block.meta);
    // The full address only for a pane the caller drives: another pane's address can carry a
    // sign-in callback or a magic-link token in its query, so everybody else's is host-only.
    let url = text("url");
    let url = if crate::server::browser_owner::owner_of(block_id).is_some_and(|o| o.eq_ignore_ascii_case(agent)) {
        url
    } else {
        shown_site(&url)
    };
    let mut out = json!({
        "pane": block_id, "kind": "pane", "url": url, "title": text("frame:title"), "floating": floating, "background": background,
        "driver": driver, "auto_approve": auto_approve,
    });
    // A popup pane names the pane that opened it.
    if let Some(opener) = block.meta.get("browser:popup_of").and_then(Value::as_str) {
        out["opener"] = json!(opener);
    }
    out
}

/// Who drives a browser pane now: the agent that owns it, else the person (including a pane they took over
/// and gave back, whose header still names its last driver as them).
fn driver_label(block_id: &str, meta: &crate::backend::obj::MetaMapType) -> String {
    crate::server::browser_owner::owner_of(block_id)
        .unwrap_or_else(|| crate::server::browser_owner::driver_of(meta).unwrap_or_else(|| "person".to_string()))
}

/// One popup window of `list`: a native window a pane's page opened, driven by its recorded
/// owner (or the person, when none is recorded).
fn window_row(id: &str, w: &crate::server::browser_popup::PopupWindow, agent: &str) -> Value {
    // As `row`: the full address only for a window the caller drives, else its host alone.
    let url = if w.owner.as_deref().is_some_and(|o| o.eq_ignore_ascii_case(agent)) {
        w.url.clone()
    } else {
        shown_site(&w.url)
    };
    json!({
        "pane": id, "kind": "window", "opener": w.opener, "url": url,
        "driver": w.owner.clone().unwrap_or_else(|| "person".to_string()),
    })
}

/// `POST /api/v1/ui/browser/list` — every browser pane and tab there is: each one's id, address,
/// title, who drives it, whether it floats, whether it is a background session, and the
/// auto-approve the caller holds on it. The caller's own opened panes come first; the rest
/// (the person's panes, another agent's, popup tabs and popup windows) follow, so an agent can
/// find what to take over with `take_control` without asking the person.
pub(crate) async fn handle_ui_browser_list(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::browser_control_types::UiBrowserListRequest>,
) -> impl IntoResponse {
    if let Err(e) = verified_block_id(&state, caller.as_deref(), &req.auth) {
        return err_response(StatusCode::UNAUTHORIZED, e);
    }
    let agent = agent_of(caller.as_deref(), &req.auth);
    let name = name_of(&state.mstore, caller.as_deref().and_then(|c| c.uid()), &req.auth.agent_id);
    let mut panes = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (block_id, floating, background) in crate::server::pane_openers::opened_by_agent(&agent) {
        let Some(block) = state.mstore.get::<Block>(&block_id).ok().flatten() else { continue };
        if block.meta.get("view").and_then(Value::as_str) == Some("browser") {
            seen.insert(block_id.clone());
            panes.push(row(&block_id, &block, floating, background, &name));
        }
    }
    // The caller's own background count, beside their own cap: the rest of the list is everybody's.
    let background = panes.iter().filter(|p| p["background"] == json!(true)).count();
    // Every other browser pane there is — a popup tab srv opened (never in `opened_by_agent`),
    // the person's own, another agent's — with who drives it.
    for block in state.mstore.get_all::<Block>().unwrap_or_default() {
        if seen.contains(&block.oid) || block.meta.get("view").and_then(Value::as_str) != Some("browser") {
            continue;
        }
        let floating = crate::server::pane_openers::is_floating(&block.oid);
        let background = crate::server::pane_openers::is_background(&block.oid);
        panes.push(row(&block.oid, &block, floating, background, &name));
    }
    for (id, w) in crate::server::browser_popup::all_windows() {
        panes.push(window_row(&id, &w, &name));
    }
    let data = json!({ "panes": panes, "background": background, "background_limit": floater_place::MAX_BACKGROUND_PER_AGENT });
    (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response()
}

/// The refusal for a pane that is not the caller's background session, or none.
fn not_background(agent: &str, pane: &str) -> Option<(StatusCode, String)> {
    if !crate::server::pane_openers::opened_by(pane, agent) {
        return Some((StatusCode::FORBIDDEN, crate::server::pane_place::NOT_YOURS.to_string()));
    }
    (!crate::server::pane_openers::is_background(pane))
        .then(|| (StatusCode::CONFLICT, format!("NOT_BACKGROUND: {pane} is not a background session: it is already a pane the person sees")))
}

/// Make the caller's background session `pane` a floating pane the person sees, on the right of the work area, at the size
/// it has. It counts as a floating pane from then on, so it is refused when the caller already has the most of those.
pub(crate) async fn show(state: &AppState, agent: &str, pane: &str) -> Result<Value, (StatusCode, String)> {
    if let Some(refusal) = not_background(agent, pane) {
        return Err(refusal);
    }
    let open = floater_place::live_floaters(state, agent).await;
    if open.len() >= floater_place::MAX_FLOATERS {
        return Err((StatusCode::TOO_MANY_REQUESTS, floater_place::limit_text(&open)));
    }
    crate::server::deeplink_guard::check_place_rate(agent).map_err(|text| (StatusCode::TOO_MANY_REQUESTS, text))?;
    let shown = bring_into_view(state, pane).await?;
    audit(state, agent, "show", pane);
    Ok(shown)
}

/// Move the window of background session `pane` into the work area, on the right, keeping the size it has.
async fn bring_into_view(state: &AppState, pane: &str) -> Result<Value, (StatusCode, String)> {
    let Some(win) = crate::server::pane_place::window_of(state, pane).await else {
        return Err((StatusCode::CONFLICT, format!("NOT_FLOATING: the window of {pane} is not open (the person may have closed it)")));
    };
    let cmd = CommandPaneOpenData { floating: Some(true), spot: Some("right".to_string()), ..Default::default() };
    match crate::server::pane_place::ask(state, win, pane, Some("size"), Some(&cmd), floater_place::WAIT).await {
        Ok(placed) => {
            crate::server::pane_openers::clear_background(pane);
            Ok(json!({ "pane": pane, "placed": placed }))
        }
        Err(crate::server::pane_place::Asked::Failed(why)) => Err((StatusCode::BAD_GATEWAY, format!("the window could not show it: {why}"))),
        Err(crate::server::pane_place::Asked::NoAnswer) => {
            Err((StatusCode::GATEWAY_TIMEOUT, "NO_ANSWER: the session's window did not answer (it may still be starting): try again".to_string()))
        }
    }
}

/// The refusal for a pane that is not a browser pane the caller opened and can put back in the background, or none.
fn not_hideable(agent: &str, pane: &str, is_browser: bool) -> Option<(StatusCode, String)> {
    if !crate::server::pane_openers::opened_by(pane, agent) {
        return Some((StatusCode::FORBIDDEN, crate::server::pane_place::NOT_YOURS.to_string()));
    }
    if crate::server::pane_openers::is_background(pane) {
        return Some((StatusCode::CONFLICT, format!("ALREADY_BACKGROUND: {pane} is already a background session")));
    }
    if !is_browser {
        return Some((StatusCode::CONFLICT, format!("NOT_BROWSER: {pane} is not a browser pane: only a browser pane can be a background session")));
    }
    (!crate::server::pane_openers::is_floating(pane))
        .then(|| (StatusCode::CONFLICT, format!("NOT_FLOATING: {pane} is not a floating pane: Pane float it first, then hide it")))
}

/// Put the caller's floating browser pane `pane` back in the background: its window goes above every display, at the
/// size it has, and it counts against the background caps again. Refused while the pane waits on the person: its question
/// would go off the screen with it.
pub(crate) async fn hide(state: &AppState, agent: &str, from: &str, pane: &str) -> Result<Value, (StatusCode, String)> {
    if let Some(why) = floater_place::background_refusal(floater_place::BACKGROUND_PLATFORM) {
        return Err((StatusCode::CONFLICT, why));
    }
    let is_browser = state.mstore.get::<Block>(pane).ok().flatten().is_some_and(|b| b.meta.get("view").and_then(Value::as_str) == Some("browser"));
    if let Some(refusal) = not_hideable(agent, pane, is_browser) {
        return Err(refusal);
    }
    crate::server::ui_handlers::not_waiting_on_user(pane)?;
    // Held until the pane is recorded as a session, or the window could not hide it.
    let slot = floater_place::reserve_background(state, agent).await.map_err(|why| (StatusCode::TOO_MANY_REQUESTS, why))?;
    crate::server::deeplink_guard::check_place_rate(agent).map_err(|text| (StatusCode::TOO_MANY_REQUESTS, text))?;
    let Some(win) = crate::server::pane_place::window_of(state, pane).await else {
        return Err((StatusCode::CONFLICT, format!("NOT_FLOATING: the window of {pane} is not open (the person may have closed it)")));
    };
    let cmd = CommandPaneOpenData { floating: Some(true), background: true, ..Default::default() };
    match crate::server::pane_place::ask(state, win, pane, Some("size"), Some(&cmd), floater_place::WAIT).await {
        Ok(placed) => {
            crate::server::pane_openers::set_background(pane, from);
            drop(slot);
            audit(state, agent, "hide", pane);
            // A question raised while the window moved found a pane the person could see, so nothing showed it.
            if crate::server::browser_attention::waiting_on_user(pane).is_some() {
                reveal_for_prompt(state, pane);
            }
            Ok(json!({ "pane": pane, "placed": placed }))
        }
        Err(crate::server::pane_place::Asked::Failed(why)) => Err((StatusCode::BAD_GATEWAY, format!("the window could not hide it: {why}"))),
        Err(crate::server::pane_place::Asked::NoAnswer) => Err((StatusCode::GATEWAY_TIMEOUT, "NO_ANSWER: the pane's window did not answer: try again".to_string())),
    }
}

/// `POST /api/v1/ui/browser/hide` — put a floating browser pane back in the background.
pub(crate) async fn handle_ui_browser_hide(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::browser_control_types::UiBrowserHideRequest>,
) -> impl IntoResponse {
    let from = match verified_block_id(&state, caller.as_deref(), &req.auth) {
        Ok(block) => block,
        Err(e) => return err_response(StatusCode::UNAUTHORIZED, e),
    };
    let agent = agent_of(caller.as_deref(), &req.auth);
    tracing::info!(agent_id = %agent, pane = %req.pane, "[ui-automation] browser hide (back to a background session)");
    match hide(&state, &agent, &from, &req.pane).await {
        Ok(data) => (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response(),
        Err((code, e)) => err_response(code, e),
    }
}

/// The Audit row for something done to a background session: `what` (open, show, hide), by `agent`, naming the pane and the
/// site it is on (the host and no more: never a path, a query or anything typed).
pub(crate) fn audit(state: &AppState, agent: &str, what: &str, pane: &str) {
    audit_by(state, Some(agent), what, pane);
}

/// The same row, by `agent`, or by the person when there is none (their own Show from the strip).
fn audit_by(state: &AppState, agent: Option<&str>, what: &str, pane: &str) {
    write_audit(state, agent, what, pane, site_of(state, pane));
}

/// What the Audit names instead of a site for an Incognito pane.
const UNNAMED_SITE: &str = "incognito";

/// The site `pane` is on now (the host, as the Audit names it), or nothing when it is not a pane with an address.
pub(crate) fn site_of(state: &AppState, pane: &str) -> String {
    let Some(block) = state.mstore.get::<Block>(pane).ok().flatten() else { return String::new() };
    if crate::server::browser_identity::browses_incognito(&block.meta) {
        return UNNAMED_SITE.to_string();
    }
    block.meta.get("url").and_then(Value::as_str).map(shown_site).unwrap_or_default()
}

/// The site of a step in a session: the page the step is about when it has an address, else the one the pane is on.
fn step_site(state: &AppState, pane: &str, url: Option<&str>) -> String {
    match url.map(shown_site).filter(|s| !s.is_empty()) {
        Some(_) if crate::server::browser_identity::is_incognito_pane(state, pane) => UNNAMED_SITE.to_string(),
        Some(site) => site,
        None => site_of(state, pane),
    }
}

/// The row for a step in a session (a navigation, a click, a fill).
pub(crate) fn audit_step(state: &AppState, agent: Option<&str>, what: &str, pane: &str, url: Option<&str>) {
    write_audit(state, agent, what, pane, step_site(state, pane, url));
}

/// The row for a pane that is already closed: its site was read before it went.
pub(crate) fn audit_closed(state: &AppState, agent: &str, what: &str, pane: &str, site: &str) {
    write_audit(state, Some(agent), what, pane, site.to_string());
}

fn write_audit(state: &AppState, agent: Option<&str>, what: &str, pane: &str, site: String) {
    let store = state.mstore.clone();
    let (agent, what, pane) = (agent.map(str::to_string), what.to_string(), pane.to_string());
    // Off the caller's path: naming the agent reads the store.
    tokio::task::spawn_blocking(move || {
        let actor = match agent {
            Some(agent) => Actor::Agent(store.agent_names_by_id(&agent).ok().flatten().map(|row| row.slug).unwrap_or(agent)),
            None => Actor::Operator,
        };
        let subject = Some(format!("pane={pane} site={site}"));
        let record = ActionRecord { actor, command: format!("browser session {what}"), target: Target { agent: None, block_id: Some(pane), subject }, request_id: String::new(), error: None };
        crate::backend::reactive::get_global_handler().audit_action(&record);
    });
}

/// The host of `url` (no scheme, sign-in, path or query). An address with no host (`data:`, `about:`, `javascript:`) shows
/// its scheme only, since the rest of it can be anything the page or the agent wrote; text that is not an address shows
/// nothing.
fn shown_site(url: &str) -> String {
    let Some((_, rest)) = url.split_once("://") else {
        let scheme = url.split_once(':').map(|(s, _)| s).filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
        return scheme.map(|s| format!("{}:", s.chars().take(20).collect::<String>())).unwrap_or_default();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.rsplit('@').next().unwrap_or("").chars().take(120).collect()
}

/// Record `agent` as the opener of the floating pane `pane` (a background session when `cmd` says so, opened from the
/// agent's pane `cmd.split_reference_block_id`), and, for a session, write its Audit row.
pub(crate) fn note_opened(state: &AppState, pane: &str, agent: &str, cmd: &CommandPaneOpenData) {
    crate::server::pane_openers::record_floating(pane, agent, cmd.background, cmd.split_reference_block_id.as_deref());
    if cmd.background {
        audit(state, agent, "open", pane);
    }
}

/// The agent pane's meta key that lists its background sessions (pane ids), which the strip in the pane shows.
pub(crate) const META_SESSIONS: &str = "agent:bgsessions";

type Lists = std::collections::BTreeMap<String, Value>;

/// What `agent:bgsessions` was last set to on each agent pane, so a change is written once.
fn written() -> std::sync::MutexGuard<'static, Lists> {
    static WRITTEN: std::sync::OnceLock<std::sync::Mutex<Lists>> = std::sync::OnceLock::new();
    WRITTEN.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// What each agent pane's `agent:bgsessions` should be: the sessions it opened that are still background ones and still
/// there. A pane with none has no list.
fn wanted(by_block: std::collections::BTreeMap<String, Vec<String>>, exists: impl Fn(&str) -> bool) -> Lists {
    let lists = by_block.into_iter().map(|(from, panes)| (from, panes.into_iter().filter(|p| exists(p)).collect::<Vec<_>>()));
    lists.filter(|(_, live)| !live.is_empty()).map(|(from, live)| (from, json!(live))).collect()
}

/// Make each agent pane's `agent:bgsessions` say which background sessions it holds, writing only what changed. The first
/// call also clears a list a previous run left on a pane. Run whenever the sessions may have changed
/// (`browser_owner::changed`).
pub(crate) fn sync_strips(state: &AppState) {
    let mut written = written();
    if written.is_empty() {
        for b in state.mstore.get_all::<Block>().unwrap_or_default() {
            if let Some(v) = b.meta.get(META_SESSIONS).filter(|v| !v.is_null()) {
                written.insert(b.oid.clone(), v.clone());
            }
        }
    }
    let exists = |pane: &str| state.mstore.get::<Block>(pane).ok().flatten().is_some();
    let wanted = wanted(crate::server::pane_openers::background_by_block(), exists);
    let panes: std::collections::BTreeSet<String> = wanted.keys().chain(written.keys()).cloned().collect();
    for from in panes {
        let value = wanted.get(&from).cloned().unwrap_or(Value::Null);
        if written.get(&from).unwrap_or(&Value::Null) == &value {
            continue;
        }
        crate::server::prep::set_block_meta(state, &[from.as_str()], &[(META_SESSIONS, value.clone())]);
        match value.is_null() {
            true => written.remove(&from),
            false => written.insert(from, value),
        };
    }
}

/// `browser.session.show`: the person shows an agent's background session, from the strip in the agent's pane.
pub const COMMAND_BROWSER_SESSION_SHOW: &str = "browser.session.show";

/// Data for `browser.session.show`: the session's pane.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBrowserSessionShowData {
    pub pane: String,
}

/// The answer to `browser.session.show`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BrowserSessionShowResult {
    pub shown: bool,
}

/// Register `browser.session.show`, accepted only from the proven AgentMux window: the person's own choice to see the
/// page, never an agent's.
pub fn register(engine: &std::sync::Arc<crate::backend::rpc::engine::WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_BROWSER_SESSION_SHOW, move |cmd: CommandBrowserSessionShowData, ctx| {
        let state = state.clone();
        async move {
            ctx.operator_only("only the person can show an agent's background session")?;
            if !crate::server::pane_openers::is_background(&cmd.pane) {
                return Err(format!("NOT_BACKGROUND: {} is not a background session", cmd.pane));
            }
            bring_into_view(&state, &cmd.pane).await.map_err(|(_, why)| why)?;
            audit_by(&state, None, "show (by the person)", &cmd.pane);
            Ok(BrowserSessionShowResult { shown: true })
        }
    });
}

/// What a hand-off does about where its pane is: a background session is shown first (the person is asked to work in a
/// page they can see, whoever the caller is: it is the caller's hand-off to make), and the hand-off is refused when it
/// cannot be, since its banner would wait on a window above every display. Any other pane is as `float_for_handoff` says.
pub(crate) async fn handoff_float(state: &AppState, asked: Option<bool>, agent: Option<&str>, pane: &str, popup: bool) -> Result<Option<Value>, String> {
    if !crate::server::pane_openers::is_background(pane) {
        return Ok(crate::server::pane_dock::float_for_handoff(state, asked, agent, pane, popup).await);
    }
    match bring_into_view(state, pane).await {
        Ok(_) => {
            audit(state, &crate::server::pane_openers::opener_of(pane).unwrap_or_default(), "show for a hand-off", pane);
            Ok(Some(json!({ "floated": true, "shown": true })))
        }
        Err((_, why)) => Err(format!("this pane is a background session no screen shows, and it could not be shown for the hand-off: {why}")),
    }
}

/// A prompt for the person (an approval, a sign-in, a request for a value, a navigation to ask about) was raised in
/// `pane`: when it is a background session its window is above every display, so it is shown, and the prompt is where
/// the person can see it. Nothing else changes for a pane the person already sees.
pub(crate) fn reveal_for_prompt(state: &AppState, pane: &str) {
    if !crate::server::pane_openers::is_background(pane) {
        return;
    }
    let (state, pane) = (state.clone(), pane.to_string());
    tokio::spawn(async move {
        match bring_into_view(&state, &pane).await {
            Ok(_) => audit(&state, &crate::server::pane_openers::opener_of(&pane).unwrap_or_default(), "show for a request to the person", &pane),
            Err((_, why)) => tracing::warn!(pane = %pane, "[browser-sessions] a prompt waits in a background session that could not be shown: {why}"),
        }
    });
}

/// Before a committing click asks the person: a background session is shown first, so the question is on a screen, and
/// the click is refused at once when it cannot be (a question in a window above every display would wait unseen for its
/// ten minutes). Any other pane is as it is.
pub(crate) async fn show_to_ask(state: &AppState, pane: &str) -> Result<(), String> {
    if !crate::server::pane_openers::is_background(pane) {
        return Ok(());
    }
    match bring_into_view(state, pane).await {
        Ok(_) => {
            audit(state, &crate::server::pane_openers::opener_of(pane).unwrap_or_default(), "show for a request to the person", pane);
            Ok(())
        }
        Err((_, why)) => Err(format!("this pane is a background session no screen shows, and it could not be shown to ask the person, so nothing was asked and the click was not made: {why}")),
    }
}

/// `POST /api/v1/ui/browser/show` — show a background session.
pub(crate) async fn handle_ui_browser_show(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::browser_control_types::UiBrowserShowRequest>,
) -> impl IntoResponse {
    if let Err(e) = verified_block_id(&state, caller.as_deref(), &req.auth) {
        return err_response(StatusCode::UNAUTHORIZED, e);
    }
    let agent = agent_of(caller.as_deref(), &req.auth);
    tracing::info!(agent_id = %agent, pane = %req.pane, "[ui-automation] browser show (background session)");
    match show(&state, &agent, &req.pane).await {
        Ok(data) => (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response(),
        Err((code, e)) => err_response(code, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_that_is_not_the_callers_background_session_is_refused_with_its_reason() {
        crate::server::pane_openers::record_background("bs-1", "alice");
        crate::server::pane_openers::record("bs-2", "alice", true);
        assert!(not_background("alice", "bs-1").is_none());
        assert_eq!(not_background("bob", "bs-1").map(|r| r.0), Some(StatusCode::FORBIDDEN));
        let shown = not_background("alice", "bs-2").expect("a pane the person sees is not a session");
        assert_eq!(shown.0, StatusCode::CONFLICT);
        assert!(shown.1.starts_with("NOT_BACKGROUND"), "{}", shown.1);
        crate::server::pane_openers::forget("bs-1");
        crate::server::pane_openers::forget("bs-2");
    }

    #[test]
    fn the_caps_name_who_holds_the_sessions() {
        let two = vec!["a".to_string(), "b".to_string()];
        assert!(floater_place::background_limit(&two, 0, 2).expect("two is the most").starts_with("BACKGROUND_LIMIT: you hold 2"));
        assert!(floater_place::background_limit(&two[..1], 0, 6).expect("six is the most").contains("on this machine"));
        assert!(floater_place::background_limit(&two[..1], 0, 5).is_none());
        assert!(floater_place::background_limit(&two[..1], 1, 2).expect("one held, one opening").contains("(a) and are opening 1 more"));
    }

    #[test]
    fn only_a_floating_browser_pane_the_caller_opened_can_be_hidden() {
        crate::server::pane_openers::record("hp-1", "alice", true);
        crate::server::pane_openers::record("hp-2", "alice", false);
        crate::server::pane_openers::record_background("hp-3", "alice");
        assert!(not_hideable("alice", "hp-1", true).is_none());
        assert_eq!(not_hideable("bob", "hp-1", true).map(|r| r.0), Some(StatusCode::FORBIDDEN));
        assert!(not_hideable("alice", "hp-1", false).expect("not a browser").1.starts_with("NOT_BROWSER"));
        assert!(not_hideable("alice", "hp-2", true).expect("docked").1.starts_with("NOT_FLOATING"));
        assert!(not_hideable("alice", "hp-3", true).expect("already hidden").1.starts_with("ALREADY_BACKGROUND"));
        for pane in ["hp-1", "hp-2", "hp-3"] {
            crate::server::pane_openers::forget(pane);
        }
    }

    #[tokio::test]
    async fn a_pane_that_waits_on_the_person_is_not_hidden() {
        if !floater_place::BACKGROUND_PLATFORM {
            return;
        }
        let state = crate::server::tests::test_state();
        let (pane, agent) = (uuid::Uuid::new_v4().to_string(), format!("uid-{}", uuid::Uuid::new_v4()));
        crate::server::browser_attention::tests::browser_block(&state, &pane);
        crate::server::pane_openers::record(&pane, &agent, true);
        let question = crate::server::browser_attention::raise(&state, &pane, &agent, crate::server::browser_attention::Kind::Handoff, json!({ "reason": "sign in" })).unwrap();

        let (status, why) = hide(&state, &agent, "own", &pane).await.expect_err("its banner would go off the screen");
        assert_eq!(status, StatusCode::CONFLICT, "{why}");
        assert!(!why.starts_with("NOT_FLOATING"), "refused before its window is looked for: {why}");
        assert!(!crate::server::pane_openers::is_background(&pane));

        crate::server::browser_attention::cancel_for(&pane);
        drop(question);
        let (_, why) = hide(&state, &agent, "own", &pane).await.expect_err("this test has no window");
        assert!(why.starts_with("NOT_FLOATING"), "nothing else stood in the way: {why}");
        crate::server::pane_openers::forget(&pane);
    }

    #[test]
    fn a_pane_hidden_is_held_by_the_agent_pane_that_hid_it() {
        crate::server::pane_openers::record("sb-1", "alice", true);
        assert!(!crate::server::pane_openers::background_by_block().values().any(|v| v.contains(&"sb-1".to_string())));
        crate::server::pane_openers::set_background("sb-1", "agent-pane-1");
        assert_eq!(crate::server::pane_openers::background_by_block().get("agent-pane-1"), Some(&vec!["sb-1".to_string()]));
        // A session opened from one pane keeps it, whoever hides it again.
        crate::server::pane_openers::set_background("sb-1", "agent-pane-2");
        assert!(crate::server::pane_openers::background_by_block().get("agent-pane-2").is_none());
        crate::server::pane_openers::forget("sb-1");
    }

    #[test]
    fn the_audit_names_the_site_and_nothing_after_it() {
        assert_eq!(shown_site("https://example.com/pay?card=4111#x"), "example.com");
        assert_eq!(shown_site("http://user:secret@host.test:8080/a"), "host.test:8080");
        // No host: the scheme at most, never what follows it.
        assert_eq!(shown_site("data:,private-credential"), "data:");
        assert_eq!(shown_site("javascript:alert(document.cookie)"), "javascript:");
        assert_eq!(shown_site("no address"), "");
    }

    #[tokio::test]
    async fn the_audit_does_not_name_an_incognito_panes_site() {
        let state = crate::server::tests::test_state();
        let (plain, private) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
        for pane in [&plain, &private] {
            crate::server::browser_attention::tests::browser_block(&state, pane);
            let mut meta = crate::backend::obj::MetaMapType::new();
            meta.insert("url".to_string(), json!("https://hidden-site.example/p"));
            if pane == &private {
                meta.insert("browser:identity".to_string(), json!(format!("incognito:{}", uuid::Uuid::new_v4())));
            }
            crate::server::http_shell::broadcast_meta_update(&state, pane, &meta).unwrap();
        }
        assert_eq!(site_of(&state, &plain), "hidden-site.example");
        assert_eq!(site_of(&state, &private), "incognito");
        assert_eq!(step_site(&state, &plain, Some("https://other.example/a")), "other.example");
        assert_eq!(step_site(&state, &plain, None), "hidden-site.example");
        assert_eq!(step_site(&state, &private, Some("https://other.example/a")), "incognito");
        assert_eq!(step_site(&state, &private, None), "incognito");
    }

    #[test]
    fn a_list_row_names_the_driver_and_a_popup_window_its_opener() {
        let meta = crate::backend::obj::MetaMapType::new();
        assert_eq!(driver_label("pane-none", &meta), "person", "a pane nobody owns or took is the person's");
        let meta = crate::server::browser_owner::took_control_meta("korp");
        assert_eq!(driver_label("pane-none", &meta), "korp", "the header names its driver");
        crate::server::browser_owner::record("pane-owned", "dax");
        assert_eq!(driver_label("pane-owned", &meta), "dax", "the owner record beats the header");
        crate::server::browser_owner::forget("pane-owned");
        let w = crate::server::browser_popup::PopupWindow {
            opener: "pane-1".to_string(),
            url: "https://a.example/".to_string(),
            owner: None,
            transferred: false,
            taken_back_at: None,
            seq: 0,
        };
        let row = window_row("popup-1", &w, "korp");
        assert_eq!(row["kind"], json!("window"));
        assert_eq!(row["opener"], json!("pane-1"));
        assert_eq!(row["driver"], json!("person"), "an unowned popup window is the person's to take");
        assert_eq!(row["url"], json!("a.example"), "another driver's window shows its host only, never a full address");
        let mine = crate::server::browser_popup::PopupWindow { owner: Some("korp".to_string()), ..w.clone() };
        assert_eq!(window_row("popup-2", &mine, "korp")["url"], json!("https://a.example/"), "a window the caller drives shows its full address");
    }

    #[test]
    fn a_caller_with_a_token_sees_the_whole_address_of_the_pane_its_name_owns() {
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def("uid-nm", "Camper", "claude", "agent", 1, "");
        def.slug = "camper-nm".into();
        store.agent_def_insert(&mut def).unwrap();
        assert_eq!(name_of(&store, Some("uid-nm"), "camper-nm"), "camper-nm");
        assert_eq!(name_of(&store, Some("uid-nm"), "someone-else"), "uid-nm", "a name that is not the caller's owns nothing");
        assert_eq!(name_of(&store, None, "camper-nm"), "camper-nm");

        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert("url".to_string(), json!("https://a.example/path?x=1"));
        let block = Block { oid: "nm-pane".to_string(), meta, ..Default::default() };
        crate::server::browser_owner::record("nm-pane", "camper-nm");
        let mine = row("nm-pane", &block, false, false, &name_of(&store, Some("uid-nm"), "camper-nm"));
        assert_eq!(mine["url"], json!("https://a.example/path?x=1"));
        let other = row("nm-pane", &block, false, false, "dax");
        assert_eq!(other["url"], json!("a.example"));
        crate::server::browser_owner::forget("nm-pane");
    }

    #[test]
    fn a_background_session_is_refused_where_its_window_cannot_be_kept_off_every_screen() {
        assert!(floater_place::background_refusal(true).is_none());
        let why = floater_place::background_refusal(false).expect("refused");
        assert!(why.starts_with("BACKGROUND_UNAVAILABLE") && why.contains("floating: true"), "{why}");
    }

    #[test]
    fn a_pane_lists_the_sessions_it_opened_that_still_exist() {
        let by_block = [("agent-1".to_string(), vec!["s1".to_string(), "gone".to_string()]), ("agent-2".to_string(), vec!["gone".to_string()])].into();
        let wanted = wanted(by_block, |pane| pane != "gone");
        assert_eq!(wanted.get("agent-1"), Some(&json!(["s1"])));
        assert!(!wanted.contains_key("agent-2"), "a pane with no session left has no list");
    }
}
