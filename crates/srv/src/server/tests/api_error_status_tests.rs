// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The HTTP status of every error message the MuxAPI and naming routes answer with today, phrase
//! by phrase. The status of a message that is still a plain string is read from its text
//! (`app_api_error_status`); this table is what that reading gives, so a change to an error's
//! type or to the reading cannot move a status without a line here changing.
//!
//! Some of these statuses are not what one would choose (a missing skill is a 500, a missing
//! blank row is a 404). They are pinned as they are: changing one is a decision of its own.

use axum::http::StatusCode;

use crate::server::http_app_api::app_api_error_status;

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
    ("memory.diff: one or both versions do not belong to agent-1", INTERNAL),
    ("globalmemory.write: name is required", INTERNAL),
    ("globalmemory: reach must be \"fleet\" or \"machine\", not \"lan\"", INTERNAL),
    ("globalmemory.write: cannot mutate the blank Bundle singleton", INTERNAL),
    ("globalmemory.read: gm-1 is not a Global Memory entry", INTERNAL),
    ("skill: no skill sk-1", INTERNAL),
    ("no account named \"work\"; Identity with action \"accounts\" lists them", INTERNAL),
    ("agent.account.switch: no such agent", INTERNAL),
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
