// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A per-turn agent whose `--resume` named a session the provider no longer has.
//!
//! Claude Code answers such a turn with "No conversation found with session ID" (on stderr, and as an error `result` with the
//! startup failure reason `resume_target_not_found`) and exits at once. The id stays in the controller and in the pane's
//! `agent:sessionid`, so every later message names it again and fails the same way, and the message that started the turn is
//! lost. The files can be gone for reasons of the machine's own (a container's volume made new, a profile cleaned): nothing in
//! the controller can bring them back, so the turn is started again on a new session.
//!
//! [`start_over`] puts the same message first in the queue with no session to resume, ahead of anything else waiting, with
//! AgentMux's record of the conversation in front of it when there is one (as a fresh session on prior history gets,
//! `persistent/resume_retry.rs`). The dead id is retired, so a message built from the meta before it was cleared does not name it
//! again, and the retry names no id, so it cannot fail the same way and loop. The pane is told in the session-outcome frame that
//! the new session continues from the record, or, when there is none to give, in the banner a rejected resume raises.

use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::{SubprocessControllerInner, SubprocessSpawnConfig, SUBPROCESS_OUTPUT_SUBJECT};
use crate::backend::blockcontroller::{core, persistent, session_recovery, shell};
use crate::backend::eventbus::EventBus;
use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
use crate::backend::mps::Broker;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

/// What the CLI says when `--resume` names a session it does not have.
const MISSING: &str = "No conversation found with session ID";
/// The same, as the startup failure reason of an error `result`.
const MISSING_REASON: &str = "resume_target_not_found";

/// Whether the turn ended because the session it was told to resume does not exist.
pub(super) fn is_missing(stderr_tail: &[String], result: Option<&Value>) -> bool {
    stderr_tail.iter().any(|line| line.contains(MISSING))
        || result.is_some_and(|frame| {
            frame.get("startup_failure_reason").and_then(Value::as_str) == Some(MISSING_REASON)
                || frame.get("errors").and_then(Value::as_array).is_some_and(|errors| errors.iter().filter_map(Value::as_str).any(|e| e.contains(MISSING)))
        })
}

/// The session the turn's argv told the CLI to resume.
pub(super) fn resumed_by(cmd: &[String], config: &SubprocessSpawnConfig) -> Option<String> {
    if config.resume_flag.is_empty() || config.resume_strategy == "codex-exec" || config.resume_strategy == "none" {
        return None;
    }
    crate::backend::agent_runtime::flag_value(cmd, &[config.resume_flag.as_str()]).filter(|sid| !sid.is_empty()).map(str::to_string)
}

/// What starting over needs from the controller.
pub(super) struct Controller<'a> {
    pub(super) inner: &'a Arc<Mutex<SubprocessControllerInner>>,
    pub(super) block_id: &'a str,
    pub(super) mstore: &'a Option<Arc<Store>>,
    pub(super) event_bus: &'a Option<Arc<EventBus>>,
    pub(super) broker: &'a Option<Arc<Broker>>,
    pub(super) filestore: &'a Option<Arc<FileStore>>,
}

/// Forget `dead_sid` and put `config` (the message the failed turn was for) first in the queue, to run on a new session.
pub(super) fn start_over(c: &Controller, dead_sid: &str, mut config: SubprocessSpawnConfig) {
    {
        let mut inner = c.inner.lock().unwrap();
        if inner.session_id.as_deref() == Some(dead_sid) {
            inner.session_id = None;
        }
        if !inner.retired_sessions.iter().any(|r| r == dead_sid) {
            inner.retired_sessions.push(dead_sid.to_string());
        }
    }
    core::persist_session_id(c.block_id, "", c.mstore, c.event_bus);
    let packet = persistent::resume_retry::continuation_packet_for(c.mstore.as_deref(), c.filestore.as_deref(), None, c.block_id);
    if let Some(packet) = &packet {
        config.message = crate::backend::continuity::prefix_user_message(&config.message, packet).unwrap_or_else(|| format!("{packet}\n\n{}", config.message));
    }
    config.session_id = None;
    // The failed turn already put the message in the transcript when its exec started. The retry sends it again (with the
    // record of the conversation in front of it, which belongs to the agent and not to the transcript), so it is flagged as
    // sent again: delivered, and not recorded a second time.
    let mut record = config.record.take().unwrap_or_else(|| RecordOrigin::new(MessageOrigin::system()));
    record.resend = true;
    config.record = Some(record);
    tracing::warn!(
        block_id = %c.block_id,
        session_id = %dead_sid,
        continued = packet.is_some(),
        "the session this turn was to resume does not exist: its message starts a new session"
    );
    tell_pane(c, dead_sid, packet.is_some());
    c.inner.lock().unwrap().pending_messages.push_front(config);
}

/// The pane's divider for the new session, and the banner when AgentMux had no record to continue it from.
fn tell_pane(c: &Controller, dead_sid: &str, continued: bool) {
    if let Some(broker) = c.broker {
        let zone = crate::backend::transcript::append::resolve_global_output_zone(c.mstore, c.block_id);
        let line = persistent::outcome_line::fresh_after_missing_session_line(dead_sid.to_string(), continued);
        shell::handle_append_block_file(broker, c.block_id, SUBPROCESS_OUTPUT_SUBJECT, line.as_bytes(), c.filestore.as_ref(), zone.as_deref());
    }
    if let Some(store) = c.mstore {
        if continued {
            session_recovery::clear_resume_failed(store, c.event_bus, c.block_id);
        } else {
            session_recovery::mark_resume_failed(store, c.event_bus, c.block_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(flag: &str, strategy: &str) -> SubprocessSpawnConfig {
        SubprocessSpawnConfig { resume_flag: flag.into(), resume_strategy: strategy.into(), message: "hello".into(), session_id: Some("dead".into()), ..Default::default() }
    }

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn a_missing_session_is_told_by_stderr_or_by_the_result() {
        assert!(is_missing(&["No conversation found with session ID: 8a21".to_string()], None));
        let by_reason = json!({"type": "result", "is_error": true, "startup_failure_reason": "resume_target_not_found"});
        assert!(is_missing(&[], Some(&by_reason)));
        let by_errors = json!({"type": "result", "is_error": true, "errors": ["No conversation found with session ID: 8a21"]});
        assert!(is_missing(&[], Some(&by_errors)));
    }

    #[test]
    fn another_failure_is_not_a_missing_session() {
        let rate = json!({"type": "result", "is_error": true, "errors": ["rate limit"], "startup_failure_reason": "other"});
        assert!(!is_missing(&["Error: boom".to_string()], Some(&rate)));
        assert!(!is_missing(&[], None));
    }

    #[test]
    fn the_session_asked_for_is_read_from_the_argv() {
        let cmd = argv(&["claude", "-p", "--resume", "8a21", "--model", "opus"]);
        assert_eq!(resumed_by(&cmd, &config("--resume", "flag")).as_deref(), Some("8a21"));
        assert_eq!(resumed_by(&cmd, &config("--resume", "")).as_deref(), Some("8a21"), "no strategy infers the flag");
        assert_eq!(resumed_by(&argv(&["claude", "-p"]), &config("--resume", "flag")), None, "a first turn resumes nothing");
        assert_eq!(resumed_by(&cmd, &config("", "flag")), None);
        assert_eq!(resumed_by(&cmd, &config("--resume", "none")), None);
        assert_eq!(resumed_by(&cmd, &config("--resume", "codex-exec")), None);
    }

    #[test]
    fn starting_over_retires_the_session_and_queues_the_message_first_with_no_session() {
        let controller = super::super::SubprocessController::new("tab".into(), "block".into(), None, None, None, None, None, Arc::from("boot"));
        let inner = Arc::clone(&controller.inner);
        {
            let mut i = inner.lock().unwrap();
            i.session_id = Some("dead".to_string());
            i.pending_messages.push_back(SubprocessSpawnConfig { message: "waiting".into(), ..Default::default() });
        }
        let (mstore, event_bus, broker, filestore) = (None, None, None, None);
        let c = Controller { inner: &inner, block_id: "block", mstore: &mstore, event_bus: &event_bus, broker: &broker, filestore: &filestore };

        start_over(&c, "dead", config("--resume", "flag"));

        let i = inner.lock().unwrap();
        assert_eq!(i.session_id, None);
        assert_eq!(i.retired_sessions, vec!["dead".to_string()]);
        let queued: Vec<_> = i.pending_messages.iter().map(|m| (m.message.as_str(), m.session_id.as_deref())).collect();
        assert_eq!(queued, vec![("hello", None), ("waiting", None)], "the failed turn's message runs first, on no session");
    }

    /// The failed turn recorded the message when its exec started, and the retry's text may carry the conversation record in
    /// front of it: the retry is flagged as sent again, so the transcript keeps its one copy and never shows the record.
    #[test]
    fn the_retry_is_not_recorded_a_second_time_whether_or_not_the_message_carried_an_origin() {
        for typed in [None, Some(RecordOrigin::new(MessageOrigin::user()))] {
            let controller = super::super::SubprocessController::new("tab".into(), "block".into(), None, None, None, None, None, Arc::from("boot"));
            let inner = Arc::clone(&controller.inner);
            let (mstore, event_bus, broker, filestore) = (None, None, None, None);
            let c = Controller { inner: &inner, block_id: "block", mstore: &mstore, event_bus: &event_bus, broker: &broker, filestore: &filestore };

            start_over(&c, "dead", SubprocessSpawnConfig { record: typed.clone(), ..config("--resume", "flag") });

            let i = inner.lock().unwrap();
            let retry = i.pending_messages.front().expect("the retry is queued");
            let record = retry.record.as_ref().expect("it carries a record flag");
            assert!(record.resend, "{typed:?}");
            if let Some(typed) = &typed {
                assert_eq!(record.origin, typed.origin, "the origin it had is kept");
            }
        }
    }
}
