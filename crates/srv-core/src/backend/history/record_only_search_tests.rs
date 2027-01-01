// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A search marked record-only never follows a session that shares the working
//! directory but is not in the agent's own record. That is how a search of
//! another agent stays inside the agent it was allowed to read.

use std::sync::Arc;

use super::record::fixtures::{append, assistant, init, store, zone, UID};
use super::*;

const CWD: &str = "/work/agent-a";

fn service(
    shared: &std::path::Path,
    records: &Arc<crate::backend::storage::filestore::FileStore>,
) -> HistoryService {
    HistoryService::from_index_and_records(
        SessionIndex::with_isolated_roots(
            vec![Box::new(ClaudeHistoryAdapter::with_roots(
                None,
                Some(shared.to_path_buf()),
                None,
            ))],
            vec![],
        ),
        record::AgentRecords::new(Some(records.clone())),
    )
}

fn transcript(shared: &std::path::Path, sid: &str, text: &str) {
    let project = shared
        .join("providers")
        .join("claude")
        .join("projects")
        .join("-work-agent-a");
    std::fs::create_dir_all(&project).unwrap();
    let line = format!(
        r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","content":[{{"type":"text","text":"{text}"}}]}},"timestamp":"2026-09-24T10:00:00Z","cwd":"{CWD}"}}"#
    );
    std::fs::write(project.join(format!("{sid}.jsonl")), format!("{line}\n")).unwrap();
}

fn search(
    svc: &HistoryService,
    query: &str,
    include_inferred: bool,
    record_only: bool,
) -> index::HistorySearchOutcome {
    let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
    let owner = HistoryOwner {
        definition_id: UID.into(),
        working_directory: Some(CWD.into()),
    };
    let opts = index::HistorySearchOptions {
        query: query.into(),
        limit: 50,
        include_inferred,
        record_only,
        ..Default::default()
    };
    svc.search_for_agent(&store, &owner, &opts).unwrap()
}

/// Two agents, one working directory. This agent's record holds its own line.
/// The other agent's session is only the file in that directory.
#[test]
fn two_agents_sharing_a_directory_keep_a_record_only_search_on_one_record() {
    let tmp = tempfile::TempDir::new().unwrap();
    let records = store();
    append(
        &records,
        &zone(),
        &[init("s-mine", CWD), assistant("s-mine", "only the record")],
    );
    transcript(tmp.path(), "s-other", "someone else wrote this");
    let svc = service(tmp.path(), &records);

    let mine = search(&svc, "only the record", true, true);
    assert_eq!(mine.hits.len(), 1, "{mine:?}");
    assert_eq!(mine.hits[0].attribution, "agent_record");
    assert_eq!(mine.hits[0].session_id, "s-mine");

    let other = search(&svc, "someone else", true, true);
    assert!(other.hits.is_empty(), "{other:?}");
    assert_eq!(other.inferred_sessions_excluded, 1);

    // The same folder is still reachable for the agent's own search.
    let own = search(&svc, "someone else", true, false);
    assert_eq!(own.hits.len(), 1, "{own:?}");
    assert_eq!(own.hits[0].attribution, "inferred");
}

/// An empty record used to keep the shared folder. Record-only does not.
#[test]
fn an_empty_record_stays_empty_when_the_search_is_record_only() {
    let tmp = tempfile::TempDir::new().unwrap();
    transcript(tmp.path(), "s-other", "someone else wrote this");
    let svc = service(tmp.path(), &store());

    let hidden = search(&svc, "someone else", true, true);
    assert!(hidden.hits.is_empty(), "{hidden:?}");
    assert_eq!(hidden.ledger_sessions, 0);
    assert_eq!(hidden.inferred_sessions_excluded, 1);

    let kept = search(&svc, "someone else", false, false);
    assert_eq!(kept.hits.len(), 1, "{kept:?}");
    assert_eq!(kept.hits[0].attribution, "inferred");
}
