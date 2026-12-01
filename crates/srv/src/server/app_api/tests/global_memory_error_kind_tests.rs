// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `globalmemory.*` answers when it does not serve a request: the HTTP status and the words,
//! for every error these functions write themselves, each made by the code that makes it in use.
//!
//! Only a missing entry or version (404) and a too-large write (400) have a status of their own.
//! Every other refusal here is a caller's mistake answered as a fault of the service (500). They
//! are pinned as they are: changing one is a decision of its own.

use axum::http::StatusCode;

use super::memory_error_kind_tests::answer;
use super::*;

const NOT_FOUND: StatusCode = StatusCode::NOT_FOUND;
const BAD_REQUEST: StatusCode = StatusCode::BAD_REQUEST;
const INTERNAL: StatusCode = StatusCode::INTERNAL_SERVER_ERROR;

fn bundle(id: &str, is_global: bool, is_system: bool) -> Bundle {
    Bundle {
        id: id.to_string(),
        name: format!("Existing ({id})"),
        description: String::new(),
        is_blank: false,
        is_global,
        provider: String::new(),
        model: String::new(),
        instructions: "original content".to_string(),
        instructions_by_provider: "{}".to_string(),
        context_files: "[]".to_string(),
        mcp_servers: "[]".to_string(),
        skills: "[]".to_string(),
        sort_order: 0,
        is_system,
        created_at: 0,
        updated_at: 0,
    }
}

/// A store with a system entry (`sys-1`), the blank singleton (`blank`) and a bundle that is not
/// Global Memory (`preset-1`).
fn state_with_entries() -> AppState {
    let state = crate::server::tests::test_state();
    state.id_store.bundle_upsert_system(&bundle("sys-1", true, true)).unwrap();
    state.id_store.bundle_upsert(&bundle("blank", false, false)).unwrap();
    state.id_store.bundle_upsert(&bundle("preset-1", false, false)).unwrap();
    state
}

/// A new ordinary entry: its id and the id of its one version.
fn entry_with_version(state: &AppState, name: &str) -> (String, String) {
    let wrote = global_memory_write_impl(state, "agent-1", "", None, name, "content", None).unwrap();
    let id = wrote["id"].as_str().unwrap().to_string();
    let history = global_memory_history_impl(state, &id).unwrap();
    let version = history["versions"][0]["id"].as_str().unwrap().to_string();
    (id, version)
}

fn write(state: &AppState, id: Option<&str>, name: &str, content: &str) -> (StatusCode, String) {
    answer(global_memory_write_impl(state, "agent-1", "", id, name, content, None))
}

#[tokio::test]
async fn what_a_write_refuses() {
    let state = state_with_entries();
    let too_large = "x".repeat(1024 * 1024 + 1);

    assert_eq!(write(&state, None, "  ", "x"), (INTERNAL, "globalmemory.write: name is required".to_string()));
    assert_eq!(
        write(&state, None, "Big", &too_large),
        (BAD_REQUEST, "globalmemory.write: content too large (1048577 bytes, max 1048576)".to_string())
    );
    assert_eq!(write(&state, Some("missing"), "N", "x"), (NOT_FOUND, "globalmemory.write: not found id=missing".to_string()));
    assert_eq!(
        write(&state, Some("sys-1"), "N", "x"),
        (INTERNAL, "globalmemory.write: cannot modify a system Global Memory entry through this API".to_string())
    );
    assert_eq!(write(&state, Some("blank"), "N", "x"), (INTERNAL, "globalmemory.write: cannot mutate the blank Bundle singleton".to_string()));
    assert_eq!(
        write(&state, Some("preset-1"), "N", "x"),
        (
            INTERNAL,
            "globalmemory.write: id=preset-1 is not a Global Memory entry — this API cannot adopt an unrelated bundle, \
             only create a new entry (omit id) or edit an existing Global Memory one"
                .to_string()
        )
    );
    assert_eq!(
        answer(global_memory_write_with_reach_impl(&state, "agent-1", "", None, "N", "x", None, Some("everywhere"))),
        (INTERNAL, "globalmemory: reach must be \"fleet\" or \"machine\", not \"everywhere\"".to_string())
    );
}

#[tokio::test]
async fn what_a_read_refuses() {
    let state = state_with_entries();

    assert_eq!(answer(global_memory_read_impl(&state, "missing")), (NOT_FOUND, "globalmemory.read: not found id=missing".to_string()));
    assert_eq!(
        answer(global_memory_read_impl(&state, "sys-1")),
        (INTERNAL, "globalmemory.read: cannot read a system Global Memory entry through this API".to_string())
    );
    assert_eq!(
        answer(global_memory_read_impl(&state, "preset-1")),
        (INTERNAL, "globalmemory.read: preset-1 is not a Global Memory entry".to_string())
    );
}

#[tokio::test]
async fn what_a_change_of_reach_refuses() {
    let state = state_with_entries();
    let reach = |id: &str, reach: &str| answer(global_memory_reach_impl(&state, "agent-1", id, reach));

    assert_eq!(reach("missing", "sideways"), (INTERNAL, "globalmemory: reach must be \"fleet\" or \"machine\", not \"sideways\"".to_string()));
    assert_eq!(reach("missing", "fleet"), (NOT_FOUND, "globalmemory.reach: not found id=missing".to_string()));
    assert_eq!(
        reach("sys-1", "fleet"),
        (
            INTERNAL,
            "globalmemory.reach: a system Global Memory entry stays on this machine and cannot be changed through this API".to_string()
        )
    );
    assert_eq!(reach("blank", "fleet"), (INTERNAL, "globalmemory.reach: cannot mutate the blank Bundle singleton".to_string()));
    assert_eq!(reach("preset-1", "fleet"), (INTERNAL, "globalmemory.reach: id=preset-1 is not a Global Memory entry".to_string()));
}

#[tokio::test]
async fn what_a_removal_refuses() {
    let state = state_with_entries();
    let remove = |id: &str| answer(global_memory_remove_impl(&state, "agent-1", "", id));

    assert_eq!(remove("missing"), (NOT_FOUND, "globalmemory.remove: not found id=missing".to_string()));
    assert_eq!(remove("sys-1"), (INTERNAL, "globalmemory.remove: cannot remove a system Global Memory entry through this API".to_string()));
    assert_eq!(remove("blank"), (INTERNAL, "globalmemory.remove: cannot mutate the blank Bundle singleton".to_string()));
    assert_eq!(remove("preset-1"), (INTERNAL, "globalmemory.remove: id=preset-1 is not a Global Memory entry".to_string()));
}

/// History, diff and revert find their entry the same way and refuse the same four things.
#[tokio::test]
async fn what_history_diff_and_revert_refuse_of_an_entry() {
    let state = state_with_entries();

    assert_eq!(answer(global_memory_history_impl(&state, "missing")), (NOT_FOUND, "globalmemory.history: not found id=missing".to_string()));
    assert_eq!(
        answer(global_memory_history_impl(&state, "sys-1")),
        (INTERNAL, "globalmemory.history: cannot history a system Global Memory entry through this API".to_string())
    );
    assert_eq!(
        answer(global_memory_diff_impl(&state, "blank", "v1", "v2")),
        (INTERNAL, "globalmemory.diff: cannot diff the blank Bundle singleton".to_string())
    );
    assert_eq!(
        answer(global_memory_revert_impl(&state, "agent-1", "", "preset-1", "v1")),
        (INTERNAL, "globalmemory.revert: id=preset-1 is not a Global Memory entry".to_string())
    );
}

#[tokio::test]
async fn what_diff_and_revert_refuse_of_a_version() {
    let state = state_with_entries();
    let (a, a_version) = entry_with_version(&state, "A");
    let (_b, b_version) = entry_with_version(&state, "B");

    assert_eq!(
        answer(global_memory_diff_impl(&state, &a, "no-such-version", &a_version)),
        (NOT_FOUND, "globalmemory.diff: version no-such-version not found".to_string())
    );
    assert_eq!(
        answer(global_memory_diff_impl(&state, &a, &a_version, "no-such-version")),
        (NOT_FOUND, "globalmemory.diff: version no-such-version not found".to_string())
    );
    assert_eq!(
        answer(global_memory_diff_impl(&state, &a, &a_version, &b_version)),
        (INTERNAL, format!("globalmemory.diff: one or both versions do not belong to {a}"))
    );
    assert_eq!(
        answer(global_memory_revert_impl(&state, "agent-1", "", &a, "no-such-version")),
        (NOT_FOUND, "globalmemory.revert: version no-such-version not found".to_string())
    );
    assert_eq!(
        answer(global_memory_revert_impl(&state, "agent-1", "", &a, &b_version)),
        (INTERNAL, format!("globalmemory.revert: version {b_version} does not belong to {a}"))
    );
}

/// An error passed on from below still gets its status from its words.
#[tokio::test]
async fn an_error_passed_on_from_below_keeps_the_status_its_words_give() {
    let state = state_with_entries();
    let fail = |_: &str| Err("globalmemory.write: reach: database is locked".to_string());

    assert_eq!(
        answer(global_memory_write_inner(&state, "agent-1", "", None, "Never saved", "x", None, Some(&fail))),
        (INTERNAL, "globalmemory.write: reach: database is locked".to_string())
    );
}

/// The status is the error's kind, whatever a value in its words says. (Read from the words, a
/// reach of `"invalid"` turned this 500 into a 400.)
#[tokio::test]
async fn the_status_does_not_follow_a_word_the_caller_typed() {
    let state = state_with_entries();

    assert_eq!(
        answer(global_memory_reach_impl(&state, "agent-1", "missing", "invalid")),
        (INTERNAL, "globalmemory: reach must be \"fleet\" or \"machine\", not \"invalid\"".to_string())
    );
}
