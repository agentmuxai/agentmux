// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `POST /api/v1/agent/skill` and the sign-in notice route answer when they do not serve a
//! request: the HTTP status and the words, for every error their code writes itself, asked through
//! the router as an agent asks.
//!
//! A caller's mistake is answered as one: a request that cannot be served as written is a 400, a
//! skill or a file of a skill that is not there a 404, a private skill a 403.

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::http_skill_tests::{call, call_route, install_app_skill, skill, AGENT};
use crate::server::tests::{test_state, token_for, M4_ACTOR_COUNTERS};

const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
const NOT_FOUND: StatusCode = StatusCode::NOT_FOUND;
const BAD_REQUEST: StatusCode = StatusCode::BAD_REQUEST;

fn answer((status, body): (StatusCode, Value)) -> (StatusCode, String) {
    (status, body["error"].as_str().unwrap_or_else(|| panic!("no error in {body}")).to_string())
}

#[tokio::test]
async fn what_the_skill_route_refuses_of_a_skill() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let state = test_state();
    let token = token_for(&state, AGENT);
    let uid = format!("uid-{AGENT}");
    state.mstore.skill_upsert_unique(&state.identity_store, &uid, &skill("sk-private", "mine", false), true).unwrap();
    state.identity_store.skill_upsert_unique_global(&skill("sk-plain", "plain", true)).unwrap();
    let app = install_app_skill(&state);
    let ask = |body: Value| {
        let (state, token) = (state.clone(), token.clone());
        async move { answer(call(&state, Some(&token), body).await) }
    };

    assert_eq!(ask(json!({ "action": "get", "agent_id": AGENT })).await, (BAD_REQUEST, "skill: skill_id is required".to_string()));
    assert_eq!(ask(json!({ "action": "get", "agent_id": AGENT, "skill_id": "sk-none" })).await, (NOT_FOUND, "skill: no skill sk-none".to_string()));
    assert_eq!(
        ask(json!({ "action": "get", "agent_id": AGENT, "skill_id": "sk-private" })).await,
        (FORBIDDEN, "FORBIDDEN: only catalog skills can be managed here, not an agent's private skill".to_string())
    );
    assert_eq!(
        ask(json!({ "action": "upsert", "agent_id": AGENT, "skill_id": "sk-private", "content": "x" })).await,
        (FORBIDDEN, "FORBIDDEN: cannot promote a private skill via the catalog".to_string())
    );
    assert_eq!(ask(json!({ "action": "upsert", "agent_id": AGENT, "content": "x" })).await, (BAD_REQUEST, "skill: name is required".to_string()));
    assert_eq!(
        ask(json!({ "action": "dance", "agent_id": AGENT })).await,
        (BAD_REQUEST, "skill: unknown action \"dance\" (list, get, upsert, delete, bind, unbind, reach, record)".to_string())
    );
    assert_eq!(
        ask(json!({ "action": "get", "agent_id": AGENT, "skill_id": "sk-plain", "file": "controls.md" })).await,
        (NOT_FOUND, "skill: plain has no files beside its text".to_string())
    );
    assert_eq!(
        ask(json!({ "action": "get", "agent_id": AGENT, "skill_id": app, "file": "nope.md" })).await,
        (NOT_FOUND, "skill: acme-word has no file \"nope.md\"; it has: controls.md, references/fader.png, scripts/run.py".to_string())
    );
}

#[tokio::test]
async fn what_the_skill_route_refuses_of_a_test_record() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let state = test_state();
    let token = token_for(&state, AGENT);
    state.identity_store.skill_upsert_unique_global(&skill("sk-plain", "plain", true)).unwrap();
    let app = install_app_skill(&state);
    let record = |extra: Value| {
        let mut body = json!({ "action": "record", "agent_id": AGENT, "skill_id": app, "skill_version": "1.0.0", "app_version": "16.0", "platform": "windows", "result": "pass" });
        for (key, value) in extra.as_object().unwrap() {
            body[key] = value.clone();
        }
        let (state, token) = (state.clone(), token.clone());
        async move { answer(call(&state, Some(&token), body).await) }
    };

    for (extra, words) in [
        (json!({ "skill_id": "sk-plain" }), "skill: plain is not a computer-use skill"),
        (json!({ "skill_version": "" }), "skill: record needs skill_version"),
        (json!({ "skill_version": "0.9.0" }), "skill: the installed version of acme-word is 1.0.0; a record is for that version"),
        (json!({ "app_version": "" }), "skill: record needs app_version"),
        (json!({ "platform": "" }), "skill: record needs platform (windows, macos or linux)"),
        (json!({ "platform": "beos" }), "skill: platform is windows, macos or linux"),
        (json!({ "result": "" }), "skill: record needs result (pass or fail)"),
        (json!({ "result": "maybe" }), "skill: result is pass or fail"),
        (json!({ "route": "telepathy" }), "skill: route is api, mcp, shortcuts or desktop"),
        (
            json!({ "evidence_sha256": "not-a-hash" }),
            "skill: evidence_sha256 is the SHA-256 of the output file or screenshot, 64 hex digits; the evidence itself is never kept",
        ),
        (json!({ "date": "yesterday" }), "skill: date is YYYY-MM-DD"),
        (json!({ "app_version": "9".repeat(65) }), "skill: app_version, runner or notes is too long"),
    ] {
        assert_eq!(record(extra.clone()).await, (BAD_REQUEST, words.to_string()), "{extra}");
    }
}

#[tokio::test]
async fn a_sign_in_notice_for_a_link_that_is_not_the_providers_is_a_bad_request() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let state = test_state();
    let token = token_for(&state, AGENT);
    let body = json!({ "agent_id": AGENT, "provider": "claude", "machine": "elsewhere", "url": "https://evil.example/x" });

    assert_eq!(
        answer(call_route(&state, "/api/v1/agent/identity/signin/notice", Some(&token), body).await),
        (BAD_REQUEST, "not a claude sign-in link".to_string())
    );
}

/// The status is the error's kind, whatever a name in its words says. (Read from the words, a
/// skill named `invalid` would make this missing file a bad request.)
#[tokio::test]
async fn the_status_does_not_follow_a_word_in_a_skills_name() {
    let _counters = M4_ACTOR_COUNTERS.lock().await;
    let state = test_state();
    let token = token_for(&state, AGENT);
    state.identity_store.skill_upsert_unique_global(&skill("sk-named", "invalid", true)).unwrap();
    let body = json!({ "action": "get", "agent_id": AGENT, "skill_id": "sk-named", "file": "notes.md" });

    assert_eq!(answer(call(&state, Some(&token), body).await), (NOT_FOUND, "skill: invalid has no files beside its text".to_string()));
}
