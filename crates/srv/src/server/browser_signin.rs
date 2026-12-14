// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `signin`: an agent signs in with a saved sign-in, and the person
//! says yes (SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §5.3).
//!
//! The agent names its pane and, when the page could take more than one, the
//! entry. Only a `login` of the tab's profile saved for exactly the site of a
//! sign-in form the page shows now can be used. The person is asked in the
//! Vault's own prompt, a window modal outside every pane, which no `UI` click
//! reaches: "Allow once", "Always for <agent> on <site>", or "Deny". Under an
//! "Always" the pane shows "<agent> is signing in to <site> [Stop]" for 5 seconds
//! first. The host types it as for the person's own choice (§5.3); the agent is
//! told only which entry was used and on which site, never a value.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::backend::vault::signins::{self, PERSONAL};
use crate::backend::vault::uses::{self, Ended, UseRequest};
use agentmux_common::api_types::UiAutomationAuth;

use super::browser_actions::{note, How, Kind};
use super::ui_handlers::{err_response, target_block_id};
use super::AppState;

/// The block meta key of the "is signing in" notice.
pub(crate) const PENDING_META_KEY: &str = "browser:signin_pending";
/// How long the person has to answer.
const ANSWER_WAIT: Duration = Duration::from_secs(10 * 60);
/// How long the notice shows before a sign-in under a grant is typed.
const NOTICE: Duration = Duration::from_secs(5);
/// What an agent is told when it names a login it may use for the page that the person hasn't shared with it.
pub(crate) const NOT_SHARED: &str = "that sign-in isn't shared with this agent's browser profile, so nothing was typed: ask the person for it with Vault share (the entry and a reason), and they decide";
/// What a container agent is told when its tab would use Personal's sign-ins (an Incognito tab uses them).
pub(crate) const NO_PERSONAL: &str = "a container agent is offered none of the person's Personal sign-ins, in an Incognito tab or any other, so nothing was typed: sign in from a tab of your own browser profile (open the pane without a profile) with a login the person shared with you, which you can ask for with Vault share (the entry and a reason)";
/// What the agent is told when another sign-in's notice shows on the pane.
pub(crate) const BUSY: &str = "another sign-in is showing its notice on this pane: nothing was typed; try again when it is done";

/// The notices showing, by id: the pane and what stops the sign-in.
static PENDING: LazyLock<Mutex<HashMap<String, (String, oneshot::Sender<()>)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Deserialize)]
pub(crate) struct SigninRequest {
    auth: UiAutomationAuth,
    #[serde(default)]
    pane: Option<String>,
    /// The saved sign-in to use; needed only when the page could take more than one.
    #[serde(default)]
    entry: Option<String>,
    /// Why the agent signs in: one line of 8 to 300 characters, required.
    #[serde(default)]
    reason: Option<String>,
    /// What to type: the login's `password` (the default), or its one-time code, `totp`.
    #[serde(default)]
    part: Option<String>,
}

/// The key "Always for <agent> on this site" is kept under, in the grants table
/// web forms use for sites: `signin:<agent>|<profile>|<origin>`, which can't be a
/// site's origin. It names the site and profile the person approved, so an entry
/// whose site or profile is edited afterwards is asked about again.
pub(crate) fn grant_key(agent: &str, profile: &str, origin: &str) -> String {
    format!("signin:{agent}|{profile}|{origin}")
}

/// [`grant_key`] for a login shared with the agent: it is used in the agent's own profile (`profile`), and the key also
/// names the profile the login is saved for (`saved`), so a login whose profile is edited afterwards is asked about again
/// whatever writes it (A6).
pub(crate) fn shared_grant_key(uid: &str, profile: &str, origin: &str, saved: &str) -> String {
    grant_key(uid, profile, &format!("{origin}|{saved}"))
}

/// Which of the sign-ins the page can take, `(entry, origin, user)`, is meant.
pub(crate) fn choose(found: Vec<(String, String, String)>, entry: Option<&str>) -> Result<(String, String, String), String> {
    if let Some(want) = entry {
        return found.into_iter().find(|(e, _, _)| e == want).ok_or_else(|| {
            "that sign-in isn't saved for a sign-in form on this page in this tab's profile, so nothing was typed (a sign-in for a site's HTTP prompt is never typed into a form: the browser answers that prompt itself when the site asks, from an entry saved for this tab's profile or one the person shared with you, which you can ask for with Vault share, and you are told what became of it)".to_string()
        });
    }
    match found.len() {
        0 => Err("no saved sign-in in this tab's profile fits a sign-in form on this page now; the person can save one when they sign in. A login saved for another origin of the same site is used here only once the person accepts this origin for it: propose it with Vault update (field also_sites, an exact https origin)".to_string()),
        1 => Ok(found.into_iter().next().unwrap_or_default()),
        _ => {
            let listed: Vec<String> = found.iter().map(|(e, o, u)| format!("{e} ({} on {o})", signins::mask(u))).collect();
            Err(format!("{} saved sign-ins fit this page; name one with entry: {}", found.len(), listed.join(", ")))
        }
    }
}

pub(crate) fn noted(state: &AppState, block_id: &str, agent: &str, how: How) {
    note(block_id, agent, Kind::Fill).detail("a saved sign-in from the Vault").how(how).record(state);
}

fn set_notice(state: &AppState, block_id: &str, value: Value) {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(PENDING_META_KEY.to_string(), value);
    if let Err(e) = super::http_shell::broadcast_meta_update(state, block_id, &meta) {
        tracing::warn!(error = %e, "[signin] couldn't show the pane's sign-in notice");
    }
}

/// A notice showing: dropped when the sign-in goes ahead or is stopped, and also
/// when the agent's call is cancelled while it shows, so no notice is left on the
/// pane with a Stop that stops nothing.
struct Showing<'a> {
    state: &'a AppState,
    block_id: &'a str,
    id: String,
}

impl Drop for Showing<'_> {
    fn drop(&mut self) {
        PENDING.lock().remove(&self.id);
        set_notice(self.state, self.block_id, Value::Null);
    }
}

/// Show "<agent> is signing in" for [`NOTICE`] (`kind` `signin`, or `account`
/// for an agent making a new account, for as long as `wait` says): `Some(true)`
/// when nobody stopped it, `None` when another notice already shows on the pane.
/// One at a time per pane, so what waits to be typed is always what the pane
/// shows and its Stop stops.
pub(crate) async fn notice(state: &AppState, block_id: &str, agent: &str, origin: &str, user: &str, kind: &str, wait: Duration) -> Option<bool> {
    let id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel();
    {
        let mut pending = PENDING.lock();
        if pending.values().any(|(b, _)| b == block_id) {
            return None;
        }
        pending.insert(id.clone(), (block_id.to_string(), tx));
    }
    let _showing = Showing { state, block_id, id: id.clone() };
    let deadline = agentmux_common::time::now_ms() + wait.as_millis() as i64;
    set_notice(state, block_id, json!({ "id": id, "agent": agent, "origin": origin, "user": signins::mask(user), "kind": kind, "deadline_ms": deadline }));
    Some(tokio::select! {
        _ = tokio::time::sleep(wait) => true,
        _ = rx => false,
    })
}

/// Clear the notice saved with every pane that has none showing. Called when
/// the host registers: a notice lives in memory, and one saved with a pane from
/// before srv restarted would show a Stop that stops nothing.
pub(crate) fn reset_notices(state: &AppState) {
    let live: std::collections::BTreeSet<String> = PENDING.lock().values().map(|(b, _)| b.clone()).collect();
    super::browser_signin_offer::clear_stale(state, PENDING_META_KEY, &live, "[signin]");
}

/// The id of the notice showing on pane `block_id`, for the tests' stand-in for the person's Stop.
#[cfg(test)]
pub(crate) fn pending_id(block_id: &str) -> Option<String> {
    PENDING.lock().iter().find(|(_, (b, _))| b == block_id).map(|(id, _)| id.clone())
}

/// The person pressed [Stop] on notice `id` of pane `block_id`.
pub(crate) fn stop(block_id: &str, id: &str) -> Result<(), String> {
    let mut pending = PENDING.lock();
    match pending.get(id) {
        Some((b, _)) if b == block_id => {}
        _ => return Err("that sign-in has already been typed or stopped".to_string()),
    }
    if let Some((_, tx)) = pending.remove(id) {
        let _ = tx.send(());
    }
    Ok(())
}

/// The saved sign-in an agent means: its entry, label, site and user name, the
/// tab's profile, and the entry's `created_at`, which tells it from one deleted
/// and made again with the same id while the person was asked.
struct Chosen {
    /// Whom an "Always" for this entry names: the agent's permanent uid when the login was reached through a share
    /// (A10), otherwise the agent.
    grant_agent: String,
    shared: bool,
    /// The profile the entry is saved for (what a share's "Always" is also bound to).
    saved: String,
    entry: String,
    label: String,
    origin: String,
    user: String,
    profile: String,
    created: i64,
    /// The entry's `updated_at` as the person is shown it: a request is bound to the entry as it was then, so one edited
    /// while it waits (a share removed and made again included) types nothing and is given no Always (A7).
    updated: i64,
}

/// Why nothing was typed: the outcome kept in the Vault's activity, how the
/// pane's log shows it, and what the agent is told.
struct Refusal {
    outcome: &'static str,
    how: How,
    code: StatusCode,
    why: String,
    /// The lease a sign-in was counted against before it was refused (see [`lease_counted`]).
    lease: Option<Counted>,
}

/// A sign-in counted against a lease: the lease's id and the day (UTC, in whole days) it was counted on, so that giving the
/// count back after midnight does not take away another sign-in's place on the new day.
type Counted = (String, i64);

/// The tab's profile, and whether it is Incognito, which keeps no sign-ins of
/// its own: it may use Personal's, asked each time.
pub(crate) fn profile_of(block: &crate::backend::obj::Block) -> (String, bool) {
    let identity = block.meta.get(super::browser_identity::IDENTITY_META_KEY).and_then(Value::as_str);
    match signins::profile_for_tab(identity) {
        Some(p) => (p, false),
        None => (PERSONAL.to_string(), true),
    }
}

/// The agent's permanent uid when `profile` is its own browser profile: the one tab where a login shared with it is
/// offered (A4). `None` for a tab of any other profile and for an agent that isn't running.
pub(crate) fn own_uid(state: &AppState, agent: &str, profile: &str) -> Option<String> {
    let uid = state.reactive_handler.get_agent(agent).and_then(|a| a.uid)?;
    (profile == format!("profile:{}", crate::backend::browser_profiles_store::agent_profile_id(&uid))).then_some(uid)
}

/// The saved sign-in of `profile` the agent means, among those that fit a
/// sign-in form the page shows now.
async fn chosen(state: &AppState, block_id: &str, agent: &str, profile: &str, entry: Option<&str>) -> Result<Chosen, Response> {
    let origins = super::browser_signin_fill::form_origins(block_id);
    let own = own_uid(state, agent, profile);
    let (store, p, who, uid, seen) = (state.identity_store.clone(), profile.to_string(), agent.to_string(), own.clone(), origins.clone());
    let found = match tokio::task::spawn_blocking(move || signins::offered_for_agent(&store, &p, &seen, &who, uid.as_deref())).await {
        Ok(Ok(f)) => f,
        Ok(Err(e)) => return Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, e)),
        Err(e) => return Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    };
    match choose(found, entry) {
        Ok((entry, origin, user)) => {
            let row = state.identity_store.vault_get(&entry).ok().flatten();
            let saved = row.as_ref().and_then(|r| crate::backend::vault::signins::fields_of(r).get(signins::PROFILE).cloned()).unwrap_or_default();
            let shared = row.is_some() && saved != profile;
            let (label, created, updated) = row.map(|r| (r.label, r.created_at, r.updated_at)).unwrap_or_default();
            // The agent's permanent uid, so a renamed agent keeps its "Always" and a new agent that takes the name doesn't get it.
            // An agent with no uid has none: it is asked every time.
            let grant_agent = if shared { own.clone() } else { super::vault_agent_grant::uid_for(state, agent, "login") }.unwrap_or_default();
            Ok(Chosen { grant_agent, shared, saved, entry, label, origin, user, profile: profile.to_string(), created, updated })
        }
        Err(e) => {
            // A login the agent may use for this page, which the person hasn't shared with it: say how to ask (A8).
            let e = match (&own, entry) {
                (Some(uid), Some(want)) if signins::unshared_for(&state.identity_store, want, &origins, agent, uid) => NOT_SHARED.to_string(),
                _ => e,
            };
            noted(state, block_id, agent, How::Refused(e.clone()));
            Err(err_response(StatusCode::BAD_REQUEST, e))
        }
    }
}

/// The person's yes: under an "Always" the notice shows and nobody pressed
/// Stop; otherwise they answered the Vault's prompt, in `agent_pane`. True when
/// nobody answered it and it went ahead.
async fn approve(state: &AppState, block_id: &str, agent: &str, agent_pane: String, c: &Chosen, incognito: bool, reason: &str) -> Result<(bool, Option<Counted>), Refusal> {
    let key = if c.shared { shared_grant_key(&c.grant_agent, &c.profile, &c.origin, &c.saved) } else { grant_key(&c.grant_agent, &c.profile, &c.origin) };
    let (store, e, k) = (state.identity_store.clone(), c.entry.clone(), key.clone());
    let own = !incognito && !c.grant_agent.is_empty();
    // A lease the person (or a test account's tag) gave this agent for this site takes the question away, up to its cap.
    let leased = if own { lease_counted(state, agent, c, reason).await } else { None };
    let granted = leased.is_some() || (own && tokio::task::spawn_blocking(move || store.vault_grant_check(&e, &k).unwrap_or(false)).await.unwrap_or(false));
    if !granted {
        return ask(state, block_id, agent, agent_pane, c, incognito, key, reason).await.map(|went_ahead| (went_ahead, None));
    }
    match notice(state, block_id, agent, &c.origin, &c.user, "signin", NOTICE).await {
        Some(true) => Ok((false, leased)),
        Some(false) => Err(Refusal { outcome: "stopped", how: How::Declined, code: StatusCode::FORBIDDEN, why: "the person stopped the sign-in: nothing was typed".to_string(), lease: leased }),
        None => Err(Refusal { outcome: "another was showing", how: How::Refused(BUSY.to_string()), code: StatusCode::CONFLICT, why: BUSY.to_string(), lease: leased }),
    }
}

/// The lease of the agent that covers this sign-in, with one sign-in counted against it on its day, or `None` (a lease whose
/// day is used up is a history line, and the person is asked as before). The sign-in is counted before it is typed so two at
/// once cannot both take the last place; what happened is written by [`lease_outcome`] once it is known.
async fn lease_counted(state: &AppState, agent: &str, c: &Chosen, reason: &str) -> Option<Counted> {
    use crate::backend::vault::leases::{self, Use};
    let (store, entry, uid, origin, who, why) = (state.identity_store.clone(), c.entry.clone(), c.grant_agent.clone(), c.origin.clone(), agent.to_string(), reason.to_string());
    let now = agentmux_common::time::now_ms();
    tokio::task::spawn_blocking(move || match leases::use_one(&store, &entry, &uid, &origin, now) {
        Use::Counted(id) => Some((id, now / leases::DAY_MS)),
        Use::Capped(id) => {
            if let Ok(Some(row)) = store.vault_get(&entry) {
                leases::note(&store, &row, &who, leases::REFUSED, &origin, "daily cap reached", &why, Some(&id));
            }
            None
        }
        Use::None => None,
    })
    .await
    .unwrap_or(None)
}

/// The outcome of a leased sign-in whose password may have reached the page: the page refused it after it was typed, or the
/// browser's answer was lost.
const MAY_HAVE_TYPED: &str = "may have been typed";

/// What became of a sign-in counted against `lease`: `done` writes the line for a sign-in under a lease; anything else gives
/// the count back (nothing was typed) and writes the refusal or failure.
async fn lease_outcome(state: &AppState, agent: &str, c: &Chosen, reason: &str, lease: Option<Counted>, outcome: &str) {
    use crate::backend::vault::leases;
    let Some((lease, day)) = lease else { return };
    let (store, entry, origin, who, why, outcome) = (state.identity_store.clone(), c.entry.clone(), c.origin.clone(), agent.to_string(), reason.to_string(), outcome.to_string());
    let _ = tokio::task::spawn_blocking(move || {
        // A sign-in the page may have had the password of stays counted: only "nothing was typed" gives the count back.
        let kept = outcome == "done" || outcome == MAY_HAVE_TYPED;
        let action = if kept { leases::USED } else { leases::REFUSED };
        if !kept {
            let _ = store.vault_lease_release_use(&lease, day);
        }
        if let Ok(Some(row)) = store.vault_get(&entry) {
            leases::note(&store, &row, &who, action, &origin, &outcome, &why, Some(&lease));
        }
    })
    .await;
}

/// The agent may still act on the pane after the wait: the person had time to
/// pause it or take it over, and nothing is typed then. The call's auth was
/// checked when it came; the wait can outlast its freshness window.
pub(crate) fn still_allowed(state: &AppState, agent_id: &str, pane: Option<&str>, block_id: &str) -> Result<(), (StatusCode, String)> {
    match super::ui_handlers::target_for(state, block_id, agent_id, pane) {
        Ok(b) if b == block_id => Ok(()),
        Ok(_) => Err((StatusCode::CONFLICT, "the pane changed while the sign-in waited: nothing was typed".to_string())),
        Err((code, e)) => Err((code, format!("{e}; nothing was typed"))),
    }
}

fn use_request(agent: &str, agent_pane: String, c: &Chosen, incognito: bool, agent_reason: &str) -> UseRequest {
    UseRequest {
        agent_reason: agent_reason.to_string(),
        id: uuid::Uuid::new_v4().to_string(),
        agent: agent.to_string(),
        block_id: agent_pane,
        entry_id: c.entry.clone(),
        entry_label: c.label.clone(),
        what: "sign-in".to_string(),
        origin: c.origin.clone(),
        field: signins::mask(&c.user),
        offer_always: !incognito && !c.grant_agent.is_empty(),
        agent_grant: !incognito && !c.grant_agent.is_empty(),
        reason: if incognito {
            "this is an Incognito tab, which keeps no sign-ins: Personal's is used, and asked for each time".to_string()
        } else if c.shared {
            format!("the person shared this login with {agent}; it hasn't signed in with it on this site before")
        } else {
            format!("{agent} hasn't signed in with this before")
        },
        kind: "login".to_string(),
        signin: true,
        shared: c.shared,
        // An Incognito tab uses Personal's login, which is asked each time.
        ask_each_time: incognito,
        requested_ms: agentmux_common::time::now_ms_u64(),
        ..Default::default()
    }
}

/// Ask the person in the Vault's prompt; an "Always" is kept under `key`. True
/// when nobody answered and it went ahead.
async fn ask(state: &AppState, block_id: &str, agent: &str, agent_pane: String, c: &Chosen, incognito: bool, key: String, reason: &str) -> Result<bool, Refusal> {
    let headline = format!("{agent} wants to sign in to {}", c.origin);
    let (ended, _) = super::vault_ask::ask(state, block_id, use_request(agent, agent_pane, c, incognito, reason), ANSWER_WAIT, &headline).await;
    match ended {
        Ended::Once => Ok(false),
        Ended::WentAhead => Ok(true),
        Ended::Always => {
            // Only for the entry the person was shown, not one made again with its id.
            let (store, e, created, updated) = (state.identity_store.clone(), c.entry.clone(), c.created, c.updated);
            let _ = tokio::task::spawn_blocking(move || store.vault_grant_add_unchanged(&e, &key, agentmux_common::time::now_ms(), created, updated)).await;
            Ok(false)
        }
        ended => {
            let (how, code) = if ended == Ended::NoAnswer { (How::TimedOut, StatusCode::REQUEST_TIMEOUT) } else { (How::Declined, StatusCode::FORBIDDEN) };
            Err(Refusal { outcome: ended.outcome(), how, code, why: ended.refusal("nothing was typed"), lease: None })
        }
    }
}

/// `POST /api/v1/ui/browser/signin`.
pub(crate) async fn handle_signin(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<SigninRequest>,
) -> Response {
    let reason = match crate::backend::vault::history::require_reason(req.reason.as_deref()) {
        Ok(r) => r,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let agent = req.auth.agent_id.chars().take(64).collect::<String>();
    let Some(block) = state.mstore.get::<crate::backend::obj::Block>(&block_id).ok().flatten() else {
        return err_response(StatusCode::NOT_FOUND, format!("no pane {block_id}"));
    };
    let (profile, incognito) = profile_of(&block);
    let agent_pane = super::vault_ask::agent_pane(&state, caller.as_deref(), &req.auth);
    if profile == PERSONAL && super::browser_identity::in_container(&state, &agent_pane) {
        noted(&state, &block_id, &agent, How::Refused(NO_PERSONAL.to_string()));
        return err_response(StatusCode::FORBIDDEN, NO_PERSONAL.to_string());
    }
    match req.part.as_deref().map(|p| p.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("password") => {}
        Some("totp") => {
            let ask = super::browser_signin_code::Ask {
                block_id: &block_id,
                agent: &agent,
                agent_id: &req.auth.agent_id,
                pane: req.pane.as_deref(),
                agent_pane,
                profile: &profile,
                incognito,
                entry: req.entry.as_deref(),
                reason: &reason,
            };
            return super::browser_signin_code::handle(&state, ask).await;
        }
        Some(other) => return err_response(StatusCode::BAD_REQUEST, format!("part is password (the default) or totp, not {other:?}")),
    }
    let c = match chosen(&state, &block_id, &agent, &profile, req.entry.as_deref()).await {
        Ok(c) => c,
        Err(response) => return response,
    };
    tracing::info!(agent = %agent, block_id = %block_id, entry = %c.entry, "[signin] an agent asked to sign in");
    let (went_ahead, lease) = match approve(&state, &block_id, &agent, agent_pane, &c, incognito, &reason).await {
        Ok(w) => w,
        Err(r) => {
            lease_outcome(&state, &agent, &c, &reason, r.lease.clone(), r.outcome).await;
            if r.outcome != Ended::NeedsReason.outcome() || crate::backend::vault::pace::pace().may_note_refusal(&agent, agentmux_common::time::now_ms()) {
                crate::backend::vault::record_line(
                    &state.identity_store,
                    crate::backend::vault::Line { entry_id: &c.entry, label: &c.label, actor: &agent, action: signins::SIGNED_IN, target: &c.origin, outcome: r.outcome, reason: &reason },
                );
                super::vault_handlers::publish(&state);
            }
            noted(&state, &block_id, &agent, r.how);
            return err_response(r.code, r.why);
        }
    };
    if let Err((code, e)) = still_allowed(&state, &req.auth.agent_id, req.pane.as_deref(), &block_id) {
        lease_outcome(&state, &agent, &c, &reason, lease, "the pane changed").await;
        noted(&state, &block_id, &agent, How::Refused(e.clone()));
        return err_response(code, e);
    }

    let filled = super::browser_signin_fill::fill_detail(&state, &block_id, &c.entry, &profile, &agent, Some((c.created, c.origin.clone(), c.updated)), &reason, false).await;
    let outcome = match &filled {
        Ok(_) => "done",
        Err((_, true)) => "failed",
        Err((_, false)) => MAY_HAVE_TYPED,
    };
    lease_outcome(&state, &agent, &c, &reason, lease, outcome).await;
    match filled {
        Ok((site, username_filled)) => {
            noted(&state, &block_id, &agent, How::Allowed);
            let mut out = json!({ "filled": true, "entry": c.entry, "site": site, "username_filled": username_filled, "password": "[secret: hidden]" });
            if went_ahead {
                out["approval"] = json!(uses::WENT_AHEAD);
            }
            (StatusCode::OK, Json(json!({ "ok": true, "data": out }))).into_response()
        }
        Err((e, _)) => {
            noted(&state, &block_id, &agent, How::Refused(e.clone()));
            err_response(StatusCode::BAD_GATEWAY, e)
        }
    }
}

/// The person removed the share of login `id` with `who` (an agent's uid, or `*`): a card still waiting on a sign-in asked
/// through that share, from an agent the entry no longer names, is answered No, so it does not stay up for a sign-in that
/// cannot go ahead (A7). Any other card on the entry (an ordinary sign-in, another agent's share) is left for the person.
/// A card answered or timing out later types nothing either if the entry changed: it was bound to the entry as shown.
pub(crate) fn share_removed(state: &AppState, id: &str, who: &str) {
    let Ok(Some(row)) = state.identity_store.vault_get(id) else { return };
    let fields = signins::fields_of(&row);
    for u in uses::uses().list().into_iter().filter(|u| u.signin && u.shared && u.entry_id == id) {
        let uid = state.reactive_handler.get_agent(&u.agent).and_then(|a| a.uid).unwrap_or_default();
        let removed = who == crate::backend::vault::shares::EVERY_AGENT || uid == who;
        if removed && !crate::backend::vault::shares::names(&fields, &uid) {
            uses::uses().answer(&u.id, uses::UseAnswer::of(uses::Decision::Deny));
        }
    }
}

/// `browser.signin_stop`, from the window only: the person's [Stop] on the notice.
pub(crate) fn register(engine: &std::sync::Arc<crate::backend::rpc::engine::WshRpcEngine>) {
    use crate::backend::rpc_types::{CommandBrowserSigninStopData, COMMAND_BROWSER_SIGNIN_STOP};
    engine.register_typed(COMMAND_BROWSER_SIGNIN_STOP, move |req: CommandBrowserSigninStopData, ctx| async move {
        ctx.operator_only("only the person stops an agent's sign-in")?;
        stop(&req.block_id, &req.id)
    });
}

#[cfg(test)]
#[path = "browser_signin_tests.rs"]
mod tests;
