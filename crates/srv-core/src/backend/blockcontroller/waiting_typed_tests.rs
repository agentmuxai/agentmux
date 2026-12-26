// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::reactive::sanitize::user_turn_message;

#[test]
fn only_the_persons_own_words_are_taken_without_the_mark_and_the_notes() {
    let notes = vec!["[AgentMux] a note".to_string(), "[AgentMux] another".to_string()];
    let marked = format!("{}\n\n{}", user_turn_message("fix the build\n\nthen push"), notes.join("\n"));
    assert_eq!(typed_words(&marked, &notes, None).as_deref(), Some("fix the build\n\nthen push"));
    assert_eq!(typed_words(&user_turn_message("plain"), &[], None).as_deref(), Some("plain"));
    assert_eq!(typed_words("a jekt from another agent", &[], None), None);
}

#[test]
fn a_stream_json_line_gives_the_same_words_whatever_shape_its_content_has() {
    let line = |content: serde_json::Value| serde_json::json!({"type": "user", "message": {"role": "user", "content": content}}).to_string();
    let marked = user_turn_message("look at this");
    assert_eq!(typed_words_of_line(&line(marked.clone().into()), &[], None).as_deref(), Some("look at this"));
    let blocks = serde_json::json!([{"type": "text", "text": marked}, {"type": "image", "source": {}}]);
    assert_eq!(typed_words_of_line(&line(blocks), &[], None).as_deref(), Some("look at this"));
    assert_eq!(typed_words_of_line("not json", &[], None), None);
}

#[test]
fn what_another_agent_a_schedule_or_agentmux_sent_is_never_taken() {
    use crate::backend::blockcontroller::health::TriggerKind;
    use crate::backend::message_origin::MessageOrigin;
    for kind in [TriggerKind::Agent, TriggerKind::Service, TriggerKind::Schedule, TriggerKind::System, TriggerKind::Task] {
        let origin = MessageOrigin::of(kind);
        assert_eq!(typed_words(&origin.as_model_text("do this"), &[], None), None, "{kind:?}");
    }
}

#[test]
fn a_waiting_command_of_the_persons_is_taken_too_and_nobody_elses() {
    use crate::backend::message_origin::{HarnessCommands, MessageOrigin};
    let user = MessageOrigin::user();
    let sent = user.as_harness_text("/compact keep the auth decisions", HarnessCommands::Claude).into_owned();
    assert_eq!(typed_words(&sent, &[], Some(&user)).as_deref(), Some("/compact keep the auth decisions"));
    // AgentMux's own compaction is the same words, and stays queued.
    assert_eq!(typed_words("/compact", &[], Some(&MessageOrigin::system())), None);
    assert_eq!(typed_words("/compact", &[], None), None);
}
