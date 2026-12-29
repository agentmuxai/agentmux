// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The routes of Bypass (docs/specs/SPEC_BROWSER_PANE_BYPASS_2026_10_16.md):
//! an agent's `request_bypass` and `end_bypass`, the person's Bypass button
//! and End bypass through the host, and the check that lets a committing
//! click through without asking. The grants themselves are `browser_bypass`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

use crate::server::browser_actions::{note, How, Kind, Note};
use crate::server::browser_bypass as bypass;
use crate::server::browser_powers::{self, Power};
use crate::server::ui_handlers::{
    banner_for, err_response, from_host, get_host_ipc, owning_agent, proxy_to_host_timeout, proxy_value, target_block_id,
};
use crate::server::AppState;

/// The pane a bypass for `target` is recorded on: the pane itself, or for
/// a popup window (which has no AgentMux header of its own) its opener. A
/// popup pane has its own header, so it has its own grant (bypass spec §4.2).
fn bypass_pane(target: &str) -> String {
    banner_for(target).0
}

/// What the header's Auto-approve button grants: all of the powers, the terminal running freely.
pub(crate) fn header_powers() -> Vec<Power> {
    vec![Power::Clicks, Power::Terminal, Power::EnterSpace, Power::Uploads]
}

/// Does a live grant of `agent` on the pane `block_id` cover a Vault fill of a field on `field_origin`, in a page
/// on `page_origin` (empty: the field is in the page itself)? Only a field in the granted site's own page counts: a
/// third-party frame (a card form, a login widget) is its own site and asks. The caller keeps refusing password
/// and one-time-code fields, and keeps asking for the kinds a grant never covers (cards, personal data).
pub(crate) fn covers_vault_fill(block_id: &str, agent: &str, field_origin: &str, page_origin: &str) -> bool {
    if field_origin.is_empty() || (!page_origin.is_empty() && page_origin != field_origin) {
        return false;
    }
    bypass::active_for(&bypass_pane(block_id), agent).is_some_and(|g| g.covers(field_origin))
}

/// Does the committing click `ask` describes pay? The element's text after its name is judged with the
/// name, so a payment word on any line asks (roadblocks report R7). A control that submits a form (it has an `action`, or
/// that is why it asks) is judged on its name as it is.
pub(crate) fn ask_is_payment(ask: &serde_json::Value) -> bool {
    let text = |k: &str| ask.get(k).and_then(|v| v.as_str()).unwrap_or("");
    let submits = !text("action").is_empty() || text("why") == "it submits a form";
    bypass::click_is_payment(text("what"), text("description"), submits)
}

/// The click `ask` asks although auto-approve is on for its site, because it pays: the words to add to the
/// banner's "Asked because", so that it doesn't read as auto-approve being broken (#47625).
pub(crate) fn payment_exception(block_id: &str, agent: &str, ask: &serde_json::Value) -> Option<&'static str> {
    let g = bypass::active_for(&bypass_pane(block_id), agent)?;
    let text = |k: &str| ask.get(k).and_then(|v| v.as_str()).unwrap_or("");
    (g.covers(text("page")) && ask_is_payment(ask))
        .then_some("auto-approve is on for this site, but a payment always asks")
}

/// The address `target` (a pane or popup window) shows, as the host reports
/// it from the browser's own record of the page: never block meta, which a
/// client can write. Not the agent's `eval`: that scans the whole page for
/// secrets first, which on a large page outlasts the person's button.
pub(crate) async fn page_url(state: &AppState, target: &str) -> Result<String, String> {
    let host = get_host_ipc(state).await?;
    let v = proxy_to_host_timeout(state, &host, "page_url", json!({ "block_id": target }), None).await?;
    if v.get("ok").and_then(|o| o.as_bool()) == Some(false) {
        return Err(v.get("error").and_then(|e| e.as_str()).unwrap_or("couldn't read the page's address").to_string());
    }
    v.pointer("/data/url")
        .and_then(|r| r.as_str())
        .map(str::to_string)
        .ok_or_else(|| "couldn't read the page's address".to_string())
}

/// The click `ask` describes (a committing click's `needs_approval`), made
/// without the person's approval if they granted `agent` a bypass on the
/// site the page is on (bypass spec §4.1). `approved` is the act request to
/// send for it. `page` is the address the host read from the page itself. A
/// payment still asks (§11.2). None: ask as usual. `log` describes the click
/// for the pane's action log. `route` is the host route that makes the click
/// (`act`, or `press` for Enter and Space taken as one).
pub(crate) async fn bypassed_click(
    state: &AppState,
    block_id: &str,
    agent: &str,
    ask: &serde_json::Value,
    approved: serde_json::Value,
    route: &str,
    log: Note,
) -> Option<Response> {
    // A click or a drag in a canvas always asks: a grant for committing clicks does not cover it (spec §4.4).
    if ask.get("canvas").and_then(|v| v.as_bool()) == Some(true) {
        return None;
    }
    // A test-mode payment in Stripe's own page or frame, right after the person approved the click that leads to it: the one
    // approval covers both (`browser_payment_pass`).
    if crate::server::browser_payment_pass::take(block_id, ask) {
        // The person may have paused the pane after this act passed its first check, as on the grant path below.
        if let Err((code, e)) = crate::server::browser_actions::not_paused(block_id) {
            return Some(log.asked(ask).fail(state, code, e));
        }
        let what = ask.get("what").and_then(|v| v.as_str()).unwrap_or("");
        tracing::info!(agent_id = %agent, block_id = %block_id, what = %what, "[browser-bypass] a test payment made on the approval just given");
        crate::server::browser_dialog::note_click(block_id, what, crate::server::browser_dialog::How::Auto);
        let made = proxy_value(state, route, approved, std::time::Duration::from_secs(20)).await;
        return Some(log.asked(ask).how(How::AutoApproved).outcome(state, made));
    }
    let pane = bypass_pane(block_id);
    let g = match bypass::active_for(&pane, agent) {
        Some(g) => g,
        // No grant on this pane: the person's standing one for this agent on the page's site makes it.
        None => {
            let page = ask.get("page").and_then(|v| v.as_str()).unwrap_or("");
            crate::server::browser_standing::activate_at(state, &pane, agent, page)?
        }
    };
    // The person may have paused the pane after this act passed
    // `target_block_id`: a paused grant is still live, so check again here.
    if let Err((code, e)) = crate::server::browser_actions::not_paused(block_id) {
        return Some(log.asked(ask).fail(state, code, e));
    }
    let what = ask.get("what").and_then(|v| v.as_str()).unwrap_or("");
    let page = ask.get("page").and_then(|v| v.as_str()).unwrap_or("");
    let origin = agentmux_common::allowed_origins::target_origin(page).unwrap_or_default();
    if !g.covers(page) {
        tracing::info!(agent_id = %agent, block_id = %block_id, origin = %crate::server::browser_identity::address_for_log(state, block_id, &origin), "[browser-bypass] paused: the page is off the granted sites, so the click asks");
        return None;
    }
    if ask_is_payment(ask) {
        tracing::info!(agent_id = %agent, block_id = %block_id, what = %what, "[browser-bypass] a payment still asks");
        return None;
    }
    if form_leaves_the_site(ask, &origin) {
        tracing::info!(agent_id = %agent, block_id = %block_id, origin = %crate::server::browser_identity::address_for_log(state, block_id, &origin), "[browser-bypass] the form sends to another site, so the click asks");
        return None;
    }
    tracing::info!(
        agent_id = %agent, block_id = %block_id, what = %what, origin = %crate::server::browser_identity::address_for_log(state, block_id, &origin),
        "[browser-bypass] committing click made without asking"
    );
    // A stop that landed while this click was being checked ends it too: the grant must still be the one it read.
    if !bypass::active_for(&pane, agent).is_some_and(|now| now.id == g.id) {
        tracing::info!(agent_id = %agent, block_id = %block_id, "[browser-bypass] the grant ended first, so the click asks");
        return None;
    }
    // The page may confirm it while the click is still running.
    crate::server::browser_dialog::note_click(block_id, what, crate::server::browser_dialog::How::Auto);
    let made = proxy_value(state, route, approved, std::time::Duration::from_secs(20)).await.map(|mut data| {
        if let Some(o) = data.as_object_mut() {
            o.insert("bypassed".to_string(), json!(true));
            o.insert("bypass_minutes_left".to_string(), json!(g.minutes_left()));
            o.insert("bypass_always".to_string(), json!(g.standing.is_some()));
            o.insert("bypass_sites".to_string(), json!(g.origins));
        }
        data
    });
    Some(log.asked(ask).how(How::AutoApproved).outcome(state, made))
}

/// Does the form this click submits send its fields to a site other than the page's? The person's
/// grant is for the site they gave, and a fake form on it can point `action` anywhere (now with a
/// secret in its fields), so such a click always asks. A click with no form has no `action`.
fn form_leaves_the_site(ask: &serde_json::Value, page_origin: &str) -> bool {
    let Some(action) = ask.get("action").and_then(|v| v.as_str()).filter(|a| !a.is_empty()) else { return false };
    agentmux_common::allowed_origins::target_origin(action).as_deref() != Some(page_origin)
}

/// A grant that was already there answers a request for it. It lasts what was asked or less: an ask for fewer
/// minutes cuts it, and the answer says so.
fn granted_asked_for(state: &AppState, pane: &str, agent: &str, asked: Option<u64>, g: bypass::Grant) -> Response {
    match asked.and_then(|m| bypass::shorten(state, pane, agent, bypass::clamp_minutes(Some(m)))) {
        Some((cut, was)) => granted_cut(&cut, Some(was)),
        None => granted(&g),
    }
}

/// The answer to a request that was granted.
fn granted(g: &bypass::Grant) -> Response {
    granted_cut(g, None)
}

/// A grant, and (when an earlier one was cut to what was asked) the minutes it had left before.
fn granted_cut(g: &bypass::Grant, cut_from: Option<u64>) -> Response {
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "data": {
            "answer": "granted", "origins": g.origins, "minutes": g.minutes, "powers": browser_powers::names(&g.powers),
            "minutes_left": g.minutes_left(), "expires_at": g.expires_at_ms, "always": g.standing.is_some(),
            "cut_from": cut_from,
        } })),
    )
        .into_response()
}

/// Is `block_id` a browser pane?
fn is_browser_pane(state: &AppState, block_id: &str) -> bool {
    let block = state.mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten();
    block.is_some_and(|b| b.meta.get("view").and_then(|v| v.as_str()) == Some("browser"))
}

/// What the checks before a banner settled: where it shows, the page it is about, and why the agent asks.
struct Screened {
    banner_at: String,
    in_window: Option<String>,
    url: String,
    reason: String,
}

/// The checks before a banner. `Err` is the answer to send now: a grant or standing row that already
/// covers the request, or a refusal.
async fn screen_request(
    state: &AppState,
    pane: &str,
    block_id: &str,
    agent: &str,
    req: &agentmux_common::api_types::UiBrowserRequestBypassRequest,
    powers: &[Power],
) -> Result<Screened, Response> {
    // A grant already there answers a request for what it carries. One that
    // lacks a power the agent now asks for is not widened by asking: the
    // person is shown the banner for the larger set.
    if let Some(g) = bypass::active_for(pane, agent).filter(|g| powers.iter().all(|p| g.satisfies(*p))) {
        return Err(granted_asked_for(state, pane, agent, req.minutes, g));
    }
    let (banner_at, in_window) = banner_for(block_id);
    if !is_browser_pane(state, &banner_at) || crate::server::browser_owner::owner_of(pane).is_none() {
        return Err(err_response(
            StatusCode::BAD_REQUEST,
            "Browser's request_auto_approve action needs a browser pane you opened: pass the `pane` its open action returned".to_string(),
        ));
    }
    let url = page_url(state, block_id).await.map_err(|e| err_response(StatusCode::BAD_GATEWAY, e))?;
    // The person's standing grant for this agent on this site answers at once,
    // with no banner, and a No from before doesn't count against it.
    if let Some(g) = crate::server::browser_standing::activate_at(state, pane, agent, &url).filter(|g| powers.iter().all(|p| g.satisfies(*p))) {
        return Err(granted(&g));
    }
    if let Some(left) = bypass::cooling_down(pane) {
        return Err(err_response(
            StatusCode::TOO_MANY_REQUESTS,
            format!(
                "the user said No to auto-approve on this pane; don't ask again for {} more minutes. Carry on with \
                 per-click approvals, or ask them in chat",
                left.as_secs().div_ceil(60)
            ),
        ));
    }
    let reason: String = req.reason.trim().chars().take(300).collect();
    if reason.is_empty() {
        return Err(err_response(StatusCode::BAD_REQUEST, "say what you need it for (`reason`)".to_string()));
    }
    crate::server::app_api::connections::host_to_ask_user(state).await.map_err(|e| err_response(StatusCode::SERVICE_UNAVAILABLE, e))?;
    Ok(Screened { banner_at, in_window, url, reason })
}

/// What a banner for a bypass asked, kept to settle the person's answer.
struct BypassAsked {
    pane: String,
    agent: String,
    origins: Vec<String>,
    powers: Vec<Power>,
    minutes: u64,
}

/// Turn the person's answer into a response: a grant, a refusal, or the `declined` / `timed_out` answer.
/// `Err` is the response to send now; `Ok` is the answer to record.
fn settle_answer(
    state: &AppState,
    asked: BypassAsked,
    answer: crate::server::browser_attention::Answer,
    owner_before: Option<String>,
) -> Result<&'static str, Response> {
    use crate::server::browser_attention::Answer;
    let BypassAsked { pane, agent, origins, powers, minutes } = asked;
    match answer {
        // A Take over while the banner was up wins over an Allow after it.
        Answer::Yes | Answer::YesAlways | Answer::YesAsking if crate::server::browser_owner::owner_of(&pane) != owner_before => {
            Err(err_response(StatusCode::FORBIDDEN, "the user took over this pane, so auto-approve wasn't turned on".to_string()))
        }
        Answer::Yes => {
            crate::server::browser_standing::resume(&pane);
            Err(granted(&bypass::grant(state, &pane, &agent, origins, powers, minutes, How::Approved)))
        }
        // Allowed for the time, but each terminal line asks first.
        Answer::YesAsking => {
            crate::server::browser_standing::resume(&pane);
            let powers = browser_powers::asking_each_line(&powers);
            Err(granted(&bypass::grant(state, &pane, &agent, origins, powers, minutes, How::Approved)))
        }
        // "Always for this agent on this site": the sites the banner named
        // become a standing row; the pane grant is made from it.
        Answer::YesAlways => {
            let names: Vec<String> = browser_powers::names(&powers).iter().map(|n| n.to_string()).collect();
            let row = crate::server::browser_standing::add_powers(state, &agent, &origins, &names)
                .map_err(|e| err_response(StatusCode::BAD_REQUEST, e))?;
            crate::server::browser_standing::resume(&pane);
            Err(granted(&bypass::grant_standing(state, &pane, &agent, row.origins.clone(), row.powers(), &row.id)))
        }
        Answer::Cancelled => {
            bypass::note_declined(&pane);
            tracing::info!(agent_id = %agent, pane = %pane, "[browser-bypass] the user said No");
            Ok("declined")
        }
        Answer::TimedOut => Ok("timed_out"),
    }
}

/// `POST /api/v1/ui/browser/request_bypass` — backs Browser's `request_bypass`
/// (SPEC_BROWSER_PANE_BYPASS_2026_10_16.md §6): a banner asks the person to
/// let this agent act without asking first, on the site the pane shows, for a
/// while; the call waits for their answer. Only their click in the pane,
/// relayed by the host, grants it.
pub(crate) async fn handle_ui_browser_request_bypass(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::UiBrowserRequestBypassRequest>,
) -> impl IntoResponse {
    let agent = req.auth.agent_id.clone();
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let pane = bypass_pane(&block_id);
    let powers = match browser_powers::parse(req.powers.as_deref()) {
        Ok(p) => p,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };
    let Screened { banner_at, in_window, url, reason } = match screen_request(&state, &pane, &block_id, &agent, &req, &powers).await {
        Ok(s) => s,
        Err(response) => return response,
    };
    let origins = match bypass::origins_for(&pane, &url) {
        Ok(o) => o,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };
    let minutes = bypass::clamp_minutes(req.minutes);
    let owner_before = crate::server::browser_owner::owner_of(&pane);
    tracing::info!(agent_id = %agent, pane = %pane, sites = origins.len(), minutes, "[browser-bypass] asking the user");
    let (answer, _waiting) = match crate::server::browser_attention::ask(
        &state,
        &banner_at,
        &agent,
        crate::server::browser_attention::Kind::Bypass,
        json!({
            "reason": reason, "origins": origins, "minutes": minutes, "window": in_window,
            "powers": browser_powers::names(&powers),
        }),
        std::time::Duration::from_secs(10 * 60),
    )
    .await
    {
        Ok(a) => a,
        Err(e) => return err_response(e.status(), e.to_string()),
    };
    let asked = BypassAsked { pane: pane.clone(), agent: agent.clone(), origins, powers, minutes };
    let answer_name = match settle_answer(&state, asked, answer, owner_before) {
        Ok(name) => name,
        Err(response) => return response,
    };
    note(&pane, &agent, Kind::AutoApproveOn).detail(&reason).how(How::from_answer(answer)).record(&state);
    (StatusCode::OK, Json(json!({ "ok": true, "data": { "answer": answer_name } }))).into_response()
}

/// `POST /api/v1/ui/browser/end_bypass` — backs Browser's `end_bypass`: an
/// agent ends its own bypass when its job is done. An agent can end a grant,
/// never start one.
pub(crate) async fn handle_ui_browser_end_bypass(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::UiBrowserEndBypassRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let pane = bypass_pane(&block_id);
    // The person's standing row for this agent would answer the next click: a stop holds it off too.
    let (ended, held_off) = crate::server::browser_standing::stop_by_agent(&state, &pane, &req.auth.agent_id);
    (StatusCode::OK, Json(json!({ "ok": true, "data": { "ended": ended, "held_off": held_off } }))).into_response()
}

/// `POST /api/v1/host/browser_bypass` — the person's Bypass button and End
/// bypass, relayed by the CEF host (bypass spec §5). Only the host can call
/// it: an agent holding the instance auth key gets 403, so no agent can grant
/// itself a bypass. Body `{block_id, on, minutes?, agent, origins}`: `agent`
/// and `origins` are what the confirmation showed; the grant is made only if
/// they are still true.
pub(crate) async fn handle_host_browser_bypass(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    if !from_host(&state, &headers).await {
        return err_response(StatusCode::FORBIDDEN, "only the AgentMux host can turn auto-approve on or off".to_string());
    }
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let block_id = s("block_id");
    let pane = bypass_pane(&block_id);
    if body.get("on").and_then(|v| v.as_bool()) != Some(true) {
        // A standing grant would be made again by the agent's next call:
        // Stop also holds that off until the person turns it on again.
        let ended = bypass::active_for_any(&pane);
        crate::server::browser_standing::stop_by_person(&state, &pane);
        return (StatusCode::OK, Json(json!({ "ok": true, "data": { "ended": ended } }))).into_response();
    }
    let block = match state.mstore.get::<crate::backend::obj::Block>(&pane) {
        Ok(Some(b)) => b,
        _ => return err_response(StatusCode::NOT_FOUND, "the pane is gone".to_string()),
    };
    let Some(owner) = owning_agent(&block, &pane) else {
        return err_response(StatusCode::CONFLICT, "no agent drives this pane any more".to_string());
    };
    if !owner.eq_ignore_ascii_case(&s("agent")) {
        return err_response(StatusCode::CONFLICT, format!("{owner} drives this pane now, not who you were shown; look again"));
    }
    if crate::server::browser_attention::waiting_on_user(&pane).is_some() {
        return err_response(StatusCode::CONFLICT, "the pane is waiting for your answer to its banner; answer that first".to_string());
    }
    let url = match page_url(&state, &pane).await {
        Ok(u) => u,
        Err(e) => return err_response(StatusCode::BAD_GATEWAY, e),
    };
    let origins = match bypass::origins_for(&pane, &url) {
        Ok(o) => o,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };
    let shown: Vec<String> = body
        .get("origins")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let shown = agentmux_common::allowed_origins::parse_list(&shown).unwrap_or_default();
    if shown != origins {
        return err_response(
            StatusCode::CONFLICT,
            format!("the page is on {} now, not what you were shown; look again", origins.join(", ")),
        );
    }
    let minutes = bypass::clamp_minutes(body.get("minutes").and_then(|v| v.as_u64()));
    // The header's button is the person saying "go ahead on this site": every power a grant can carry except the
    // terminal asking per line (the stricter of the two, which a person picks on purpose). A button that granted
    // only clicks left Enter, Space, uploads and a web terminal asking, which read as Auto-approve being broken.
    crate::server::browser_standing::resume(&pane);
    let g = bypass::grant(&state, &pane, &owner, origins, header_powers(), minutes, How::ByUser);
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "data": { "origins": g.origins, "minutes": g.minutes, "expires_at": g.expires_at_ms } })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A committing click on `page`, as the act route asks it.
    fn ask_on(page: &str) -> serde_json::Value {
        json!({ "what": "Click \"Delete\"", "page": page, "why": "its name says it commits" })
    }

    fn log_for(pane: &str, agent: &str) -> Note {
        note(pane, agent, Kind::Click)
    }

    /// After the agent's stop answers, a committing click asks the person: on the site the grant was for,
    /// on another site in the same pane, and when the click is made at once after the stop.
    #[tokio::test]
    async fn a_committing_click_after_the_agents_stop_asks_the_person() {
        let state = crate::server::tests::test_state();
        let (agent, pane) = ("stop-ask-agent", "stop-ask-pane");
        let row = crate::server::browser_standing::tests_row(agent, "stop-ask.example.com");
        let (here, elsewhere) = ("https://stop-ask.example.com/app", "https://other-site.example.org/pick");
        // A grant from the person's standing row answers the click without asking.
        let first = bypassed_click(&state, pane, agent, &ask_on(here), json!({}), "act", log_for(pane, agent)).await;
        assert!(first.is_some(), "before the stop the grant answers");
        // The stop answers; the very next click, on either site, asks.
        let (ended, held_off) = crate::server::browser_standing::stop_by_agent(&state, pane, agent);
        assert!(ended && held_off);
        assert!(bypassed_click(&state, pane, agent, &ask_on(here), json!({}), "act", log_for(pane, agent)).await.is_none());
        assert!(bypassed_click(&state, pane, agent, &ask_on(elsewhere), json!({}), "act", log_for(pane, agent)).await.is_none());
        assert!(bypass::active_for(pane, agent).is_none());
        let _ = crate::server::browser_standing::revoke(&state, &row);
    }

    /// The header's button covers every power an ask can need, so no kind of ask is left to a power the person
    /// could not give from the header: committing clicks, Enter and Space, a file chooser, a web terminal.
    #[tokio::test]
    async fn the_headers_auto_approve_carries_every_power_but_the_per_line_terminal() {
        let state = crate::server::tests::test_state();
        let g = bypass::grant(&state, "header-powers-pane", "header-powers-agent", vec!["https://header-powers.example.com".to_string()], header_powers(), 15, How::ByUser);
        for p in [Power::Clicks, Power::Terminal, Power::EnterSpace, Power::Uploads] {
            assert!(g.satisfies(p), "{p:?}");
        }
        assert!(g.allows_terminal() && !g.asks_each_line(), "the terminal runs without a question per line");
        assert!(g.satisfies(Power::TerminalAsk), "a request for the questioning terminal is already covered");
        bypass::end(&state, "header-powers-pane", "test", false, How::ByUser);
    }

    /// A Vault fill is covered by the grant only in the granted site's own page.
    #[tokio::test]
    async fn a_grant_covers_a_vault_fill_only_in_the_granted_sites_own_page() {
        let state = crate::server::tests::test_state();
        let (agent, pane) = ("fill-cover-agent", "fill-cover-pane");
        let site = "https://fill-cover.example.com";
        bypass::grant(&state, pane, agent, vec![site.to_string()], header_powers(), 15, How::ByUser);
        assert!(covers_vault_fill(pane, agent, site, ""), "the page's own field");
        assert!(covers_vault_fill(pane, agent, site, site), "the same site named twice");
        assert!(!covers_vault_fill(pane, agent, "https://pay.example.org", site), "a third-party frame on the page asks");
        assert!(!covers_vault_fill(pane, agent, "https://other.example.org", "https://other.example.org"), "another site asks");
        assert!(!covers_vault_fill(pane, agent, "", ""), "an unknown site asks");
        assert!(!covers_vault_fill(pane, "another-agent", site, ""), "another agent holds no grant");
        assert!(!covers_vault_fill("no-grant-pane", agent, site, ""), "no grant, no cover");
        bypass::end(&state, pane, "test", false, How::ByUser);
        assert!(!covers_vault_fill(pane, agent, site, ""), "after the stop it asks again");
    }

    /// A grant for one site does not answer a click on another site.
    #[tokio::test]
    async fn a_grant_for_one_site_does_not_answer_a_click_on_another() {
        let state = crate::server::tests::test_state();
        let (agent, pane) = ("site-bound-agent", "site-bound-pane");
        bypass::grant(&state, pane, agent, vec!["https://site-bound.example.com".to_string()], vec![Power::Clicks], 15, How::ByUser);
        let other = ask_on("https://accounts.other.example.org/choose");
        assert!(bypassed_click(&state, pane, agent, &other, json!({}), "act", log_for(pane, agent)).await.is_none());
        bypass::end(&state, pane, "test", false, How::ByUser);
    }
    #[test]
    fn a_pane_holds_its_own_grant() {
        // A popup pane (or any pane) is its own: only a popup window, which
        // has no header, is covered by its opener's grant.
        assert_eq!(super::bypass_pane("a-pane-id"), "a-pane-id");
    }

    #[test]
    fn a_form_sending_to_another_site_always_asks() {
        let ask = |action: serde_json::Value| serde_json::json!({ "what": "Click \"Save\"", "action": action });
        let page = "https://appstoreconnect.apple.com";
        assert!(!super::form_leaves_the_site(&ask(serde_json::json!("https://appstoreconnect.apple.com/save")), page));
        assert!(!super::form_leaves_the_site(&ask(serde_json::Value::Null), page));
        assert!(super::form_leaves_the_site(&ask(serde_json::json!("https://evil.example/collect")), page));
        assert!(super::form_leaves_the_site(&ask(serde_json::json!("javascript:send()")), page));
    }
}
