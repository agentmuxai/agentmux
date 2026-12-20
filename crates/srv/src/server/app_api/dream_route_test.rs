// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The runner test of a route runner (SPEC_DREAMS_ANY_RUNNER §2.2, §2.3): one call with the fixed prompt of the harness test
//! and no memory in it, judged the same way. A call through the gateway carries no tools, so no tool call can appear; the
//! test proves the key is accepted, the model answers, the answer has the pass's shape and its tokens are counted.

use super::dream_run::{ask_route, RouteCall};
use crate::backend::memory::dream_harness::{judge, Called, Verdict, TEST_PROMPT};
use crate::server::AppState;

/// Test a route runner: the same prompt and the same verdict as a harness runner's test, on the route's own key or the named
/// Vault entry's. The call is counted to `call.agent` like a pass, and a cap or a refusal fails the test with its reason.
#[cfg_attr(not(test), allow(dead_code))] // the `Dreams` tool's runner_test action (A5) is its caller
pub(crate) async fn test_route_runner(state: &AppState, call: &RouteCall<'_>) -> Verdict {
    judge(&ask_route(state, call, TEST_PROMPT.to_string()).await.map(|answer| Called { answer, tool_calls: 0 }))
}

