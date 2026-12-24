// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Use a strong password" on a sign-up form
//! (SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §6).
//!
//! When the person focuses a field for a new password in a pane's page, the
//! host says so (`credential.Signup`, with the field's `passwordrules`,
//! `minlength` and `maxlength` and the user name typed so far); srv offers it in
//! the block meta [`SIGNUP_META_KEY`] (the frame's origin only), and the pane's
//! key button gets "Use a strong password (saved to the Vault)" in its menu,
//! marked operator-only. Choosing it sends `browser.signup_password`, which only
//! the window may: srv generates a password under the field's rules, keeps it
//! as a `login` entry tagged unconfirmed **before** anything is typed, so the
//! value exists only in the Vault when the site first sees it, then has the host
//! set it into the new-password field and its confirm field.
//!
//! A form sent with it (`credential.SignupSent`) waits for the site to take it, as a
//! password change does (`browser_change`): the form posted itself and the document
//! that answers has no field for a new password and no error status ([`landed`]), or
//! a page that sends by script takes the form down and it stays down
//! ([`form_gone`]; drawn again while still watched, [`form_back`] takes it back).
//! srv then records the user name sent and drops the tag. A form never sent leaves
//! the entry unconfirmed in the Vault; one that stays or comes back, and an outcome
//! that can't be told, leave it so too and the pane asks the person whether to keep
//! the password. Choosing it again
//! for the same user name (the site refused the password) replaces the unconfirmed
//! value, the refused one kept as a version; another user name is another account,
//! with an entry of its own.
//! A sign-up sent with a password the person typed is offered "Save to Vault?"
//! like a sign-in.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::backend::vault::generate::{self, RulesRequest};
use crate::backend::vault::setting_key::AGENTMUX;
use crate::backend::vault::signins::Space;
use crate::backend::vault::{signups, PERSON};

use super::AppState;

/// The block meta key the pane reads the offer from.
pub(crate) const SIGNUP_META_KEY: &str = "browser:signup";
/// How long a sent form can still confirm the password made for it.
const CONFIRM_WITHIN: Duration = Duration::from_secs(30 * 60);
const HOST_WAIT: Duration = Duration::from_secs(20);

/// The new-password field a pane's page last had the focus in: its frame's
/// origin, the token the listener marked it with, and what the page says a
/// password there may be.
#[derive(Debug, Clone, Default)]
pub(crate) struct Field {
    pub origin: String,
    /// Only this field is filled: `data-agentmux-signup` holds it.
    pub field: String,
    pub username: String,
    pub passwordrules: Option<String>,
    pub minlength: Option<usize>,
    pub maxlength: Option<usize>,
}

/// The entry last made for a pane's sign-up, until the form is sent with it.
#[derive(Debug, Clone)]
struct Made {
    origin: String,
    username: String,
    entry: String,
    at: Instant,
}

/// A form sent with a password made here, waiting for the site to take it. Held
/// in memory only, as a sign-in waiting to be offered is.
struct Waiting {
    entry: String,
    origin: String,
    username: Zeroizing<String>,
    password: Zeroizing<String>,
    at: Instant,
    /// The page's own form is sending it: the document that answers says what came of it.
    posted: bool,
}

/// How long a sign-up sent by the page's script is waited on before the person is asked.
const ASK_AFTER: Duration = Duration::from_secs(60);
/// How long a form that posted itself is waited on: the site's answer can be slow.
const POSTED_ASK_AFTER: Duration = Duration::from_secs(5 * 60);
/// How long the page's listener watches a sent form: 60 s from the send, and a little over.
const WATCHED_FOR: Duration = Duration::from_secs(70);

static OFFERED: LazyLock<Mutex<HashMap<String, Field>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static SENT: LazyLock<Mutex<HashMap<String, Waiting>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Sign-ups confirmed because their form went, while it can still come back, by pane.
static LEFT: LazyLock<Mutex<HashMap<String, Waiting>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static MADE: LazyLock<Mutex<HashMap<String, Made>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The person focused a new-password field of `field.origin` in pane `block_id`.
/// Nothing is offered in Incognito, or on a page anyone on the network could
/// read or change.
pub(crate) fn focused(state: &AppState, block_id: &str, field: Field) {
    if !token(&field.field) || !super::browser_signin_fill::fillable(&field.origin) || super::browser_signin_offer::profile_of(state, block_id).is_none() {
        return;
    }
    let origin = field.origin.clone();
    let was = OFFERED.lock().insert(block_id.to_string(), field).map(|f| f.origin);
    if was.as_deref() != Some(origin.as_str()) {
        set_meta(state, block_id, json!({ "origin": origin }));
    }
}

/// A field token as the listener makes one: letters, digits and `-`, at most 64.
fn token(t: &str) -> bool {
    !t.is_empty() && t.len() <= 64 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Pane `block_id`'s main frame loaded a new page: its fields went with the old one.
pub(crate) fn navigated(state: &AppState, block_id: &str) {
    if OFFERED.lock().remove(block_id).is_some() {
        set_meta(state, block_id, Value::Null);
    }
}

/// Forget every pane's offer and clear the ones saved with panes. Called when
/// the host registers, as `browser_signin_fill::reset_lists` is; the page offers
/// again the next time the person focuses the field.
pub(crate) fn reset_offers(state: &AppState) {
    OFFERED.lock().clear();
    super::browser_signin_offer::clear_stale(state, SIGNUP_META_KEY, &BTreeSet::new(), "[signup]");
}

fn set_meta(state: &AppState, block_id: &str, value: Value) {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(SIGNUP_META_KEY.to_string(), value);
    if let Err(e) = super::http_shell::broadcast_meta_update(state, block_id, &meta) {
        tracing::warn!(error = %e, "[signup] couldn't show the pane's offer");
    }
}

/// A password for `field`: under its `passwordrules`, else its `minlength` and
/// `maxlength`, else the defaults, clipped to `maxlength`. Rules that can't be
/// read are dropped (the length limits still hold); rules that can are the
/// site's, so when they leave no strong password, or contradict each other,
/// none is made rather than one the site would refuse. `minlength` is a floor,
/// never clipped: a field whose most allowed is shorter gets no password.
pub(crate) fn new_password(field: &Field) -> Result<Zeroizing<String>, String> {
    let length = field.minlength.filter(|n| *n > generate::DEFAULT_LENGTH).map(|n| n.min(generate::MAX_LENGTH));
    let passwordrules = field.passwordrules.clone().filter(|r| !r.trim().is_empty() && generate::readable(r));
    let rules = generate::rules(&RulesRequest { passwordrules, length, words: None, maxlength: field.maxlength })
        .map_err(|e| format!("this field's rules leave no strong password, so none was made: {e}"))?;
    if let Some(min) = field.minlength.filter(|n| *n > rules.length) {
        return Err(format!("this field asks for at least {min} characters but takes at most {}, so no password was made", rules.length));
    }
    generate::generate(&rules)
}

/// The person chose "Use a strong password" in pane `block_id`: make one, keep
/// it in the Vault, then set it into the page. Gives the site.
pub(crate) async fn make(state: &AppState, block_id: &str) -> Result<String, String> {
    make_picked(state, block_id, false).await
}

/// [`make`], for a pick made with the keyboard: `keep_focus` when it was Tab, which moved focus on before the
/// fill ran, so the host gives focus back to where it went once the fields are filled.
pub(crate) async fn make_picked(state: &AppState, block_id: &str, keep_focus: bool) -> Result<String, String> {
    let profile = super::browser_signin_offer::profile_of(state, block_id).ok_or("this tab keeps no sign-ins (Incognito)")?;
    let field = OFFERED.lock().get(block_id).cloned().ok_or("the page has no field for a new password now")?;
    make_for(state, block_id, field, profile, PERSON, "", None, keep_focus).await.map(|(origin, _)| origin)
}

/// Make a password for `field` of pane `block_id`, keep it in the Vault under
/// `profile` (with `extra` as one more tag; `reason` is the agent's, kept with the Activity line) before anything is typed, then set
/// it into the page, as `actor`'s doing. Gives the site and the entry; never
/// the value. A password made earlier for this pane and site, still unconfirmed,
/// is replaced (the site refused it), the refused one kept as a version.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn make_for(state: &AppState, block_id: &str, field: Field, profile: String, actor: &str, reason: &str, extra: Option<&'static str>, keep_focus: bool) -> Result<(String, String), String> {
    let username = field.username.clone();
    // A question about the password this one replaces is moot.
    super::browser_signin_offer::drop_sign_up_question(state, block_id);
    let earlier = MADE.lock().get(block_id).filter(|m| m.origin == field.origin && m.username == username && m.at.elapsed() < CONFIRM_WITHIN).map(|m| m.entry.clone());
    let password = new_password(&field)?;
    let (origin, field_token) = (field.origin.clone(), field.field.clone());
    let space = Space { profile, origin: origin.clone(), realm: String::new(), proxy: false };
    let (store, value, who) = (state.identity_store.clone(), password.clone(), actor.to_string());
    let (entry, label) = tokio::task::spawn_blocking(move || {
        if let Some(id) = earlier {
            if let Some(label) = signups::replace_by(&store, &id, &value, &who)? {
                return Ok((id, label));
            }
        }
        signups::create_by(&store, &space, &field.username, &value, extra, &who)
    })
    .await
    .map_err(|e| e.to_string())??;
    MADE.lock().insert(block_id.to_string(), Made { origin: origin.clone(), username, entry: entry.clone(), at: Instant::now() });
    super::vault_handlers::publish(state);
    let body = json!({ "block_id": block_id, "origin": origin, "field": field_token, "password": password.as_str(), "keep_focus": keep_focus });
    let filled = super::ui_handlers::proxy_value(state, "signup_fill", body, HOST_WAIT).await;
    drop(password);
    let outcome = if filled.is_ok() { "done" } else { "failed" };
    let line = crate::backend::vault::Line { entry_id: &entry, label: &label, actor, action: "filled on sign-up", target: &origin, outcome, reason };
    crate::backend::vault::record_line(&state.identity_store, line);
    filled.map_err(|(_, e)| format!("the password is saved in the Vault as {label}, but wasn't filled: {e}"))?;
    Ok((origin, entry))
}

/// A sign-up form of `origin` was sent in pane `block_id`. A password made for
/// that site and profile, sent as made, waits for the site to take the form
/// ([`landed`], [`form_gone`]), however long ago it was made and across an srv restart (found
/// in the Vault, not in `MADE`); any other password is the person's own, offered
/// "Save to Vault?" as a sign-in is. Never logged.
pub(crate) fn sent(state: &AppState, block_id: &str, origin: &str, username: Zeroizing<String>, password: Zeroizing<String>) {
    // What was sent before is not what the next page answers, nor what there is to ask about.
    forget(block_id);
    super::browser_signin_offer::drop_sign_up_question(state, block_id);
    if let Some(profile) = super::browser_signin_offer::profile_of(state, block_id) {
        let space = Space { profile, origin: origin.to_string(), realm: String::new(), proxy: false };
        match signups::made_with(&state.identity_store, &space, &password) {
            Ok(Some(entry)) => {
                super::browser_change::forget(block_id);
                // From here the entry says it was sent, so it is not lost if nothing says what came of it.
                match signups::mark_sent(&state.identity_store, &entry, &username, &password) {
                    Ok(_) => super::vault_handlers::publish(state),
                    Err(e) => tracing::warn!(error = %e, "[signup] couldn't mark the sign-up's password as sent"),
                }
                let origin = origin.to_string();
                hold(state, block_id, Waiting { entry, origin, username, password, at: Instant::now(), posted: false });
                return;
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "[signup] couldn't look for the sign-up's password"),
        }
    } else {
        // An Incognito tab keeps no sign-ins, so nothing is confirmed here. The form has gone all the same: the next
        // password made in this pane is another account's.
        let mut made = MADE.lock();
        if made.get(block_id).is_some_and(|m| m.origin == origin) {
            made.remove(block_id);
        }
    }
    super::browser_signin_offer::offer(state, block_id, origin, username, Some(password));
}

/// Keep what pane `block_id` just sent until its page answers, or the person is asked.
fn hold(state: &AppState, block_id: &str, sent: Waiting) {
    // A retry under the name sent replaces this entry; another name is another account.
    if !sent.username.is_empty() {
        if let Some(made) = MADE.lock().get_mut(block_id).filter(|m| m.entry == sent.entry) {
            made.username = sent.username.to_string();
        }
    }
    let at = sent.at;
    SENT.lock().insert(block_id.to_string(), sent);
    ask_later(state.clone(), block_id.to_string(), at);
}

/// Asks the person about the sign-up sent at `at` in pane `block_id`, if nothing has said what came of it in time.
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

/// What came of the sign-up pane `block_id` sent can't be told any more: ask the person.
pub(crate) fn give_up(state: &AppState, block_id: &str) {
    let waiting = SENT.lock().remove(block_id);
    if let Some(sent) = waiting {
        ask(state, block_id, sent);
    }
}

/// The entry stays unconfirmed, and the pane asks whether to keep the password that was sent.
fn ask(state: &AppState, block_id: &str, sent: Waiting) {
    super::browser_signin_offer::ask_sign_up(state, block_id, &sent.origin, sent.username, sent.password, sent.entry);
}

/// Pane `block_id` sent something else: a sign-up it sent before is not what comes next.
pub(crate) fn forget(block_id: &str) {
    SENT.lock().remove(block_id);
    LEFT.lock().remove(block_id);
}

/// Pane `block_id`'s form is posting the sign-up it was just sent with.
pub(crate) fn posted(block_id: &str) {
    if let Some(w) = SENT.lock().get_mut(block_id) {
        w.posted = true;
    }
}

/// The sign-up form left pane `block_id`'s document and stayed gone. A form that is posting itself may only be hidden
/// while it waits: its answer says ([`landed`]).
pub(crate) fn form_gone(state: &AppState, block_id: &str) {
    let gone = {
        let mut waiting = SENT.lock();
        match waiting.get(block_id) {
            Some(w) if !w.posted && w.at.elapsed() <= WATCHED_FOR => waiting.remove(block_id),
            _ => None,
        }
    };
    let Some(sent) = gone else { return };
    if confirm(state, &sent) {
        keep_for_return(block_id.to_string(), sent);
    }
}

/// Holds `sent` for as long as its form can still come back, and no longer: it carries the password.
fn keep_for_return(block_id: String, sent: Waiting) {
    let at = sent.at;
    LEFT.lock().insert(block_id.clone(), sent);
    tokio::spawn(async move {
        tokio::time::sleep(WATCHED_FOR.saturating_sub(at.elapsed())).await;
        let mut left = LEFT.lock();
        if left.get(&block_id).is_some_and(|w| w.at == at) {
            left.remove(&block_id);
        }
    });
}

/// The sign-up form that had left pane `block_id`'s document is there again: the site did not take it, or it can't be
/// told. The entry is unconfirmed again.
pub(crate) fn form_back(state: &AppState, block_id: &str) {
    let Some(sent) = LEFT.lock().remove(block_id).filter(|w| w.at.elapsed() <= WATCHED_FOR) else { return };
    match signups::unconfirm(&state.identity_store, &sent.entry, &sent.password) {
        Ok(true) => {
            super::vault_handlers::publish(state);
            ask(state, block_id, sent);
        }
        // Written since: whoever wrote it has the newer word.
        Ok(false) => {}
        Err(e) => tracing::warn!(error = %e, "[signup] couldn't take back a sign-up's confirmation"),
    }
}

/// Pane `block_id` has a new document after a sign-up was sent: `form` if it shows a field for a new password, `ok`
/// unless the site answered with an error. It is the site's answer only when the form posted itself.
pub(crate) fn landed(state: &AppState, block_id: &str, form: bool, ok: bool) {
    let Some(sent) = SENT.lock().remove(block_id) else { return };
    if sent.posted && ok && !form {
        confirm(state, &sent);
    } else {
        ask(state, block_id, sent);
    }
}

/// The site took the sign-up: the entry records the user name sent and loses its tag. Only while it still holds the
/// password that was sent; true if it did.
fn confirm(state: &AppState, sent: &Waiting) -> bool {
    match signups::confirm_by(&state.identity_store, &sent.entry, &sent.username, &sent.password, AGENTMUX) {
        Ok(true) => {
            super::vault_handlers::publish(state);
            true
        }
        Ok(false) => false,
        Err(e) => {
            tracing::warn!(error = %e, "[signup] couldn't confirm the sign-up's password");
            false
        }
    }
}

/// `browser.signup_password`, from the window only: an agent can't make the
/// person's password for them through the pane's menu.
pub(crate) fn register(engine: &std::sync::Arc<crate::backend::rpc::engine::WshRpcEngine>, state: &AppState) {
    use crate::backend::rpc_types::{CommandBrowserSignupPasswordData, COMMAND_BROWSER_SIGNUP_PASSWORD};
    let st = state.clone();
    engine.register_typed(COMMAND_BROWSER_SIGNUP_PASSWORD, move |req: CommandBrowserSignupPasswordData, ctx| {
        let state = st.clone();
        async move {
            ctx.operator_only("only the person chooses to make a password for a sign-up")?;
            super::browser_signin_list::close(&state, &req.block_id);
            make(&state, &req.block_id).await.map(|_| ())
        }
    });
}

#[cfg(test)]
#[path = "browser_signup_tests.rs"]
mod tests;
