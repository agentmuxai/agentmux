// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The sites an agent limited its browser pane to with
//! `OpenBrowser({allowed_origins})`
//! (docs/specs/SPEC_BROWSER_PANE_ALLOWED_ORIGINS_2026_10_09.md).
//!
//! One list per chain of panes: the pane `OpenBrowser` opened (the root) and
//! every popup pane opened from it, or from those. Like the owner map, this
//! is srv's own record, kept in memory and in a file across a restart
//! (`browser_pane_records`): the block's `browser:allowed_origins`
//! meta key mirrors it for the pane's header, and clients can't write it. The
//! host keeps a copy of every member's list, pushed with the owned-pane set
//! (`browser_host_sync`), and stops navigations off it.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use agentmux_common::allowed_origins;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::{json, Value};

use crate::server::ui_handlers as ui;
use crate::server::AppState;

/// Block meta key mirroring a pane's list, for its header.
pub(crate) const ALLOWED_META_KEY: &str = "browser:allowed_origins";
/// Block meta key holding the sites a pane was opened with, so a retake brings them back apart from the ones added since.
pub(crate) const OPENED_META_KEY: &str = "browser:opened_origins";

#[derive(Default)]
struct Lists {
    /// Panes a stopped navigation's report found to have no list: the host's
    /// copy of one was behind (an early copy from the block's own meta, which
    /// outlives srv's in-memory record across a restart). Pushed to the host
    /// so it drops that copy; cleared when the pane is limited again or gone.
    unlimited: std::collections::HashSet<String>,
    /// Root pane → its chain's list (normal form, `allowed_origins::parse`).
    lists: HashMap<String, Vec<String>>,
    /// Root pane → the sites its chain was opened with. Nothing is added to it later, and an agent's own text goes
    /// into a secret field only on these.
    opened: HashMap<String, Vec<String>>,
    /// Every member pane, the root included → its root.
    members: HashMap<String, String>,
}

fn lists() -> &'static Mutex<Lists> {
    static L: OnceLock<Mutex<Lists>> = OnceLock::new();
    L.get_or_init(Default::default)
}

fn lock() -> std::sync::MutexGuard<'static, Lists> {
    lists().lock().unwrap_or_else(|p| p.into_inner())
}

/// Limit `root` (a pane `OpenBrowser` just opened) to `list`.
pub(crate) fn set(root: &str, list: Vec<String>) {
    set_with(root, list.clone(), list);
}

/// Limit `root` to `list`, of which `opened` are the sites it was opened with.
fn set_with(root: &str, list: Vec<String>, opened: Vec<String>) {
    let mut l = lock();
    l.unlimited.remove(root);
    l.opened.insert(root.to_string(), opened);
    l.lists.insert(root.to_string(), list);
    l.members.insert(root.to_string(), root.to_string());
    drop(l);
    crate::server::browser_owner::changed().notify_one();
}

/// `pane`, a popup pane `opener` just opened, joins `opener`'s chain, if it
/// has a list. Returns the list it now shares.
pub(crate) fn join(pane: &str, opener: &str) -> Option<Vec<String>> {
    let mut l = lock();
    let root = l.members.get(opener)?.clone();
    let list = l.lists.get(&root)?.clone();
    l.members.insert(pane.to_string(), root);
    drop(l);
    crate::server::browser_owner::changed().notify_one();
    Some(list)
}

/// Put back `pane`'s place in the chain of `root` and the chain's `list`, as `browser_pane_records`
/// kept them across a restart. A chain that is already there keeps its list.
pub(crate) fn restore(pane: &str, root: &str, list: Vec<String>, opened: Vec<String>) {
    let mut l = lock();
    l.lists.entry(root.to_string()).or_insert(list);
    l.opened.entry(root.to_string()).or_insert(opened);
    l.members.insert(pane.to_string(), root.to_string());
    drop(l);
    crate::server::browser_owner::changed().notify_one();
}

/// Panes' chain roots, or chains' sites, in a stable order.
type Sorted<T> = std::collections::BTreeMap<String, T>;

/// Every limited pane's chain root, each chain's list, and the sites each was opened with, for `browser_pane_records`.
pub(crate) fn chains() -> (Sorted<String>, Sorted<Vec<String>>, Sorted<Vec<String>>) {
    let l = lock();
    let sorted = |of: &HashMap<String, Vec<String>>| -> Sorted<Vec<String>> { of.iter().map(|(r, list)| (r.clone(), list.clone())).collect() };
    (l.members.iter().map(|(p, r)| (p.clone(), r.clone())).collect(), sorted(&l.lists), sorted(&l.opened))
}

/// The sites `pane`'s chain was opened with, if it has a list.
pub(crate) fn opened_for(pane: &str) -> Option<Vec<String>> {
    let l = lock();
    let root = l.members.get(pane)?;
    l.opened.get(root).cloned()
}

/// `pane`'s list, if its chain has one.
pub(crate) fn list_for(pane: &str) -> Option<Vec<String>> {
    let l = lock();
    let root = l.members.get(pane)?;
    l.lists.get(root).cloned()
}

/// Add `origin` to `pane`'s chain's list: the person allowed it. Returns the
/// list after, and the chain's members, whose header shows it.
pub(crate) fn allow(pane: &str, origin: &str) -> Option<(Vec<String>, Vec<String>)> {
    let mut l = lock();
    let root = l.members.get(pane)?.clone();
    let list = l.lists.get_mut(&root)?;
    if !list.iter().any(|o| o == origin) {
        list.push(origin.to_string());
    }
    let list = list.clone();
    let members = l.members.iter().filter(|(_, r)| **r == root).map(|(m, _)| m.clone()).collect();
    drop(l);
    crate::server::browser_owner::changed().notify_one();
    Some((list, members))
}

/// Take `origin` off `pane`'s chain's list again: an addition that was made for a navigation that never went.
/// Returns the list after, and the chain's members, as `allow` does.
pub(crate) fn disallow(pane: &str, origin: &str) -> Option<(Vec<String>, Vec<String>)> {
    let mut l = lock();
    let root = l.members.get(pane)?.clone();
    let list = l.lists.get_mut(&root)?;
    list.retain(|o| o != origin);
    let list = list.clone();
    let members = l.members.iter().filter(|(_, r)| **r == root).map(|(m, _)| m.clone()).collect();
    drop(l);
    crate::server::browser_owner::changed().notify_one();
    Some((list, members))
}

/// `pane` was closed or taken over: it leaves its chain. The others keep the
/// list, even when `pane` was the root: a popup pane can outlive its opener
/// and still be the agent's, and must not lose its limit with it. The list
/// goes when its last pane does. Returns whether `pane` had a list.
pub(crate) fn drop_pane(pane: &str) -> bool {
    let mut l = lock();
    l.unlimited.remove(pane);
    let Some(root) = l.members.remove(pane) else { return false };
    if !l.members.values().any(|r| *r == root) {
        l.lists.remove(&root);
        l.opened.remove(&root);
    }
    drop(l);
    crate::server::browser_owner::changed().notify_one();
    true
}

/// `pane` leaves its chain for good, and any popup panes still in it keep the list it had: they stay one agent's, and a
/// new list for `pane` (another agent took it over, `take_control`) must not change what they may reach. [`drop_pane`]
/// leaves the list under the root's own name, which a new [`set`] on that pane would overwrite.
pub(crate) fn leave_chain(pane: &str) {
    let mut l = lock();
    l.unlimited.remove(pane);
    let old_root = l.members.remove(pane);
    let rest: Vec<String> = match &old_root {
        Some(root) => l.members.iter().filter(|(_, r)| *r == root).map(|(m, _)| m.clone()).collect(),
        None => l.members.iter().filter(|(_, r)| *r == pane).map(|(m, _)| m.clone()).collect(),
    };
    let root = old_root.unwrap_or_else(|| pane.to_string());
    if rest.is_empty() {
        l.lists.remove(&root);
        l.opened.remove(&root);
    } else if root == pane {
        // The chain is named after the pane: rename it, so the pane can start a list of its own.
        if let Some(list) = l.lists.remove(&root) {
            let renamed = format!("{pane}:{}", uuid::Uuid::new_v4());
            for m in rest {
                l.members.insert(m, renamed.clone());
            }
            if let Some(opened) = l.opened.remove(&root) {
                l.opened.insert(renamed.clone(), opened);
            }
            l.lists.insert(renamed, list);
        }
    }
    drop(l);
    crate::server::browser_owner::changed().notify_one();
}

/// Record that `pane` has no list although the host holds one for it.
fn confirm_unlimited(pane: &str) {
    lock().unlimited.insert(pane.to_string());
}

/// The panes srv has found the host holds a stale list for.
pub(crate) fn confirmed_unlimited() -> Vec<String> {
    lock().unlimited.iter().cloned().collect()
}

/// Every member pane's list, for the host.
pub(crate) fn snapshot() -> HashMap<String, Vec<String>> {
    let l = lock();
    l.members
        .iter()
        .filter_map(|(m, r)| l.lists.get(r).map(|list| (m.clone(), list.clone())))
        .collect()
}

/// Write `list` (or nothing) to each of `panes`' headers, with the sites each was opened with.
pub(crate) fn publish(state: &AppState, panes: &[String], list: Option<&[String]>) {
    let value = list.map(|l| json!(l)).unwrap_or(Value::Null);
    for pane in panes {
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert(ALLOWED_META_KEY.to_string(), value.clone());
        let opened = list.and_then(|_| opened_for(pane)).map(|o| json!(o)).unwrap_or(Value::Null);
        meta.insert(OPENED_META_KEY.to_string(), opened);
        if let Err(e) = crate::server::http_shell::broadcast_meta_update(state, pane, &meta) {
            tracing::debug!(pane = %pane, error = %e, "[browser-allowlist] pane header not updated");
        }
    }
}

/// Check `OpenBrowser`'s `allowed_origins`: `None` when not given, the list
/// in its normal form when it is, or why it can't be used.
pub(crate) fn list_for_open(entries: Option<&[String]>, url: &str) -> Result<Option<Vec<String>>, String> {
    let Some(entries) = entries else { return Ok(None) };
    let list = allowed_origins::parse_list(entries).map_err(|e| format!("allowed_origins: {e}"))?;
    if list.is_empty() {
        return Err("allowed_origins is empty: leave it out, or list the sites the pane may go to".to_string());
    }
    if !allowed_origins::allows(&list, url) {
        return Err(format!("url {url:?} isn't on allowed_origins ({})", list.join(", ")));
    }
    Ok(Some(list))
}

/// Mirror a new pane's list (if any) into the meta it's created with.
pub(crate) fn mirror(meta: &mut crate::backend::obj::MetaMapType, list: Option<&[String]>) {
    if let Some(list) = list {
        meta.insert(ALLOWED_META_KEY.to_string(), json!(list));
    }
}

/// Limit `pane`, which `OpenBrowser` just opened, to `list` if one was given,
/// and send it to the host at once, not on the next sync: the host must have
/// it before the pane's first navigation can leave it.
pub(crate) async fn limit_new_pane(state: &AppState, pane: &str, list: Option<Vec<String>>) {
    if let Some(list) = list {
        limit_pane(state, pane, list.clone(), list).await;
    }
}

/// `limit_new_pane` for a pane whose list has grown since it was opened with `opened`.
pub(crate) async fn limit_pane(state: &AppState, pane: &str, list: Vec<String>, opened: Vec<String>) {
    set_with(pane, list.clone(), opened);
    publish(state, &[pane.to_string()], Some(&list));
    crate::server::browser_host_sync::push(state).await;
}

/// Why a popup pane to `url` from `opener` isn't opened, if it isn't: the
/// host asks before offering one off the opener's list, and this checks again
/// from srv's own record.
pub(crate) fn refuse_popup(opener: &str, url: &str) -> Option<&'static str> {
    list_for(opener)
        .is_some_and(|l| !allowed_origins::allows(&l, url))
        .then_some("it isn't on the sites the pane that opened it is limited to")
}

/// `pane`, a popup pane that `join`ed its opener's chain (`list`) as soon as
/// it opened, once its ownership is settled: with an owner it shares the
/// chain's limit, in its header and on the host; with none (the opener was
/// taken over meanwhile) it leaves the chain. The host push waits until here,
/// so nothing yields between opening the pane and settling who owns it.
pub(crate) async fn settle_popup_pane(state: &AppState, pane: &str, list: Option<Vec<String>>, owned: bool) {
    let Some(list) = list else { return };
    if owned {
        publish(state, &[pane.to_string()], Some(&list));
    } else {
        drop_pane(pane);
        publish(state, &[pane.to_string()], None);
    }
    crate::server::browser_host_sync::push(state).await;
}

/// Why an agent's own `BrowserNavigate` of `pane` to `url` is refused, if it is: the pane is limited to
/// some sites and `url` isn't a web address at all, so there is no site to add. A web address off the
/// list is not refused: see `admit_agent_navigation`.
pub(crate) fn refuse_non_web_navigation(pane: &str, url: &str) -> Option<String> {
    let list = list_for(pane)?;
    if allowed_origins::allows(&list, url) || allowed_origins::target_origin(url).is_some() {
        return None;
    }
    Some(format!("{url:?} isn't a web address, so this pane (limited to {}) can't load it", list.join(", ")))
}

/// An agent's own `BrowserNavigate` of `pane` to a web address off the pane's sites goes ahead like a page's
/// link does (`went_ahead`): the site joins the pane's list before the host navigates, so the host lets it
/// through. Returns the site it added, for `settle_agent_navigation` to confirm once the navigation was sent,
/// or to take back if it was not. Nothing is refused and nobody is asked.
pub(crate) async fn admit_agent_navigation(state: &AppState, pane: &str, url: &str) -> Option<String> {
    let list = list_for(pane)?;
    if allowed_origins::allows(&list, url) {
        return None;
    }
    let origin = allowed_origins::target_origin(url)?;
    let (list, members) = allow(pane, &origin)?;
    publish(state, &members, Some(&list));
    crate::server::browser_host_sync::push(state).await;
    Some(origin)
}

/// The end of an agent's navigation that `admit_agent_navigation` let in: sent, the agent's next tool answer
/// says the site was added; not sent, the site is taken off the list again and nothing is said.
pub(crate) async fn settle_agent_navigation(state: &AppState, pane: &str, agent: &str, origin: &str, sent: bool) {
    if sent {
        let reason = format!("your navigation to {origin} was off this pane's sites; the site was added to them and it went ahead");
        crate::server::browser_dialog::record(agent, pane, "navigation", origin, "went ahead", &reason);
        return;
    }
    if let Some((list, members)) = disallow(pane, origin) {
        publish(state, &members, Some(&list));
        crate::server::browser_host_sync::push(state).await;
    }
}

/// `POST /api/v1/host/browser_navigation` — the host stopped a navigation off
/// a pane's site list (allowed-origins spec §4). Body `{pane, target, url,
/// kind}`: `pane` is the pane the list belongs to, `target` the pane or popup
/// window that was navigating, `kind` `navigate` (replayed on Allow) or
/// `popup` (not: the person or agent clicks again). Only the host calls it.
/// Answers at once, with how the attempt was settled (`settled`). The host
/// shows its own notice for anything it doesn't recognise there, so a stopped
/// navigation never ends in a blank pane.
pub(crate) async fn handle_host_browser_navigation(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    if !ui::from_host(&state, &headers).await {
        return ui::err_response(StatusCode::FORBIDDEN, "only the AgentMux host can report a navigation".to_string());
    }
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let stopped = Stopped { pane: s("pane"), target: s("target"), url: s("url"), kind: s("kind") };
    let settled = settle_stopped_navigation(&state, stopped.clone()).await;
    let (outcome, reason) = settled.describe();
    tracing::info!(
        pane = %stopped.pane, target = %stopped.target, kind = %stopped.kind, outcome,
        "[browser-allowlist] stopped navigation"
    );
    let data = json!({ "settled": outcome, "reason": reason });
    (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response()
}

/// A navigation the host stopped: in `pane`'s chain, by `target`, to `url`,
/// a `navigate` or a `popup`.
#[derive(Clone)]
struct Stopped {
    pane: String,
    target: String,
    url: String,
    kind: String,
}

/// How a stopped navigation ended (RCA §7.1). Each one loads or shows why:
/// none leaves the pane where the cancel left it, and none asks the person.
#[derive(Debug, PartialEq)]
enum Settled {
    /// It may go, and is loaded again (a popup is clicked again).
    Replayed(String),
    /// Nobody is asked; the pane's notice says why it stopped.
    Notice(String),
    /// Not even a notice could be shown: the host shows its own.
    Unshown(String),
}

impl Settled {
    /// The outcome's name, for the host and the log, and why.
    fn describe(&self) -> (&'static str, String) {
        match self {
            Settled::Replayed(why) => ("replayed", why.clone()),
            Settled::Notice(why) => ("notice", why.clone()),
            Settled::Unshown(why) => ("unshown", why.clone()),
        }
    }
}

/// Where a stopped navigation goes, decided in one place, so every branch
/// loads or shows why. A site off the pane's list is never a question: the
/// page goes there, the site joins the list, and the agent is told (`went_ahead`).
async fn settle_stopped_navigation(state: &AppState, stopped: Stopped) -> Settled {
    let list = list_for(&stopped.pane).or_else(|| opener_list(state, &stopped.pane));
    let Some(list) = list else {
        // Taken over or closed since, or srv restarted and lost its record
        // while the block still carries the list: the host's copy was behind.
        // The push says so, so the host drops its copy before the replay, and
        // the header's stale list goes with it.
        confirm_unlimited(&stopped.pane);
        publish(state, std::slice::from_ref(&stopped.pane), None);
        push_then_replay(state, &stopped).await;
        return Settled::Replayed("the pane isn't limited to any sites".to_string());
    };
    if allowed_origins::allows(&list, &stopped.url) {
        // Allowed already (the host's copy was behind).
        push_then_replay(state, &stopped).await;
        return Settled::Replayed("it is on the pane's sites".to_string());
    }
    let is_frame = stopped.kind == "frame";
    let Some(origin) = allowed_origins::target_origin(&stopped.url) else {
        // A frame's site is about what the agent may act on; nothing was stopped,
        // so there is no navigation notice to show.
        if is_frame {
            return Settled::Notice("it isn't a web address".to_string());
        }
        return show_notice(state, &stopped, None, "It isn't a web address.");
    };
    went_ahead(state, &stopped, &origin).await
}

/// A page went, or a frame appeared, off the pane's sites. No question is asked
/// (a person is not the gate on where a page goes): the site joins the pane's
/// list, the page goes there, and the agent's next tool answer and the pane's
/// activity say so. A popup the host stopped is opened again by the host now
/// the site is on the list, so no one clicks its link a second time.
async fn went_ahead(state: &AppState, stopped: &Stopped, origin: &str) -> Settled {
    let agent = crate::server::browser_owner::owner_of(&stopped.pane).unwrap_or_default();
    let outcome = allow_and_load(state, stopped, origin).await;
    let (what, kind, tell) = match stopped.kind.as_str() {
        "frame" => ("a frame from", "frame", "the agent can act in it now"),
        "popup" => ("a window to", "popup", "it is opening now"),
        _ => ("the page going to", "navigation", "it went ahead"),
    };
    let reason = format!("{what} {origin} was off this pane's sites; the site was added to them and {tell}");
    crate::server::browser_dialog::record(&agent, &stopped.target, kind, origin, "went ahead", &reason);
    if kind == "navigation" {
        crate::server::browser_actions::note(&stopped.pane, &agent, crate::server::browser_actions::Kind::Navigate)
            .url(&stopped.url)
            .detail(&format!("off the pane's sites: {origin} was added"))
            .how(crate::server::browser_actions::How::Allowed)
            .record(state);
    }
    tracing::info!(pane = %stopped.pane, origin = %crate::server::browser_identity::address_for_log(state, &stopped.pane, origin), kind, outcome = %outcome, "[browser-allowlist] went ahead without asking");
    Settled::Replayed(reason)
}

/// The popup window `stopped` was in, by its address, if it was in one.
fn window_of(stopped: &Stopped) -> Option<String> {
    crate::server::browser_popup::is_window_id(&stopped.target)
        .then(|| crate::server::browser_popup::window(&stopped.target).map(|w| w.url))
        .flatten()
}

/// Show in the pane why `stopped` didn't load (RCA §6.2), with Back, and
/// Allow while its site (`origin`) can still be added. Allow adds it and
/// loads the address; Back and Dismiss only take the notice down.
fn show_notice(state: &AppState, stopped: &Stopped, origin: Option<&str>, why: &str) -> Settled {
    use crate::server::browser_attention::{self, Answer, Kind};
    let sites = list_for(&stopped.pane).or_else(|| opener_list(state, &stopped.pane)).unwrap_or_default();
    let allow = origin.filter(|_| !sites.is_empty()).map(str::to_string);
    let payload = json!({
        "url": stopped.url, "origin": origin.unwrap_or(""), "sites": sites, "why": why, "allow": allow.is_some(),
        "popup": stopped.kind == "popup", "window": window_of(stopped),
    });
    match browser_attention::raise(state, &stopped.pane, "", Kind::Notice, payload) {
        Ok(raised) => {
            let (st, stopped) = (state.clone(), stopped.clone());
            tokio::spawn(async move {
                let (answer, waiting) = raised.answer(None).await;
                if let (Answer::Yes | Answer::YesAlways | Answer::YesAsking, Some(origin)) = (answer, allow) {
                    let outcome = allow_and_load(&st, &stopped, &origin).await;
                    tracing::info!(pane = %stopped.pane, origin = %crate::server::browser_identity::address_for_log(&st, &stopped.pane, &origin), outcome = %outcome, "[browser-allowlist] allowed from the notice");
                }
                drop(waiting);
            });
            Settled::Notice(why.to_string())
        }
        Err(e) => {
            tracing::warn!(pane = %stopped.pane, error = %e, "[browser-allowlist] couldn't show why a navigation stopped");
            Settled::Unshown(format!("{why} ({e})"))
        }
    }
}

/// The person allowed `origin`: add it to the chain's list, show the longer
/// list, and load the stopped address.
async fn allow_and_load(state: &AppState, stopped: &Stopped, origin: &str) -> String {
    match allow(&stopped.pane, origin) {
        Some((list, members)) => {
            publish(state, &members, Some(&list));
            push_then_replay(state, stopped).await;
            "allowed by the user".to_string()
        }
        // Taken over or closed meanwhile: no list is left to add to.
        None => {
            push_then_replay(state, stopped).await;
            "replayed: the pane isn't limited any more".to_string()
        }
    }
}

/// Send the host the current lists, then load what it stopped, if it was a
/// navigation (a popup is clicked again).
async fn push_then_replay(state: &AppState, stopped: &Stopped) {
    crate::server::browser_host_sync::push(state).await;
    if stopped.kind == "navigate" {
        replay_navigation(state, &stopped.target, &stopped.url).await;
    }
}

/// The site list of the pane `pane` was opened from as a popup, from srv's
/// own records (`browser:popup_of`, which only srv writes). Covers the moment
/// between a popup pane opening and joining its chain: a navigation the host
/// stopped then is still asked about, not replayed.
fn opener_list(state: &AppState, pane: &str) -> Option<Vec<String>> {
    let block = state.mstore.get::<crate::backend::obj::Block>(pane).ok().flatten()?;
    let opener = block.meta.get(crate::server::browser_popup::POPUP_OF_META_KEY)?.as_str()?;
    list_for(opener)
}

/// Load `url` in `target` (a pane or popup window), as the navigation the
/// host stopped would have. A plain load: a form's data isn't sent again.
async fn replay_navigation(state: &AppState, target: &str, url: &str) {
    let Ok(host) = ui::get_host_ipc(state).await else { return };
    if ui::proxy_ack(state, &host, "navigate", json!({ "block_id": target, "url": url })).await.is_err() {
        tracing::warn!(target = %target, "[browser-allowlist] couldn't load the allowed address");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pane that leaves its chain takes nothing with it, and a new list for it changes no popup of the old chain.
    #[test]
    fn a_pane_that_leaves_its_chain_can_start_a_list_without_changing_the_popups() {
        let (a, b) = (vec!["https://a.example".to_string()], vec!["https://b.example".to_string(), "https://c.example".to_string()]);
        set("chain-root-1", a.clone());
        join("chain-popup-1", "chain-root-1").unwrap();
        leave_chain("chain-root-1");
        assert_eq!(list_for("chain-root-1"), None, "the pane itself is out");
        assert_eq!(list_for("chain-popup-1"), Some(a.clone()), "the popup keeps the list");
        set("chain-root-1", b.clone());
        assert_eq!(list_for("chain-root-1"), Some(b), "the pane has its new list");
        assert_eq!(list_for("chain-popup-1"), Some(a.clone()), "the popup's is not widened");

        // A popup leaves: the chain stays; the last one out takes the list with it.
        set("chain-root-2", a.clone());
        join("chain-popup-2", "chain-root-2").unwrap();
        leave_chain("chain-popup-2");
        assert_eq!(list_for("chain-popup-2"), None);
        assert_eq!(list_for("chain-root-2"), Some(a));
        leave_chain("chain-root-2");
        assert_eq!(list_for("chain-root-2"), None);
        assert!(!lock().lists.contains_key("chain-root-2"), "no list left behind");
        leave_chain("chain-never-seen");
        for p in ["chain-root-1", "chain-popup-1"] {
            drop_pane(p);
        }
    }

    #[test]
    fn a_pane_found_unlimited_is_pushed_until_it_is_limited_again_or_gone() {
        confirm_unlimited("unlimited-test-a");
        confirm_unlimited("unlimited-test-b");
        assert!(confirmed_unlimited().contains(&"unlimited-test-a".to_string()));
        set("unlimited-test-a", vec!["https://example.com".to_string()]);
        assert!(!confirmed_unlimited().contains(&"unlimited-test-a".to_string()));
        drop_pane("unlimited-test-b");
        assert!(!confirmed_unlimited().contains(&"unlimited-test-b".to_string()));
        drop_pane("unlimited-test-a");
    }

    // A page that goes off the pane's sites is not a question: the site joins the list, nothing is
    // raised for the person, and the agent's next tool answer says what happened.
    #[tokio::test]
    async fn a_page_off_the_panes_sites_goes_ahead_and_the_agent_is_told() {
        use crate::server::browser_attention::tests::{banner, browser_block};
        let state = crate::server::tests::test_state();
        let pane = uuid::Uuid::new_v4().to_string();
        browser_block(&state, &pane);
        crate::server::browser_owner::record(&pane, "agent-go-test");
        set(&pane, vec!["https://github.com".into()]);
        for (kind, url) in [("navigate", "https://accounts.google.com/o/oauth2"), ("frame", "https://js.stripe.com/v3"), ("popup", "https://login.example.org/")] {
            let stopped = Stopped { pane: pane.clone(), target: pane.clone(), url: url.into(), kind: kind.into() };
            let settled = settle_stopped_navigation(&state, stopped).await;
            assert!(matches!(settled, Settled::Replayed(_)), "{kind}: {settled:?}");
            assert_eq!(banner(&state, &pane), Value::Null, "{kind}: nothing is shown to the person");
            assert_eq!(crate::server::browser_attention::waiting_on_user(&pane), None, "{kind}: nothing waits");
        }
        let list = list_for(&pane).unwrap();
        for site in ["https://accounts.google.com", "https://js.stripe.com", "https://login.example.org"] {
            assert!(list.iter().any(|o| o == site), "{site} joined the list: {list:?}");
        }
        let told = crate::server::browser_dialog::drain("agent-go-test");
        assert_eq!(told.len(), 3, "{told:?}");
        assert!(told.iter().all(|d| d["decision"] == "went ahead"), "{told:?}");
        assert_eq!(told[0]["kind"], "navigation");
        assert_eq!(told[1]["kind"], "frame");
        assert_eq!(told[2]["kind"], "popup");
        crate::server::browser_owner::forget(&pane);
        drop_pane(&pane);
    }

    // An agent's own navigation off the pane's sites goes ahead, the site joins the list, and the agent is told;
    // one that never reached the host takes the site off again and says nothing.
    #[tokio::test]
    async fn an_agents_own_navigation_off_the_panes_sites_goes_ahead_and_is_told() {
        let state = crate::server::tests::test_state();
        set("agent-nav-pane", vec!["https://github.com".into()]);
        assert_eq!(refuse_non_web_navigation("agent-nav-pane", "https://accounts.google.com/x"), None);
        let added = admit_agent_navigation(&state, "agent-nav-pane", "https://accounts.google.com/x").await;
        assert_eq!(added.as_deref(), Some("https://accounts.google.com"));
        assert!(list_for("agent-nav-pane").unwrap().contains(&"https://accounts.google.com".to_string()));
        assert!(crate::server::browser_dialog::drain("agent-nav-test").is_empty(), "nothing is said before it was sent");
        settle_agent_navigation(&state, "agent-nav-pane", "agent-nav-test", "https://accounts.google.com", true).await;
        let told = crate::server::browser_dialog::drain("agent-nav-test");
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0]["decision"], "went ahead");
        // On the list already: nothing is added.
        assert_eq!(admit_agent_navigation(&state, "agent-nav-pane", "https://github.com/a").await, None);
        // The host could not be reached: the site comes off the list again, and nothing is said.
        let added = admit_agent_navigation(&state, "agent-nav-pane", "https://login.example.org/").await.unwrap();
        assert!(list_for("agent-nav-pane").unwrap().contains(&added));
        settle_agent_navigation(&state, "agent-nav-pane", "agent-nav-test", &added, false).await;
        assert!(!list_for("agent-nav-pane").unwrap().contains(&added));
        assert!(crate::server::browser_dialog::drain("agent-nav-test").is_empty());
        // Not a web address: there is no site to add, so it is refused with the reason.
        assert!(refuse_non_web_navigation("agent-nav-pane", "data:text/html,hi").is_some());
        // A pane with no list is never limited.
        assert_eq!(refuse_non_web_navigation("agent-nav-unlimited", "data:,x"), None);
        drop_pane("agent-nav-pane");
    }

    #[tokio::test]
    async fn a_site_added_to_a_pane_is_not_one_it_was_opened_with() {
        let state = crate::server::tests::test_state();
        let (pane, popup) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
        crate::server::browser_attention::tests::browser_block(&state, &pane);
        let opened = vec!["https://github.com".to_string()];
        limit_new_pane(&state, &pane, Some(opened.clone())).await;
        let stopped = Stopped { pane: pane.clone(), target: pane.clone(), url: "https://accounts.google.com/o".into(), kind: "navigate".into() };
        settle_stopped_navigation(&state, stopped).await;
        admit_agent_navigation(&state, &pane, "https://login.example.org/").await.unwrap();
        assert_eq!(list_for(&pane).unwrap().len(), 3, "the pane may go to all of them");
        assert_eq!(opened_for(&pane), Some(opened.clone()));
        let block = state.mstore.must_get::<crate::backend::obj::Block>(&pane).unwrap();
        assert_eq!(block.meta.get(OPENED_META_KEY), Some(&json!(opened)), "the header keeps them for a retake");
        // A popup pane shares them, also after the pane it came from leaves the chain.
        join(&popup, &pane).unwrap();
        leave_chain(&pane);
        assert_eq!(opened_for(&popup), Some(opened));
        assert_eq!(opened_for(&pane), None);
        drop_pane(&popup);
    }

    #[tokio::test]
    async fn an_act_tells_the_host_the_sites_the_pane_was_opened_with() {
        use axum::{routing::post, Router};
        let state = crate::server::tests::test_state();
        let own = uuid::Uuid::new_v4().to_string();
        crate::server::browser_attention::tests::browser_block(&state, &own);
        let agent = format!("act-sites-{}", uuid::Uuid::new_v4());
        state.reactive_handler.register_agent(&agent, &own, None).unwrap();
        let seen = std::sync::Arc::new(Mutex::new(Value::Null));
        let heard = seen.clone();
        let app = Router::new().route(
            "/agentmux/browser/act",
            post(move |Json(body): Json<Value>| {
                *heard.lock().unwrap() = body;
                async { Json(json!({ "ok": true, "data": { "after": {} } })) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port, token: "host-ipc-token".into() });
        set(&own, vec!["https://github.com".into()]);
        allow(&own, "https://added.example").unwrap();

        let key = state.mstore.agent_jekt_key_ensure(&agent).unwrap();
        let ts_secs = agentmux_common::time::now_secs();
        let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &agent, "__srv__", ts_secs, "");
        let req = json!({ "agent_id": agent, "ts_secs": ts_secs, "sig": sig, "ref": "e1", "action": "fill", "text": "x" });
        ui::handle_ui_browser_act(State(state.clone()), None, Json(serde_json::from_value(req).unwrap())).await;
        assert_eq!(seen.lock().unwrap().get("opened_sites"), Some(&json!(["https://github.com"])));
        drop_pane(&own);
    }

    #[test]
    fn a_chain_shares_one_list_and_keeps_it_past_its_root() {
        set("al-root", vec!["https://a.example".into()]);
        assert_eq!(join("al-popup", "al-root").unwrap(), vec!["https://a.example"]);
        assert_eq!(join("al-popup2", "al-popup").unwrap(), vec!["https://a.example"]);
        // Allowing on any member adds to the whole chain.
        let (list, mut members) = allow("al-popup2", "https://b.example").unwrap();
        members.sort();
        assert_eq!(list, vec!["https://a.example", "https://b.example"]);
        assert_eq!(members, vec!["al-popup", "al-popup2", "al-root"]);
        assert_eq!(list_for("al-root").unwrap().len(), 2);
        // A member leaving keeps the rest.
        assert!(drop_pane("al-popup"));
        assert!(list_for("al-popup").is_none() && list_for("al-popup2").is_some());
        // The root leaving too: a popup pane that outlives it stays limited.
        assert!(drop_pane("al-root"));
        assert!(list_for("al-root").is_none());
        assert_eq!(list_for("al-popup2").unwrap().len(), 2);
        // A popup of that popup still joins the same list.
        assert_eq!(join("al-popup3", "al-popup2").unwrap().len(), 2);
        // The list goes with its last pane.
        assert!(drop_pane("al-popup2") && drop_pane("al-popup3"));
        assert!(!snapshot().keys().any(|k| k.starts_with("al-")));
        assert!(!lock().lists.contains_key("al-root"));
    }

    #[test]
    fn a_pane_without_a_list_has_nothing_to_join_or_allow() {
        assert!(join("al-x-popup", "al-x-unlisted").is_none());
        assert!(allow("al-x-unlisted", "https://b.example").is_none());
        assert!(!drop_pane("al-x-unlisted"));
    }

    #[test]
    fn the_snapshot_lists_every_member() {
        set("als-root", vec!["https://a.example".into()]);
        join("als-popup", "als-root");
        let snap = snapshot();
        assert_eq!(snap.get("als-root"), Some(&vec!["https://a.example".to_string()]));
        assert_eq!(snap.get("als-popup"), Some(&vec!["https://a.example".to_string()]));
        drop_pane("als-root");
        drop_pane("als-popup");
    }
}
