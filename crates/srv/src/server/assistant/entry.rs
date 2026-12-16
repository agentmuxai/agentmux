// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A connection of an assistant, as this computer knows it: what AgentMux Cloud lists for the signed-in account.

use serde::Deserialize;

/// One entry of the connections list (`GET /api/assistant/v1/connections`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Entry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub vendor: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Deserialize)]
struct List {
    #[serde(default)]
    connections: Vec<Entry>,
}

/// The entries of a connections answer: the ones that parse, and none when the answer isn't one.
pub(crate) fn parse_list(body: &str) -> Vec<Entry> {
    serde_json::from_str::<List>(body).map(|l| l.connections).unwrap_or_default()
}

impl Entry {
    /// Whether the connection may be used now: ended and paused ones are not.
    pub fn active(&self) -> bool {
        self.status == "active"
    }

    /// Whether the person gave it this scope.
    pub fn holds(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }

    /// The slug of the board it works from: fixed by the connection, never by a call.
    pub fn board_slug(&self) -> String {
        let alnum: String = self.id.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        let start = alnum.len().saturating_sub(8);
        format!("assistant-{}", &alnum[start..])
    }

    /// The name the assistant holds a task under: the board's slug, which is its own.
    pub fn holder(&self) -> String {
        self.board_slug()
    }

    /// The name the board shows.
    pub fn board_name(&self) -> String {
        format!("Assistant: {}", self.name.trim())
    }

    /// Who the audit names for what it does: the connection, never the person.
    pub fn actor(&self) -> String {
        format!("assistant:{}", self.id)
    }
}
