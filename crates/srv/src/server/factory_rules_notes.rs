// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tells an agent when its factory rules change (`docs/specs/SPEC_FACTORY_RULES_2026_12_24.md` section 4): a new seat,
//! someone new answering to it, or a new lead. A seat has several writers (the app, the `Agents` tool, another AgentMux
//! on this computer, a spawn), so this does not hook them. It compares what the agent would be told now with what its
//! conversation has, which is the rules in the startup file its process started on or the last note since. It compares
//! as a message is about to be given to the agent, so the note goes with that message, and it starts no turn. A change
//! while a turn runs joins the turn, on [`super::startup_refresh`]'s checks.
//!
//! It also adds the rules' reminder to the answer of a message sent past the sender's lead (section 5).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use crate::backend::global_recipient::Recipient;
use crate::backend::obj::{self, Block};
use crate::backend::reactive::held_notes;
use crate::server::AppState;

/// The held note's key when the rules themselves changed, and when only the line naming the seat did: a later note of
/// the same kind replaces the earlier one, and a line never replaces the whole text.
const RULES_KEY: &str = "factory-rules-changed";
const SEAT_KEY: &str = "factory-seat-changed";

/// The jobs taken from each pane's agent that its latest note names, by block id.
static ENDED: LazyLock<Mutex<HashMap<String, Vec<String>>>> = LazyLock::new(Default::default);

/// Who has been reminded about writing to whom: once is enough.
static REMINDED: LazyLock<Mutex<HashSet<(String, String)>>> = LazyLock::new(Default::default);

/// Adds `reminder` to `answer` when the message an agent just sent, and srv took, went past the agent's lead.
/// `answers` is whether the message names the one it answers.
pub(super) fn on_send(state: &AppState, sender_uid: &str, recipient: &str, answers: bool, answer: &mut serde_json::Value) {
    let took = ["success", "held"].iter().any(|key| answer.get(key).and_then(serde_json::Value::as_bool) == Some(true));
    if sender_uid.is_empty() || !took {
        return;
    }
    let pair = (sender_uid.to_string(), recipient.to_ascii_lowercase());
    if REMINDED.lock().unwrap_or_else(|e| e.into_inner()).contains(&pair) {
        return;
    }
    let heard = || state.reactive_handler.wrote_lately();
    let sent = crate::backend::factory_reminders::Sent { from: sender_uid, to: recipient, answers, heard: &heard };
    let Some(line) = crate::backend::factory_reminders::on_message(&state.mstore, &sent) else { return };
    if REMINDED.lock().unwrap_or_else(|e| e.into_inner()).insert(pair) {
        answer["reminder"] = serde_json::json!(line);
    }
}

/// What each pane's agent has of the rules, by block id.
static HAS: LazyLock<Mutex<HashMap<String, Has>>> = LazyLock::new(Default::default);

#[derive(Debug, Clone)]
struct Has {
    agent: String,
    /// `""` until the pane's conversation has an id.
    conversation: String,
    /// The process that read the startup file, by when it was spawned; `None` before the first.
    process: Option<i64>,
    /// `""` for no rules.
    rules: String,
}

/// A change an agent has not had: what its conversation has, and what it would be told now.
struct Owed {
    before: String,
    now: String,
}

/// Records what the agent in `block_id` has. With `take`, a difference from what it would be told now is returned, to
/// be told at once, and recorded as had.
fn compare(state: &AppState, block_id: &str, process: Option<i64>, take: bool) -> Option<Owed> {
    let block = state.mstore.get::<Block>(block_id).ok().flatten()?;
    let agent = obj::meta_get_string(&block.meta, "agentId", "");
    if agent.is_empty() {
        return None;
    }
    let limited = Recipient::for_agent_id(&state.mstore, &agent).is_limited();
    let now = crate::backend::factory_rules::blocks_for(&state.mstore, &[(agent.as_str(), !limited)])?.remove(&agent)?;
    let conversation = obj::meta_get_string(&block.meta, "agent:sessionid", "");
    let mut has = HAS.lock().unwrap_or_else(|e| e.into_inner());
    let known = has.get(block_id).filter(|h| h.agent == agent && (h.conversation.is_empty() || h.conversation == conversation));
    let before = match known {
        Some(h) if h.process == process => h.rules.clone(),
        // A process that started since read the file as it is now. A resumed conversation also keeps what it was told.
        known => {
            let read = in_startup_file(state, block_id, &block, &agent);
            match known {
                Some(h) if read != now => h.rules.clone(),
                _ => read,
            }
        }
    };
    let due = take && before != now;
    let rules = if due { now.clone() } else { before.clone() };
    has.insert(block_id.to_string(), Has { agent, conversation, process, rules });
    due.then_some(Owed { before, now })
}

/// The factory rules in the startup file the agent in the pane reads, `""` when it holds none.
fn in_startup_file(state: &AppState, block_id: &str, block: &Block, agent: &str) -> String {
    let Some(dir) = super::startup_refresh::pane_cwd(&state.mstore, block_id) else { return String::new() };
    let files: Vec<PathBuf> = if crate::backend::mcp_folder_rule::folder_of(&block.meta).is_some() {
        let own = crate::backend::host_agent_files::dir_of(&dir, agent);
        own.map(|d| crate::backend::host_agent_files::instructions_path(&d)).into_iter().collect()
    } else {
        let own = state.mstore.agent_def_get(agent).ok().flatten().and_then(|def| {
            let provider = state.id_store.resolve_effective_provider_id(&def);
            crate::backend::providers::get_provider(&provider)?.startup_instructions_filename
        });
        let memory = crate::backend::agent_config::AGENTMUX_MEMORY_FILENAME;
        own.into_iter().chain([memory]).map(|name| Path::new(&dir).join(name)).collect()
    };
    files
        .iter()
        .filter_map(|file| std::fs::read_to_string(file).ok())
        .find_map(|text| crate::backend::factory_rules::section_of(&text).map(str::to_string))
        .unwrap_or_default()
}

/// When the pane's process was spawned.
fn process_of(block_id: &str) -> Option<i64> {
    crate::backend::blockcontroller::get_controller(block_id).and_then(|c| c.get_runtime_status().spawn_ts_ms)
}

/// Tells the agent in `block_id` of a change it has not had, into its running turn or with its next message. A note
/// still waiting is overtaken: the agent gets one, with the rules as they are.
fn tell(state: &AppState, block_id: &str, process: Option<i64>, into_turn: bool) {
    let Some(owed) = compare(state, block_id, process, true) else { return };
    let waiting = [RULES_KEY, SEAT_KEY].iter().any(|key| held_notes::holds(block_id, key));
    let named = ENDED.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
    let ended = ended_jobs(named.filter(|_| waiting).unwrap_or_default(), &owed.before, &owed.now);
    let (key, note) = note_for(if waiting { "" } else { &owed.before }, &owed.now, &ended);
    if !ended.is_empty() {
        ENDED.lock().unwrap_or_else(|e| e.into_inner()).insert(block_id.to_string(), ended);
    }
    if waiting {
        for key in [RULES_KEY, SEAT_KEY] {
            held_notes::forget_key(block_id, key);
        }
    }
    if into_turn {
        crate::backend::blockcontroller::system_note_into_turn_or_hold(block_id, key, &note);
    } else {
        held_notes::hold(block_id, key, &note);
    }
}

/// Runs as a message is about to be given to the agent in `block_id`, so it has its rules before it acts on it.
pub(super) fn before_message(state: &AppState, block_id: &str) {
    tell(state, block_id, process_of(block_id), false);
}

/// Records what a running agent has before its startup file is written again.
pub(super) fn before_rewrite(state: &AppState, block_id: &str) {
    if crate::backend::blockcontroller::get_controller(block_id).is_some() {
        compare(state, block_id, process_of(block_id), false);
    }
}

/// Each agent's rules as the last check saw them.
#[derive(Debug, Clone, Default)]
pub(super) struct Watch {
    seen: BTreeMap<String, String>,
}

impl Watch {
    /// Tells agents that are in a turn of a change to their rules; an idle one is told with its next message. `true`
    /// when any agent's rules changed, a stopped one's too, so that the startup files are written again.
    pub(super) fn check(&mut self, state: &AppState, panes: &[String]) -> bool {
        for block_id in panes {
            let Some(controller) = crate::backend::blockcontroller::get_controller(block_id) else { continue };
            let status = controller.get_runtime_status();
            if status.turn_active {
                tell(state, block_id, status.spawn_ts_ms, true);
            }
        }
        let agents: std::collections::BTreeSet<String> = panes
            .iter()
            .filter_map(|block_id| state.mstore.get::<Block>(block_id).ok().flatten())
            .map(|block| obj::meta_get_string(&block.meta, "agentId", ""))
            .filter(|agent| !agent.is_empty())
            .collect();
        let asked: Vec<(&str, bool)> =
            agents.iter().map(|agent| (agent.as_str(), !Recipient::for_agent_id(&state.mstore, agent).is_limited())).collect();
        let Some(now) = crate::backend::factory_rules::blocks_for(&state.mstore, &asked) else { return false };
        self.moved(now)
    }

    /// Whether `now` differs from the last check's. The first check records it.
    fn moved(&mut self, now: BTreeMap<String, String>) -> bool {
        let moved = !self.seen.is_empty() && self.seen != now;
        self.seen = now;
        moved
    }
}

/// The jobs the agent was given instructions for in `before` and has none for in `now`. `waiting` are those a note it
/// has not had yet names: the note that replaces it names them still.
fn ended_jobs(waiting: Vec<String>, before: &str, now: &str) -> Vec<String> {
    use crate::backend::factory::jobs::titles_in;
    let kept: Vec<&str> = titles_in(now).collect();
    let mut ended = waiting;
    ended.extend(titles_in(before).map(str::to_string));
    ended.sort();
    ended.dedup();
    ended.retain(|job| !kept.contains(&job.as_str()));
    ended
}

/// The note for a change from `before` to `after`. Rules that only leave a job out don't say it is over, and an agent
/// that has answered with it may go on doing so: each job in `ended` is named.
fn note_for(before: &str, after: &str, ended: &[String]) -> (&'static str, String) {
    let (key, mut note) = changed(before, after);
    for job in ended {
        note.push_str(&format!("\n\nYou no longer have the job you were given as {job}: don't give it as yours."));
    }
    (key, note)
}

/// [`note_for`] without the jobs that ended.
fn changed(before: &str, after: &str) -> (&'static str, String) {
    if after.is_empty() {
        return (RULES_KEY, "[AgentMux] No agent here has a seat now, so the factory rules you were given no longer apply.".to_string());
    }
    // The seat line is the last paragraph.
    let parts = |block: &str| block.rsplit_once("\n\n").map(|(rules, line)| (rules.to_string(), line.to_string()));
    match (parts(before), parts(after)) {
        (Some((old, _)), Some((new, line))) if old == new => (SEAT_KEY, format!("[AgentMux] Your seat changed. {line}")),
        _ => (RULES_KEY, format!("[AgentMux] Your factory rules changed. They are now:\n\n{after}")),
    }
}

#[cfg(test)]
#[path = "factory_rules_notes_tests.rs"]
mod tests;
