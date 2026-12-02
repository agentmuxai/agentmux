// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a self-scoped call answers when its owner cannot be found, and what the bundle reads
//! answer when they do not serve a request: the HTTP status and the words, each error made by the
//! code that makes it in use.
//!
//! The owner's errors reach the caller under the name of the call that asked (`memory.list: ..`),
//! and their status must be the same under every name.

use axum::http::StatusCode;

use super::memory_error_kind_tests::answer;
use super::*;

const NOT_FOUND: StatusCode = StatusCode::NOT_FOUND;
const BAD_REQUEST: StatusCode = StatusCode::BAD_REQUEST;

/// An attributed caller whose row is gone: a token that outlived its agent.
const GONE: SelfOwner<'static> = SelfOwner::Uid("uid-oek-gone");

#[tokio::test]
async fn a_bundle_nobody_has_is_not_found_and_a_get_that_names_nothing_is_a_bad_request() {
    let state = crate::server::tests::test_state();

    assert_eq!(answer(bundle_get_impl(&state, "missing", "").await), (NOT_FOUND, "bundle.get: not found id=missing".to_string()));
    assert_eq!(answer(bundle_get_impl(&state, "", "Nobody's").await), (NOT_FOUND, "bundle.get: not found name=Nobody's".to_string()));
    assert_eq!(answer(bundle_get_impl(&state, "", "").await), (BAD_REQUEST, "bundle.get: provide id or name".to_string()));
}

#[tokio::test]
async fn a_caller_whose_row_is_gone_is_not_found_under_every_call() {
    let state = crate::server::tests::test_state();
    let gone = |call: &str| (NOT_FOUND, format!("{call}: calling agent uid-oek-gone not found"));

    assert_eq!(answer(bundle_self_get_impl(&state, GONE).await), gone("bundle.self.get"));
    assert_eq!(answer(memory_list_impl(&state, GONE)), gone("memory.list: memory"));
    assert_eq!(answer(memory_read_impl(&state, GONE, "MEMORY.md")), gone("memory.read: memory"));
    assert_eq!(answer(memory_write_impl(&state, GONE, "MEMORY.md", "x", None)), gone("memory.write: memory"));
    assert_eq!(answer(memory_history_impl(&state, GONE, "MEMORY.md")), gone("memory.history"));
    assert_eq!(answer(memory_diff_impl(&state, GONE, "v1", "v2")), gone("memory.diff"));
    assert_eq!(answer(memory_revert_impl(&state, GONE, "MEMORY.md", "v1")), gone("memory.revert"));
}

#[tokio::test]
async fn a_name_no_agent_has_is_not_found() {
    let state = crate::server::tests::test_state();

    assert_eq!(answer(memory_list_impl(&state, "nobody-oek")), (NOT_FOUND, "memory.list: memory: agent nobody-oek not found".to_string()));
}

/// An agent bound to a bundle that is gone. (The two errors about a missing blank bundle cannot be
/// made here: the store always has that row and refuses to delete it.)
#[tokio::test]
async fn a_bound_bundle_that_is_gone_is_not_found() {
    let state = crate::server::tests::test_state();
    let mut template = crate::backend::storage::agents::test_agent_def("tmpl-oek", "Template", "claude", "agent", 1, "");
    template.is_seeded = 1;
    state.mstore.agent_def_insert(&mut template).unwrap();
    let launch = crate::backend::storage::agents::AgentInstance {
        memory_id: "bundle-oek-gone".to_string(),
        instance_name: "Launch".to_string(),
        ..crate::backend::storage::agents::test_agent_instance("launch-oek", "tmpl-oek", "", 1)
    };
    state.mstore.instance_create(&launch).unwrap();

    assert_eq!(
        answer(bundle_self_get_impl(&state, SelfOwner::Uid("launch-oek")).await),
        (NOT_FOUND, "bundle.self.get: memory_id bundle-oek-gone not found".to_string())
    );
}
