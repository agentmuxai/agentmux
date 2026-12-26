// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `memory.*` answers when it does not serve a request: the HTTP status and the words, for
//! every error these functions write themselves. Each is made by the code that makes it in
//! use, so a change to how an error gets its status shows here as a changed line.
//!
//! A caller's mistake is answered as one (docs/specs/SPEC_MUXAPI_CALLER_MISTAKE_STATUSES_2026_12_02.md):
//! a request that cannot be served as written is a 400, a thing that is not there a 404, a thing
//! the caller may not touch through this call a 403.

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

/// A version that is not the caller's to use here: another agent's, or the agent's own version of
/// another file where the call names the file.
#[tokio::test]
async fn a_version_that_is_not_the_agents_or_not_the_files_is_refused() {
    let (tmp_a, tmp_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let state = state_with_agents(&[("agent-mek-4a", tmp_a.path()), ("agent-mek-4b", tmp_b.path())]);
    memory_write_impl(&state, "agent-mek-4a", "MEMORY.md", "a's", None).unwrap();
    let memory = newest_version(&state, "agent-mek-4a", "MEMORY.md");

    assert_eq!(
        answer(memory_diff_impl(&state, "agent-mek-4b", &memory, &memory)),
        (StatusCode::FORBIDDEN, "memory.diff: one or both versions do not belong to agent-mek-4b".to_string())
    );
    assert_eq!(
        answer(memory_revert_impl(&state, "agent-mek-4b", "MEMORY.md", &memory)),
        (StatusCode::FORBIDDEN, format!("memory.revert: version {memory} does not belong to agent-mek-4b/MEMORY.md"))
    );
    assert_eq!(
        answer(memory_revert_impl(&state, "agent-mek-4a", "notes.md", &memory)),
        (StatusCode::FORBIDDEN, format!("memory.revert: version {memory} does not belong to agent-mek-4a/notes.md"))
    );
}

#[tokio::test]
async fn a_diff_of_versions_of_two_files_is_a_bad_request() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agents(&[("agent-mek-7", tmp.path())]);
    memory_write_impl(&state, "agent-mek-7", "MEMORY.md", "hello", None).unwrap();
    memory_write_impl(&state, "agent-mek-7", "notes.md", "notes", None).unwrap();
    let memory = newest_version(&state, "agent-mek-7", "MEMORY.md");
    let notes = newest_version(&state, "agent-mek-7", "notes.md");

    assert_eq!(
        answer(memory_diff_impl(&state, "agent-mek-7", &memory, &notes)),
        (
            StatusCode::BAD_REQUEST,
            "memory.diff: from_version_id and to_version_id are versions of different files (MEMORY.md vs notes.md)".to_string()
        )
    );
}

/// What the file system calls a missing file, in this platform's words.
fn no_such_file() -> String {
    std::io::Error::from_raw_os_error(2).to_string()
}

#[tokio::test]
async fn a_read_of_a_file_the_agent_does_not_have_is_not_found() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agents(&[("agent-mek-8", tmp.path())]);
    memory_write_impl(&state, "agent-mek-8", "MEMORY.md", "hello", None).unwrap();

    assert_eq!(
        answer(memory_read_impl(&state, "agent-mek-8", "notes.md")),
        (StatusCode::NOT_FOUND, format!("memory.read: notes.md: {}", no_such_file()))
    );
}

/// Every rule for a memory file's name, on every call that takes one.
#[tokio::test]
async fn a_filename_that_breaks_a_rule_is_a_bad_request() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agents(&[("agent-mek-9", tmp.path())]);
    let long = format!("{}.md", "x".repeat(201));
    let names = [
        ("", "filename must not be empty".to_string()),
        ("notes.txt", "filename must end with .md, got: notes.txt".to_string()),
        ("a/b.md", "filename must not contain path separators: a/b.md".to_string()),
        ("..md", "filename must not contain path separators: ..md".to_string()),
        (".md", "filename stem must not be empty (.md is not a valid name)".to_string()),
        (long.as_str(), "filename stem too long (201 chars, max 200)".to_string()),
        ("my notes.md", "filename stem must be alphanumeric + '-_', got: my notes".to_string()),
    ];

    for (name, words) in &names {
        assert_eq!(answer(memory_read_impl(&state, "agent-mek-9", name)), (StatusCode::BAD_REQUEST, format!("memory.read: {words}")));
        assert_eq!(answer(memory_write_impl(&state, "agent-mek-9", name, "x", None)), (StatusCode::BAD_REQUEST, format!("memory.write: {words}")));
        assert_eq!(answer(memory_history_impl(&state, "agent-mek-9", name)), (StatusCode::BAD_REQUEST, format!("memory.history: {words}")));
        assert_eq!(answer(memory_revert_impl(&state, "agent-mek-9", name, "v1")), (StatusCode::BAD_REQUEST, format!("memory.revert: {words}")));
    }
}

/// The status is the error's kind, whatever a name in its words says. (Read from the words, a
/// missing file named `invalid-notes.md` would be a bad request, and a file name `not found` a
/// missing thing.)
#[tokio::test]
async fn the_status_does_not_follow_a_word_in_a_files_name() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agents(&[("agent-mek-6", tmp.path())]);
    memory_write_impl(&state, "agent-mek-6", "MEMORY.md", "hello", None).unwrap();

    assert_eq!(
        answer(memory_read_impl(&state, "agent-mek-6", "invalid-notes.md")),
        (StatusCode::NOT_FOUND, format!("memory.read: invalid-notes.md: {}", no_such_file()))
    );
    assert_eq!(
        answer(memory_read_impl(&state, "agent-mek-6", "not found")),
        (StatusCode::BAD_REQUEST, "memory.read: filename must end with .md, got: not found".to_string())
    );
}

/// An error these functions pass on from below still gets its status from its words.
#[tokio::test]
async fn an_error_passed_on_from_below_keeps_the_status_its_words_give() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_agents(&[("agent-mek-5", tmp.path())]);

    let (status, words) = answer(memory_list_impl(&state, "agent-nobody"));
    assert_eq!(status, StatusCode::NOT_FOUND, "{words}");
    assert!(words.starts_with("memory.list: ") && words.contains("not found"), "{words}");
}

/// An agent with no working directory of its own and no spawn on record, as a container agent has: launched in `cwd`,
/// in a pane of `pane_of`.
fn launched_in(state: &AppState, agent: &str, pane_of: &str, cwd: &std::path::Path) {
    let block_id = format!("block-of-{agent}");
    let mut pane = crate::backend::obj::Block { oid: block_id.clone(), ..Default::default() };
    pane.meta.insert("agentId".into(), serde_json::json!(pane_of));
    pane.meta.insert("cmd:cwd".into(), serde_json::json!(cwd.to_string_lossy()));
    state.mstore.insert(&mut pane).unwrap();
    assert!(state.mstore.instance_record_launch(agent, &block_id, 1_000, "").unwrap());
}

/// `agent` with the account folder `config` and a blank working directory.
fn state_with_blank_folder(agent: &str, config: &std::path::Path) -> AppState {
    let state = state_with_agents(&[(agent, config)]);
    let mut def = state.mstore.agent_def_get(agent).unwrap().unwrap();
    def.working_directory = String::new();
    state.mstore.agent_def_update(&mut def).unwrap();
    state
}

#[tokio::test]
async fn a_running_agent_whose_spawn_is_not_on_record_writes_its_memory() {
    let (config, cwd) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let state = state_with_blank_folder("agent-mek-7", config.path());
    launched_in(&state, "agent-mek-7", "agent-mek-7", cwd.path());

    memory_write_impl(&state, "agent-mek-7", "MEMORY.md", "a rule", None).unwrap();
    let dir = crate::backend::memory::native_files::memory_dir_for_cwd(&config.path().to_string_lossy(), &cwd.path().to_string_lossy());
    assert_eq!(std::fs::read_to_string(dir.join("MEMORY.md")).unwrap(), "a rule");
}

#[tokio::test]
async fn a_memory_write_with_no_known_folder_is_a_conflict_that_says_what_to_do() {
    let (config, cwd) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let state = state_with_blank_folder("agent-mek-8", config.path());
    let (status, words) = answer(memory_write_impl(&state, "agent-mek-8", "MEMORY.md", "a rule", None));
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(words.contains("no verified memory directory") && words.contains("start it"), "{words}");

    // A pane that is another agent's now says nothing about this one.
    launched_in(&state, "agent-mek-8", "agent-other", cwd.path());
    assert_eq!(answer(memory_write_impl(&state, "agent-mek-8", "MEMORY.md", "a rule", None)).0, StatusCode::CONFLICT);
}
