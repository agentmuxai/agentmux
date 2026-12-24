// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pin change an agent asked for that went to review: what srv keeps for it, where it stands, and how it ends
//! (`SPEC_UNVOUCHED_PIN_CHANGES_REVIEWED_BY_THE_SUPER_AGENT`, sections 4 to 7).
//!
//! The request itself is a sensitive request (`sender_key_repin` or `sender_pin_forget`), filed by `pin_ask`; its facts are only
//! srv's own record of the pin and of what was refused for the name. This keeps, by the request's id, what the countdown's end
//! needs and what the asking agent's next call is answered from. When the countdown ends unvetoed the change is made here, as
//! the agent that asked, after checking again that the pin and what was refused are what was shown and that no refusal check
//! stands against it; the pin log says who asked, which super agent approved, and that the countdown ended unvetoed.

use std::sync::{LazyLock, Mutex, MutexGuard};

use serde_json::{json, Value};

use super::pin_ask::describe;
use super::pins::{change, Change, Review};
use super::*;
use crate::backend::rpc_types::CommandPinsChangeData;
use crate::backend::sensitive_requests::{self as requests, Request, Status};
use crate::sagas::sensitive_window as window;

/// The sensitive operation of a move and of a forget.
pub(crate) const OP_MOVE: &str = "sender_key_repin";
pub(crate) const OP_FORGET: &str = "sender_pin_forget";

/// Requests that may wait at once.
const MAX_KEPT: usize = 64;
/// How long a no (the super agent's or the person's) is answered again without asking, in milliseconds.
const DECLINED_FOR_MS: i64 = 10 * 60 * 1000;

/// What one agent's call means: the same call again is asking where the same request stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Key {
    pub change: String,
    pub kind: String,
    pub agent: String,
    pub channel: String,
    pub asker: String,
    pub expect: String,
}

/// What the end of the countdown needs, from srv's record at filing.
#[derive(Debug, Clone)]
pub(crate) struct Held {
    pub change: String,
    pub kind: String,
    pub agent_id: String,
    pub channel: String,
    /// The pinned key's fingerprint or install label, and the refused one, as shown.
    pub from: String,
    pub to: String,
    /// The same, whole: what the end of the countdown compares.
    pub from_full: String,
    pub to_full: String,
    pub asker_slug: String,
}

#[derive(Default)]
struct Table {
    held: Vec<(String, Held)>,
    keys: Vec<(Key, String)>,
}

static TABLE: LazyLock<Mutex<Table>> = LazyLock::new(|| Mutex::new(Table::default()));

fn table() -> MutexGuard<'static, Table> {
    TABLE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The operation for a change.
pub(crate) fn op_for(change: &str) -> &'static str {
    if change == "forget" {
        OP_FORGET
    } else {
        OP_MOVE
    }
}

/// The pin as a request's facts name it: `lan`, or `wan <channel>`.
pub(crate) fn pin_label(kind: &str, channel: &str) -> String {
    if kind == "lan" {
        "lan".to_string()
    } else {
        format!("wan {channel}")
    }
}

fn how_of(change: &str) -> Change {
    if change == "forget" {
        Change::Forget
    } else {
        Change::Adopt
    }
}

/// Whether another request can wait: the ones the registry has dropped are forgotten first.
pub(crate) fn has_room() -> bool {
    let mut t = table();
    let gone = |id: &str| requests::registry().get(id).is_none();
    t.held.retain(|(id, _)| !gone(id));
    t.keys.retain(|(_, id)| !gone(id));
    t.held.len() < MAX_KEPT
}

/// Keeps what a filed request needs, and that this agent's call is this request.
pub(crate) fn remember(id: &str, key: Key, held: Held) {
    let mut t = table();
    if !t.held.iter().any(|(i, _)| i == id) {
        t.held.push((id.to_string(), held));
    }
    t.keys.retain(|(k, _)| *k != key);
    t.keys.push((key, id.to_string()));
}

fn take(id: &str) -> Option<Held> {
    let mut t = table();
    let at = t.held.iter().position(|(i, _)| i == id)?;
    Some(t.held.remove(at).1)
}

fn forget_key(key: &Key) {
    table().keys.retain(|(k, _)| k != key);
}

/// Where this agent's request for this change stands, if it has one that is not forgotten: what the agent's call is answered with.
/// A request that ended (made, stopped or expired) is told once, and the same call after that files afresh; a no is told again
/// for `DECLINED_FOR_MS`.
pub(crate) fn status(key: &Key, now_ms: i64) -> Option<Value> {
    let id = table().keys.iter().find(|(k, _)| k == key).map(|(_, id)| id.clone())?;
    let Some(r) = requests::registry().get(&id) else {
        forget_key(key);
        return None;
    };
    let declined_until = r.ended_ms.unwrap_or(now_ms) + DECLINED_FOR_MS;
    match r.status {
        Status::Done | Status::Failed | Status::Expired | Status::Unknown => forget_key(key),
        Status::Denied | Status::Vetoed if now_ms >= declined_until => {
            forget_key(key);
            return None;
        }
        _ => {}
    }
    let by = r.decided_by.as_deref().map_or("no super agent reviewed it".to_string(), |a| format!("approved by {a}"));
    Some(match r.status {
        Status::Asked => json!({ "status": "in_review", "request_id": id, "note": "the super agent has it; ask again with the same arguments to see where it stands" }),
        Status::Pending | Status::Running => {
            let left = window::status(&id).map_or(0, |w| ((w.deadline_ms - now_ms).max(0) + 999) / 1000);
            json!({ "status": "countdown", "seconds_left": left, "request_id": id, "note": format!("{by}; the person can still veto it, and when the countdown ends unvetoed the pin changes") })
        }
        Status::Done => json!({ "status": "allowed", "request_id": id, "note": "the pin was changed" }),
        Status::Failed => json!({ "status": "refused", "request_id": id, "reason": window::status(&id).and_then(|w| w.error).unwrap_or_else(|| "it could not be done".to_string()) }),
        Status::Denied | Status::Vetoed => {
            let retry = ((declined_until - now_ms).max(0) + 999) / 1000;
            let why = if r.status == Status::Vetoed { "the person stopped it".to_string() } else { r.deny_reason.clone() };
            json!({ "status": "declined", "request_id": id, "reason": why, "retry_after_seconds": retry, "note": "it is not asked again for a while" })
        }
        Status::Expired => json!({ "status": "expired", "request_id": id, "note": "nobody reviewed it in time; ask again if the change is still needed" }),
        Status::Unknown => json!({ "status": "refused", "request_id": id, "reason": "it was under way, and AgentMux can't say whether it happened; look at the pin before you ask again" }),
        Status::Cancelled => {
            forget_key(key);
            return None;
        }
    })
}

/// The request still open for this pin, for the pins screen's "a change is under review".
pub(crate) fn open_for(kind: &str, agent: &str, channel: &str) -> Option<String> {
    let pin = pin_label(kind, channel);
    [OP_MOVE, OP_FORGET].into_iter().find_map(|op| {
        requests::registry().open_matching(op, "agent", &agent.to_lowercase()).into_iter().find(|r| r.facts.get("pin").is_some_and(|p| *p == pin)).map(|r| r.id)
    })
}

/// One pin log line for a change that was refused, at filing or when the countdown ended: who asked, which pin, from what to
/// what, and why.
pub(crate) fn note_refused(held: &Held, why: &str, when: &str, approved_by: Option<&str>) {
    let entry = json!({
        "action": "refused",
        "change": held.change,
        "kind": held.kind,
        "agent": held.agent_id,
        "channel": (!held.channel.is_empty()).then_some(&held.channel),
        "from": held.from,
        "to": (!held.to.is_empty()).then_some(&held.to),
        "by": held.asker_slug,
        "approved_by": approved_by,
        "when": when,
        "why": why,
    });
    crate::server::reactive::lan_continuity::audit(&entry);
}

/// The countdown ended unvetoed: makes the change, as the agent that asked, if it is still exactly what was shown.
pub(crate) async fn run_after_countdown(state: AppState, request: Request) -> Result<(), String> {
    let held = take(&request.id).ok_or("the request this was filed for is no longer known; ask again with Agents ask_pin_change")?;
    let done = apply(&state, &held, &request);
    if let Err(why) = &done {
        note_refused(&held, why, "countdown_ended", request.decided_by.as_deref());
    }
    done
}

fn apply(state: &AppState, held: &Held, request: &Request) -> Result<(), String> {
    let how = how_of(&held.change);
    let expect = if how == Change::Adopt { held.to.clone() } else { held.from.clone() };
    let shown = describe(state, &held.kind, Some(&expect), how, &held.agent_id, &held.channel)
        .map_err(|r| format!("the pin or what was refused for {} is not what was shown ({}), so nothing was changed; ask again", held.agent_id, r.message))?;
    if shown.from_full != held.from_full || shown.to_full != held.to_full {
        return Err(format!("the pin for {} is not the one that was shown, so nothing was changed; ask again", held.agent_id));
    }
    let refused = super::pin_checks::refuse_retired(state, &held.kind, &held.agent_id, how)
        .or_else(|| super::pin_checks::refuse_reason(&held.kind, &held.agent_id, &held.channel, how, agentmux_common::time::now_secs()));
    if let Some(why) = refused {
        return Err(format!("stopped when the countdown ended: {why}"));
    }
    let req = CommandPinsChangeData { kind: held.kind.clone(), agent_id: held.agent_id.clone(), channel: (!held.channel.is_empty()).then(|| held.channel.clone()), expect: (how == Change::Adopt).then(|| held.to.clone()) };
    let review = Review { asker: &held.asker_slug, approver: request.decided_by.as_deref(), request_id: &request.id };
    change(state, &req, how, Some(&review))
}

/// A pin just changed, whichever way: ends the requests still open for it (the person moved it in the window, say), so none runs a
/// second time, and tells the agents that asked. `except` is the request that made the change.
pub(crate) fn pin_changed(state: &AppState, kind: &str, agent: &str, channel: &str, except: Option<&str>) {
    let pin = pin_label(kind, channel);
    for op in [OP_MOVE, OP_FORGET] {
        for r in requests::registry().open_matching(op, "agent", &agent.to_lowercase()).into_iter().filter(|r| r.facts.get("pin").is_some_and(|p| *p == pin) && Some(r.id.as_str()) != except) {
            if r.status == Status::Pending {
                window::cancelled(state, &r.id);
            }
            if requests::registry().finish(&r.id, Status::Done, agentmux_common::time::now_ms()).is_ok() {
                take(&r.id);
                window::tell_askers(&r, &format!("[AgentMux] The pin for {} was changed another way, so your request to {} is no longer needed.", crate::backend::reactive::sanitize::quote_in_system_note(agent), crate::backend::reactive::sanitize::quote_in_system_note(&r.summary)));
            }
        }
    }
}

/// The person vetoed the countdown: the pin log says so, as the person's.
pub(crate) fn note_vetoed(request: &Request) {
    if !matches!(request.op.as_str(), OP_MOVE | OP_FORGET) {
        return;
    }
    take(&request.id);
    let pin = request.facts.get("pin").cloned().unwrap_or_default();
    let (kind, channel) = pin.split_once(' ').map_or((pin.as_str(), ""), |(k, c)| (k, c));
    let entry = json!({
        "action": "vetoed",
        "kind": kind,
        "agent": request.facts.get("agent"),
        "channel": (!channel.is_empty()).then_some(channel),
        "from": request.facts.get("from"),
        "to": request.facts.get("to"),
        "by": request.requester_slug,
        "approved_by": request.decided_by,
        "vetoed_by": "person",
    });
    crate::server::reactive::lan_continuity::audit(&entry);
}
