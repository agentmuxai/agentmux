// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! What the stdout reader does when the loop guard (`agents::loop_guard`) says the agent is stuck: end
//! the turn with the control-protocol interrupt, then hold a note and tell the leader
//! (`blockcontroller/loop_stop.rs`). A brake, not a stop: the process and the session stay, and the next
//! message goes on from there.

use super::*;
use crate::agents::loop_guard::Stuck;

/// Ask the harness to end its turn (the control-protocol interrupt). `false` when its stdin is gone or full.
pub(super) fn interrupt_turn(inner: &Mutex<PersistentInner>) -> bool {
    let tx = inner.lock().unwrap().stdin_tx.clone();
    tx.is_some_and(|tx| tx.try_send(interrupt_control_request_line()).is_ok())
}

/// The same, for the turn of one process: the interrupt goes out only if that process is still the current one. A
/// replaced process's reader still sees frames for a moment, and `stdin_tx` already belongs to its successor.
fn interrupt_turn_of(inner: &Mutex<PersistentInner>, generation: u64) -> bool {
    let tx = {
        let g = inner.lock().unwrap();
        if g.spawn_generation != generation {
            return false;
        }
        g.stdin_tx.clone()
    };
    tx.is_some_and(|tx| tx.try_send(interrupt_control_request_line()).is_ok())
}

/// The turns AgentMux ended on purpose (the spend cap, the Supervisor), by block: when, and the reason the transcript
/// gives. The interrupted turn's `is_error` result is the end that was asked for, not a failure, and the reader must not
/// read it as one.
fn cap_ends() -> &'static Mutex<std::collections::HashMap<String, (std::time::Instant, &'static str)>> {
    static ENDS: std::sync::OnceLock<Mutex<std::collections::HashMap<String, (std::time::Instant, &'static str)>>> = std::sync::OnceLock::new();
    ENDS.get_or_init(Default::default)
}

/// How long after the interrupt its result still counts as the cap's: a turn that never answers must not make the next
/// turn's real failure look like it.
const CAP_END_WINDOW: std::time::Duration = std::time::Duration::from_secs(30);

/// End the turn in progress for the spend cap, with the control-protocol interrupt: the process and the session stay.
/// Nothing to end (no turn in flight, or no process) is not an error.
pub(in super::super) fn interrupt_for_cap(c: &PersistentSubprocessController) -> Result<(), String> {
    if !c.health_monitor.is_active_turn() {
        return Ok(());
    }
    interrupt_marked(c, CAP_ENDED)
}

/// End the turn in progress because the Supervisor found it stuck: the same interrupt, with its own reason in the
/// transcript. Unlike the cap's, nothing to end is an error: the caller must not count a cancel that did nothing.
pub(in super::super) fn interrupt_for_supervisor(c: &PersistentSubprocessController) -> Result<(), String> {
    if !c.health_monitor.is_active_turn() {
        return Err("no turn is in flight".to_string());
    }
    interrupt_marked(c, SUPERVISOR_ENDED)
}

/// Send the interrupt for a turn in flight, marking its result as ended for `why`.
fn interrupt_marked(c: &PersistentSubprocessController, why: &'static str) -> Result<(), String> {
    cap_ends().lock().unwrap().insert(c.block_id.clone(), (std::time::Instant::now(), why));
    if interrupt_turn(&c.inner) {
        return Ok(());
    }
    cap_ends().lock().unwrap().remove(&c.block_id);
    Err("the harness's input is closed or full".to_string())
}

/// Why the result frame the reader is looking at ended a turn AgentMux interrupted on purpose, if it did. Takes the mark.
pub(in super::super) fn take_end(block_id: &str) -> Option<&'static str> {
    cap_ends().lock().unwrap().remove(block_id).and_then(|(at, why)| (at.elapsed() < CAP_END_WINDOW).then_some(why))
}

/// End the turn for `stuck`. The interrupt's `error_during_execution` result is the end we asked for, which
/// the reader must not read as a failure. What the agent was stuck doing when the turn ended; `None` when the
/// interrupt could not be sent (the process is gone or its stdin is full, or `generation` is no longer the current
/// process), in which case nobody is told: the turn did not end.
pub(in super::super) fn end_the_turn(inner: &Mutex<PersistentInner>, generation: u64, block_id: &str, mstore: Option<&Arc<Store>>, stuck: &Stuck) -> Option<String> {
    if !interrupt_turn_of(inner, generation) {
        return None;
    }
    crate::backend::blockcontroller::loop_stop::after_ending(block_id, mstore, stuck);
    Some(stuck.describe())
}

/// Why a turn the spend cap ended stopped, as the transcript says it.
pub(in super::super) const CAP_ENDED: &str = "the model route's daily spend cap was used";

/// Why a turn the Supervisor cancelled stopped, as the transcript says it.
pub(in super::super) const SUPERVISOR_ENDED: &str = "the Supervisor cancelled it because it looked stuck";

/// `line`, the `result` frame of a turn we ended, with our reason as its text: the CLI's own words for an interrupt
/// are a generic "Agent encountered an error". The frame stays an error result so the pane shows the reason, and
/// carries `agentmux_stopped: true` so the translator does not mark the turn as failed.
pub(in super::super) fn plain_end_frame(line: &str, why: &str) -> String {
    let Ok(mut frame) = serde_json::from_str::<serde_json::Value>(line) else { return line.to_string() };
    let Some(obj) = frame.as_object_mut() else { return line.to_string() };
    obj.insert("result".to_string(), serde_json::Value::String(format!("Stopped by AgentMux: {why}.")));
    obj.insert("agentmux_stopped".to_string(), serde_json::Value::Bool(true));
    frame.to_string()
}

/// Marks a `result` frame of a turn AgentMux interrupted on purpose (e.g. pane close) without rewriting its text,
/// so the translator does not treat the CLI's `is_error: true` interrupt reply as a failed turn.
pub(in super::super) fn mark_stopped_frame(line: &str) -> String {
    let Ok(mut frame) = serde_json::from_str::<serde_json::Value>(line) else { return line.to_string() };
    let Some(obj) = frame.as_object_mut() else { return line.to_string() };
    obj.insert("agentmux_stopped".to_string(), serde_json::Value::Bool(true));
    frame.to_string()
}
