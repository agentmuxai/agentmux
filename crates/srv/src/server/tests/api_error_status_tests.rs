// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The HTTP status of every error message the MuxAPI and naming routes answer with today, phrase
//! by phrase. The status of a message that is still a plain string is read from its text
//! (`ErrorKind::of_text`); this table is what that reading gives, so a change to an error's
//! type or to the reading cannot move a status without a line here changing. A message whose
//! code gives it a kind is pinned below the table, through the code that makes it.
//!
//! Some of these statuses are not what one would choose (a missing skill is a 500, a missing
//! blank row is a 404). They are pinned as they are: changing one is a decision of its own.

use axum::http::StatusCode;

use crate::server::api_error::ApiError;

/// The status of a message that is a plain string when it reaches its route.
fn app_api_error_status(message: &str) -> StatusCode {
    ApiError::from(message.to_string()).status()
}

const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
const NOT_FOUND: StatusCode = StatusCode::NOT_FOUND;
const BAD_REQUEST: StatusCode = StatusCode::BAD_REQUEST;
const INTERNAL: StatusCode = StatusCode::INTERNAL_SERVER_ERROR;

/// A message as its code writes it, with sample values where the code has variables.
const PHRASES: &[(&str, StatusCode)] = &[
    // Refused: who is asking.
    ("FORBIDDEN: this acts for an agent, so the request must carry that agent's token (AGENTMUX_AGENT_TOKEN)", FORBIDDEN),
    ("FORBIDDEN: the request's token must name the agent this acts for, by a name only that agent answers to", FORBIDDEN),
    ("FORBIDDEN: account not linked to this agent", FORBIDDEN),
    ("FORBIDDEN: only catalog skills can be managed here, not an agent's private skill", FORBIDDEN),
    ("FORBIDDEN: cannot promote a private skill via the catalog", FORBIDDEN),
    // Not found.
    ("memory.diff: version 12 not found", NOT_FOUND),
    ("memory.revert: version 12 not found", NOT_FOUND),
    ("memory: agent agent-1 not found", NOT_FOUND),
    ("globalmemory.write: not found id=gm-1", NOT_FOUND),
    ("globalmemory.read: not found id=gm-1", NOT_FOUND),
    ("globalmemory.diff: version 12 not found", NOT_FOUND),
    ("globalmemory.revert: version 12 not found", NOT_FOUND),
    ("globalmemory.reach: not found id=gm-1", NOT_FOUND),
    ("globalmemory.remove: not found id=gm-1", NOT_FOUND),
    ("globalmemory.history: not found id=gm-1", NOT_FOUND),
    ("bundle.get: not found id=b-1", NOT_FOUND),
    ("bundle.get: not found name=Rules", NOT_FOUND),
    ("bundle.self.get: memory_id b-1 not found", NOT_FOUND),
    ("identity.account.validate: account acc-1 not found", NOT_FOUND),
    ("calling agent uid-1 not found", NOT_FOUND),
    ("not found: tab:tab-1", NOT_FOUND),
    ("tab not found: tab-1", NOT_FOUND),
    // Not found by its text, though the caller named nothing that is missing.
    ("bundle.self.get: blank singleton not found", NOT_FOUND),
    ("memory: memory directory for agent uid-1 not found", NOT_FOUND),
    ("memory.history: store: not found", NOT_FOUND),
    // A request that cannot be served as it was written.
    ("bundle.get: provide id or name", BAD_REQUEST),
    ("memory.read: notes.md is not a regular file", BAD_REQUEST),
    ("memory.write: content too large (300000 bytes, max 262144)", BAD_REQUEST),
    ("globalmemory.write: content too large (300000 bytes, max 262144)", BAD_REQUEST),
    ("invalid request body: expected value at line 1 column 1", BAD_REQUEST),
    ("invalid tabId arg", BAD_REQUEST),
    // Everything else is a fault of the service, by its text: a real fault, and today also these
    // mistakes of the caller and missing things.
    ("database is locked", INTERNAL),
    ("memory.write: rename: Permission denied (os error 13)", INTERNAL),
    ("bundle.self.get: blank singleton row missing", INTERNAL),
    ("memory.read: notes.md: No such file or directory (os error 2)", INTERNAL),
    ("memory.read: filename must end with .md, got: notes.txt", INTERNAL),
    ("memory.write: filename must not contain path separators: a/b.md", INTERNAL),
    ("memory.write: memory: agent agent-1 has no local row and no spawn on record, so its memory directory can't be verified for a write", INTERNAL),
    ("memory.diff: one or both versions do not belong to agent-1", INTERNAL),
    ("memory.diff: from_version_id and to_version_id are versions of different files (MEMORY.md vs notes.md)", INTERNAL),
    ("memory.revert: version 12 does not belong to agent-1/notes.md", INTERNAL),
    ("globalmemory.write: name is required", INTERNAL),
    ("globalmemory: reach must be \"fleet\" or \"machine\", not \"lan\"", INTERNAL),
    ("globalmemory.write: cannot mutate the blank Bundle singleton", INTERNAL),
    ("globalmemory.read: gm-1 is not a Global Memory entry", INTERNAL),
    ("globalmemory.write: cannot modify a system Global Memory entry through this API", INTERNAL),
    ("globalmemory.write: id=gm-1 is not a Global Memory entry — this API cannot adopt an unrelated bundle, only create a new entry (omit id) or edit an existing Global Memory one", INTERNAL),
    ("globalmemory.read: cannot read a system Global Memory entry through this API", INTERNAL),
    ("globalmemory.reach: a system Global Memory entry stays on this machine and cannot be changed through this API", INTERNAL),
    ("globalmemory.reach: cannot mutate the blank Bundle singleton", INTERNAL),
    ("globalmemory.reach: id=gm-1 is not a Global Memory entry", INTERNAL),
    ("globalmemory.remove: cannot remove a system Global Memory entry through this API", INTERNAL),
    ("globalmemory.remove: cannot mutate the blank Bundle singleton", INTERNAL),
    ("globalmemory.remove: id=gm-1 is not a Global Memory entry", INTERNAL),
    ("globalmemory.history: cannot history a system Global Memory entry through this API", INTERNAL),
    ("globalmemory.diff: cannot diff the blank Bundle singleton", INTERNAL),
    ("globalmemory.revert: id=gm-1 is not a Global Memory entry", INTERNAL),
    ("globalmemory.diff: one or both versions do not belong to gm-1", INTERNAL),
    ("globalmemory.revert: version 12 does not belong to gm-1", INTERNAL),
    ("globalmemory.revert: no version was recorded (unexpected: entry is not global)", INTERNAL),
    ("skill: no skill sk-1", INTERNAL),
    ("skill: skill_id is required", INTERNAL),
    ("skill: name is required", INTERNAL),
    ("skill: unknown action \"dance\" (list, get, upsert, delete, bind, unbind, reach, record)", INTERNAL),
    ("skill: plain has no files beside its text", INTERNAL),
    ("skill: acme-word has no file \"nope.md\"; it has: controls.md", INTERNAL),
    ("skill: plain is not a computer-use skill", INTERNAL),
    ("skill: record needs skill_version", INTERNAL),
    ("skill: the installed version of acme-word is 1.0.0; a record is for that version", INTERNAL),
    ("skill: platform is windows, macos or linux", INTERNAL),
    ("skill: result is pass or fail", INTERNAL),
    ("skill: route is api, mcp, shortcuts or desktop", INTERNAL),
    ("skill: evidence_sha256 is the SHA-256 of the output file or screenshot, 64 hex digits; the evidence itself is never kept", INTERNAL),
    ("skill: date is YYYY-MM-DD", INTERNAL),
    ("skill: app_version, runner or notes is too long", INTERNAL),
    ("no account named \"work\"; Identity with action \"accounts\" lists them", INTERNAL),
    ("\"work\" names more than one account; use its id", INTERNAL),
    ("agent.account.switch: no such agent", INTERNAL),
    ("agent.account.switch: say which agent", INTERNAL),
    ("agent.account.switch: unknown agent 'ghost': no agent row, definition or active registry record resolves it", INTERNAL),
    ("agent.account.switch: more than one agent is named 'Agent twin-1'; use its agent_id", INTERNAL),
    ("UNKNOWN_ACCOUNT: no claude account \"nope\"; the accounts are: me@example.com (claude:e5a76b18d9784205)", INTERNAL),
    ("AMBIGUOUS_ACCOUNT: 2 claude accounts of me@example.com have quota; name one: me@example.com (claude:e5a76b18d9784205), me@example.com (claude:e5a76b18d9784205)", INTERNAL),
    ("NO_ACCOUNT_WITH_QUOTA: no claude account has quota now; the accounts are: only-name", INTERNAL),
    ("NO_ACCOUNT_WITH_QUOTA: no claude account of solo@example.com has quota now; the accounts are: solo@example.com (claude:ebd16258523b79a5)", INTERNAL),
    ("ACCOUNT_CANT_RUN: out-name: its access token has lapsed and AgentMux cannot tell that it will renew; sign in to it again", INTERNAL),
    ("ACCOUNT_CANT_RUN: Work key: its key was rejected; replace it in Connectors > Accounts", INTERNAL),
    ("ACCOUNT_CANT_RUN: me@example.com: it is not signed in; sign in to it first", INTERNAL),
    ("ACCOUNT_CANT_RUN: this agent runs on a model route, which is billed to the route's key; move it back to its own sign-in first", INTERNAL),
    ("agent.account.switch: an API key is chosen from a Claude agent's own account menu", INTERNAL),
    ("not a claude sign-in link", INTERNAL),
    // The reading is by exact case.
    ("Invalid filename", INTERNAL),
    ("Forbidden: no", INTERNAL),
];

#[test]
fn every_message_in_use_keeps_its_status() {
    for (message, status) in PHRASES {
        assert_eq!(app_api_error_status(message), *status, "{message}");
    }
}

/// `FORBIDDEN` is read at the start only, and wins over what the rest of the message says.
#[test]
fn a_refusal_is_read_at_the_start_and_before_anything_else() {
    assert_eq!(app_api_error_status("FORBIDDEN: the entry was not found"), FORBIDDEN);
    assert_eq!(app_api_error_status("memory.read: FORBIDDEN"), INTERNAL);
    assert_eq!(app_api_error_status("globalmemory.read: not found id=invalid"), NOT_FOUND);
}

const NO_TOKEN: &str = "FORBIDDEN: this acts for an agent, so the request must carry that agent's token (AGENTMUX_AGENT_TOKEN)";
const TOKEN_NAMES_ANOTHER: &str = "FORBIDDEN: the request's token must name the agent this acts for, by a name only that agent answers to";

/// The token guards say what kind their error is. The words an agent reads are the ones it read
/// before, to the letter, and the status is still 403.
#[tokio::test]
async fn the_token_guards_refuse_in_the_same_words_with_a_403() {
    use crate::server::actor::{require_token, require_token_actor, ActorSite};
    use crate::server::caller::Caller;

    let state = crate::server::tests::test_state();
    let mut def = crate::backend::storage::agents::test_agent_def("uid-aes-alpha", "Alpha Agent", "claude", "agent", 1, "");
    def.slug = "aes-alpha".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let alpha = Caller::Agent { uid: "uid-aes-alpha".to_string() };

    let none = require_token(&state, None, ActorSite::MemoryList, "aes-alpha").unwrap_err();
    assert_eq!((none.status(), none.to_string().as_str()), (FORBIDDEN, NO_TOKEN));
    let unattributed = require_token(&state, Some(&Caller::Unattributed), ActorSite::MemoryList, "aes-alpha").unwrap_err();
    assert_eq!((unattributed.status(), unattributed.to_string().as_str()), (FORBIDDEN, NO_TOKEN));
    assert!(require_token(&state, Some(&alpha), ActorSite::MemoryList, "aes-alpha").is_ok());

    let none = require_token_actor(&state, None, ActorSite::SkillManage, "aes-alpha").await.unwrap_err();
    assert_eq!((none.status(), none.to_string().as_str()), (FORBIDDEN, NO_TOKEN));
    let other = require_token_actor(&state, Some(&alpha), ActorSite::SkillManage, "someone-else").await.unwrap_err();
    assert_eq!((other.status(), other.to_string().as_str()), (FORBIDDEN, TOKEN_NAMES_ANOTHER));
    assert_eq!(require_token_actor(&state, Some(&alpha), ActorSite::SkillManage, "aes-alpha").await.unwrap(), ("aes-alpha".to_string(), "uid-aes-alpha".to_string()));
}

/// What the routes answer is the guard's error as it is: the status of its kind and the message as the body.
#[tokio::test]
async fn a_route_answers_a_guards_refusal_with_its_words_as_the_error() {
    use axum::body::Body;
    use axum::http::{Method, Request};
    use tower::ServiceExt;

    let state = crate::server::tests::test_state();
    let request = Request::builder().method(Method::GET).uri("/api/v1/agent/memory/list?agent_id=anyone").header("X-AuthKey", "test-secret-key");
    let response = crate::server::routes::build_router(state).oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(response.status(), FORBIDDEN);
    let body: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body, serde_json::json!({ "error": NO_TOKEN }));
}
