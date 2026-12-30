// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an archive does not hold, and the instructions it does bring, are said on the computer the agent arrives on.

use super::cli_source_tests::archive_of;
use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::AgentContent;
use crate::server::tests::test_state;

#[tokio::test]
async fn the_importing_computer_is_told_what_the_file_does_not_hold() {
    let source = test_state();
    let dir = tempfile::tempdir().unwrap();
    let mut def = test_agent_def("agent-with-a-set", "Reader", "claude", "host", 1, "");
    source.mstore.agent_def_insert(&mut def).unwrap();
    source.mstore.agent_bundles_set(&def.id, &["b1".to_string()]).unwrap();
    let (path, _) = archive_of(&source, &def, dir.path());

    let dest = test_state();
    let loaded = load(&path).unwrap();
    let plan = make_plan_on(&dest, &loaded, Mode::Copy, None, &Where::native(), false).map_err(|e| e.message).unwrap();
    let said = |warnings: &[String]| warnings.iter().any(|w| w.contains("1 picked instruction set") && w.contains("add them again here"));
    assert!(said(&plan.warnings), "{:?}", plan.warnings);
    // The person decides on the card, so it names them too.
    let body = card_body(&plan, &loaded);
    assert!(body.contains("It had 1 picked instruction set, which the file does not hold."), "{body}");
    let answer = report(&loaded, &plan, true, None);
    assert!(said(&serde_json::from_value::<Vec<String>>(answer["warnings"].clone()).unwrap()), "{answer}");
}

#[tokio::test]
async fn the_person_deciding_is_told_the_file_brings_instructions() {
    let source = test_state();
    let dir = tempfile::tempdir().unwrap();
    let mut def = test_agent_def("agent-with-a-soul", "Writer", "claude", "host", 1, "");
    source.mstore.agent_def_insert(&mut def).unwrap();
    let soul = AgentContent { agent_id: def.id.clone(), content_type: "soul".into(), content: "Be kind. ".repeat(350), updated_at: 1 };
    source.mstore.agent_content_set(&soul).unwrap();
    let (path, _) = archive_of(&source, &def, dir.path());

    let dest = test_state();
    let loaded = load(&path).unwrap();
    let plan = make_plan_on(&dest, &loaded, Mode::Copy, None, &Where::native(), false).map_err(|e| e.message).unwrap();
    let body = card_body(&plan, &loaded);
    assert!(body.contains("The file brings startup instructions of its own (3 KiB)"), "{body}");
    let answer = report(&loaded, &plan, true, None);
    let warnings = serde_json::from_value::<Vec<String>>(answer["warnings"].clone()).unwrap();
    assert!(warnings.iter().any(|w| w.contains("startup instructions of its own (3 KiB)")), "{answer}");
}

#[tokio::test]
async fn two_instruction_texts_at_their_limit_still_import() {
    use crate::backend::agent_archive::definition::MAX_INSTRUCTIONS_BYTES;
    let source = test_state();
    let dir = tempfile::tempdir().unwrap();
    let mut def = test_agent_def("agent-with-long-texts", "Scribe", "claude", "host", 1, "");
    source.mstore.agent_def_insert(&mut def).unwrap();
    // A backslash is two bytes in JSON, so the two of them pass a mebibyte on the way into the file.
    for kind in ["soul", "agentmd"] {
        let text = AgentContent { agent_id: def.id.clone(), content_type: kind.into(), content: "\\".repeat(MAX_INSTRUCTIONS_BYTES), updated_at: 1 };
        source.mstore.agent_content_set(&text).unwrap();
    }
    let (path, _) = archive_of(&source, &def, dir.path());

    let loaded = load(&path).map_err(|e| e.message).unwrap();
    let definition = &loaded.parsed.definition;
    assert_eq!(definition.soul.as_ref().map(String::len), Some(MAX_INSTRUCTIONS_BYTES));
    assert_eq!(definition.agentmd.as_ref().map(String::len), Some(MAX_INSTRUCTIONS_BYTES));
}

#[test]
fn a_size_and_a_count_read_as_a_person_says_them() {
    assert_eq!(counted(1, "conversation"), "1 conversation");
    assert_eq!(counted(3, "memory file"), "3 memory files");
    assert_eq!(size_words(11 * 1024), "11 KiB");
    assert_eq!(size_words(0), "1 KiB");
    assert_eq!(size_words(5 << 20), "5 MiB");
}

#[test]
fn the_arrival_note_says_what_did_not_come() {
    let facts = NoteFacts {
        name: "Reader".into(),
        copy: false,
        host_hint: String::new(),
        os: "linux".into(),
        app_version: "0.0.0".into(),
        signature: "not signed".into(),
        dropped: Vec::new(),
        left_out: Some("1 skill".into()),
        memory_files: 0,
        sessions: 0,
        conversation_file: false,
    };
    let note = place::arrival_note(&facts);
    assert!(note.contains("It also had 1 skill, which did not come."), "{note}");
    // Markdown shows a line indented four spaces as code.
    assert!(note.lines().all(|line| !line.starts_with("    ")), "{note}");
    assert!(note.contains("the same agent that ran on another computer"), "{note}");
}

#[test]
fn the_arrival_note_names_a_conversation_file_only_when_one_is_placed() {
    let mut facts = NoteFacts {
        name: "Reader".into(),
        copy: true,
        host_hint: String::new(),
        os: "linux".into(),
        app_version: "0.0.0".into(),
        signature: "not signed".into(),
        dropped: Vec::new(),
        left_out: None,
        memory_files: 1,
        sessions: 0,
        conversation_file: false,
    };
    let note = place::arrival_note(&facts);
    assert!(note.contains("The Personal Memory (1 file) came too. There was no conversation to bring."), "{note}");
    assert!(!note.contains("imported-conversation.md"), "{note}");

    facts.memory_files = 2;
    facts.sessions = 1;
    facts.conversation_file = true;
    let note = place::arrival_note(&facts);
    assert!(note.contains("The Personal Memory (2 files) and conversation (1 session) came too."), "{note}");
    assert!(note.contains("The conversation is in `imported-conversation.md`"), "{note}");

    facts.conversation_file = false;
    let note = place::arrival_note(&facts);
    assert!(note.contains("No readable copy of the conversation was added"), "{note}");
    assert!(!note.contains("imported-conversation.md"), "{note}");
}
