// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One error for an HTTP answer that is not a success: what kind of failure it is, and the words
//! the caller reads.
//!
//! The kind decides the HTTP status. The words are for the agent or person who reads them and
//! decide nothing: a refusal may keep its `FORBIDDEN:` prefix because callers know it, not because
//! anything reads it. Code that knows why it fails says so ([`ApiError::refused`],
//! [`ApiError::not_found`], [`ApiError::bad_request`], [`ApiError::conflict`],
//! [`ApiError::internal`]).
//!
//! Most of the service layer still returns a plain `String`. Such an error becomes an `ApiError`
//! through `From<String>`, which reads the kind from the text as the routes always did
//! ([`ErrorKind::of_text`]). `tests/api_error_status_tests.rs` pins the status of every message
//! in use, so giving an error its kind where it is made cannot move a status unseen.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

/// Why a request was not served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorKind {
    /// The caller may not do this: 403.
    Refused,
    /// What the caller named does not exist: 404.
    NotFound,
    /// The request cannot be served as it was written: 400.
    BadRequest,
    /// The request is right, and cannot be served as things stand now: 409.
    Conflict,
    /// The service failed: 500.
    Internal,
}

impl ErrorKind {
    pub(crate) fn status(self) -> StatusCode {
        match self {
            ErrorKind::Refused => StatusCode::FORBIDDEN,
            ErrorKind::NotFound => StatusCode::NOT_FOUND,
            ErrorKind::BadRequest => StatusCode::BAD_REQUEST,
            ErrorKind::Conflict => StatusCode::CONFLICT,
            ErrorKind::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// The kind of an error that is still a plain string, read from its text. FORBIDDEN is a
    /// refusal. "not found" is a missing thing: a caller holding a stale or unknown id names a
    /// missing resource, not a malformed request (SPEC_WINDOW_NAME_API_HARDENING_2026_08_08.md
    /// §3.2). Argument errors are bad requests. Everything unrecognized is a fault of the service
    /// (e.g. SQLite write failures).
    pub(crate) fn of_text(e: &str) -> ErrorKind {
        if e.starts_with("FORBIDDEN") {
            ErrorKind::Refused
        } else if e.contains("not found") {
            ErrorKind::NotFound
        } else if e.contains("provide ") || e.contains("not a regular file") || e.contains("too large") || e.contains("invalid") {
            ErrorKind::BadRequest
        } else {
            ErrorKind::Internal
        }
    }
}

/// An error an HTTP route answers with: `{"error": message}` under the status of its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApiError {
    kind: ErrorKind,
    message: String,
}

impl ApiError {
    /// The caller may not do this. The message keeps whatever prefix its readers know.
    pub(crate) fn refused(message: impl Into<String>) -> Self {
        ApiError { kind: ErrorKind::Refused, message: message.into() }
    }

    /// What the caller named does not exist.
    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        ApiError { kind: ErrorKind::NotFound, message: message.into() }
    }

    /// The request cannot be served as it was written.
    pub(crate) fn bad_request(message: impl Into<String>) -> Self {
        ApiError { kind: ErrorKind::BadRequest, message: message.into() }
    }

    /// Nothing in the request is wrong, and it cannot be served as things stand now: the caller
    /// can do nothing about it by writing the request differently.
    pub(crate) fn conflict(message: impl Into<String>) -> Self {
        ApiError { kind: ErrorKind::Conflict, message: message.into() }
    }

    /// The service failed: the store, the file system, a state that should not exist.
    pub(crate) fn internal(message: impl Into<String>) -> Self {
        ApiError { kind: ErrorKind::Internal, message: message.into() }
    }

    /// This error under the name of the call that met it: `<call>: <message>`. The kind is the
    /// same, so an error passed up keeps its status whatever is written before its words.
    pub(crate) fn under(self, call: &str) -> Self {
        ApiError { kind: self.kind, message: format!("{call}: {}", self.message) }
    }

    pub(crate) fn status(&self) -> StatusCode {
        self.kind.status()
    }
}

impl From<String> for ApiError {
    /// An error that is still a plain string: its kind is read from its text.
    fn from(message: String) -> Self {
        ApiError { kind: ErrorKind::of_text(&message), message }
    }
}

impl From<crate::server::account_episodes::SwitchError> for ApiError {
    /// The status of each reason an account switch did not happen. This match is the one place
    /// that decides it.
    fn from(e: crate::server::account_episodes::SwitchError) -> Self {
        use crate::server::account_episodes::SwitchRefusal;
        let kind = match e.reason() {
            SwitchRefusal::NoAgentNamed | SwitchRefusal::AgentNameShared | SwitchRefusal::AccountNameShared | SwitchRefusal::KeyNotForThisAgent => ErrorKind::BadRequest,
            SwitchRefusal::UnknownAgent | SwitchRefusal::NoSuchAccount => ErrorKind::NotFound,
            SwitchRefusal::NoQuota | SwitchRefusal::CantRun => ErrorKind::Conflict,
            SwitchRefusal::Failed => ErrorKind::Internal,
        };
        ApiError { kind, message: e.to_string() }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status(), Json(json!({ "error": self.message }))).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn body(response: Response) -> serde_json::Value {
        serde_json::from_slice(&axum::body::to_bytes(response.into_body(), 4096).await.unwrap()).unwrap()
    }

    /// The status is the kind's, whatever the words say.
    #[tokio::test]
    async fn the_status_is_the_kinds_and_the_body_is_the_message() {
        let cases = [
            (ApiError::refused("the entry was not found"), StatusCode::FORBIDDEN),
            (ApiError::not_found("FORBIDDEN: no"), StatusCode::NOT_FOUND),
            (ApiError::bad_request("database is locked"), StatusCode::BAD_REQUEST),
            (ApiError::conflict("the entry was not found"), StatusCode::CONFLICT),
            (ApiError::internal("memory.diff: version 12 not found"), StatusCode::INTERNAL_SERVER_ERROR),
            (ApiError::not_found("calling agent uid-1 has no row").under("memory.list"), StatusCode::NOT_FOUND),
            (ApiError::from("database is locked".to_string()), StatusCode::INTERNAL_SERVER_ERROR),
        ];
        for (error, status) in cases {
            let message = error.to_string();
            let response = error.into_response();
            assert_eq!(response.status(), status, "{message}");
            assert_eq!(body(response).await, json!({ "error": message }));
        }
    }
}
