// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::record::fixtures::{append, assistant, init, store, zone, UID};
use super::*;

const CWD: &str = "/work/agent-a";

/// A service over a real Claude adapter rooted at `shared`, and the
/// agent's record in `records`.
fn service(shared: &std::path::Path, records: &Arc<crate::backend::storage::filestore::FileStore>) -> HistoryService {
    HistoryService::from_index_and_records(
        SessionIndex::with_isolated_roots(
            vec![Box::new(ClaudeHistoryAdapter::with_roots(None, Some(shared.to_path_buf()), None))],
            vec![],
        ),
        record::AgentRecords::new(Some(records.clone())),
    )
}

fn transcript(shared: &std::path::Path, sid: &str, text: &str) {
    let project = shared.join("providers").join("claude").join("projects").join("-work-agent-a");
    std::fs::create_dir_all(&project).unwrap();
    let line = format!(
        r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","content":[{{"type":"text","text":"{text}"}}]}},"timestamp":"2026-09-24T10:00:00Z","cwd":"{CWD}"}}"#
    );
    std::fs::write(project.join(format!("{sid}.jsonl")), format!("{line}\n")).unwrap();
}

fn search(svc: &HistoryService, query: &str, include_inferred: bool) -> index::HistorySearchOutcome {
    let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
    let owner = HistoryOwner { definition_id: UID.into(), working_directory: Some(CWD.into()) };
    let opts = index::HistorySearchOptions { query: query.into(), limit: 50, include_inferred, ..Default::default() };
    svc.search_for_agent(&store, &owner, &opts).unwrap()
}

/// 39% of the sessions on the host measured have no provider transcript
/// left (Claude's cleanup, a deleted account folder). They're still in
/// AgentMux's record, and found there.
#[test]
fn a_session_whose_transcript_is_gone_is_found_in_the_agents_record() {
    let tmp = tempfile::TempDir::new().unwrap();
    let records = store();
    append(&records, &zone(), &[init("s-gone", CWD), assistant("s-gone", "only the record remembers this")]);
    let out = search(&service(tmp.path(), &records), "record remembers", false);
    assert_eq!(out.hits.len(), 1, "{out:?}");
    assert_eq!(out.hits[0].source, "agentmux_record");
    assert_eq!(out.hits[0].attribution, "agent_record");
    assert_eq!(out.hits[0].session_id, "s-gone");
    assert_eq!((out.ledger_sessions, out.record_only_sessions), (1, 1));
    assert!(out.complete, "{out:?}");
}

/// A session whose transcript still exists is read from the transcript,
/// once — not again from the record.
#[test]
fn a_session_with_a_transcript_is_searched_there_once() {
    let tmp = tempfile::TempDir::new().unwrap();
    let records = store();
    append(&records, &zone(), &[init("s1", CWD), assistant("s1", "words in both places")]);
    transcript(tmp.path(), "s1", "words in both places");
    let out = search(&service(tmp.path(), &records), "both places", false);
    assert_eq!(out.hits.len(), 1, "{out:?}");
    assert_eq!(out.hits[0].source, "provider_transcript");
    assert_eq!((out.ledger_sessions, out.record_only_sessions), (1, 0));
}

/// Found by folder but not in the agent's record: another agent's session
/// in a shared folder, or one older than the record. Left out and counted
/// — `include_inferred` searches it, labelled.
#[test]
fn a_session_found_only_by_folder_is_left_out_when_the_agent_has_a_record() {
    let tmp = tempfile::TempDir::new().unwrap();
    let records = store();
    append(&records, &zone(), &[init("s1", CWD), assistant("s1", "mine")]);
    transcript(tmp.path(), "s-other", "someone else wrote this");
    let svc = service(tmp.path(), &records);

    let out = search(&svc, "someone else", false);
    assert!(out.hits.is_empty(), "{out:?}");
    assert_eq!(out.inferred_sessions_excluded, 1);

    let out = search(&svc, "someone else", true);
    assert_eq!(out.hits.len(), 1, "{out:?}");
    assert_eq!(out.hits[0].attribution, "inferred");
}

/// An agent with no record at all (never ran on a build that keeps one)
/// has nothing better than its folder, so it keeps that.
#[test]
fn an_agent_without_a_record_keeps_the_folder_match() {
    let tmp = tempfile::TempDir::new().unwrap();
    transcript(tmp.path(), "s-folder", "found by folder");
    let out = search(&service(tmp.path(), &store()), "by folder", false);
    assert_eq!(out.hits.len(), 1, "{out:?}");
    assert_eq!(out.hits[0].attribution, "inferred");
    assert_eq!(out.ledger_sessions, 0);
}

fn ran_on(records: &crate::backend::storage::filestore::FileStore, provider: &str, started_at_ms: i64) {
    crate::backend::continuity_segments::record_start(
        records,
        crate::backend::continuity_segments::Start {
            segment_id: String::new(),
            agent_uid: UID.into(),
            definition_id: Some(UID.into()),
            provider: provider.into(),
            config_dir: None,
            provider_session_id: None,
            cwd: CWD.into(),
            channel: "test".into(),
            agentmux_version: "0.0.0".into(),
            block_id: "b".into(),
            zone: None,
            byte_start: None,
            started_at_ms,
            continuity_rung: crate::backend::continuity_segments::Rung::Fresh,
            predecessor_segment_id: None,
            lease_epoch: None,
            identity_key: None,
            forked_from: None,
        },
    )
    .unwrap();
}

/// Only Claude's conversations are read. An agent that ran on another harness, or runs on one now, is told so instead
/// of "complete, no hits".
#[test]
fn a_harness_that_is_not_read_makes_the_answer_incomplete_and_is_named() {
    let tmp = tempfile::TempDir::new().unwrap();
    let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
    let owner = HistoryOwner { definition_id: UID.into(), working_directory: Some(CWD.into()) };
    let ask = |svc: &HistoryService, harness: &str, until_ms: Option<i64>| {
        let opts = index::HistorySearchOptions { query: "anything".into(), limit: 50, harness: harness.into(), until_ms, ..Default::default() };
        svc.search_for_agent(&store, &owner, &opts).unwrap()
    };

    let records = store_with_claude_only();
    let svc = service(tmp.path(), &records);
    assert!(ask(&svc, "claude", None).complete);
    let now = ask(&svc, "codex", None);
    assert!(!now.complete, "{now:?}");
    assert_eq!(now.incomplete_reasons, vec!["harness_not_read"]);
    assert_eq!(now.harnesses_not_read, vec!["codex"]);
    assert!(now.hint.is_some_and(|h| h.contains("harnesses_not_read")));

    // On Claude now, and on Gemini for a while: only a window that ends before that is complete.
    ran_on(&records, "gemini", 5_000);
    assert_eq!(ask(&svc, "claude", None).harnesses_not_read, vec!["gemini"]);
    assert!(ask(&svc, "claude", Some(4_000)).complete);
}

fn store_with_claude_only() -> Arc<crate::backend::storage::filestore::FileStore> {
    let records = store();
    ran_on(&records, "claude", 1_000);
    records
}

/// A session the segment log names but nothing holds any more can't be
/// searched, and the answer says so.
#[test]
fn a_logged_session_with_no_content_anywhere_makes_the_answer_incomplete() {
    let tmp = tempfile::TempDir::new().unwrap();
    let records = store();
    crate::backend::continuity_segments::record_start(
        &records,
        crate::backend::continuity_segments::Start {
            segment_id: String::new(),
            agent_uid: UID.into(),
            definition_id: Some(UID.into()),
            provider: "claude".into(),
            config_dir: None,
            provider_session_id: Some("s-lost".into()),
            cwd: CWD.into(),
            channel: "test".into(),
            agentmux_version: "0.0.0".into(),
            block_id: "b".into(),
            zone: None,
            byte_start: None,
            started_at_ms: 1_000,
            continuity_rung: crate::backend::continuity_segments::Rung::Fresh,
            predecessor_segment_id: None,
            lease_epoch: None,
            identity_key: None,
            forked_from: None,
        },
    )
    .unwrap();
    let out = search(&service(tmp.path(), &records), "anything", false);
    assert!(!out.complete, "{out:?}");
    assert_eq!(out.incomplete_reasons, vec!["unreadable_sessions"]);
    assert_eq!(out.sessions_unreadable[0].session_id, "s-lost");
}
