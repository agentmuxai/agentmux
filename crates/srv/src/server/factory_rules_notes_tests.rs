// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent has its seat's rules with its next message whatever the order of seat and start, and gets them once.

use std::sync::Arc;

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::registry::{AgentSeat, DefinitionStore};
use crate::server::tests::test_state;

/// A state with a lead seated, so the rules have started, and a pane for an agent with no seat yet, running in `dir`.
struct Bench {
    state: AppState,
    lead: String,
    agent: String,
    block: String,
    dir: tempfile::TempDir,
}

impl Bench {
    fn new() -> Self {
        Self::on("claude")
    }

    /// The agent runs on `provider`; its lead on Claude.
    fn on(provider: &str) -> Self {
        let state = test_state();
        let dir = tempfile::tempdir().unwrap();
        state.mstore.set_def_registry(Arc::new(DefinitionStore::open(dir.path().join("definitions")).unwrap()));
        let add = |name: &str, provider: &str| {
            let id = uuid::Uuid::new_v4().to_string();
            let mut def = test_agent_def(&id, name, provider, "host", 1, "");
            state.mstore.agent_def_insert(&mut def).unwrap();
            id
        };
        let (lead, agent) = (add("Fay", "claude"), add("Vic", provider));
        state.mstore.agent_seat_set(&lead, Some(&AgentSeat { role: "foreman".into(), ..Default::default() })).unwrap();
        let block = format!("factory-note-{}", uuid::Uuid::new_v4());
        let mut pane = Block {
            oid: block.clone(),
            meta: serde_json::from_value(serde_json::json!({ "view": "agent", "agentId": agent, "cmd:cwd": dir.path().to_string_lossy() })).unwrap(),
            ..Default::default()
        };
        state.mstore.insert(&mut pane).unwrap();
        Bench { state, lead, agent, block, dir }
    }

    fn seat(&self, role: &str) {
        let seat = AgentSeat { role: role.into(), lead: Some(self.lead.clone()), ..Default::default() };
        self.state.mstore.agent_seat_set(&self.agent, Some(&seat)).unwrap();
    }

    fn now(&self) -> String {
        crate::backend::factory_rules::block_for(&self.state.mstore, &self.agent, true)
    }

    /// The startup file as a launch or a refresh writes it from the seat as it is.
    fn write_file(&self) {
        std::fs::write(self.dir.path().join("CLAUDE.md"), format!("# Memory\n\n{}\n", self.now())).unwrap();
    }

    /// The next message as the agent gets it from a process spawned at `process`, delivered or dropped.
    fn message(&self, process: i64, delivered: bool) -> String {
        tell(&self.state, &self.block, Some(process), false);
        let (text, notes) = held_notes::attach(&self.block, "next");
        if delivered {
            notes.delivered();
        }
        text
    }
}

fn notes_in(text: &str) -> usize {
    text.matches("[AgentMux] Your ").count()
}

#[tokio::test]
async fn a_seat_set_before_the_start_is_in_the_file_and_is_not_said_again() {
    let b = Bench::new();
    b.seat("worker");
    b.write_file();
    assert_eq!(b.message(1, true), "next");
    assert_eq!(b.message(1, true), "next");
}

#[tokio::test]
async fn a_seat_set_while_the_agent_starts_goes_with_its_first_message_once() {
    let b = Bench::new();
    b.write_file();
    b.seat("worker");
    let first = b.message(1, true);
    assert_eq!(notes_in(&first), 1, "{first}");
    assert!(first.contains(&b.now()), "{first}");
    assert_eq!(b.message(1, true), "next");
}

#[tokio::test]
async fn a_seat_set_just_after_the_start_goes_with_the_next_message() {
    let b = Bench::new();
    b.write_file();
    assert_eq!(b.message(1, true), "next");
    b.seat("worker");
    // The file is written again with the new seat; the running agent has not read it.
    b.write_file();
    let next = b.message(1, true);
    assert_eq!(notes_in(&next), 1, "{next}");
    assert!(next.contains("answer to **Fay**"), "{next}");
    assert_eq!(b.message(1, true), "next");
}

#[tokio::test]
async fn a_file_written_again_before_the_first_message_does_not_hide_the_change() {
    let b = Bench::new();
    b.write_file();
    b.seat("worker");
    // What `before_rewrite` does for a running agent: what it was started with is recorded first.
    compare(&b.state, &b.block, Some(1), false);
    b.write_file();
    assert_eq!(notes_in(&b.message(1, true)), 1);
    assert_eq!(b.message(1, true), "next");
}

#[tokio::test]
async fn a_seat_changed_twice_while_the_agent_starts_is_said_once_as_it_is() {
    let b = Bench::new();
    b.write_file();
    b.seat("worker");
    // The first message is dropped with its note, and the seat changes again before the next.
    assert_eq!(notes_in(&b.message(1, false)), 1);
    b.seat("specialist");
    let got = b.message(1, true);
    assert_eq!(notes_in(&got), 1, "{got}");
    assert!(got.contains(&b.now()) && !got.contains("a **worker**"), "{got}");
    assert_eq!(b.message(1, true), "next");
}

#[tokio::test]
async fn a_restarted_agent_is_told_only_when_its_new_process_read_older_rules() {
    let b = Bench::new();
    b.seat("worker");
    b.write_file();
    assert_eq!(b.message(1, true), "next");

    // Changed while stopped, and the file written again: the new process has read it.
    b.seat("specialist");
    b.write_file();
    assert_eq!(b.message(2, true), "next");

    // Changed and restarted before the file was written again: the new process read the old one.
    b.seat("worker");
    let got = b.message(3, true);
    assert_eq!(notes_in(&got), 1, "{got}");
    assert_eq!(b.message(3, true), "next");
}

/// No file to read back: the rules go with the first message, and that is the only way they go.
#[tokio::test]
async fn an_agent_with_no_startup_file_gets_its_rules_with_its_first_message_once() {
    let b = Bench::on("a-harness-with-no-startup-file");
    b.seat("worker");
    let first = b.message(1, true);
    assert_eq!(notes_in(&first), 1, "{first}");
    assert_eq!(first.matches("answer to **Fay**").count(), 1, "{first}");
    assert_eq!(b.message(1, true), "next");
    // A harness that starts a process for each turn has been told already.
    assert_eq!(b.message(2, true), "next");
}

#[test]
fn files_are_written_again_after_any_change_but_the_first_look() {
    let now = |block: &str| BTreeMap::from([("a".to_string(), block.to_string())]);
    let mut watch = Watch::default();
    assert!(!watch.moved(now("")), "first sight");
    assert!(!watch.moved(now("")));
    assert!(watch.moved(now("rules\n\nline")));
}

#[test]
fn someone_new_answering_to_an_agent_is_one_line() {
    let (key, note) = note_for("rules\n\nNo one answers to you.", "rules\n\n**Ren** answers to you.", &Ended::default(), &Ended::default());
    assert_eq!((key, note.as_str()), (SEAT_KEY, "[AgentMux] Your seat changed. **Ren** answers to you."));
}

#[test]
fn the_rules_going_away_is_said() {
    let (key, note) = note_for("rules\n\nline", "", &Ended::default(), &Ended::default());
    assert_eq!(key, RULES_KEY);
    assert!(note.contains("no longer apply"), "{note}");
}

#[tokio::test]
async fn a_job_taken_away_is_named_and_a_renamed_boards_job_is_not() {
    use crate::backend::factory::jobs::paragraph;
    use crate::backend::storage::work_boards::BoardEdit;
    let b = Bench::new();
    let work = &b.state.work_store;
    let now_ms = agentmux_common::time::now_ms();
    let named = |name: &str| BoardEdit { name: Some(name.into()), ..Default::default() };
    let board = work.work_board_create(&named("Software"), "test", now_ms).unwrap();
    let had = format!("rules\n\n{}\n\nline", paragraph("reviewer", &board.slug, "You review."));

    let (_, note) = note_for(&had, "rules\n\nline", &ended(work, &had, "rules\n\nline"), &Ended::default());
    assert!(note.contains(&format!("no longer have the job you were given as **reviewer** in the factory of board {}", board.slug)), "{note}");

    let slug = BoardEdit { slug: Some("renamed".into()), ..Default::default() };
    work.work_board_edit(&board.id, &slug, now_ms).unwrap();
    let has = format!("rules\n\n{}\n\nline", paragraph("reviewer", "renamed", "You review."));
    assert_eq!(ended(work, &had, &has), Ended::default());
}

#[tokio::test]
async fn a_role_taken_away_is_named_until_the_agent_has_heard() {
    let b = Bench::new();
    b.seat("worker");
    b.write_file();
    assert_eq!(b.message(1, true), "next");
    b.state.mstore.agent_seat_set(&b.agent, None).unwrap();
    // The first note is dropped and the seat changes again before the next.
    let dropped = b.message(1, false);
    assert!(dropped.contains("You are no longer a **worker**"), "{dropped}");
    b.seat("specialist");
    let got = b.message(1, true);
    assert!(got.contains("You are no longer a **worker**"), "{got}");
}

#[tokio::test]
async fn a_role_given_back_takes_back_only_a_note_the_agent_was_given() {
    let b = Bench::new();
    b.seat("worker");
    b.write_file();
    assert_eq!(b.message(1, true), "next");
    // A note that was dropped took nothing from what the agent has heard.
    b.state.mstore.agent_seat_set(&b.agent, None).unwrap();
    b.message(1, false);
    b.seat("worker");
    let got = b.message(1, true);
    assert!(!got.contains("This replaces"), "{got}");

    b.state.mstore.agent_seat_set(&b.agent, None).unwrap();
    assert!(b.message(1, true).contains("You are no longer a **worker**"));
    b.seat("worker");
    let got = b.message(1, true);
    assert!(got.contains("This replaces what an earlier note said you had lost: you are a **worker** again."), "{got}");
    // Said once.
    b.seat("specialist");
    let got = b.message(1, true);
    assert!(!got.contains("This replaces"), "{got}");
}
