// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which agent owns which agent-opened browser pane
//! (docs/specs/SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3).
//!
//! An agent may drive a browser pane only if it opened that pane with
//! `OpenBrowser`. The authority is this in-memory map, written only by
//! `ui_handlers::handle_ui_browser_open` after verifying the caller's
//! signed identity. The block's `browser:owner_agent` meta key mirrors it
//! for the "Driven by" badge, and both must agree:
//!
//! - a client that writes the meta key itself gains nothing, since the map
//!   has no entry for it;
//! - a duplicated pane copies the meta key but gets a new block id, which
//!   the map doesn't know;
//! - the human's Take over clears the meta key; the client-write guard
//!   (`guard_client_meta_write`) then drops the map entry, so ownership ends
//!   for good, and no client can set the key at all;
//! - deleting the block drops its entry (`wcore::delete_block`);
//! - after srv restarts the map is filled again from `browser_pane_records`, for the panes whose block
//!   still names the same owner (a Take over cleared the key; a copy has no record).
//! - a Take over is remembered for a day, so the agent that lost the pane is told
//!   what happened instead of guessing (`lost_message`); a pane that closed is only logged,
//!   since a deleted block is already answered as "no such pane".
//! - the agent gets such a pane back with `retake` once the person pressed Give back in the pane
//!   header (relayed by the host, like every answer to a pane's banner, so no agent can give itself
//!   the pane) or took the pane over during the agent's own hand-off; otherwise the person is still
//!   using it and the agent is told to wait.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::backend::obj::{Block, MetaMapType};

/// Block meta key mirroring the owner, for the frontend.
pub(crate) const OWNER_META_KEY: &str = "browser:owner_agent";

/// Block meta key naming the agent that drove the pane last, written by srv whenever an agent becomes
/// its driver and kept through the person's Take over, so the pane header can offer "Give back to X".
pub(crate) const LAST_DRIVER_META_KEY: &str = "browser:last_driver";

/// Block meta key naming the agent the person gave the pane back to (their Give back click, relayed by the
/// host), so the retake still works after an srv restart. Cleared when an agent drives the pane again.
pub(crate) const GIVEN_BACK_META_KEY: &str = "browser:given_back";

/// Block meta key set to true while the agent that drives the pane did not open it (`take_control`), so the header
/// says "took control". Cleared when the agent lets the pane go.
pub(crate) const TOOK_CONTROL_META_KEY: &str = "browser:took_control";

fn owners() -> &'static Mutex<HashMap<String, String>> {
    static OWNERS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    OWNERS.get_or_init(Default::default)
}

/// Record `agent_id` as the owner of `block_id`. Only `OpenBrowser` calls this.
pub(crate) fn record(block_id: &str, agent_id: &str) {
    lost().lock().unwrap_or_else(|p| p.into_inner()).remove(block_id);
    // A bypass belongs to the owner it was granted to.
    crate::server::browser_bypass::forget(block_id, "the pane got a new owner");
    owners()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(block_id.to_string(), agent_id.to_string());
    changed().notify_one();
}

/// Put back the owner `browser_pane_records` kept across a restart, for a pane whose block still
/// names that agent. Only the owner is restored; the take-over record and a pane's grants keep their own rules.
pub(crate) fn restore(block_id: &str, agent_id: &str) {
    owners().lock().unwrap_or_else(|p| p.into_inner()).insert(block_id.to_string(), agent_id.to_string());
    changed().notify_one();
}

/// Every pane an agent owns and the agent, for `browser_pane_records`.
pub(crate) fn all_owners() -> std::collections::BTreeMap<String, String> {
    owners().lock().unwrap_or_else(|p| p.into_inner()).iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Drop `block_id`'s owner: the pane was deleted or taken over. Its bypass,
/// if any, ends with the ownership.
pub(crate) fn forget(block_id: &str) {
    forget_because(block_id, Lost::Closed);
}

/// Why an agent no longer drives a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lost {
    /// The person's Take over.
    TookOver,
    /// The pane was closed, or no longer exists.
    Closed,
}

/// What srv remembers about a pane an agent lost to a Take over.
struct LostEntry {
    at: std::time::Instant,
    /// Who drove it.
    agent: String,
    /// The person pressed Give back in the pane header.
    given_back: bool,
    /// A hand-off of this agent's was up when the person took the pane over: the person was
    /// working in the pane at the agent's own request, and that request ended with the Take over.
    during_handoff: bool,
}

/// Panes the person took over, newest few hundred. In memory like the
/// owner map, so after an srv restart there is nothing here and the plain
/// refusal is the right answer.
fn lost() -> &'static Mutex<HashMap<String, LostEntry>> {
    static LOST: OnceLock<Mutex<HashMap<String, LostEntry>>> = OnceLock::new();
    LOST.get_or_init(Default::default)
}

const LOST_KEPT: usize = 256;

/// How long a lost pane is remembered, so an agent that comes back the next day is still told what happened.
const LOST_KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Drop `block_id`'s owner and remember why. Its bypass, if any, ends with the
/// ownership, and so does a pause (the action log stays, for the person to
/// read). Logged, so a refusal an agent reports can be traced to its cause.
pub(crate) fn forget_because(block_id: &str, why: Lost) {
    crate::server::browser_bypass::forget(block_id, "the agent no longer drives the pane");
    crate::server::browser_actions::forget_pause(block_id);
    crate::server::browser_agent_calls::forget(block_id);
    let removed = owners()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(block_id);
    // The person's Take over ends the agent's say over where the pane is, as it does over what the page does.
    if why == Lost::TookOver {
        crate::server::pane_openers::forget(block_id);
    }
    if let Some(agent) = removed {
        tracing::info!(pane = %block_id, agent_id = %agent, why = ?why, "[browser-owner] agent no longer drives the pane");
        // Only a Take over is worth telling the agent about: a closed pane's block is
        // already gone, so its next call is answered "no such pane" before this is read.
        if why == Lost::TookOver {
            let during_handoff = crate::server::browser_attention::waiting_on_user(block_id) == Some(crate::server::browser_attention::Kind::Handoff);
            let mut map = lost().lock().unwrap_or_else(|p| p.into_inner());
            map.retain(|_, e| e.at.elapsed() < LOST_KEPT_FOR);
            if map.len() >= LOST_KEPT {
                if let Some(oldest) = map.iter().min_by_key(|(_, e)| e.at).map(|(k, _)| k.clone()) {
                    map.remove(&oldest);
                }
            }
            map.insert(block_id.to_string(), LostEntry { at: std::time::Instant::now(), agent, given_back: false, during_handoff });
        }
        changed().notify_one();
    }
}

/// How long ago, in words an agent can read.
fn ago(d: std::time::Duration) -> String {
    let m = d.as_secs() / 60;
    match m {
        0 => "just now".to_string(),
        1..=89 => format!("{m} min ago"),
        _ => format!("{} h ago", m / 60),
    }
}

/// What to tell the agent that lost a pane to the person's Take over. Another
/// agent asking about the same pane gets the plain refusal, and never learns who
/// drove it. None after an srv restart (nothing is remembered) or for a pane the
/// agent never opened.
pub(crate) fn lost_message(pane: &str, agent_id: &str) -> Option<String> {
    let map = lost().lock().unwrap_or_else(|p| p.into_inner());
    let e = map.get(pane).filter(|e| e.agent.eq_ignore_ascii_case(agent_id) && e.at.elapsed() < LOST_KEPT_FOR)?;
    let how = if e.given_back || e.during_handoff {
        "The user is done with it: take it back with Browser's retake action"
    } else {
        "When the user presses Give back, or has left the pane alone for a minute, take it back with Browser's retake action"
    };
    Some(format!(
        "the user took over pane {pane:?} ({}). {how} (same page: snapshot it first), or open a new pane with Browser's open action",
        ago(e.at.elapsed())
    ))
}

/// How long ago the person took `block_id` over from an agent, if srv remembers it (not after a restart).
pub(crate) fn taken_over_ago(block_id: &str) -> Option<std::time::Duration> {
    lost().lock().unwrap_or_else(|p| p.into_inner()).get(block_id).map(|e| e.at.elapsed())
}

/// Make the person's takeover of `block_id` `by` older, for a test of the idle rule.
#[cfg(test)]
pub(crate) fn age_lost(block_id: &str, by: std::time::Duration) {
    if let Some(e) = lost().lock().unwrap_or_else(|p| p.into_inner()).get_mut(block_id) {
        e.at = e.at.checked_sub(by).unwrap_or(e.at);
    }
}

/// The person pressed Give back on `block_id`: the agent that lost it may retake it.
pub(crate) fn mark_given_back(block_id: &str) {
    if let Some(e) = lost().lock().unwrap_or_else(|p| p.into_inner()).get_mut(block_id) {
        e.given_back = true;
    }
}

/// How long the person must have left a pane they took over alone before the agent that lost it may drive it again.
pub(crate) const IDLE_BEFORE_RETAKE: std::time::Duration = std::time::Duration::from_secs(60);

/// The person took `block_id` over from `agent_id` and has neither given it back nor taken it over at the agent's own
/// request: only their idleness can return it. Some(how long ago they took it over) then, so the caller knows to ask the
/// host when they last used the pane.
pub(crate) fn takeover_in_use(block: &Block, block_id: &str, agent_id: &str) -> Option<std::time::Duration> {
    let given_back_to = block.meta.get(GIVEN_BACK_META_KEY).and_then(|v| v.as_str());
    if given_back_to.is_some_and(|a| a.eq_ignore_ascii_case(agent_id)) {
        return None;
    }
    let map = lost().lock().unwrap_or_else(|p| p.into_inner());
    let e = map.get(block_id).filter(|e| e.agent.eq_ignore_ascii_case(agent_id) && e.at.elapsed() < LOST_KEPT_FOR)?;
    (!e.given_back && !e.during_handoff).then(|| e.at.elapsed())
}

/// May `agent_id` drive `block` (`block_id`) again, the pane it lost to the person's Take over? Yes once the person
/// gave the pane back (remembered in memory and in the block's meta, which outlives an srv restart), or took it over
/// during the agent's own hand-off, or has not used the pane for [`IDLE_BEFORE_RETAKE`]; a pane the person is still
/// using is refused with what to do. `since_input` is how long ago the host last saw the person use the pane's page:
/// `Duration::MAX` when it never has, None when the host could not say (then only Give back counts). The caller then
/// writes the owner meta (`retaken_meta`) and records the agent (`record`).
pub(crate) fn may_retake(
    block: &Block,
    block_id: &str,
    agent_id: &str,
    since_input: Option<std::time::Duration>,
) -> Result<(), String> {
    let given_back_to = block.meta.get(GIVEN_BACK_META_KEY).and_then(|v| v.as_str());
    if given_back_to.is_some_and(|a| a.eq_ignore_ascii_case(agent_id)) {
        return Ok(());
    }
    let map = lost().lock().unwrap_or_else(|p| p.into_inner());
    let Some(e) = map.get(block_id).filter(|e| e.agent.eq_ignore_ascii_case(agent_id) && e.at.elapsed() < LOST_KEPT_FOR) else {
        return Err(format!(
            "pane {block_id:?} is not one you lost to the user in the last 24 hours: retake gets back a pane you drove and the \
             user took over. Open a new one with Browser's open action"
        ));
    };
    if e.given_back || e.during_handoff {
        return Ok(());
    }
    if person_has_left(since_input, e.at.elapsed()) {
        return Ok(());
    }
    let used = since_input.map(|d| format!(", last touched {}", ago_exact(d.min(e.at.elapsed())))).unwrap_or_default();
    Err(format!(
        "the user took over pane {block_id:?} ({}{used}) and is using it. Wait until they press Give back or leave it alone for {} s, \
         or ask them in chat",
        ago(e.at.elapsed()),
        IDLE_BEFORE_RETAKE.as_secs()
    ))
}

/// Has the person left a pane they took over alone for [`IDLE_BEFORE_RETAKE`]? Their Take over click is their last touch
/// if they never used the page itself. Unknown (the host could not say) is not left.
fn person_has_left(since_input: Option<std::time::Duration>, since_takeover: std::time::Duration) -> bool {
    since_input.is_some_and(|d| d.min(since_takeover) >= IDLE_BEFORE_RETAKE)
}

/// How long ago, to the second under a minute.
fn ago_exact(d: std::time::Duration) -> String {
    match d.as_secs() {
        s @ 0..=59 => format!("{s} s ago"),
        _ => ago(d),
    }
}

/// The meta that shows `agent` driving a pane: the owner the header reads, and the last driver Give back names.
pub(crate) fn driver_meta(agent: &str) -> MetaMapType {
    let mut m = MetaMapType::new();
    m.insert(OWNER_META_KEY.to_string(), serde_json::json!(agent));
    m.insert(LAST_DRIVER_META_KEY.to_string(), serde_json::json!(agent));
    m
}

/// [`driver_meta`] for an agent that drives a pane again: the Give back it used is spent.
pub(crate) fn retaken_meta(agent: &str) -> MetaMapType {
    let mut m = driver_meta(agent);
    m.insert(GIVEN_BACK_META_KEY.to_string(), serde_json::Value::Null);
    m
}

/// The meta that shows `agent` driving a pane it did not open.
pub(crate) fn took_control_meta(agent: &str) -> MetaMapType {
    let mut m = retaken_meta(agent);
    m.insert(TOOK_CONTROL_META_KEY.to_string(), serde_json::json!(true));
    m
}

/// The meta of a pane nobody drives and the person did not take over: an agent let it go (`release`).
pub(crate) fn released_meta() -> MetaMapType {
    [OWNER_META_KEY, LAST_DRIVER_META_KEY, GIVEN_BACK_META_KEY, TOOK_CONTROL_META_KEY]
        .into_iter()
        .map(|k| (k.to_string(), serde_json::Value::Null))
        .collect()
}

/// Who drives a browser pane, for `Pane layout`: the agent's id, `person` after they took it over from an agent that
/// has not got it back, or None for a pane no agent has driven.
pub(crate) fn driver_of(meta: &MetaMapType) -> Option<String> {
    let text = |k: &str| meta.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let gave_back = text(GIVEN_BACK_META_KEY).is_some();
    text(OWNER_META_KEY).map(str::to_string).or_else(|| text(LAST_DRIVER_META_KEY).filter(|_| !gave_back).map(|_| "person".to_string()))
}

/// Every pane an agent owns. The host keeps a copy, to decide inside
/// `on_before_popup` which of a pane's popups open in-app
/// (SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md §3); it is
/// only a hint there, since who may drive what is always checked here.
pub(crate) fn owned_panes() -> Vec<String> {
    let mut v: Vec<String> = owners()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .keys()
        .cloned()
        .collect();
    v.sort();
    v
}

/// Woken whenever the set of owned panes changes, or the host needs the
/// whole set again (it registered). See `browser_host_sync`.
pub(crate) fn changed() -> &'static tokio::sync::Notify {
    static CHANGED: OnceLock<tokio::sync::Notify> = OnceLock::new();
    CHANGED.get_or_init(tokio::sync::Notify::new)
}

pub(crate) fn owner_of(block_id: &str) -> Option<String> {
    owners()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(block_id)
        .cloned()
}

/// Why a caller may not drive a pane. Not an authentication failure: the
/// caller's identity was already verified.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Denied {
    /// No such block (closed, or never existed).
    NotFound(String),
    /// The block exists, but this caller may not drive it.
    Forbidden(String),
}

/// May `agent_id` drive `pane`? `block` is the pane's block as stored (None if
/// it no longer exists) and `recorded` its entry in the owner map.
pub(crate) fn check(
    block: Option<&Block>,
    recorded: Option<&str>,
    agent_id: &str,
    pane: &str,
) -> Result<(), Denied> {
    let block = block
        .ok_or_else(|| Denied::NotFound(format!("no pane {pane:?} (it may have been closed)")))?;
    let view = block
        .meta
        .get("view")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if view != "browser" {
        return Err(Denied::Forbidden(format!(
            "pane {pane:?} is not a browser pane"
        )));
    }
    if !recorded.is_some_and(|r| r.eq_ignore_ascii_case(agent_id)) {
        if recorded.is_none() {
            if let Some(why) = lost_message(pane, agent_id) {
                return Err(Denied::Forbidden(why));
            }
        }
        return Err(Denied::Forbidden(format!(
            "pane {pane:?} is not a browser pane you own: an agent can drive only browser \
             panes it opened itself with Browser's open action, and loses one the user takes over"
        )));
    }
    let mirrored = block
        .meta
        .get(OWNER_META_KEY)
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !mirrored.eq_ignore_ascii_case(agent_id) {
        return Err(Denied::Forbidden(format!(
            "the user took over pane {pane:?}; open a new one with Browser's open action if you still need a browser"
        )));
    }
    Ok(())
}

/// Meta keys only srv writes, from its own records: who drives a pane, the
/// banner that asks the person something, the bypass the person granted,
/// what the agent did and whether the person paused it, what opened a
/// popup, the sites a pane is limited to, and which agent coaches a worker.
pub(crate) fn srv_only_keys() -> [&'static str; 16] {
    [
        OWNER_META_KEY,
        LAST_DRIVER_META_KEY,
        GIVEN_BACK_META_KEY,
        TOOK_CONTROL_META_KEY,
        crate::server::browser_allowlist::ALLOWED_META_KEY,
        crate::server::browser_allowlist::OPENED_META_KEY,
        crate::server::browser_attention::ATTENTION_META_KEY,
        crate::server::browser_bypass::BYPASS_META_KEY,
        crate::server::browser_actions::ACTIONS_META_KEY,
        crate::server::browser_actions::PAUSED_META_KEY,
        crate::server::browser_popup::POPUP_OF_META_KEY,
        crate::server::browser_popup::POPUP_FROM_META_KEY,
        crate::server::browser_popup::POPUP_WINDOWS_META_KEY,
        crate::server::app_api::agent_spawn::COACHED_BY_META_KEY,
        crate::backend::host_grant::META_KEY_OPENED_BY_AGENT,
        crate::server::identity_handlers::signin_pane::SIGNIN_TEST_META_KEY,
    ]
}

/// Remove srv-only keys from the meta a client gives a NEW block
/// (`pane.open` over RPC or HTTP, `object.CreateBlock`). Removed rather than
/// refused, so duplicating a pane still works: the copy is an ordinary pane,
/// without an owner, a banner, or a claim to be a popup. srv's own callers
/// (`OpenBrowser`, the popup route) set these keys after this check, through
/// `open_pane` directly. Returns the keys it removed.
pub(crate) fn strip_srv_only_keys(meta: &mut MetaMapType) -> Vec<&'static str> {
    srv_only_keys().into_iter().filter(|k| meta.remove(*k).is_some()).collect()
}

/// Guard for meta updates that come from a client (the `setmeta` WebSocket
/// command and the `UpdateObjectMeta` service call), not from srv itself.
/// `browser:owner_agent` is srv's to write: a client may only clear it, which
/// is the human's Take over and ends that pane's ownership for good. Setting
/// or changing it is refused, so a taken-over agent can't write itself back.
/// `browser:attention` (the hand-off and approval banner) is srv's alone:
/// a client that could write it could keep a real request's id and change
/// what the banner tells the human they're approving.
pub(crate) fn guard_client_meta_write(oref: &str, meta: &MetaMapType) -> Result<(), String> {
    // The popup keys name the pane that opened this one and its site, shown
    // to the person as "Popup from …": a client that could write them could
    // make any pane claim to come from a site it doesn't.
    // The site list is the agent's limit on its pane: a client that could
    // write it could widen it.
    // A tab's identity is fixed when it is opened: changing it would move a
    // live tab to another jar under the person's feet.
    // Who coaches a worker is what the limits on forking count: a client that
    // could write it could free a leader's slots or let a worker fork.
    // The bypass strip shows what the person granted: a client that could
    // write it could show a grant that doesn't exist, or hide one that does.
    // The action log is the person's record of what the agent did, and the
    // pause flag what they decided: a client could rewrite or hide either.
    // Who drove the pane last and who it was given back to are what Give back and a retake rest on: a client that
    // could write them could give a pane to an agent the person never gave it to.
    for key in [
        LAST_DRIVER_META_KEY,
        GIVEN_BACK_META_KEY,
        TOOK_CONTROL_META_KEY,
        crate::server::browser_attention::ATTENTION_META_KEY,
        crate::server::browser_bypass::BYPASS_META_KEY,
        crate::server::browser_actions::ACTIONS_META_KEY,
        crate::server::browser_actions::PAUSED_META_KEY,
        crate::server::browser_allowlist::ALLOWED_META_KEY,
        crate::server::browser_allowlist::OPENED_META_KEY,
        crate::server::browser_identity::IDENTITY_META_KEY,
        crate::server::browser_popup::POPUP_OF_META_KEY,
        crate::server::browser_popup::POPUP_FROM_META_KEY,
        crate::server::browser_popup::POPUP_WINDOWS_META_KEY,
        crate::server::app_api::agent_spawn::COACHED_BY_META_KEY,
        // The folder a container agent's Files pane is confined to: a client that could clear it would lift the limit.
        crate::server::files_root::FILES_ROOT_META_KEY,
        // Which agent opened a pane, and so whose grant it holds: a client that could write it could hold another agent's.
        crate::backend::host_grant::META_KEY_OPENED_BY_AGENT,
        // Which panes sign-in test mode opened: a client that could write it could make any pane skip the person's ask.
        crate::server::identity_handlers::signin_pane::SIGNIN_TEST_META_KEY,
    ] {
        if meta.contains_key(key) {
            return Err(format!("{key} is written only by AgentMux itself"));
        }
    }
    let Some(value) = meta.get(OWNER_META_KEY) else {
        return Ok(());
    };
    if !value.is_null() {
        return Err(format!(
            "{OWNER_META_KEY} is written by AgentMux itself when an agent opens a browser pane; \
             a client can only clear it (Take over)"
        ));
    }
    if let Some(block_id) = oref.strip_prefix("block:") {
        forget_because(block_id, Lost::TookOver);
        // Take over also answers any hand-off or approval still up on the
        // pane: an Approve clicked after it must not go through.
        crate::server::browser_attention::cancel_for(block_id);
        // And ends the site limit: the person browses freely. The header
        // shows the limit only while an agent drives the pane, so the meta
        // key left behind shows nothing.
        crate::server::browser_allowlist::drop_pane(block_id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn block(view: &str, owner: Option<&str>) -> Block {
        let mut b = Block::default();
        b.meta.insert("view".to_string(), json!(view));
        if let Some(o) = owner {
            b.meta.insert(OWNER_META_KEY.to_string(), json!(o));
        }
        b
    }

    #[test]
    fn the_opener_may_drive_its_pane() {
        let b = block("browser", Some("lark"));
        assert!(check(Some(&b), Some("lark"), "lark", "p1").is_ok());
        // Agent ids compare case-insensitively, as elsewhere.
        assert!(check(Some(&b), Some("Lark"), "lark", "p1").is_ok());
    }

    #[test]
    fn another_agent_may_not() {
        let b = block("browser", Some("lark"));
        let e = check(Some(&b), Some("lark"), "korp", "p1").unwrap_err();
        assert!(
            matches!(&e, Denied::Forbidden(m) if m.contains("not a browser pane you own")),
            "{e:?}"
        );
    }

    #[test]
    fn a_forged_meta_key_without_a_recorded_owner_is_refused() {
        // A client wrote the meta key, or the pane was duplicated: no map entry.
        let b = block("browser", Some("lark"));
        assert!(check(Some(&b), None, "lark", "p1").is_err());
    }

    #[test]
    fn take_over_clears_the_meta_key_and_ends_ownership() {
        let b = block("browser", None);
        let e = check(Some(&b), Some("lark"), "lark", "p1").unwrap_err();
        assert!(
            matches!(&e, Denied::Forbidden(m) if m.contains("took over")),
            "{e:?}"
        );
    }

    #[test]
    fn only_browser_panes_and_only_existing_ones() {
        let b = block("term", Some("lark"));
        assert!(matches!(
            check(Some(&b), Some("lark"), "lark", "p1"),
            Err(Denied::Forbidden(_))
        ));
        assert!(matches!(
            check(None, Some("lark"), "lark", "p1"),
            Err(Denied::NotFound(_))
        ));
    }

    #[test]
    fn record_owner_of_and_forget() {
        record("test-block-browser-owner-rt", "lark");
        assert_eq!(
            owner_of("test-block-browser-owner-rt").as_deref(),
            Some("lark")
        );
        assert_eq!(owner_of("test-block-browser-owner-unknown"), None);
        forget("test-block-browser-owner-rt");
        assert_eq!(owner_of("test-block-browser-owner-rt"), None);
    }

    fn meta(key: &str, v: serde_json::Value) -> MetaMapType {
        let mut m = MetaMapType::new();
        m.insert(key.to_string(), v);
        m
    }

    #[test]
    fn a_client_cannot_set_the_owner_key() {
        // The taken-over agent writing itself back, or any client faking an owner.
        let e =
            guard_client_meta_write("block:test-guard-set", &meta(OWNER_META_KEY, json!("lark")))
                .unwrap_err();
        assert!(e.contains("only clear it"), "{e}");
    }

    #[test]
    fn a_client_clearing_the_owner_key_ends_ownership_for_good() {
        record("test-guard-clear", "lark");
        guard_client_meta_write(
            "block:test-guard-clear",
            &meta(OWNER_META_KEY, serde_json::Value::Null),
        )
        .unwrap();
        assert_eq!(owner_of("test-guard-clear"), None);
        // Even if the key were somehow written back, the map no longer agrees.
        let b = block("browser", Some("lark"));
        assert!(check(
            Some(&b),
            owner_of("test-guard-clear").as_deref(),
            "lark",
            "test-guard-clear"
        )
        .is_err());
    }

    #[test]
    fn a_client_cannot_write_the_banner_at_all() {
        // Rewriting a real request's banner (same id, harmless-looking text)
        // would make the human approve something they weren't shown.
        let key = crate::server::browser_attention::ATTENTION_META_KEY;
        let forged = json!({ "id": "real-id", "kind": "approval", "what": "Click \"Cancel\"" });
        assert!(guard_client_meta_write("block:test-guard-attn", &meta(key, forged)).is_err());
        assert!(guard_client_meta_write("block:test-guard-attn", &meta(key, serde_json::Value::Null)).is_err());
    }

    #[test]
    fn a_client_cannot_write_the_bypass_strip() {
        let key = crate::server::browser_bypass::BYPASS_META_KEY;
        let forged = json!({ "agent": "lark", "origins": ["https://github.com"], "expires_at": 0 });
        assert!(guard_client_meta_write("block:test-guard-bypass", &meta(key, forged)).is_err());
        assert!(guard_client_meta_write("block:test-guard-bypass", &meta(key, serde_json::Value::Null)).is_err());
        let mut m = MetaMapType::new();
        m.insert(key.into(), json!({ "agent": "lark" }));
        assert_eq!(strip_srv_only_keys(&mut m), vec![key]);
    }

    #[test]
    fn a_client_cannot_write_the_action_log_or_the_pause() {
        use crate::server::browser_actions::{ACTIONS_META_KEY, PAUSED_META_KEY};
        for key in [ACTIONS_META_KEY, PAUSED_META_KEY] {
            assert!(guard_client_meta_write("block:test-guard-log", &meta(key, json!({ "count": 0, "entries": [] }))).is_err());
            assert!(guard_client_meta_write("block:test-guard-log", &meta(key, serde_json::Value::Null)).is_err());
            let mut m = MetaMapType::new();
            m.insert(key.into(), json!(true));
            assert_eq!(strip_srv_only_keys(&mut m), vec![key]);
        }
    }

    #[test]
    fn take_over_ends_a_bypass() {
        record("test-guard-bypass-end", "lark");
        crate::server::browser_bypass::tests_put("test-guard-bypass-end", "lark");
        assert!(crate::server::browser_bypass::active_for("test-guard-bypass-end", "lark").is_some());
        guard_client_meta_write("block:test-guard-bypass-end", &meta(OWNER_META_KEY, serde_json::Value::Null)).unwrap();
        assert!(crate::server::browser_bypass::active_for("test-guard-bypass-end", "lark").is_none());
    }

    #[test]
    fn a_client_cannot_write_the_popup_keys() {
        use crate::server::browser_popup::{POPUP_FROM_META_KEY, POPUP_OF_META_KEY, POPUP_WINDOWS_META_KEY};
        for key in [POPUP_OF_META_KEY, POPUP_FROM_META_KEY, POPUP_WINDOWS_META_KEY] {
            assert!(guard_client_meta_write("block:test-guard-popup", &meta(key, json!("x"))).is_err());
            assert!(guard_client_meta_write("block:test-guard-popup", &meta(key, serde_json::Value::Null)).is_err());
        }
    }

    #[test]
    fn a_client_cannot_mark_a_pane_as_opened_by_sign_in_test_mode() {
        let key = crate::server::identity_handlers::signin_pane::SIGNIN_TEST_META_KEY;
        assert!(guard_client_meta_write("block:test-guard-signin", &meta(key, json!(true))).is_err());
        assert!(guard_client_meta_write("block:test-guard-signin", &meta(key, serde_json::Value::Null)).is_err());
        let mut m = MetaMapType::new();
        m.insert(key.into(), json!(true));
        assert_eq!(strip_srv_only_keys(&mut m), vec![key], "a new pane from a client starts without it");
    }

    #[test]
    fn a_new_block_from_a_client_starts_without_srv_only_keys() {
        let mut m = MetaMapType::new();
        m.insert("view".into(), json!("browser"));
        m.insert("url".into(), json!("https://example.com"));
        m.insert(OWNER_META_KEY.into(), json!("lark"));
        m.insert(crate::server::browser_popup::POPUP_FROM_META_KEY.into(), json!("https://bank.example"));
        m.insert(crate::server::browser_popup::POPUP_OF_META_KEY.into(), json!("some-pane"));
        let mut removed = strip_srv_only_keys(&mut m);
        removed.sort();
        assert_eq!(removed, vec!["browser:owner_agent", "browser:popup_from", "browser:popup_of"]);
        assert_eq!(m.len(), 2);
        assert!(strip_srv_only_keys(&mut m).is_empty());
    }

    #[test]
    fn other_meta_writes_pass_untouched() {
        record("test-guard-other", "lark");
        guard_client_meta_write(
            "block:test-guard-other",
            &meta("url", json!("https://example.com")),
        )
        .unwrap();
        assert_eq!(owner_of("test-guard-other").as_deref(), Some("lark"));
        forget("test-guard-other");
    }

    fn null_owner() -> MetaMapType {
        let mut m = MetaMapType::new();
        m.insert(OWNER_META_KEY.to_string(), serde_json::Value::Null);
        m
    }

    #[test]
    fn a_take_over_is_named_in_the_agents_next_refusal() {
        let pane = uuid::Uuid::new_v4().to_string();
        record(&pane, "lark");
        guard_client_meta_write(&format!("block:{pane}"), &null_owner()).unwrap();
        assert!(owner_of(&pane).is_none());
        let e = check(Some(&block("browser", None)), None, "lark", &pane).unwrap_err();
        assert!(
            matches!(&e, Denied::Forbidden(m) if m.contains("the user took over pane") && m.contains("just now")),
            "{e:?}"
        );
    }

    #[test]
    fn another_agent_is_not_told_who_lost_the_pane() {
        let pane = uuid::Uuid::new_v4().to_string();
        record(&pane, "lark");
        guard_client_meta_write(&format!("block:{pane}"), &null_owner()).unwrap();
        let e = check(Some(&block("browser", None)), None, "korp", &pane).unwrap_err();
        assert!(
            matches!(&e, Denied::Forbidden(m) if m.contains("not a browser pane you own") && !m.contains("lark") && !m.contains("took over")),
            "{e:?}"
        );
    }

    #[test]
    fn a_pane_that_closed_leaves_no_take_over_note() {
        let pane = uuid::Uuid::new_v4().to_string();
        record(&pane, "lark");
        forget(&pane);
        assert!(owner_of(&pane).is_none());
        assert!(lost_message(&pane, "lark").is_none());
    }

    #[test]
    fn a_pane_never_owned_gets_the_plain_refusal() {
        let pane = uuid::Uuid::new_v4().to_string();
        let e = check(Some(&block("browser", None)), None, "lark", &pane).unwrap_err();
        assert!(matches!(&e, Denied::Forbidden(m) if m.contains("not a browser pane you own")), "{e:?}");
    }

    #[test]
    fn a_new_owner_forgets_the_old_reason() {
        let pane = uuid::Uuid::new_v4().to_string();
        record(&pane, "lark");
        guard_client_meta_write(&format!("block:{pane}"), &null_owner()).unwrap();
        assert!(lost_message(&pane, "lark").is_some());
        record(&pane, "korp");
        assert!(lost_message(&pane, "lark").is_none());
        forget(&pane);
    }

    #[test]
    fn a_taken_over_pane_is_retaken_only_after_give_back() {
        let pane = uuid::Uuid::new_v4().to_string();
        let oref = format!("block:{pane}");
        let b = block("browser", None);
        assert!(may_retake(&b, &pane, "lark", None).is_err(), "a pane never driven");
        record(&pane, "lark");
        guard_client_meta_write(&oref, &null_owner()).unwrap();
        let e = may_retake(&b, &pane, "lark", None).unwrap_err();
        assert!(e.contains("is using it") && e.contains("Give back"), "{e}");
        assert!(may_retake(&b, &pane, "korp", None).is_err(), "another agent never lost it");
        mark_given_back(&pane);
        assert!(may_retake(&b, &pane, "lark", None).is_ok());
        assert!(may_retake(&b, &pane, "LARK", None).is_ok(), "agent ids compare without case");
        assert!(may_retake(&b, &pane, "korp", None).is_err(), "given back to lark, not to korp");
        record(&pane, "lark");
        assert!(may_retake(&b, &pane, "lark", None).is_err(), "retaken: nothing left to retake");
        forget(&pane);
    }

    /// The person's Give back is in the block's meta, so an srv restart (which forgets the lost record) does not undo it.
    #[test]
    fn a_give_back_in_the_blocks_meta_survives_a_restart() {
        let pane = uuid::Uuid::new_v4().to_string();
        let mut b = block("browser", None);
        b.meta.insert(GIVEN_BACK_META_KEY.to_string(), json!("lark"));
        assert!(may_retake(&b, &pane, "lark", None).is_ok());
        assert!(may_retake(&b, &pane, "korp", None).is_err(), "given back to lark only");
        assert!(retaken_meta("lark").get(GIVEN_BACK_META_KEY).is_some_and(|v| v.is_null()), "driving again spends it");
    }

    #[test]
    fn the_person_has_left_after_a_minute_of_no_input_and_no_takeover_click() {
        use std::time::Duration as D;
        assert!(person_has_left(Some(D::from_secs(61)), D::from_secs(300)), "idle 61 s");
        assert!(!person_has_left(Some(D::from_secs(5)), D::from_secs(300)), "typed 5 s ago");
        assert!(!person_has_left(Some(D::from_secs(600)), D::from_secs(10)), "took over 10 s ago");
        assert!(person_has_left(Some(D::MAX), D::from_secs(61)), "never used the page; took over 61 s ago");
        assert!(!person_has_left(Some(D::MAX), D::from_secs(59)), "never used the page; took over 59 s ago");
        assert!(!person_has_left(None, D::from_secs(3600)), "the host could not say");
    }

    #[test]
    fn a_takeover_in_use_is_told_from_one_given_back_or_made_at_a_hand_off() {
        let pane = uuid::Uuid::new_v4().to_string();
        let b = block("browser", None);
        assert!(takeover_in_use(&b, &pane, "lark").is_none(), "never lost");
        record(&pane, "lark");
        guard_client_meta_write(&format!("block:{pane}"), &null_owner()).unwrap();
        assert!(takeover_in_use(&b, &pane, "lark").is_some());
        assert!(takeover_in_use(&b, &pane, "korp").is_none(), "another agent");
        let err = may_retake(&b, &pane, "lark", Some(std::time::Duration::from_secs(4))).unwrap_err();
        assert!(err.contains("last touched 0 s ago") && err.contains("60 s"), "{err}");  // took over just now
        mark_given_back(&pane);
        assert!(takeover_in_use(&b, &pane, "lark").is_none(), "given back");
        record(&pane, "lark");
        forget(&pane);
    }

    #[test]
    fn the_agent_is_told_how_to_get_the_pane_back() {
        let pane = uuid::Uuid::new_v4().to_string();
        record(&pane, "lark");
        guard_client_meta_write(&format!("block:{pane}"), &null_owner()).unwrap();
        let waiting = lost_message(&pane, "lark").unwrap();
        assert!(waiting.contains("When the user presses Give back") && waiting.contains("retake"), "{waiting}");
        mark_given_back(&pane);
        let given = lost_message(&pane, "lark").unwrap();
        assert!(given.contains("The user is done with it") && given.contains("retake"), "{given}");
        record(&pane, "lark");
        forget(&pane);
    }

    #[test]
    fn a_client_cannot_write_the_last_driver_or_the_give_back() {
        for key in [LAST_DRIVER_META_KEY, GIVEN_BACK_META_KEY, TOOK_CONTROL_META_KEY] {
            assert!(guard_client_meta_write("block:test-guard-last", &meta(key, json!("lark"))).is_err(), "{key}");
            assert!(guard_client_meta_write("block:test-guard-last", &meta(key, serde_json::Value::Null)).is_err(), "{key}");
            let mut m = MetaMapType::new();
            m.insert(key.into(), json!("lark"));
            assert_eq!(strip_srv_only_keys(&mut m), vec![key], "a new pane from a client has neither");
        }
    }

    #[test]
    fn who_drives_a_pane_is_the_agent_the_person_or_nobody() {
        let mut m = MetaMapType::new();
        assert_eq!(driver_of(&m), None, "never driven");
        m.insert(OWNER_META_KEY.into(), json!("lark"));
        m.insert(LAST_DRIVER_META_KEY.into(), json!("lark"));
        assert_eq!(driver_of(&m).as_deref(), Some("lark"));
        m.insert(OWNER_META_KEY.into(), serde_json::Value::Null);
        assert_eq!(driver_of(&m).as_deref(), Some("person"), "taken over from lark");
        m.insert(GIVEN_BACK_META_KEY.into(), json!("lark"));
        assert_eq!(driver_of(&m), None, "given back: nobody drives it");
        m.remove(GIVEN_BACK_META_KEY);
        for (k, v) in released_meta() {
            assert!(v.is_null(), "{k}");
            m.insert(k, v);
        }
        assert_eq!(driver_of(&m), None, "released");
        let took = took_control_meta("lark");
        assert_eq!(took.get(TOOK_CONTROL_META_KEY), Some(&json!(true)));
        assert_eq!(took.get(OWNER_META_KEY), Some(&json!("lark")));
        assert!(took.get(GIVEN_BACK_META_KEY).is_some_and(|v| v.is_null()));
    }

    #[test]
    fn an_agent_driving_shows_as_owner_and_last_driver() {
        let m = driver_meta("lark");
        assert_eq!(m.get(OWNER_META_KEY), Some(&json!("lark")));
        assert_eq!(m.get(LAST_DRIVER_META_KEY), Some(&json!("lark")));
    }

    #[test]
    fn how_long_ago_reads_in_words() {
        use std::time::Duration;
        assert_eq!(ago(Duration::from_secs(5)), "just now");
        assert_eq!(ago(Duration::from_secs(61 * 60)), "61 min ago");
        assert_eq!(ago(Duration::from_secs(5 * 3600)), "5 h ago");
    }
}
