// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `generate_password` on a form that changes a password
//! (SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §7.3).
//!
//! A form with a `current-password` field changes an account that already exists, and a wrong change
//! locks the person out of it. So, unlike a new account:
//! - the person is asked **every time**, in the Vault's own prompt. There is no "Always", the standing
//!   `accounts` permission does not apply, and silence is a no;
//! - the new password is a **pending version** of the saved sign-in for that site and user
//!   (`backend::vault::changes`), not an entry of its own and not its value: the saved password stays
//!   the one that works until the change form is seen to be gone. The page's listener reports the form
//!   sent (`credential.ChangeSent`, [`sent`]). It is taken when the form posted itself and the document
//!   that answers has no change form and no error status ([`landed`]), or when a page that sends by
//!   script takes the form down and it stays down ([`form_gone`]). Then the old one is kept 7 days for the
//!   person to put back. A form that comes back, or an outcome that can't be told (another document, or
//!   none in time), keeps the saved password, and the pane asks the person which one works. A form a
//!   script took down that is drawn again while the page is still watched takes the change back
//!   ([`form_back`]) and asks in the same way. A password an agent typed itself is asked about only once the site has
//!   taken it; after any other outcome the Activity says it couldn't be told. One question per site is up at a time;
//! - an Incognito tab keeps no sign-ins, so there is nothing saved to change there.
//!
//! The agent fills the current password with `signin`, naming its field (`ref`; a saved sign-in, as it asks today), fills the
//! rest itself and clicks the form's button, which asks as any committing click does.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use parking_lot::Mutex;
use serde_json::json;
use agentmux_common::browser_control_types::NOTHING_TYPED;
use zeroize::Zeroizing;

use crate::backend::vault::signins::{self, Space};
use crate::backend::vault::uses::{self, Ended, UseRequest};
use crate::backend::vault::{changes, Line};

use super::browser_actions::{note, How, Kind};
use super::browser_signup::Field;
use super::ui_handlers::err_response;
use super::AppState;

const ANSWER_WAIT: Duration = Duration::from_secs(10 * 60);
#[cfg(not(test))]
const NOTICE: Duration = Duration::from_secs(10);
#[cfg(test)]
const NOTICE: Duration = Duration::from_millis(150);
const HOST_WAIT: Duration = Duration::from_secs(20);
/// How long a change sent by the page's script is waited on before the person is asked.
const ASK_AFTER: Duration = Duration::from_secs(60);
/// How long a form that posted itself is waited on: the site's answer can be slow.
const POSTED_ASK_AFTER: Duration = Duration::from_secs(5 * 60);
/// How long a change taken because its form went can still be taken back: the page's listener watches for 60 s from
/// the send.
const TAKE_BACK_FOR: Duration = Duration::from_secs(70);

/// Whose the password a change form was sent with is.
enum Of {
    /// The one made in the Vault for an agent's change.
    Made(changes::Sent),
    /// One the person typed. Nothing is written until the site has taken it; `saved` is what was then written.
    /// `filled`: the form named no account and the name was filled in here, so the person is asked before anything is
    /// written, and only once the site has taken the change.
    Person { username: Zeroizing<String>, filled: bool, saved: Option<signins::Saved> },
    /// One `agent` typed itself: the person is asked, as before one is made for an agent. `question`: the id of the
    /// Vault question this change put up.
    Agent { username: Zeroizing<String>, agent: String, question: Option<String> },
}

/// A change a form was sent with, not yet known to be taken.
struct Waiting {
    at: Instant,
    change: Of,
    /// The page's own form is sending it: the document that answers says what came of it.
    posted: bool,
    /// The profile of its pane, which can be closed by the time this is asked about.
    profile: String,
    origin: String,
    /// For asking the person, if it comes to that; in memory only.
    password: Zeroizing<String>,
}

/// Changes sent and not yet answered, by pane.
static SENT: LazyLock<Mutex<HashMap<String, Waiting>>> = LazyLock::new(Default::default);
/// Changes taken because their form went, while it can still come back, by pane.
static LEFT: LazyLock<Mutex<HashMap<String, Waiting>>> = LazyLock::new(Default::default);
/// The Vault question up about a password an agent typed, by profile, origin and account (empty when the form named
/// none): its request's id, and the pane its card is in.
static ASKING: LazyLock<Mutex<HashMap<Account, (String, String)>>> = LazyLock::new(Default::default);
/// The account each of those questions is about, by the request's id. Kept apart from the request, which goes out on the
/// `vault` event an agent may read: only the app window's own list carries it.
static ACCOUNTS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);
/// A profile, an origin and a user name.
type Account = (String, String, String);
/// Changes that only may have happened, not asked about while an earlier one of the account still is: the pane that
/// sent it, and what it sent.
static LATER: LazyLock<Mutex<HashMap<Account, (String, Waiting)>>> = LazyLock::new(Default::default);
/// How often a held change looks whether its question can be asked.
#[cfg(not(test))]
const LOOK_AGAIN: Duration = Duration::from_secs(2);
#[cfg(test)]
const LOOK_AGAIN: Duration = Duration::from_millis(50);
/// What the Activity line is called when a held change is let go.
const NOT_ASKED: &str = "a password change was not asked about";
/// What it is called when the strip of a saved change is let go before it came up.
const NOT_SHOWN: &str = "a changed password was saved, and its notice was not shown";
/// The Activity action when nobody is asked to keep a password an agent typed.
const UNTOLD: &str = "couldn't tell whether the site took a new password";
/// What the Activity line is called when the person was asked, and when the password was typed.
const ASKED: &str = "asked to change the password";
const FILLED: &str = "filled on password change";
/// The detail of the pane's action note.
const DETAIL: &str = "a changed password";
const BUSY: &str = "another notice is showing on this pane: no password was made; try again when it is done";

/// What the handler knows of the request and the pane when the host says the form is a password change.
pub(crate) struct Asked<'a> {
    pub block_id: &'a str,
    pub agent: &'a str,
    pub agent_id: &'a str,
    pub pane: Option<&'a str>,
    pub agent_pane: String,
    pub reason: &'a str,
    pub profile: String,
    pub incognito: bool,
    /// The form's field for the new password, as the host marked it, and the user name.
    pub field: Field,
}

fn use_request(agent: &str, agent_pane: String, origin: &str, agent_reason: &str) -> UseRequest {
    UseRequest {
        agent_reason: agent_reason.to_string(),
        id: uuid::Uuid::new_v4().to_string(),
        agent: agent.to_string(),
        block_id: agent_pane,
        entry_label: format!("your password on {origin}"),
        what: "password change".to_string(),
        origin: origin.to_string(),
        // Asked every time, with no Always: a changed password locks the person out of the account if it is wrong.
        offer_always: false,
        reason: "a changed password stops the old one working on the site; the Vault keeps the old one for 7 days".to_string(),
        kind: "login".to_string(),
        // Silence is a no for an account, and no standing permission or grant answers for the person.
        account: true,
        change: true,
        requested_ms: agentmux_common::time::now_ms_u64(),
        ..Default::default()
    }
}

/// An Activity line for the saved sign-in `entry` that this change is about.
fn line(state: &AppState, entry: &str, label: &str, a: &Asked<'_>, action: &str, outcome: &str) {
    let l = Line { entry_id: entry, label, actor: a.agent, action, target: &a.field.origin, outcome, reason: a.reason };
    crate::backend::vault::record_line(&state.identity_store, l);
    super::vault_handlers::publish(state);
}

fn refuse(state: &AppState, a: &Asked<'_>, why: String) -> Response {
    note(a.block_id, a.agent, Kind::Fill).detail(DETAIL).how(How::Refused(why.clone())).record(state);
    err_response(StatusCode::BAD_REQUEST, why)
}

/// `generate_password` on a password-change form: ask, count down, make the pending password, type it.
pub(crate) async fn handle(state: &AppState, a: Asked<'_>) -> Response {
    let origin = a.field.origin.clone();
    if a.incognito {
        return refuse(state, &a, format!("this is an Incognito tab, which keeps no sign-ins, so there is no saved password for {origin} to change: ask the person"));
    }
    if !super::browser_signin_fill::fillable(&origin) {
        return refuse(state, &a, format!("{origin} isn't https, so no password was made for it"));
    }
    // Before the person is asked: a field whose rules leave no strong password gets none.
    if let Err(e) = super::browser_signup::new_password(&a.field) {
        return refuse(state, &a, e);
    }
    let space = Space { profile: a.profile.clone(), origin: origin.clone(), realm: String::new(), proxy: false };
    let (store, who, user) = (state.identity_store.clone(), a.agent.to_string(), a.field.username.clone());
    let sp = space.clone();
    let saved = match tokio::task::spawn_blocking(move || changes::saved_login(&store, &sp, &user, &who)).await {
        Ok(Ok(row)) => row,
        Ok(Err(e)) => return refuse(state, &a, e),
        Err(e) => return refuse(state, &a, e.to_string()),
    };
    tracing::info!(agent = %a.agent, block_id = %a.block_id, origin = %crate::server::browser_identity::address_for_log(state, &a.block_id, &origin), "[change] an agent asked to change a saved password");
    if let Err((ended, code, how, why)) = approve(state, &a, &origin).await {
        line(state, &saved.id, &saved.label, &a, ASKED, ended.outcome());
        note(a.block_id, a.agent, Kind::Fill).detail(DETAIL).how(how).record(state);
        return err_response(code, why);
    }
    match super::browser_signin::notice(state, a.block_id, a.agent, &origin, &a.field.username, "change", NOTICE).await {
        Some(true) => {}
        Some(false) => {
            line(state, &saved.id, &saved.label, &a, ASKED, "stopped");
            note(a.block_id, a.agent, Kind::Fill).detail(DETAIL).how(How::Declined).record(state);
            return err_response(StatusCode::FORBIDDEN, "the person stopped it: no password was made".to_string());
        }
        None => return refuse(state, &a, BUSY.to_string()),
    }
    if let Err((code, e)) = super::browser_signin::still_allowed(state, a.agent_id, a.pane, a.block_id) {
        note(a.block_id, a.agent, Kind::Fill).detail(DETAIL).how(How::Refused(e.clone())).record(state);
        return err_response(code, e);
    }
    match make(state, &a, &saved).await {
        Ok(()) => {
            note(a.block_id, a.agent, Kind::Fill).detail(DETAIL).how(How::Allowed).record(state);
            let out = json!({
                "change": true,
                "entry": saved.id,
                "site": origin,
                "profile": a.profile,
                "password": "[secret: hidden]",
                "kept": "the saved password stays the one that works until the change form is seen to be gone from the site's answer; if that can't be told, the person is asked which password works. The old one is then kept 7 days",
            });
            (StatusCode::OK, Json(json!({ "ok": true, "data": out }))).into_response()
        }
        Err(e) => {
            note(a.block_id, a.agent, Kind::Fill).detail(DETAIL).how(How::Refused(e.clone())).record(state);
            err_response(StatusCode::BAD_GATEWAY, e)
        }
    }
}

/// Ask the person; only "Allow once" goes on.
async fn approve(state: &AppState, a: &Asked<'_>, origin: &str) -> Result<(), (Ended, StatusCode, How, String)> {
    let headline = format!("{} wants to change your password on {origin}", a.agent);
    let (ended, _) = super::vault_ask::ask(state, a.block_id, use_request(a.agent, a.agent_pane.clone(), origin, a.reason), ANSWER_WAIT, &headline).await;
    match ended {
        Ended::Once => Ok(()),
        other => Err(super::browser_account::not_allowed(other, "an agent changes a password")),
    }
}

/// Make the password, keep it as the saved sign-in's pending change, then type it into the page.
async fn make(state: &AppState, a: &Asked<'_>, saved: &crate::backend::storage::vault::VaultRow) -> Result<(), String> {
    // A change sent from this pane before is not what the page answers from here on.
    forget(a.block_id);
    let password = super::browser_signup::new_password(&a.field)?;
    let (store, row, value, who) = (state.identity_store.clone(), saved.clone(), password.clone(), a.agent.to_string());
    let change = tokio::task::spawn_blocking(move || changes::start(&store, &row, &value, &who)).await.map_err(|e| e.to_string())??;
    let body = json!({ "block_id": a.block_id, "origin": a.field.origin, "field": a.field.field, "password": password.as_str() });
    let filled = super::ui_handlers::proxy_value(state, "signup_fill", body, HOST_WAIT).await;
    drop(password);
    // Dropped only when it is known that no page saw it: the host says so, or was never there to ask. A lost or late
    // answer is not that.
    let unseen = matches!(&filled, Err((code, e)) if *code == StatusCode::SERVICE_UNAVAILABLE || e.contains(NOTHING_TYPED));
    let store = state.identity_store.clone();
    let settled = tokio::task::spawn_blocking(move || if unseen { changes::abandon(&store, &change) } else { changes::typed(&store, &change) });
    if let Err(e) = settled.await.map_err(|e| e.to_string()).and_then(|r| r) {
        tracing::warn!(error = %e, unseen, "[change] couldn't settle the password change just made");
    }
    line(state, &saved.id, &saved.label, a, FILLED, if filled.is_ok() { "done" } else { "failed" });
    match filled {
        Ok(_) => Ok(()),
        Err((_, e)) if unseen => Err(format!("the password wasn't typed, so none was kept: {e}")),
        Err((_, e)) => Err(format!("the page may have the new password, so it is kept in the Vault beside the saved one, which is unchanged: {e}")),
    }
}

/// A password-change form of `origin` was sent in pane `block_id` with `password`. It waits for the change form to be
/// gone ([`landed`], [`form_gone`]), whether the password was made here for an agent or the person typed it: a change
/// the site refuses leaves the saved password as it was. `agent_input`: an agent's input was reaching the page, so a
/// password not made here is the agent's own typing. Never logged.
pub(crate) fn sent(state: &AppState, block_id: &str, origin: &str, mut username: Zeroizing<String>, password: Zeroizing<String>, agent_input: bool) {
    let Some(profile) = super::browser_signin_offer::profile_of(state, block_id) else { return };
    let space = Space { profile, origin: origin.to_string(), realm: String::new(), proxy: false };
    match changes::sent_with(&state.identity_store, &space, &password) {
        Ok(Some(change)) => {
            super::browser_signup::forget(block_id);
            return wait(state, block_id, space, Of::Made(change), password);
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "[change] couldn't look for the pending password"),
    }
    // A change form often has no user-name field. A name the pane was just sent alone is whose it is; else it is that of
    // the one sign-in this tab could be offered, if there is only one.
    if username.is_empty() {
        username = super::browser_signin_offer::take_name(block_id, origin).unwrap_or(username);
    }
    let agent = match agent_input.then(|| super::browser_owner::owner_of(block_id)) {
        // An agent typed in a pane nobody is recorded as driving: there is no one to ask about, and nothing is kept.
        Some(None) => return tracing::info!(block_id, "[change] an agent's input sent a password change in a pane with no driver"),
        found => found.flatten(),
    };
    // No name is filled in for what an agent typed: the question it leads to resolves the account.
    let (mut filled, mut unclear) = (false, false);
    if username.is_empty() && agent.is_none() {
        let uid = super::browser_owner::owner_of(block_id).and_then(|a| super::browser_signin::own_uid(state, &a, &space.profile));
        match changes::unnamed(&state.identity_store, &space, uid.as_deref()) {
            Ok(changes::Unnamed::Of(user)) if !user.is_empty() => (username, filled) = (Zeroizing::new(user), true),
            Ok(found) => unclear = found == changes::Unnamed::Unclear,
            // Not being able to read them is not knowing whose it is.
            Err(e) => {
                unclear = true;
                tracing::warn!(error = %e, "[change] couldn't read the saved sign-ins");
            }
        }
    }
    // The same password sent again is the same change; after another one, what came of the last can't be told.
    let again = SENT.lock().get(block_id).is_some_and(|w| *w.password == *password);
    if !again {
        give_up(state, block_id);
    }
    super::browser_signup::give_up(state, block_id);
    // Keeping it, or asking to, could only add an account that isn't one. The next sign-in with the new password says
    // whose it is, and offers the update then.
    if unclear {
        return tracing::info!(block_id, "[change] a password change named no account, and the site has several sign-ins: nothing kept");
    }
    let change = match agent {
        Some(agent) => Of::Agent { username, agent, question: None },
        None => Of::Person { username, filled, saved: None },
    };
    wait(state, block_id, space, change, password);
}

/// Holds what pane `block_id` sent until the site's answer, or until it can't be waited for any more.
fn wait(state: &AppState, block_id: &str, of: Space, change: Of, password: Zeroizing<String>) {
    let at = Instant::now();
    let waiting = Waiting { at, change, posted: false, profile: of.profile, origin: of.origin, password };
    SENT.lock().insert(block_id.to_string(), waiting);
    ask_later(state.clone(), block_id.to_string(), at);
}

/// Asks the person about the change sent at `at` in pane `block_id`, if nothing has said what came of it in time.
fn ask_later(state: AppState, block_id: String, at: Instant) {
    let posted = move |block_id: &str| SENT.lock().get(block_id).filter(|w| w.at == at).map(|w| w.posted);
    tokio::spawn(async move {
        tokio::time::sleep(ASK_AFTER).await;
        if posted(&block_id) == Some(true) {
            tokio::time::sleep(POSTED_ASK_AFTER - ASK_AFTER).await;
        }
        if posted(&block_id).is_some() {
            give_up(&state, &block_id);
        }
    });
}

/// Pane `block_id`'s form is posting the change it was just sent with.
pub(crate) fn posted(block_id: &str) {
    if let Some(w) = SENT.lock().get_mut(block_id) {
        w.posted = true;
    }
}

/// The change form left pane `block_id`'s document and stayed gone. A form that is posting itself may only be hidden
/// while it waits: its answer says ([`landed`]).
pub(crate) fn form_gone(state: &AppState, block_id: &str) {
    let done = {
        let mut waiting = SENT.lock();
        match waiting.get(block_id) {
            Some(w) if !w.posted => waiting.remove(block_id),
            _ => None,
        }
    };
    if let Some(mut w) = done {
        confirm(state, block_id, &mut w);
        keep_for_return(block_id.to_string(), w);
    }
}

/// Holds `w` for as long as its form can still come back.
fn keep_for_return(block_id: String, w: Waiting) {
    let at = w.at;
    LEFT.lock().insert(block_id.clone(), w);
    tokio::spawn(async move {
        tokio::time::sleep(TAKE_BACK_FOR.saturating_sub(at.elapsed())).await;
        let mut left = LEFT.lock();
        if left.get(&block_id).is_some_and(|w| w.at == at) {
            left.remove(&block_id);
        }
    });
}

/// The change form that had left pane `block_id`'s document is there again: the site did not take it, or it can't be
/// told. What was written is put back, unless it has been edited since, and the person is asked which password works.
/// For a password an agent typed, its question goes and nothing is asked.
pub(crate) fn form_back(state: &AppState, block_id: &str) {
    let Some(w) = LEFT.lock().remove(block_id).filter(|w| w.at.elapsed() <= TAKE_BACK_FOR) else { return };
    let taken_back = match &w.change {
        // Nothing is written without the person's yes; the question that said the site took it goes.
        Of::Agent { username, agent, question } => {
            // Only this change's question: with it no longer up the person has answered it, or another change of the
            // site has its own up, and there is nothing to add.
            let profile = super::browser_signin_offer::profile_of(state, block_id);
            let asked = |p: String| (p, w.origin.clone(), username.to_string());
            if profile.zip(question.as_deref()).is_some_and(|(p, id)| withdraw_one(state, &asked(p), id)) {
                untold(state, &w.profile, &w.origin, username, agent);
            }
            Ok(false)
        }
        Of::Made(change) => changes::take_back(&state.identity_store, change, &w.password),
        Of::Person { saved: Some(saved), .. } => signins::undo_if_unchanged(&state.identity_store, saved),
        // A question still up said the site took it: what can be asked now is which password works.
        Of::Person { username, saved: None, .. } => Ok(super::browser_signin_offer::drop_change_question(state, block_id, &w.origin, username, &w.password)),
    };
    match taken_back {
        Ok(true) => {
            if let Of::Person { saved: Some(saved), .. } = &w.change {
                super::browser_signin_offer::drop_saved_strip(state, block_id, saved);
            }
            super::vault_handlers::publish(state);
            ask(state, block_id, w);
        }
        // Nothing was written, or it was written since: whoever wrote it has the newer word.
        Ok(false) => {}
        Err(e) => tracing::warn!(error = %e, "[change] couldn't take back a changed password"),
    }
}

/// Pane `block_id` has a new document after a change was sent: `form` if it shows a change form, `ok` unless the site
/// answered with an error. It is the site's answer to the change only when the form posted itself.
pub(crate) fn landed(state: &AppState, block_id: &str, form: bool, ok: bool) {
    let Some(mut w) = SENT.lock().remove(block_id) else { return };
    if w.posted && ok && !form {
        confirm(state, block_id, &mut w);
    } else {
        ask(state, block_id, w);
    }
}

/// What came of the change pane `block_id` sent can't be told any more: ask the person.
pub(crate) fn give_up(state: &AppState, block_id: &str) {
    let waiting = SENT.lock().remove(block_id);
    if let Some(w) = waiting {
        ask(state, block_id, w);
    }
}

/// The site took the change: its password becomes the saved one.
fn confirm(state: &AppState, block_id: &str, w: &mut Waiting) {
    // A question about an earlier password of this account is out of date.
    one_question(state, w, account_of(&w.change), Instant::now());
    match &mut w.change {
        Of::Made(change) => match changes::taken(&state.identity_store, change) {
            Ok(Some(_)) => super::vault_handlers::publish(state),
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "[change] couldn't make the changed password current"),
        },
        Of::Person { username, filled, saved } => {
            *saved = super::browser_signin_offer::changed(state, block_id, &w.origin, username.clone(), w.password.clone(), *filled);
        }
        Of::Agent { username, agent, question } => {
            *question = ask_agent(state, block_id, &w.origin, username.clone(), w.password.clone(), agent.clone());
        }
    }
}

/// The saved password stays, and the pane asks which one works. One made here is also kept in the sign-in's earlier
/// values until the person says, so neither is lost.
fn ask(state: &AppState, block_id: &str, w: Waiting) {
    ask_after(state, block_id, w, false);
}

/// [`ask`]; `another`: it was held back for an earlier question about the account.
fn ask_after(state: &AppState, block_id: &str, w: Waiting, another: bool) {
    let username = match &w.change {
        // The question about a password an agent typed says the site took it, so there is none here.
        Of::Agent { username, agent, .. } => return untold(state, &w.profile, &w.origin, username, agent),
        Of::Made(change) => Zeroizing::new(change.username().to_string()),
        Of::Person { username, .. } => username.clone(),
    };
    // Nothing to ask where the Vault has this very password, or is to keep none for the site, and nowhere to ask once
    // the pane is closed.
    let typed = matches!(w.change, Of::Person { .. });
    if !pane_is_there(state, block_id) || (typed && !super::browser_signin_offer::worth_asking(state, block_id, &w.origin, &username, &w.password)) {
        return not_asked(state, &(w.profile.clone(), w.origin.clone(), username.to_string()), &w.password);
    }
    // A change the site took is still to be answered: one that only may have happened waits for that.
    if took_one_asked(state, block_id, &w.origin, &username) {
        return hold_back(state, block_id, &username, w);
    }
    one_question(state, &w, &username, w.at);
    super::browser_signin_offer::ask_change(state, block_id, &w.origin, username, w.password, another);
}

/// The account a sent change names; empty when its form named none.
fn account_of(change: &Of) -> &str {
    match change {
        Of::Made(sent) => sent.username(),
        Of::Person { username, .. } | Of::Agent { username, .. } => username,
    }
}

/// Whether the person still has to answer about a change of `username`'s password that the site took.
fn took_one_asked(state: &AppState, block_id: &str, origin: &str, username: &str) -> bool {
    use super::browser_signin_offer::{same_account, took_change_asked};
    let Some(profile) = super::browser_signin_offer::profile_of(state, block_id) else { return false };
    took_change_asked(state, &profile, origin, username)
        || ASKING.lock().iter().any(|((p, o, u), (_, pane))| *p == profile && o == origin && same_account(u, username) && pane_is_there(state, pane))
}

fn pane_is_there(state: &AppState, block_id: &str) -> bool {
    state.mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten().is_some()
}

/// Holds the change `w` that pane `block_id` sent until the earlier question about its account is answered or gone, and
/// asks about it then, in the pane's turn. Held no longer than a question is ([`ANSWER_WAIT`]); Activity says when one is
/// let go unasked.
fn hold_back(state: &AppState, block_id: &str, username: &str, w: Waiting) {
    let account = (w.profile.clone(), w.origin.clone(), username.to_string());
    super::browser_signin_offer::drop_waiting_sign_ins(state, &account.0, &account.1, &account.2, &w.password, w.at);
    let_go(state, &account, &w.password);
    let (at, since) = (w.at, Instant::now());
    LATER.lock().insert(account.clone(), (block_id.to_string(), w));
    let (state, block_id) = (state.clone(), block_id.to_string());
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(LOOK_AGAIN).await;
            // A newer change of the account took its place, or made it out of date.
            if !LATER.lock().get(&account).is_some_and(|(_, w)| w.at == at) {
                return;
            }
            let there = pane_is_there(&state, &block_id);
            let free = there && !took_one_asked(&state, &block_id, &account.1, &account.2);
            if there && !free && since.elapsed() < ANSWER_WAIT {
                continue;
            }
            let held = {
                let mut later = LATER.lock();
                match later.get(&account) {
                    Some((_, w)) if w.at == at => later.remove(&account),
                    _ => None,
                }
            };
            match held {
                Some((_, w)) if free => ask_after(&state, &block_id, w, true),
                Some((_, w)) => not_asked(&state, &account, &w.password),
                None => {}
            }
            return;
        }
    });
}

/// Whether `held` may be the account `username` of `origin` in `profile`.
fn same_as((p, o, u): &Account, profile: &str, origin: &str, username: &str) -> bool {
    p == profile && o == origin && super::browser_signin_offer::same_account(u, username)
}

/// Takes the changes of `username`'s password on `origin` held back before the person signed in there, each with the
/// password it was to. They are out of date.
pub(crate) fn take_held(profile: &str, origin: &str, username: &str) -> Vec<(Account, Zeroizing<String>)> {
    let of_account = |(p, o, u): &Account| p == profile && o == origin && (u == username || u.is_empty());
    LATER.lock().extract_if(|account, _| of_account(account)).map(|(account, (_, w))| (account, w.password)).collect()
}

/// Lets go of the changes of `account` held back before a newer one to `password`. One to that very password is the
/// same change; Activity says of any other that it was not asked about.
fn let_go(state: &AppState, account: &Account, password: &str) {
    let gone: Vec<(Account, (String, Waiting))> = LATER.lock().extract_if(|held, _| same_as(held, &account.0, &account.1, &account.2)).collect();
    for (account, (_, w)) in gone.iter().filter(|(_, (_, w))| *w.password != password) {
        not_asked(state, account, &w.password);
    }
}

/// Activity says the person was never asked about a change of this account to `password`. Not where the Vault has that
/// very password: nothing is lost then.
pub(crate) fn not_asked(state: &AppState, (profile, origin, username): &Account, password: &str) {
    let space = Space { profile: profile.clone(), origin: origin.clone(), realm: String::new(), proxy: false };
    if signins::saved_as(&state.identity_store, &space, username, password) == Ok(Some(true)) {
        return;
    }
    let listed = signins::offered_to_person(&state.identity_store, profile, std::slice::from_ref(origin)).unwrap_or_default();
    let of_account = listed.iter().find(|l| super::browser_signin_offer::same_account(&l.user, username));
    let row = of_account.and_then(|l| state.identity_store.vault_get(&l.entry).ok().flatten());
    // With no sign-in of the account saved, the line stands on its own.
    let (entry_id, label) = row.map_or_else(|| (String::new(), format!("your password on {origin}")), |row| (row.id, row.label));
    let actor = crate::backend::vault::PERSON;
    let l = Line { entry_id: &entry_id, label: &label, actor, action: NOT_ASKED, target: origin, outcome: "not kept", reason: "" };
    crate::backend::vault::record_line(&state.identity_store, l);
    super::vault_handlers::publish(state);
}

/// Activity says the change saved in `entry` was never shown to the person.
pub(crate) fn saved_unseen(state: &AppState, entry: &str, origin: &str) {
    let Some(row) = state.identity_store.vault_get(entry).ok().flatten() else { return };
    let actor = crate::backend::vault::PERSON;
    let l = Line { entry_id: &row.id, label: &row.label, actor, action: NOT_SHOWN, target: origin, outcome: "kept", reason: "" };
    crate::backend::vault::record_line(&state.identity_store, l);
    super::vault_handlers::publish(state);
}

/// One question about a password change of an account is up at a time: those before `newer` go, in any pane. So do the
/// sign-ins that wait from before `at`: when the change was sent, or now for one the site took.
fn one_question(state: &AppState, newer: &Waiting, username: &str, at: Instant) {
    let account = (newer.profile.clone(), newer.origin.clone(), username.to_string());
    super::browser_signin_offer::drop_change_questions(state, &account.0, &account.1, username, &newer.password, at);
    withdraw(state, &account.0, &account.1, username);
    let_go(state, &account, &newer.password);
}

/// Takes down the Vault questions about a password an agent typed for `username` on `origin`.
fn withdraw(state: &AppState, profile: &str, origin: &str, username: &str) {
    let gone: Vec<String> = {
        let mut asking = ASKING.lock();
        let keys: Vec<Account> = asking.keys().filter(|k| same_as(k, profile, origin, username)).cloned().collect();
        keys.iter().filter_map(|k| asking.remove(k)).map(|(id, _)| id).collect()
    };
    if gone.is_empty() {
        return;
    }
    for id in gone {
        uses::uses().forget(&id);
    }
    super::vault_handlers::publish(state);
}

/// Takes down the question `id`, if it is still the one up for `site`. Whether it was.
fn withdraw_one(state: &AppState, site: &Account, id: &str) -> bool {
    if !settle(site, id) {
        return false;
    }
    uses::uses().forget(id);
    super::vault_handlers::publish(state);
    true
}

/// Whether the question `id` is still the one up for `site`; it is not up any more then.
fn settle(site: &Account, id: &str) -> bool {
    let mut asking = ASKING.lock();
    let current = asking.get(site).is_some_and(|(i, _)| i == id);
    if current {
        asking.remove(site);
    }
    current
}

/// The site did not clearly take a password `agent` typed: nobody is asked to keep it, and the Activity of the sign-in
/// it would have changed says so.
fn untold(state: &AppState, profile: &str, origin: &str, username: &str, agent: &str) {
    let space = Space { profile: profile.to_string(), origin: origin.to_string(), realm: String::new(), proxy: false };
    match changes::saved_login(&state.identity_store, &space, username, agent) {
        Ok(row) => {
            let l = Line { entry_id: &row.id, label: &row.label, actor: agent, action: UNTOLD, target: origin, outcome: "not kept", reason: "" };
            crate::backend::vault::record_line(&state.identity_store, l);
            super::vault_handlers::publish(state);
        }
        Err(e) => tracing::info!(agent = %agent, error = %e, "[change] an agent's own change was not kept"),
    }
}

/// For the app window only: the account each waiting question about a typed password is about, by its request's id.
pub(crate) fn asked_accounts() -> HashMap<String, String> {
    ACCOUNTS.lock().clone()
}

/// A password `agent` typed into a change form itself: the person is asked, as before one is made for an agent, and only
/// a yes keeps it, in the agent's name. A sign-in the agent may not use is left alone. The question's id.
fn ask_agent(state: &AppState, block_id: &str, origin: &str, username: Zeroizing<String>, password: Zeroizing<String>, agent: String) -> Option<String> {
    let profile = super::browser_signin_offer::profile_of(state, block_id)?;
    let (state, block_id, origin) = (state.clone(), block_id.to_string(), origin.to_string());
    let agent_pane = state.reactive_handler.get_agent(&agent).map(|a| a.block_id).unwrap_or_default();
    // No words of the agent's: it asked for nothing. It typed the password itself and the site has it.
    let mut request = use_request(&agent, agent_pane.clone(), &origin, "");
    request.agent_typed = true;
    let (site, id) = ((profile.clone(), origin.clone(), username.to_string()), request.id.clone());
    let card_in = if agent_pane.is_empty() { block_id.clone() } else { agent_pane.clone() };
    ASKING.lock().insert(site.clone(), (id.clone(), card_in));
    let asked = id.clone();
    tokio::spawn(async move {
        let space = Space { profile, origin: origin.clone(), realm: String::new(), proxy: false };
        let row = match changes::saved_login(&state.identity_store, &space, &username, &agent) {
            Ok(row) => row,
            Err(e) => {
                settle(&site, &id);
                return tracing::info!(agent = %agent, error = %e, "[change] an agent's own change was not kept");
            }
        };
        // Taken down before it was asked.
        if !ASKING.lock().get(&site).is_some_and(|(i, _)| *i == id) {
            return;
        }
        let headline = format!("{agent} changed your password on {origin}, save the new one");
        // There before the question is, so the list read for it has it.
        ACCOUNTS.lock().insert(id.clone(), signins::fields_of(&row).get("username").cloned().unwrap_or_default());
        let (ended, _) = super::vault_ask::ask(&state, &block_id, request, ANSWER_WAIT, &headline).await;
        ACCOUNTS.lock().remove(&id);
        // Taken down for a newer change or a form that came back: this one has no answer to record.
        if !settle(&site, &id) {
            return;
        }
        if !matches!(ended, Ended::Once) {
            let l = Line { entry_id: &row.id, label: &row.label, actor: &agent, action: ASKED, target: &origin, outcome: ended.outcome(), reason: "" };
            crate::backend::vault::record_line(&state.identity_store, l);
        } else if let Err(e) = changes::keep_typed(&state.identity_store, &row, &origin, &password, &agent) {
            tracing::warn!(error = %e, "[change] couldn't keep the password an agent typed");
        }
        super::vault_handlers::publish(&state);
    });
    Some(asked)
}

/// Pane `block_id`'s page closed or another change starts: what was sent before is not what comes next.
pub(crate) fn forget(block_id: &str) {
    SENT.lock().remove(block_id);
    LEFT.lock().remove(block_id);
}

/// Puts the change pane `block_id` still holds past its watch, as time would.
#[cfg(test)]
pub(crate) fn end_watch(block_id: &str) {
    if let Some(w) = LEFT.lock().get_mut(block_id) {
        w.at = Instant::now().checked_sub(TAKE_BACK_FOR + Duration::from_secs(1)).expect("the machine has been up that long");
    }
}
