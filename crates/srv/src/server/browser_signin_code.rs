// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `signin` with `part: "totp"`: the one-time code of a saved login, typed into the code field of its sign-in
//! (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §4.1).
//!
//! srv makes the code from the login's `totp` part when the step goes ahead and hands it to the host, which types it only
//! into a code field in the page's own frame, and only if that frame is of exactly the origin the login is saved for
//! (`browser_api/totp_fill.rs`). The agent is told `typed` or why not: never the seed or the digits.
//!
//! A code goes ahead on the agent's reason with no card, as a password does (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md
//! §4.1): within the agent's pace for uses and the login's own pace for codes, recorded in the login's history before it is
//! typed, and only into a code field of the exact site the login is saved for. A login the person tagged `person-only` (or
//! `master`) still asks every time, there is no "Always", and silence is a no. A code is typed once for each time step of its
//! period in a pane: a second use in the same step is refused, so a page cannot have the agent type one code twice.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use parking_lot::Mutex;
use serde_json::json;

use super::browser_actions::How;
use super::browser_signin::{noted, NOT_SHARED};
use super::ui_handlers::err_response;
use super::AppState;
use crate::backend::vault::uses::UseRequest;
use crate::backend::vault::{self, login_tags, signins, totp};

const ANSWER_WAIT: Duration = Duration::from_secs(10 * 60);
const HOST_WAIT: Duration = Duration::from_secs(30);

/// The time step of the last code typed for a pane and an entry: a second code in the same step is refused.
pub(super) static LAST: LazyLock<Mutex<HashMap<(String, String), u64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// What the call asks, as `handle_signin` has settled it.
pub(crate) struct Ask<'a> {
    pub block_id: &'a str,
    pub agent: &'a str,
    pub agent_id: &'a str,
    pub pane: Option<&'a str>,
    pub agent_pane: String,
    pub profile: &'a str,
    pub incognito: bool,
    pub entry: Option<&'a str>,
    pub reason: &'a str,
}

/// The login a code is typed for: its site's origin, label and version.
struct Target {
    entry: String,
    origin: String,
    label: String,
    user: String,
    created: i64,
    /// The person keeps this login behind a card for every use: it asks, and silence is a no.
    held_back: bool,
    /// The login's last change: a change while the person is asked ends the request.
    updated: i64,
    shared: bool,
}

fn refuse(state: &AppState, a: &Ask<'_>, code: StatusCode, why: impl Into<String>) -> Response {
    let why = why.into();
    noted(state, a.block_id, a.agent, How::Refused(why.clone()));
    err_response(code, why)
}

/// The origins a login is looked up for: only the one the page is on when it is one of the login's own, else all of them.
fn site_of_page(own: Vec<String>, page: Option<&str>) -> Vec<String> {
    match page.and_then(|p| own.iter().find(|o| o.as_str() == p)) {
        Some(o) => vec![o.clone()],
        None => own,
    }
}

/// The login the agent named, if the tab may use it: saved for this tab's profile or shared with the agent, in a Vault open
/// to it, with a site this page could be of.
async fn target(state: &AppState, a: &Ask<'_>, entry: &str) -> Result<Target, Response> {
    let (store, entry_id, profile, who) = (state.identity_store.clone(), entry.to_string(), a.profile.to_string(), a.agent.to_string());
    let own = super::browser_signin::own_uid(state, a.agent, a.profile);
    // The address the host reads from the page itself, not block meta: a login that lists several sites gets its code for
    // the one the page is on. Unreadable, or not one of the login's own origins: the login's first site, as before.
    let page = super::browser_bypass_routes::page_url(state, a.block_id).await.ok().and_then(|u| agentmux_common::allowed_origins::target_origin(&u));
    let found = tokio::task::spawn_blocking(move || {
        let row = store.vault_get(&entry_id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no sign-in {entry_id}"))?;
        let origins = site_of_page(login_tags::own_origins(&row), page.as_deref());
        let offered = signins::offered_for_agent(&store, &profile, &origins, &who, own.as_deref())?;
        let Some((_, origin, user)) = offered.into_iter().find(|(e, _, _)| *e == entry_id) else {
            let unshared = own.as_deref().is_some_and(|uid| signins::unshared_for(&store, &entry_id, &origins, &who, uid));
            return Err(if unshared { NOT_SHARED.to_string() } else { "that sign-in isn't saved for this tab's profile, or it has no site, so no code was typed".to_string() });
        };
        let saved = signins::fields_of(&row).get(signins::PROFILE).cloned().unwrap_or_default();
        let shared = saved != profile;
        let held_back = vault::no_card::holds_back(&store, &entry_id);
        Ok(Target { entry: entry_id, origin, label: row.label.clone(), user: signins::mask(&user), created: row.created_at, held_back, updated: row.updated_at, shared })
    })
    .await;
    match found {
        Ok(Ok(t)) => Ok(t),
        Ok(Err(e)) => Err(refuse(state, a, StatusCode::BAD_REQUEST, e)),
        Err(e) => Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

/// The question for the person: the login's site and that a code of its seed is typed there.
fn question(a: &Ask<'_>, t: &Target) -> UseRequest {
    UseRequest {
        agent_reason: a.reason.to_string(),
        id: uuid::Uuid::new_v4().to_string(),
        agent: a.agent.to_string(),
        block_id: a.agent_pane.clone(),
        entry_id: t.entry.clone(),
        entry_label: t.label.clone(),
        what: "sign-in code".to_string(),
        origin: t.origin.clone(),
        field: t.user.clone(),
        offer_always: false,
        agent_grant: false,
        reason: format!("{} wants to type this login's one-time code into its sign-in page: a code made from the login's authenticator seed, which the agent never sees", a.agent),
        kind: "login".to_string(),
        signin: true,
        shared: t.shared,
        // Only a login the person holds back is asked about; any other goes ahead on the agent's reason (`no_card`).
        silence_is_no: t.held_back,
        requested_ms: agentmux_common::time::now_ms_u64(),
        ..Default::default()
    }
}

/// The way the use goes ahead: on the agent's reason with no card, or on the person's yes when the login is held back (silence
/// is a no then). `Ok(true)` when nobody answered a card and it went ahead.
async fn approved(state: &AppState, a: &Ask<'_>, t: &Target) -> Result<bool, Response> {
    let headline = format!("{} wants to type a one-time code for {}", a.agent, t.origin);
    let (ended, _) = super::vault_ask::ask(state, a.block_id, question(a, t), ANSWER_WAIT, &headline).await;
    if !ended.allowed() {
        let code = if ended == vault::uses::Ended::NoAnswer { StatusCode::REQUEST_TIMEOUT } else { StatusCode::FORBIDDEN };
        return Err(refuse(state, a, code, ended.refusal("no code was typed")));
    }
    // A login held back never goes ahead on silence; if it ever did, nobody said yes and nothing is typed.
    if ended == vault::uses::Ended::WentAhead && t.held_back {
        return Err(refuse(state, a, StatusCode::FORBIDDEN, "nobody answered, so no code was typed"));
    }
    Ok(ended == vault::uses::Ended::WentAhead)
}

/// Whether the login holds a seed that makes codes, without making one.
async fn seed_usable(state: &AppState, t: &Target) -> Result<(), String> {
    let (store, entry, created) = (state.identity_store.clone(), t.entry.clone(), t.created);
    tokio::task::spawn_blocking(move || vault::value_for_fill(&store, &entry, created, "totp").map_err(|_| "this login has no one-time code seed saved, so no code was typed".to_string()).and_then(|part| totp::Totp::parse(&part).map(|_| ())))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// The code now, made from the login's `totp` part, and the step it is for. Refused when a code was already typed in this
/// pane for this login in the same step.
async fn make_code(state: &AppState, a: &Ask<'_>, t: &Target) -> Result<(zeroize::Zeroizing<String>, u64), Response> {
    let (store, entry, created) = (state.identity_store.clone(), t.entry.clone(), t.created);
    let made = tokio::task::spawn_blocking(move || {
        let part = vault::value_for_fill(&store, &entry, created, "totp")?;
        let seed = totp::Totp::parse(&part)?;
        let now = agentmux_common::time::now_ms() as u64 / 1000;
        Ok::<_, String>((seed.code_at(now)?, now / seed.period(), seed.seconds_left(now)))
    })
    .await;
    let (code, step, left) = match made {
        Ok(Ok(m)) => m,
        Ok(Err(e)) => return Err(refuse(state, a, StatusCode::BAD_REQUEST, e)),
        Err(e) => return Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    };
    // The step is taken under the lock, before the host types: two calls at once cannot both pass.
    let key = (a.block_id.to_string(), t.entry.clone());
    if LAST.lock().insert(key, step) == Some(step) {
        return Err(refuse(state, a, StatusCode::CONFLICT, format!("a code for this sign-in was already typed in this pane in this step: if the page refused it, wait {left} seconds for the next step and try again")));
    }
    // The login's own pace for codes: the same step in a pane is refused above and costs nothing.
    let now = agentmux_common::time::now_ms();
    if let Err(why) = vault::code_pace::code_pace().admit(&t.entry, now) {
        LAST.lock().remove(&(a.block_id.to_string(), t.entry.clone()));
        return Err(refuse(state, a, StatusCode::TOO_MANY_REQUESTS, why));
    }
    Ok((code, step))
}

/// Whether a code may still be made for the login a code was typed for, by the checks the code step makes again after a wait:
/// the agent is still on the pane, the login is still the one that was approved (the same site and version), and the agent may
/// still use it. A login the person holds back is never retyped without a question, so it is not usable here.
pub(super) async fn still_usable(state: &AppState, a: &Ask<'_>, typed: (&str, i64, i64)) -> bool {
    if super::browser_signin::still_allowed(state, a.agent_id, a.pane, a.block_id).is_err() {
        return false;
    }
    let Some(entry) = a.entry else { return false };
    match target(state, a, entry).await {
        Ok(now) => !now.held_back && (now.origin.as_str(), now.created, now.updated) == typed,
        Err(_) => false,
    }
}

/// `Browser signin` with `part: "totp"`.
pub(crate) async fn handle(state: &AppState, a: Ask<'_>) -> Response {
    let Some(entry) = a.entry.map(str::trim).filter(|e| !e.is_empty()) else {
        return refuse(state, &a, StatusCode::BAD_REQUEST, "signin with part totp needs the entry: the login whose one-time code to type (list shows the logins you may use)");
    };
    let t = match target(state, &a, entry).await {
        Ok(t) => t,
        Err(response) => return response,
    };
    if !super::browser_signin_fill::fillable(&t.origin) {
        return refuse(state, &a, StatusCode::BAD_REQUEST, format!("{} isn't https, so no code was typed", t.origin));
    }
    // A login with no usable seed is refused before anyone is asked: the code itself is made at use.
    if let Err(e) = seed_usable(state, &t).await {
        return refuse(state, &a, StatusCode::BAD_REQUEST, e);
    }
    let went_ahead = match approved(state, &a, &t).await {
        Ok(w) => w,
        Err(response) => {
            line(state, &a, &t, "refused");
            return response;
        }
    };
    if let Err((code, e)) = super::browser_signin::still_allowed(state, a.agent_id, a.pane, a.block_id) {
        return refuse(state, &a, code, e);
    }
    // The login may have been edited, shared elsewhere or closed while the person was asked: it is looked up again, and
    // only the one that was approved gets a code.
    match target(state, &a, &t.entry).await {
        Ok(now) if (now.origin.as_str(), now.created, now.updated) == (t.origin.as_str(), t.created, t.updated) => {}
        Ok(_) => return refuse(state, &a, StatusCode::CONFLICT, "the login changed while the sign-in waited, so no code was typed: ask again"),
        Err(response) => return response,
    }
    let (code, step) = match make_code(state, &a, &t).await {
        Ok(c) => c,
        Err(response) => return response,
    };
    let body = json!({ "block_id": a.block_id, "origin": t.origin, "code": code.as_str() });
    let typed = super::ui_handlers::proxy_value(state, "totp_fill", body, HOST_WAIT).await;
    // Whatever the host says, the code is not in it: an error that quotes it is cleaned before the agent can see it.
    let typed = typed.map_err(|(c, e)| (c, e.replace(code.as_str(), "[hidden]")));
    drop(code);
    // The page may have had the code and refused it: that still used the step, and says so.
    let refused = typed.as_ref().ok().filter(|v| v.get("filled").and_then(|f| f.as_bool()) == Some(false)).map(|v| v.get("note").and_then(|n| n.as_str()).unwrap_or("the page refused it").to_string());
    line_after_step(state, &a, &t, if typed.is_ok() && refused.is_none() { "done" } else { "failed" }).await;
    if let Some(note) = refused {
        return refuse(state, &a, StatusCode::BAD_GATEWAY, format!("the code was typed but the page did not keep it ({note}): wait for the next step before asking again"));
    }
    match typed {
        Ok(_) => {
            let _ = state.identity_store.vault_touch(&t.entry, agentmux_common::time::now_ms());
            super::vault_handlers::publish(state);
            noted(state, a.block_id, a.agent, How::Allowed);
            // The approved click that submits it may come minutes later: it types a fresh code if this one has expired.
            super::browser_code_fresh::remember(state, &a, &t.entry, &t.label, &t.origin, (t.created, t.updated), step).await;
            let mut out = json!({ "typed": true, "entry": t.entry, "site": t.origin, "code": "[secret: hidden]", "next": "the code is in the field, marked secret: submit the page's own button yourself (if the person's approval of that click takes longer than the code lives, a fresh code is typed before the click)" });
            if went_ahead {
                out["approval"] = json!(vault::uses::WENT_AHEAD);
            }
            (StatusCode::OK, Json(json!({ "ok": true, "data": out }))).into_response()
        }
        Err((c, e)) => {
            // Only the host's own answer that no field took the code frees the step; a lost answer keeps it.
            if c == StatusCode::BAD_REQUEST {
                let mut last = LAST.lock();
                let key = (a.block_id.to_string(), t.entry.clone());
                if last.get(&key) == Some(&step) {
                    last.remove(&key);
                }
            }
            refuse(state, &a, if c == StatusCode::BAD_REQUEST { StatusCode::BAD_GATEWAY } else { c }, e)
        }
    }
}

/// The history line of a code typed or refused.
fn line(state: &AppState, a: &Ask<'_>, t: &Target, outcome: &str) {
    vault::record_line(&state.identity_store, vault::Line { entry_id: &t.entry, label: &t.label, actor: a.agent, action: totp::TYPED, target: &t.origin, outcome, reason: a.reason });
}

/// The history line of a code the host was asked to type, with the pane's picture: the step ran, so the person can see what
/// the page showed after it.
async fn line_after_step(state: &AppState, a: &Ask<'_>, t: &Target, outcome: &str) {
    let line = vault::Line { entry_id: &t.entry, label: &t.label, actor: a.agent, action: totp::TYPED, target: &t.origin, outcome, reason: a.reason };
    super::browser_signin_shot::record_with_shot(state, a.block_id, line).await;
}

#[cfg(test)]
mod tests {
    use super::site_of_page;

    fn own() -> Vec<String> {
        vec!["https://a.example.com".to_string(), "https://login.example.net".to_string()]
    }

    #[test]
    fn a_page_on_a_listed_site_gets_the_code_for_that_site() {
        assert_eq!(site_of_page(own(), Some("https://login.example.net")), vec!["https://login.example.net".to_string()]);
    }

    #[test]
    fn a_page_on_no_listed_site_or_an_unreadable_one_keeps_the_logins_own_order() {
        assert_eq!(site_of_page(own(), Some("https://evil.example.org")), own());
        assert_eq!(site_of_page(own(), Some("https://a.example.com.evil.org")), own());
        assert_eq!(site_of_page(own(), Some("http://a.example.com")), own());
        assert_eq!(site_of_page(own(), None), own());
    }
}
