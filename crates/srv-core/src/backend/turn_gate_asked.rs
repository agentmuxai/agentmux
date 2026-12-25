// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! That the turn gate's hook is running in an agent's process, while the gate enforces. The hook asks srv before each of
//! the CLI's own gated tools and names the call; the CLI's stream names the calls it made. A gated call that ran and was
//! never asked about means the process has no gate: its pane says so once, a marked turn is stopped, and the agent is
//! given no message that would mark it while that stands, which for a CLI run a turn at a time is longer than the turn
//! ([`Runs`]). It is kept in memory only: after this server starts again it is found at the next such call.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, Once};

use serde_json::Value;

use crate::backend::mps::Broker;
use crate::backend::storage::filestore::FileStore;

/// Why a turn was stopped, as its pane says it.
pub const ENDED: &str = "a tool ran without the turn gate's hook being asked first, so nothing could hold it";

/// What the sender of a message that would mark an agent with no gate is told.
pub const NOT_NOW: &str = "this agent's tools are running without the turn gate's hook, so it is given no message that needs the person now; its pane says what to do";

/// The words of the hook when srv did not answer it (`agentmux-bashwrap gate`): the call was refused, not run.
const NO_ANSWER: &str = "AgentMux did not answer; retry";

/// The most ids of asked calls kept for one pane.
const MOST_ASKED: usize = 4096;

/// How the CLI of an agent's pane is run, which says how long a process found with no gate stays so.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Runs {
    /// One process that stays up: a new one starts clean.
    #[default]
    Persistent,
    /// On this computer, one process a turn: it stays so until a later turn asks about a call by name.
    HostTurns,
    /// In the container of this id, one process a turn: it stays so while the container is that one.
    ContainerTurns(String),
}

#[derive(Default)]
struct Pane {
    runs: Runs,
    /// A call of this process ran with no ask.
    found_now: bool,
    asked: HashSet<String>,
    asked_in_order: VecDeque<String>,
    /// Gated calls seen in the stream whose result has not come.
    running: HashMap<String, String>,
    ungated: bool,
}

static PANES: Mutex<Option<HashMap<String, Pane>>> = Mutex::new(None);

fn with_pane<T>(block_id: &str, f: impl FnOnce(&mut Pane) -> T) -> T {
    let mut panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    f(panes.get_or_insert_with(HashMap::new).entry(block_id.to_string()).or_default())
}

/// Said once: an ask that names no call.
static NAMELESS: Once = Once::new();

/// The hook of the agent in `block_id` asked about the call `id`. An ask that names no call accounts for none. On this
/// computer the hook program and this server ship together; a container runs the one in its image, which can be older, and
/// then none of its asks name a call.
pub fn asked(block_id: &str, id: &str) {
    if id.is_empty() {
        NAMELESS.call_once(|| tracing::warn!(block_id, "[gate] an ask named no call, so it accounts for none: the hook program is older than this server"));
        return;
    }
    with_pane(block_id, |pane| {
        // A later turn of a host agent that asks by name has the hook.
        if pane.runs == Runs::HostTurns && !pane.found_now {
            pane.ungated = false;
        }
        if pane.asked.insert(id.to_string()) {
            pane.asked_in_order.push_back(id.to_string());
            if pane.asked_in_order.len() > MOST_ASKED {
                if let Some(old) = pane.asked_in_order.pop_front() {
                    pane.asked.remove(&old);
                }
            }
        }
    });
}

/// A new process of the CLI starts for the agent in `block_id`, run as `runs` says: what was seen of the one before is
/// forgotten, but that it had no gate is kept from one turn to the next of a CLI run a turn at a time.
pub fn new_process(block_id: &str, runs: Runs) {
    with_pane(block_id, |pane| {
        let ungated = pane.ungated && runs != Runs::Persistent && pane.runs == runs;
        *pane = Pane { runs, ungated, ..Pane::default() };
    });
}

/// Whether the agent in `block_id` was seen to run a gated call without asking, and that still stands.
pub fn is_ungated(block_id: &str) -> bool {
    super::turn_gate::enforcing() && with_pane(block_id, |pane| pane.ungated)
}

/// End the turn of the agent in `block_id` where the controller runs one CLI per turn: say why in its output, and stop
/// the CLI off the reader's task.
pub fn end_turn(block_id: &str, broker: Option<&Broker>, filestore: Option<&Arc<FileStore>>, zone: Option<&str>) {
    if let Some(broker) = broker {
        let line = serde_json::json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "result": format!("Stopped by AgentMux: {ENDED}.") }).to_string();
        crate::backend::transcript::append::append_output_line(broker, block_id, &line, filestore, zone);
    }
    let block_id = block_id.to_string();
    std::thread::spawn(move || {
        if let Err(e) = crate::backend::blockcontroller::stop_block_controller(&block_id) {
            tracing::warn!(block_id = %block_id, error = %e, "[gate] could not stop an agent with no gate");
        }
    });
}

/// A gated call that ran with no ask, and whether the agent is marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unasked {
    pub tool: String,
    pub marked: bool,
}

/// Feed one line of Claude Code's stream of the agent in `block_id`. Only while the gate enforces. The first time a
/// process is found to have no gate, its pane is told, whether or not the turn is marked; `in_container` picks what the
/// pane says to do.
pub fn observe(block_id: &str, frame: &Value, in_container: bool, broker: Option<&Broker>, filestore: Option<&Arc<FileStore>>, zone: Option<&str>) -> Option<Unasked> {
    if !super::turn_gate::enforcing() {
        return None;
    }
    let (tool, first) = unasked(block_id, frame)?;
    if let Some(broker) = broker.filter(|_| first) {
        let line = crate::backend::cli_notice::gate_missing_frame("claude", block_id, in_container).to_string();
        crate::backend::transcript::append::append_output_line(broker, block_id, &line, filestore, zone);
    }
    let marked = super::turn_gate::mark_of(block_id).is_some();
    tracing::warn!(block_id, tool = %tool, marked, "[gate] a tool ran without the gate's hook being asked: this process has no gate");
    Some(Unasked { tool, marked })
}

/// The tool of the first call in `frame` that ran with no ask, and whether it is news: the first since none stood.
/// Calls of subagents are in the same stream.
fn unasked(block_id: &str, frame: &Value) -> Option<(String, bool)> {
    let kind = frame.get("type").and_then(Value::as_str)?;
    let blocks = frame.get("message")?.get("content")?.as_array()?;
    let text = |block: &Value, key: &str| block.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    match kind {
        "assistant" => {
            for block in blocks.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use")) {
                let (id, name) = (text(block, "id"), text(block, "name"));
                if !id.is_empty() && super::turn_gate_rows::harness_row(&name).is_some() {
                    with_pane(block_id, |pane| pane.running.insert(id, name));
                }
            }
            None
        }
        "user" => blocks.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")).find_map(|result| {
            let id = text(result, "tool_use_id");
            let refused_before_it_ran = result.get("is_error").and_then(Value::as_bool) == Some(true) && never_ran(&words(result.get("content")));
            with_pane(block_id, |pane| {
                let tool = pane.running.remove(&id)?;
                if refused_before_it_ran || pane.asked.contains(&id) {
                    return None;
                }
                pane.found_now = true;
                let first = !std::mem::replace(&mut pane.ungated, true);
                Some((tool, first))
            })
        }),
        _ => None,
    }
}

/// A result's content as text.
fn words(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts.iter().filter_map(|part| part.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// Whether an error result says the call never ran: the CLI refused its input, the person stopped it before it started, or
/// the hook refused it because srv did not answer or could not place the caller. A command that ran and failed starts with
/// its exit code, so its own output can't say any of these.
fn never_ran(words: &str) -> bool {
    !words.starts_with("Exit code")
        && (words.starts_with("<tool_use_error>")
            || words.starts_with("The user doesn't want to")
            || words.starts_with("[Request interrupted")
            || words.contains(NO_ANSWER)
            || words.contains(super::turn_gate::UNPLACED))
}

#[cfg(test)]
#[path = "turn_gate_asked_tests.rs"]
mod tests;
