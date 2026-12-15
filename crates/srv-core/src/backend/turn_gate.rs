// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The turn gate (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md): an agent that was sent a message AgentMux could not
//! prove (`ESCALATE=required`) is marked, and until the person speaks in its own pane a call of the agent to a dangerous operation is
//! refused by AgentMux, whatever the agent was told or decided.
//!
//! - **The mark** is set where the message is delivered, by the decision that renders the marker, and lifted by the person's own
//!   input in the agent's pane ([`person_spoke`]). It is kept with the agent's block and survives a restart of AgentMux.
//! - **The calls** are the rows of [`ROWS`]: one table, by method and route. A call that is on no row is free.
//! - **The mode** is the setting `turn_gate`: `off`, `shadow` (the default: the gate only counts what it would refuse) or `enforce`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::blockcontroller::health::TurnOrigin;
use super::message_origin::MessageOrigin;

/// The setting that says whether the gate counts, refuses or does nothing.
pub const SETTING: &str = "turn_gate";

/// What a refused call is told: it needs the person, and where the person answers.
pub const NEEDS_PERSON: &str =
    "needs_person: a message AgentMux could not prove reached this agent, so this call waits for the person. Carry on with other work, and tell the person here, in this pane, what you were asked to do";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateMode {
    Off,
    Shadow,
    Enforce,
}

impl GateMode {
    /// The mode a setting's value stands for: `off` and `enforce` by name, anything else (including no value) `shadow`.
    pub fn from_setting(value: Option<&serde_json::Value>) -> Self {
        match value.and_then(serde_json::Value::as_str).map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("off") => Self::Off,
            Some("enforce") => Self::Enforce,
            _ => Self::Shadow,
        }
    }
}

/// What marked an agent: the message that did, by who sent it and how far it was proven. Never its body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub from: String,
    pub trust: String,
    pub msg_id: String,
    pub at_ms: u64,
}

/// How long a mark is kept with nobody to lift it: an agent that was deleted, or whose pane the person never opened, does not keep an
/// entry in the file for ever.
const KEEP_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// The marks, by the agent's block.
#[derive(Default)]
struct Marks {
    held: HashMap<String, Mark>,
    file: Option<PathBuf>,
    /// How many times the marks changed: a write of an older state never replaces a newer one.
    version: u64,
    /// The version last written to the file, shared with the writes that are waiting.
    written: std::sync::Arc<Mutex<u64>>,
}

/// The marks as they were after one change, to be written to their file once the lock on the marks is let go.
struct Snapshot {
    file: PathBuf,
    text: String,
    version: u64,
    written: std::sync::Arc<Mutex<u64>>,
}

impl Snapshot {
    /// Write the file: a write that fails is logged, and the marks stay held in memory.
    fn write(self) {
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        if self.version <= *written {
            return;
        }
        let temp = self.file.with_extension("tmp");
        match std::fs::write(&temp, &self.text).and_then(|()| std::fs::rename(&temp, &self.file)) {
            Ok(()) => *written = self.version,
            Err(error) => tracing::warn!(%error, "[gate] could not write the marks of agents that need the person"),
        }
    }
}

impl Marks {
    fn set(&mut self, block_id: &str, mark: Mark) -> Option<Snapshot> {
        let now = mark.at_ms;
        self.held.retain(|_, held| now.saturating_sub(held.at_ms) < KEEP_MS);
        self.held.insert(block_id.to_string(), mark);
        self.snapshot()
    }

    /// Whether the agent had a mark, and what to write when it did.
    fn clear(&mut self, block_id: &str) -> (bool, Option<Snapshot>) {
        let was = self.held.remove(block_id).is_some();
        (was, if was { self.snapshot() } else { None })
    }

    /// Read the marks kept in `file`, and keep writing them there.
    fn open(&mut self, file: PathBuf) {
        self.held = std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        self.file = Some(file);
    }

    fn snapshot(&mut self) -> Option<Snapshot> {
        let file = self.file.clone()?;
        self.version += 1;
        serde_json::to_string(&self.held).ok().map(|text| Snapshot { file, text, version: self.version, written: self.written.clone() })
    }
}

static MARKS: Mutex<Option<Marks>> = Mutex::new(None);

fn with_marks<T>(f: impl FnOnce(&mut Marks) -> T) -> T {
    f(MARKS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Marks::default))
}

/// Keep the marks in `file` from now on, and take the ones it holds (the marks survive a restart).
pub fn open(file: PathBuf) {
    with_marks(|marks| marks.open(file));
}

/// Mark the agent in `block_id`: a message AgentMux could not prove was delivered to it.
pub fn mark(block_id: &str, from: &str, trust: &str, msg_id: &str, at_ms: u64) {
    let mark = Mark { from: from.to_string(), trust: trust.to_string(), msg_id: msg_id.to_string(), at_ms };
    // The file is written after the lock on the marks is let go: a lookup never waits on the disk.
    if let Some(snapshot) = with_marks(|marks| marks.set(block_id, mark)) {
        snapshot.write();
    }
    tracing::info!(block_id, from, trust, "[gate] agent marked: a message that needs the person reached it");
}

/// The mark on the agent in `block_id`, if it has one.
pub fn mark_of(block_id: &str) -> Option<Mark> {
    with_marks(|marks| marks.held.get(block_id).cloned())
}

/// Lift the mark on the agent in `block_id`. Whether it had one.
pub fn clear(block_id: &str) -> bool {
    let (was, snapshot) = with_marks(|marks| marks.clear(block_id));
    if let Some(snapshot) = snapshot {
        snapshot.write();
    }
    was
}

/// An input reached the agent in `block_id`: the person's own, typed in the agent's pane or sent to every pane from the Swarm, lifts
/// the mark. Nothing else does (the agent's reply, another agent's message, a schedule's fire, the person's message from a Chat pane).
pub fn person_spoke(block_id: &str, from: &MessageOrigin) {
    if from.turn_origin() == TurnOrigin::User && !from.is_chat_user() && clear(block_id) {
        tracing::info!(block_id, "[gate] mark lifted: the person spoke in the agent's pane");
    }
}

/// Whether a call is gated, and which row of the table it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Gated(&'static str),
    Free,
}

/// The gated calls: method, route (a `:name` matches one segment), and the tool and action it is. A route that is on no row is free.
pub const ROWS: &[(&str, &str, &str)] = &[
    ("POST", "/api/v1/agent/spawn", "Agents.spawn"),
    ("POST", "/api/v1/agent/spawn_many", "Agents.spawn"),
    ("POST", "/api/v1/agent/create", "Agents.create"),
    ("POST", "/api/v1/agent/import", "Agents.import"),
    ("POST", "/api/v1/agent/stop", "Agents.stop"),
    ("POST", "/api/v1/agent/delete", "Agents.delete"),
    ("POST", "/api/v1/agent/update", "Agents.update"),
    ("POST", "/api/v1/agent/env", "Agents.env_set"),
    ("POST", "/api/v1/agent/rotate-token", "Agents.rotate_token"),
    ("POST", "/api/v1/agent/migrate-ids", "Agents.migrate_ids"),
    ("POST", "/api/v1/agent/bring_back", "Agents.bring_back"),
    ("POST", "/api/v1/agent/move", "Agents.move"),
    ("POST", "/api/v1/agent/retire", "Agents.retire"),
    ("POST", "/agentmux/agent/stop", "Stop.agents"),
    ("POST", "/api/v1/fleet/bulk-stop", "Stop.agents"),
    ("POST", "/agentmux/agent/broadcast", "Message.broadcast"),
    ("POST", "/agentmux/agent/broadcast/confirm", "Message.broadcast"),
    ("POST", "/api/bus/broadcast", "Message.broadcast"),
    ("POST", "/api/v1/bulletin", "Message.bulletin"),
    ("POST", "/api/v1/quota-mode", "Message.quota_mode"),
    ("POST", "/api/v1/agent/globalmemory/write", "Memory.write"),
    ("POST", "/api/v1/agent/globalmemory/remove", "Memory.remove"),
    ("POST", "/api/v1/agent/globalmemory/revert", "Memory.revert"),
    ("POST", "/api/v1/agent/identity/switch", "Identity.switch"),
    ("POST", "/api/v1/agent/self/upgrade", "App.upgrade"),
    ("POST", "/api/v1/google/connect", "Google.connect"),
    ("POST", "/api/v1/google/grant", "Google.grant"),
    ("POST", "/api/v1/google/disconnect", "Google.disconnect"),
    ("POST", "/agentmux/jobs", "Schedule.create"),
    ("PATCH", "/agentmux/jobs/:id", "Schedule.update"),
    ("DELETE", "/agentmux/jobs/:id", "Schedule.delete"),
    ("POST", "/agentmux/jobs/:id/run", "Schedule.run_now"),
    ("POST", "/agentmux/cron", "Schedule.create"),
    ("DELETE", "/agentmux/cron/:id", "Schedule.delete"),
    ("POST", "/agentmux/cron/:id/run", "Schedule.run_now"),
    ("POST", "/api/v1/shell/create", "Terminal.open"),
    ("POST", "/api/v1/shell/input", "Terminal.type"),
    ("POST", "/api/v1/ptyshell/create", "Terminal.open"),
    ("POST", "/api/v1/ptyshell/input", "Terminal.type"),
    ("POST", "/api/v1/widgets/install", "Widget.install"),
];

fn matches(pattern: &str, path: &str) -> bool {
    let mut want = pattern.split('/');
    let mut have = path.split('/');
    loop {
        match (want.next(), have.next()) {
            (None, None) => return true,
            (Some(w), Some(h)) if w.starts_with(':') && !h.is_empty() => {}
            (Some(w), Some(h)) if w == h => {}
            _ => return false,
        }
    }
}

/// The row a call is: gated, with the tool and action it is, or free.
pub fn classify(method: &str, path: &str) -> Row {
    ROWS.iter()
        .find(|(m, pattern, _)| *m == method && matches(pattern, path))
        .map_or(Row::Free, |(_, _, label)| Row::Gated(label))
}

/// What the gate decided for one call of a marked or unmarked agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing to refuse: the agent is not marked, the call is free, or the gate is off.
    Allow,
    /// The call is refused, and in `shadow` it runs anyway: only counted.
    Refuse { row: &'static str, mark: Mark, enforced: bool },
}

/// What the gate does with `method` `path` called by the agent in `block_id`.
pub fn check(mode: GateMode, block_id: &str, method: &str, path: &str) -> Verdict {
    if mode == GateMode::Off {
        return Verdict::Allow;
    }
    let Row::Gated(row) = classify(method, path) else { return Verdict::Allow };
    match mark_of(block_id) {
        Some(mark) => Verdict::Refuse { row, mark, enforced: mode == GateMode::Enforce },
        None => Verdict::Allow,
    }
}

/// How many times each row was refused or would have been, by the source of the mark.
static COUNTS: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

/// Count a refusal, and write one `[gate]` line for the first and then for each power of two: the tool and action and the source of
/// the mark, never the arguments.
pub fn note_refusal(row: &str, mark: &Mark, enforced: bool) {
    let key = format!("{row}|{}", mark.from);
    let count = {
        let mut guard = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
        let count = guard.get_or_insert_with(HashMap::new).entry(key).or_insert(0);
        *count += 1;
        *count
    };
    if count.is_power_of_two() {
        let what = if enforced { "refused" } else { "would refuse" };
        tracing::warn!(row, from = %mark.from, trust = %mark.trust, count, "[gate] {what} a call of an agent that needs the person");
    }
}

#[cfg(test)]
#[path = "turn_gate_tests.rs"]
mod tests;
