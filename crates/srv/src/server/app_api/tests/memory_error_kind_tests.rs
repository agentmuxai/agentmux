// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `memory.*` answers when it does not serve a request: the HTTP status and the words, for
//! every error these functions write themselves. Each is made by the code that makes it in
//! use, so a change to how an error gets its status shows here as a changed line.
//!
//! Three of these are a caller's mistake answered as a fault of the service (500). They are pinned
//! as they are: changing one is a decision of its own.

use axum::http::StatusCode;

use super::*;
use crate::server::api_error::ApiError;

fn state_with_agents(agents: &[(&str, &std::path::Path)]) -> AppState {
    let state = crate::server::tests::test_state();
    for (id, dir) in agents {
        let mut def = crate::backend::storage::AgentDefinition {
            working_directory: dir.to_string_lossy().into_owned(),
            ..crate::backend::storage::agents::test_agent_def(id, "Test Agent", "claude", "host", 0, "")
        };
        state.mstore.agent_def_insert(&mut def).unwrap();
        let env = crate::backend::storage::AgentContent {
            agent_id: id.to_string(),
            content_type: "env".to_string(),
            content: format!("CLAUDE_CONFIG_DIR={}\n", dir.display()),
            updated_at: 0,
        };
        state.mstore.agent_content_set(&env).unwrap();
    }
    state
}

/// The status and the words a route answers this error with.
#[track_caller]
pub(super) fn answer<T: std::fmt::Debug>(result: Result<T, impl Into<ApiError>>) -> (StatusCode, String) {
    let error: ApiError = result.map(|_| ()).unwrap_err().into();
    (error.status(), error.to_string())
}

/// The id of the newest version of `filename`.
fn newest_version(state: &AppState, agent: &str, filename: &str) -> String {
    let history = memory_history_impl(state, agent, filename).unwrap();
    history["versions"][0]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_read_of_something_that_is_not_a_file_is_a_bad_request() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agents(&[("agent-mek-1", tmp.path())]);
    memory_write_impl(&state, "agent-mek-1", "MEMORY.md", "hello", None).unwrap();
    let dir = SelfOwner::Slug("agent-mek-1").dir(&state.mstore).unwrap();
    std::fs::create_dir(dir.join("folder.md")).unwrap();

    assert_eq!(
        answer(memory_read_impl(&state, "agent-mek-1", "folder.md")),
        (StatusCode::BAD_REQUEST, "memory.read: folder.md is not a regular file".to_string())
    );
}

#[tokio::test]
async fn a_write_over_the_size_limit_is_a_bad_request() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agents(&[("agent-mek-2", tmp.path())]);
    let content = "x".repeat(10 * 1024 * 1024 + 1);

    assert_eq!(
        answer(memory_write_impl(&state, "agent-mek-2", "MEMORY.md", &content, None)),
        (StatusCode::BAD_REQUEST, "memory.write: content too large (10485761 bytes, max 10485760)".to_string())
    );
}

#[tokio::test]
async fn a_version_nobody_has_is_not_found() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agents(&[("agent-mek-3", tmp.path())]);
    memory_write_impl(&state, "agent-mek-3", "MEMORY.md", "hello", None).unwrap();
    let real = newest_version(&state, "agent-mek-3", "MEMORY.md");

    assert_eq!(
        answer(memory_diff_impl(&state, "agent-mek-3", "no-such-version", &real)),
        (StatusCode::NOT_FOUND, "memory.diff: version no-such-version not found".to_string())
    );
    assert_eq!(
        answer(memory_diff_impl(&state, "agent-mek-3", &real, "no-such-version")),
        (StatusCode::NOT_FOUND, "memory.diff: version no-such-version not found".to_string())
    );
    assert_eq!(
        answer(memory_revert_impl(&state, "agent-mek-3", "MEMORY.md", "no-such-version")),
        (StatusCode::NOT_FOUND, "memory.revert: version no-such-version not found".to_string())
    );
}

#[tokio::test]
async fn a_version_of_another_agent_or_another_file_is_answered_as_a_fault() {
    let (tmp_a, tmp_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let state = state_with_agents(&[("agent-mek-4a", tmp_a.path()), ("agent-mek-4b", tmp_b.path())]);
    memory_write_impl(&state, "agent-mek-4a", "MEMORY.md", "a's", None).unwrap();
    memory_write_impl(&state, "agent-mek-4a", "notes.md", "a's notes", None).unwrap();
    let memory = newest_version(&state, "agent-mek-4a", "MEMORY.md");
    let notes = newest_version(&state, "agent-mek-4a", "notes.md");

    assert_eq!(
        answer(memory_diff_impl(&state, "agent-mek-4b", &memory, &memory)),
        (StatusCode::INTERNAL_SERVER_ERROR, "memory.diff: one or both versions do not belong to agent-mek-4b".to_string())
    );
    assert_eq!(
        answer(memory_diff_impl(&state, "agent-mek-4a", &memory, &notes)),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "memory.diff: from_version_id and to_version_id are versions of different files (MEMORY.md vs notes.md)".to_string()
        )
    );
    assert_eq!(
        answer(memory_revert_impl(&state, "agent-mek-4b", "MEMORY.md", &memory)),
        (StatusCode::INTERNAL_SERVER_ERROR, format!("memory.revert: version {memory} does not belong to agent-mek-4b/MEMORY.md"))
    );
    assert_eq!(
        answer(memory_revert_impl(&state, "agent-mek-4a", "notes.md", &memory)),
        (StatusCode::INTERNAL_SERVER_ERROR, format!("memory.revert: version {memory} does not belong to agent-mek-4a/notes.md"))
    );
}

/// The status is the error's kind, whatever a name in its words says. (Read from the words, a
/// file named `invalid-notes.md` turned this 500 into a 400.)
#[tokio::test]
async fn the_status_does_not_follow_a_word_in_a_files_name() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agents(&[("agent-mek-6", tmp.path())]);
    memory_write_impl(&state, "agent-mek-6", "MEMORY.md", "hello", None).unwrap();
    memory_write_impl(&state, "agent-mek-6", "invalid-notes.md", "notes", None).unwrap();
    let memory = newest_version(&state, "agent-mek-6", "MEMORY.md");
    let notes = newest_version(&state, "agent-mek-6", "invalid-notes.md");

    assert_eq!(
        answer(memory_diff_impl(&state, "agent-mek-6", &memory, &notes)),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "memory.diff: from_version_id and to_version_id are versions of different files (MEMORY.md vs invalid-notes.md)".to_string()
        )
    );
}

/// An error these functions pass on from below still gets its status from its words.
#[tokio::test]
async fn an_error_passed_on_from_below_keeps_the_status_its_words_give() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agents(&[("agent-mek-5", tmp.path())]);

    assert_eq!(
        answer(memory_read_impl(&state, "agent-mek-5", "notes.txt")),
        (StatusCode::INTERNAL_SERVER_ERROR, "memory.read: filename must end with .md, got: notes.txt".to_string())
    );
    let (status, words) = answer(memory_list_impl(&state, "agent-nobody"));
    assert_eq!(status, StatusCode::NOT_FOUND, "{words}");
    assert!(words.starts_with("memory.list: ") && words.contains("not found"), "{words}");
}
