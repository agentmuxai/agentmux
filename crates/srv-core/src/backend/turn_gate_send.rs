// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent that needs the person (`turn_gate`) may send to other agents (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md §6).
//!
//! - **Free:** a message to its lead, to the front door, or to an agent that has messaged it since it was marked, so it can still report and
//!   answer. Anything else it sends to an agent it has not been in touch with, a send that carries files, and a run of sends to many
//!   agents in a minute, is held for the person (`enforce`) or counted (`shadow`).
//! - **Carried:** a message that asks for work (not a reply) from a marked agent marks its recipient with the same roots, so one answer at
//!   a root lifts what was carried from it. Every message a marked agent sends says so in its marker (`SENDER_MARKED=1`), whoever receives it.
//!
//! The decision about a send is made where the message is accepted (`server::turn_gate_layer::hold_send`); the carrying where it is
//! delivered (`reactive::handler`), by the same request, so the marker and the mark cannot differ.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use super::reactive::handler::{Handler, LookupOutcome};
use super::reactive::types::InjectionRequest;
use super::{jekt_v2, turn_gate};

/// The route of the signed send: the MCP server's `Message` tool, which no agent token is checked on.
pub const SEND_ROUTE: &str = "/agentmux/reactive/inject";
/// The rows of a held send.
pub const ROW_FIRST_CONTACT: &str = "Message.first_contact";
pub const ROW_BROADCAST: &str = "Message.broadcast";
pub const ROW_FILES: &str = "Message.files";
/// The agent every marked agent may still reach: the one the operator works with.
pub const FRONT_DOOR: &str = "agenty";
/// The marker field a message of a marked agent carries.
pub const MARKER_FIELD: &str = " SENDER_MARKED=1";

const WINDOW_MS: u64 = 60_000;
/// Agents a marked agent may meet for the first time in a minute before its sends read as a broadcast.
const BROADCAST_SHAPED: usize = 4;
/// Agents a marked agent may send work to in a minute.
const CARRY_LIMIT: usize = 10;
/// Agents remembered as having messaged a marked agent.
const MAX_HEARD: usize = 64;
/// Tasks remembered as filed by a marked agent, and for how long.
const MAX_TASKS: usize = 4096;
const TASK_KEEP_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// How far up the seats a lead is looked for.
const MAX_LEADS: usize = 8;

/// What the gate needs to know about one send.
pub struct Facts<'a> {
    /// The agent the sender addressed, as it wrote it.
    pub target: &'a str,
    pub files: bool,
    /// Whether the message asks for work: it carries the mark.
    pub carries_work: bool,
    /// Whether the target is the sender's lead, or above it.
    pub is_lead: bool,
}

struct Sent {
    at_ms: u64,
    target: String,
    carried: bool,
    first_contact: bool,
}

#[derive(Default)]
struct State {
    /// Per marked agent: the agents that have messaged it since it was marked, as they name themselves, lower-cased.
    heard: HashMap<String, Vec<String>>,
    /// Per marked agent: its sends in the last minute.
    sent: HashMap<String, VecDeque<Sent>>,
    /// Tasks a marked agent filed or assigned: the roots of its mark and its name, by task.
    tasks: HashMap<String, FiledTask>,
}

struct FiledTask {
    /// The block of the agent that filed or assigned it.
    filer: String,
    /// The filer alone once one of them is the root of a pane that is gone; none when the filer's pane is gone too.
    roots: Vec<String>,
    /// How far the message that marked the filer was proven.
    trust: String,
    from: String,
    at_ms: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    f(STATE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(State::default))
}

fn name_of(who: &str) -> String {
    who.trim().to_ascii_lowercase()
}

/// A message from `from` reached the marked agent in `block_id`: it may be answered.
pub fn note_heard(block_id: &str, from: &str) {
    let from = name_of(from);
    if from.is_empty() {
        return;
    }
    with_state(|s| {
        let heard = s.heard.entry(block_id.to_string()).or_default();
        if !heard.contains(&from) && heard.len() < MAX_HEARD {
            heard.push(from);
        }
    });
}

/// The agent in `block_id` is no longer marked: what was remembered of it goes.
pub fn forget(block_id: &str) {
    with_state(|s| {
        s.heard.remove(block_id);
        s.sent.remove(block_id);
    });
}

/// The row that holds a send of the marked agent in `block_id`, or none when it goes. Every call is counted as a send of the agent.
pub fn row_of(block_id: &str, facts: &Facts<'_>, now_ms: u64) -> Option<&'static str> {
    let target = name_of(facts.target);
    with_state(|s| {
        let reachable = facts.is_lead || target == FRONT_DOOR || s.heard.get(block_id).is_some_and(|h| h.contains(&target));
        let sent = s.sent.entry(block_id.to_string()).or_default();
        sent.retain(|o| now_ms.saturating_sub(o.at_ms) < WINDOW_MS);
        sent.push_back(Sent { at_ms: now_ms, target, carried: facts.carries_work, first_contact: !reachable });
        let distinct = |keep: &dyn Fn(&Sent) -> bool| sent.iter().filter(|o| keep(o)).map(|o| o.target.as_str()).collect::<std::collections::HashSet<_>>().len();
        if facts.files {
            Some(ROW_FILES)
        } else if facts.carries_work && distinct(&|o| o.carried) > CARRY_LIMIT {
            Some(ROW_BROADCAST)
        } else if reachable {
            None
        } else if distinct(&|o| o.first_contact) >= BROADCAST_SHAPED {
            Some(ROW_BROADCAST)
        } else {
            Some(ROW_FIRST_CONTACT)
        }
    })
}

/// The marked agent whose block is `filer` filed or assigned the task `task_id`: whoever it reaches is marked with the filer's roots.
pub fn note_task(task_id: &str, filer: &str, from: &str, at_ms: u64) {
    let roots = turn_gate::roots_of(filer);
    if roots.is_empty() {
        return;
    }
    let trust = turn_gate::mark_of(filer).map(|m| m.trust).unwrap_or_default();
    with_state(|s| {
        s.tasks.retain(|_, t| at_ms.saturating_sub(t.at_ms) < TASK_KEEP_MS);
        if s.tasks.len() < MAX_TASKS {
            s.tasks.insert(task_id.to_string(), FiledTask { filer: filer.to_string(), roots, trust, from: from.to_string(), at_ms });
        }
    });
}

/// The blocks in `gone` held marks and no longer exist. A task filed with one of them among its roots now stands on the
/// agent that filed it, as a message carried from one becomes its receiver's own: it carries while that agent stands as a
/// root, so the person's answer there ends it. When the filer's pane is gone too, it marks whoever it reaches as their own.
pub fn roots_gone(gone: &[String]) {
    with_state(|s| {
        for task in s.tasks.values_mut().filter(|t| t.roots.iter().any(|root| gone.contains(root))) {
            task.roots = if gone.contains(&task.filer) { Vec::new() } else { vec![task.filer.clone()] };
        }
    });
}

/// The text of the task `task_id` reached the agent in `block_id` (it was started on it, or it claimed it). When a marked agent filed or
/// assigned it, or `by_block` is the marked agent that started it, the agent is marked with their roots.
pub fn task_reached(task_id: &str, block_id: &str, by_block: Option<&str>, by_name: &str, at_ms: u64) {
    let filed = with_state(|s| s.tasks.get(task_id).map(|t| (t.roots.clone(), t.from.clone(), t.trust.clone())));
    let started = by_block.map(turn_gate::roots_of).unwrap_or_default();
    let (mut roots, from) = match filed {
        // A root's pane and the filer's are both gone ([`roots_gone`]): it can be answered only where it arrives.
        Some((roots, from, trust)) if roots.is_empty() => return turn_gate::mark(block_id, &from, &trust, task_id, at_ms),
        Some((roots, ..)) if !started.is_empty() => ([started, roots].concat(), by_name.to_string()),
        Some((roots, from, _)) => (roots, from),
        None => (started, by_name.to_string()),
    };
    // A root the person has since answered carries nothing.
    roots.retain(|root| turn_gate::stands_as_root(root));
    let Some(trust) = roots.first().and_then(|root| turn_gate::mark_of(root)).map(|m| m.trust) else { return };
    turn_gate::mark_carried(block_id, &from, &trust, task_id, at_ms, &roots);
}

/// Whether `target` (as the sender wrote it, and as the agent it names here, when it names one) is a lead of the agent `sender_uid`, primary or
/// further, or a lead above one, following the seats `leads_of` reads (every lead of an agent). A lead on another computer is only named, so
/// the walk does not go on from it.
pub fn leads_include(sender_uid: &str, target: &str, target_uid: Option<&str>, leads_of: impl Fn(&str) -> Vec<String>) -> bool {
    let named = name_of(target);
    let mut seen = std::collections::HashSet::from([sender_uid.to_string()]);
    let mut frontier = vec![sender_uid.to_string()];
    for _ in 0..MAX_LEADS {
        let mut next = Vec::new();
        for at in &frontier {
            for lead in leads_of(at) {
                if name_of(&lead) == named || target_uid == Some(lead.as_str()) {
                    return true;
                }
                if !super::agent_seat::is_remote_lead(&lead) && seen.insert(lead.clone()) {
                    next.push(lead);
                }
            }
        }
        if next.is_empty() {
            return false;
        }
        frontier = next;
    }
    false
}

/// Whether a message asks for work and so carries the mark: its kind is work, it carries files or names a task, and it is not a reply.
pub fn carries_work(req: &InjectionRequest) -> bool {
    let kind_is_work = matches!(jekt_v2::settle(&jekt_v2::Terms::of(req)), Ok((jekt_core::envelope::Kind::Work, _)));
    let files = req.files.as_ref().is_some_and(|f| !f.is_empty());
    let names_task = req.terms.as_deref().is_some_and(|t| t.task.is_some());
    (kind_is_work || files || names_task) && req.in_reply_to.is_none()
}

/// The sender of a message that is being delivered: the block its token named when it was accepted, and whether that agent needs the person.
pub struct Sender {
    block: Option<String>,
    marked: bool,
}

impl Sender {
    /// `uid` is the sender's, as its token named it when the message was accepted.
    pub fn of(handler: &Handler, uid: &str) -> Self {
        let uid = uid.trim();
        let found = if uid.is_empty() { LookupOutcome::NotFound } else { handler.lookup_delivery_target(uid) };
        let block = match found {
            LookupOutcome::One(reg) => Some(reg.block_id),
            LookupOutcome::Ambiguous(_) | LookupOutcome::NotFound => None,
        };
        let marked = block.as_deref().is_some_and(|b| turn_gate::mark_of(b).is_some());
        Sender { block, marked }
    }

    /// Whether the delivery of `req` from this sender marks the recipient with the sender's roots.
    pub fn would_mark(&self, req: &InjectionRequest) -> bool {
        self.marked && carries_work(req)
    }

    /// The marker block of the message, with the field that says its sender needs the person when it does.
    pub fn wrap(&self, wrapped: String) -> String {
        if self.marked { with_sender_marked(wrapped) } else { wrapped }
    }

    /// The message was delivered to the agent in `recipient`. A marked recipient may answer who sent it; a message that asks for work from a
    /// marked sender marks the recipient with the sender's roots.
    pub fn delivered(&self, req: &InjectionRequest, recipient: &str, msg_id: &str, at_ms: u64) {
        // Only a sender the host knows by its token is remembered as one to answer: a name an unproven message claims is not.
        let Some(sender) = self.block.as_deref() else { return };
        let from = req.source_agent.as_deref().unwrap_or("");
        if self.marked && carries_work(req) {
            let trust = super::reactive::sanitize::delivery_how(req).1;
            turn_gate::mark_carried(recipient, from, &trust, msg_id, at_ms, &turn_gate::roots_of(sender));
        }
        if turn_gate::mark_of(recipient).is_some() {
            note_heard(recipient, from);
        }
    }
}

/// `wrapped`, a marker block AgentMux wrote, with the field that says its sender needs the person.
pub fn with_sender_marked(wrapped: String) -> String {
    let Some((tag, rest)) = wrapped.split_once('\n') else { return wrapped };
    match tag.rfind(" MSGID=") {
        Some(at) => format!("{}{MARKER_FIELD}{}\n{rest}", &tag[..at], &tag[at..]),
        None => wrapped,
    }
}

#[cfg(test)]
#[path = "turn_gate_send_tests.rs"]
mod tests;
