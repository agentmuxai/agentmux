// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Why an account switch did not happen: what went wrong, for code, and the words the caller reads.

/// Why an account switch did not happen: what went wrong, and the words the caller reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SwitchError {
    reason: SwitchRefusal,
    message: String,
}

/// What went wrong, for code. The words are for whoever reads them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwitchRefusal {
    /// The request names no agent.
    NoAgentNamed,
    /// No agent has that id or name.
    UnknownAgent,
    /// More than one agent has the name: the request must say which.
    AgentNameShared,
    /// No account has the name asked for.
    NoSuchAccount,
    /// The name asked for fits more than one account: the request must say which.
    AccountNameShared,
    /// The request is right, and no account it could mean has quota now.
    NoQuota,
    /// The request is right, and the account or the agent cannot take this switch as things are
    /// (not signed in, a key rejected, an agent on a model route).
    CantRun,
    /// An API key for an agent that is not Claude: no such agent takes one.
    KeyNotForThisAgent,
    /// AgentMux failed: the store, a restart, anything passed up from below.
    Failed,
}

impl SwitchError {
    pub(crate) fn new(reason: SwitchRefusal, message: impl Into<String>) -> Self {
        SwitchError { reason, message: message.into() }
    }

    pub(crate) fn reason(&self) -> SwitchRefusal {
        self.reason
    }

    /// The same error under the name of the call that met it: `<call>: <message>`.
    pub(crate) fn under(self, call: &str) -> Self {
        SwitchError { reason: self.reason, message: format!("{call}: {}", self.message) }
    }
}

impl std::fmt::Display for SwitchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<String> for SwitchError {
    /// An error passed up from below as words (a store error): AgentMux failed.
    fn from(message: String) -> Self {
        SwitchError::new(SwitchRefusal::Failed, message)
    }
}

impl From<SwitchError> for String {
    fn from(e: SwitchError) -> Self {
        e.message
    }
}
