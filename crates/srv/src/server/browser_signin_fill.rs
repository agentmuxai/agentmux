// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Filling a saved sign-in by the person's own choice
//! (SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §5.3).
//!
//! When a frame of a pane shows a sign-in form, the host says so
//! (`credential.Form`); srv lists the `login` entries the tab's profile holds for
//! exactly that frame's origin in the block meta [`SIGNINS_META_KEY`] (entry id,
//! origin, masked user name: never a password). The pane shows a key button with
//! their number, which opens a menu marked operator-only, so no agent's `UI`
//! click reaches its items: the person choosing "Sign in as al***" is their
//! approval. That sends `browser.signin_fill`, which only the window may, and
//! srv hands the host the user name and password to type into that frame.
//!
//! Only `https`, or `http` on this computer: a sign-in is never typed into a
//! page anyone on the network could read or change.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{json, Value};

use crate::backend::vault::signins;

use super::AppState;

/// The block meta key the pane reads its saved sign-ins from.
pub(crate) const SIGNINS_META_KEY: &str = "browser:signins";
const HOST_WAIT: Duration = Duration::from_secs(60);

/// The frame origins each pane's page showed a sign-in form for.
static FORMS: LazyLock<Mutex<HashMap<String, BTreeSet<String>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Whether a sign-in may be typed into a page of `origin`: `https`, or `http` on this computer.
pub(crate) fn fillable(origin: &str) -> bool {
    if origin.starts_with("https://") {
        return true;
    }
    let Some(host) = origin.strip_prefix("http://") else { return false };
    let host = host.rsplit_once(':').map_or(host, |(h, port)| if port.chars().all(|c| c.is_ascii_digit()) { h } else { host });
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// A frame of pane `block_id` of `origin` shows a sign-in form.
pub(crate) fn form(state: &AppState, block_id: &str, origin: &str) {
    if !fillable(origin) {
        return;
    }
    super::browser_signin_offer::form_shown(state, block_id, origin);
    let added = FORMS.lock().entry(block_id.to_string()).or_default().insert(origin.to_string());
    if added {
        publish(state, block_id);
    }
}

/// Forget every pane's forms and clear the lists saved with them. Called when
/// the host registers: after srv restarts the forms are gone while a list saved
/// with a pane stays, and after the host restarts its pages are new and it no
/// longer knows to say they navigated. The host then tells srv again of every
/// form its pages still show (`signin_notice::resend_forms`).
pub(crate) fn reset_lists(state: &AppState) {
    reset_in(state, &FORMS);
}

/// [`reset_lists`] on a given table of forms, so a test can clear its own
/// without taking down the forms of tests running beside it.
fn reset_in(state: &AppState, forms: &Mutex<HashMap<String, BTreeSet<String>>>) {
    forms.lock().clear();
    super::browser_signin_offer::clear_stale(state, SIGNINS_META_KEY, &BTreeSet::new(), "[signin-fill]");
}

/// Pane `block_id`'s main frame loaded a new page: its forms went with the old one.
pub(crate) fn navigated(state: &AppState, block_id: &str) {
    if FORMS.lock().remove(block_id).is_some() {
        set_meta(state, block_id, Value::Null);
    }
}

/// The frame origins pane `block_id`'s page shows a sign-in form for now.
pub(crate) fn form_origins(block_id: &str) -> Vec<String> {
    FORMS.lock().get(block_id).map(|o| o.iter().cloned().collect()).unwrap_or_default()
}

/// The saved sign-ins pane `block_id`'s page can take, as the pane lists them.
fn listed(state: &AppState, block_id: &str) -> Vec<Value> {
    let origins = form_origins(block_id);
    let Some(profile) = super::browser_signin_offer::profile_of(state, block_id) else { return Vec::new() };
    match signins::offered_to_person(&state.identity_store, &profile, &origins) {
        Ok(found) => found
            .into_iter()
            .map(|l| {
                let mut row = json!({ "entry": l.entry, "origin": l.origin, "user": signins::mask(&l.user) });
                if l.unconfirmed {
                    row["unconfirmed"] = json!(true);
                }
                row
            })
            .collect(),
        Err(e) => {
            tracing::warn!(error = %e, "[signin-fill] couldn't read the saved sign-ins");
            Vec::new()
        }
    }
}

/// Show pane `block_id` the saved sign-ins its page can take (none: no button).
pub(crate) fn publish(state: &AppState, block_id: &str) {
    if !FORMS.lock().contains_key(block_id) {
        return;
    }
    let list = listed(state, block_id);
    set_meta(state, block_id, if list.is_empty() { Value::Null } else { Value::Array(list) });
}

/// The Vault changed (an entry saved, edited, moved or deleted): refresh the list
/// of every pane whose page shows a sign-in form, so a sign-in saved while the
/// page is open can be used and a deleted one goes from the menu. Panes whose
/// list didn't change aren't written.
pub(crate) fn refresh_all(state: &AppState) {
    let panes: Vec<String> = FORMS.lock().keys().cloned().collect();
    for block_id in panes {
        let list = listed(state, &block_id);
        let value = if list.is_empty() { Value::Null } else { Value::Array(list) };
        let current = state
            .mstore
            .get::<crate::backend::obj::Block>(&block_id)
            .ok()
            .flatten()
            .and_then(|b| b.meta.get(SIGNINS_META_KEY).cloned())
            .unwrap_or(Value::Null);
        if current != value {
            set_meta(state, &block_id, value);
        }
    }
}

fn set_meta(state: &AppState, block_id: &str, value: Value) {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(SIGNINS_META_KEY.to_string(), value);
    if let Err(e) = super::http_shell::broadcast_meta_update(state, block_id, &meta) {
        tracing::warn!(error = %e, "[signin-fill] couldn't show the pane's saved sign-ins");
    }
}

/// The person chose entry `entry` from pane `block_id`'s "Sign in as" menu: type
/// it into the page, if the page still shows a form for the site it is saved for.
pub(crate) async fn fill(state: &AppState, block_id: &str, entry: &str) -> Result<(), String> {
    fill_picked(state, block_id, entry, false).await
}

/// [`fill`], for a pick made with the keyboard: `keep_focus` when it was Tab, which moved focus on before the
/// fill ran, so the host gives focus back to where it went once the fields are typed.
pub(crate) async fn fill_picked(state: &AppState, block_id: &str, entry: &str, keep_focus: bool) -> Result<(), String> {
    // A pick closes the pane's list, by click or by key.
    super::browser_signin_list::close(state, block_id);
    let profile = super::browser_signin_offer::profile_of(state, block_id).ok_or("this tab keeps no sign-ins (Incognito)")?;
    fill_as(state, block_id, entry, &profile, crate::backend::vault::PERSON, None, "", keep_focus).await.map(|_| ())
}

/// Type sign-in `entry` of `profile` into pane `block_id`'s page, if the page
/// still shows a form for the site it is saved for, and record it as `actor`'s.
/// Gives the site and whether a user name field was filled; never a value.
/// `shown`: for an agent's sign-in, the entry's `created_at`, site and `updated_at` the
/// person approved. Nothing is typed if the entry was made again with its id, or
/// edited (its site, or who it is shared with, included), while they were asked.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn fill_as(state: &AppState, block_id: &str, entry: &str, profile: &str, actor: &str, shown: Option<(i64, String, i64)>, reason: &str, keep_focus: bool) -> Result<(String, bool), String> {
    fill_detail(state, block_id, entry, profile, actor, shown, reason, keep_focus, None).await.map(|(site, filled, _, _)| (site, filled)).map_err(|(e, _)| e)
}

/// [`fill_as`], and when it fails, whether it is known that nothing was typed: a refusal before the host was asked, or the
/// host's own answer that no field took the password. A lost answer, or a page that had the password and refused it, is
/// not known (`false`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn fill_detail(state: &AppState, block_id: &str, entry: &str, profile: &str, actor: &str, shown: Option<(i64, String, i64)>, reason: &str, keep_focus: bool, field: Option<&str>) -> Result<(String, bool, Vec<String>, Option<String>), (String, bool)> {
    let origins = form_origins(block_id);
    // An agent's sign-in is limited to the Vaults it may use, and in its own profile's tab to the logins shared with it.
    let own = shown.is_some().then(|| super::browser_signin::own_uid(state, actor, profile)).flatten();
    let agent = shown.is_some().then(|| actor.to_string());
    let (store, id, profile) = (state.identity_store.clone(), entry.to_string(), profile.to_string());
    let (origin, username, password, label) = tokio::task::spawn_blocking(move || {
        let who = agent.as_deref().map(|a| (a, own.as_deref()));
        let Some((created, site, updated)) = shown else {
            return signins::for_fill(&store, &id, &profile, &origins, who);
        };
        if store.vault_get(&id).map_err(|e| e.to_string())?.map(|r| (r.created_at, r.updated_at)) != Some((created, updated)) {
            return Err("the sign-in was deleted, replaced or changed while the person was asked, so nothing was typed".to_string());
        }
        let found = signins::for_fill(&store, &id, &profile, &origins, who)?;
        if found.0 != site {
            return Err(format!("the sign-in's site was changed from {site} while the person was asked, so nothing was typed"));
        }
        Ok(found)
    })
    .await
    .map_err(|e| (e.to_string(), true))?
    .map_err(|e| (e, true))?;
    if !fillable(&origin) {
        return Err((format!("{origin} isn't https, so the sign-in wasn't typed"), true));
    }
    let mut body = json!({ "block_id": block_id, "origin": origin, "username": &username, "password": password.as_str(), "keep_focus": keep_focus });
    if let Some(field) = field {
        body["field"] = json!(field);
    }
    let typed = super::ui_handlers::proxy_value(state, "signin_fill", body, HOST_WAIT).await;
    drop(password);
    // A password the page had and refused is not a failure to type it.
    let refused_after_typing = typed.as_ref().ok().filter(|v| v.get("typed").and_then(Value::as_bool) == Some(true) && v.get("filled").and_then(Value::as_bool) == Some(false)).and_then(|v| v.get("note").and_then(Value::as_str)).map(str::to_string);
    let outcome = if typed.is_ok() && refused_after_typing.is_none() { "done" } else { "failed" };
    let line = crate::backend::vault::Line { entry_id: entry, label: &label, actor, action: signins::SIGNED_IN, target: &origin, outcome, reason };
    // An agent's step leaves the pane's picture in the history; the person's own pick does not.
    if actor == crate::backend::vault::PERSON {
        crate::backend::vault::record_line(&state.identity_store, line);
    } else {
        super::browser_signin_shot::record_with_shot(state, block_id, line).await;
    }
    if let Some(note) = refused_after_typing {
        return Err((note, false));
    }
    if typed.is_ok() {
        if let Err(e) = state.identity_store.vault_touch(entry, agentmux_common::time::now_ms()) {
            tracing::warn!(error = %e, "[signin-fill] couldn't note the sign-in's use");
        }
        super::vault_handlers::publish(state);
    }
    let typed = typed.map_err(|(code, e)| (e, code == axum::http::StatusCode::BAD_REQUEST))?;
    let page_accounts: Vec<String> = typed
        .get("page_accounts")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).take(4).collect())
        .unwrap_or_default();
    let warning = account_warning(&username, &page_accounts);
    Ok((origin, typed.get("username_filled").and_then(Value::as_bool).unwrap_or(false), page_accounts, warning))
}

/// When the page shows an account the Vault entry is not for: the entry's
/// user name is an address, the page shows addresses, and none of them is
/// it. The warning names only what the page showed (never the entry's user
/// name, which is not the agent's to learn here). A user name that is not
/// an address can never be told apart this way, and says nothing.
pub(crate) fn account_warning(username: &str, page_accounts: &[String]) -> Option<String> {
    if !username.contains('@') || page_accounts.is_empty() {
        return None;
    }
    if page_accounts.iter().any(|a| a.eq_ignore_ascii_case(username)) {
        return None;
    }
    Some(format!(
        "the page shows the account{} {}, which is not the account of the Vault sign-in just typed: submitting may sign in as that account instead. Take a snapshot and check which account the page is signing in as before submitting",
        if page_accounts.len() == 1 { "" } else { "s" },
        page_accounts.join(", ")
    ))
}

/// `browser.signin_fill`, from the window only: an agent's sign-in goes through
/// `Browser` `signin` and its approval window (B3), never this.
pub(crate) fn register(engine: &std::sync::Arc<crate::backend::rpc::engine::WshRpcEngine>, state: &AppState) {
    use crate::backend::rpc_types::{CommandBrowserSigninFillData, COMMAND_BROWSER_SIGNIN_FILL};
    let st = state.clone();
    engine.register_typed(COMMAND_BROWSER_SIGNIN_FILL, move |req: CommandBrowserSigninFillData, ctx| {
        let state = st.clone();
        async move {
            ctx.operator_only("only the person chooses a saved sign-in to fill")?;
            fill(&state, &req.block_id, &req.entry).await
        }
    });
}

#[cfg(test)]
#[path = "browser_signin_fill_tests.rs"]
mod tests;
