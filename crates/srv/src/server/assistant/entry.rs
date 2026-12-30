// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A connection of an assistant, as this computer knows it: what AgentMux Cloud lists for the signed-in account.

use serde::Deserialize;

/// One entry of the connections list (`GET /api/assistant/v1/connections`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct Entry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub vendor: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub status: String,
    /// Seconds since 1970.
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub last_used_at: Option<i64>,
    /// Set when AgentMux Cloud paused it for repeated refused calls (`abuse`); a pause the person made says nothing here.
    #[serde(default)]
    pub paused_for: Option<String>,
    /// Seconds since 1970: when that pause ends by itself.
    #[serde(default)]
    pub paused_until: Option<i64>,
    /// Seconds since 1970: when a connection made with a token ends.
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// The computer that answers its calls, as AgentMux Cloud holds it. `None` when the answer has no `home` at all
    /// (a Cloud that keeps none); `Some(None)` when it says none is set yet.
    #[serde(default, deserialize_with = "said")]
    pub home: Option<Option<Home>>,
}

/// The install a connection's calls go to, and that computer's name.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Home {
    pub install: String,
    #[serde(default)]
    pub name: String,
}

/// A `home` that is in the answer, `null` included.
fn said<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<Home>>, D::Error> {
    Option::<Home>::deserialize(d).map(Some)
}

/// Which computer answers a connection, seen from the install `install` on the computer `name`: `here`, `this_computer`
/// (another AgentMux on it), `elsewhere` (with that computer's name), or `none` while no computer does.
pub(crate) fn answers(home: Option<&Home>, install: Option<&str>, name: &str) -> (&'static str, String) {
    match home {
        None => ("none", String::new()),
        Some(h) if Some(h.install.as_str()) == install => ("here", String::new()),
        Some(h) if h.name == name => ("this_computer", String::new()),
        Some(h) => ("elsewhere", h.name.clone()),
    }
}

/// A connection that ran out: nobody ended it, its token's time was up. Listed apart from the live ones for a while.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Ended {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub vendor: String,
    /// Seconds since 1970.
    pub ended_at: i64,
}

#[derive(Debug, Deserialize)]
struct List {
    #[serde(default)]
    connections: Vec<Entry>,
    #[serde(default)]
    ended: Vec<Ended>,
}

/// The entries of a connections answer: the ones that parse, and none when the answer isn't one.
pub(crate) fn parse_list(body: &str) -> Vec<Entry> {
    serde_json::from_str::<List>(body).map(|l| l.connections).unwrap_or_default()
}

/// The entries of an answer that is a connections list; `None` for anything else, which `parse_list` reads as empty.
pub(crate) fn read_list(body: &str) -> Option<Vec<Entry>> {
    #[derive(Deserialize)]
    struct Whole {
        connections: Vec<Entry>,
    }
    serde_json::from_str::<Whole>(body).ok().map(|l| l.connections)
}

/// The ones that ran out, from the same answer: none when it gives none, as an older AgentMux Cloud does.
pub(crate) fn parse_ended(body: &str) -> Vec<Ended> {
    serde_json::from_str::<List>(body).map(|l| l.ended).unwrap_or_default()
}

/// The display name of a vendor, by the id AgentMux Cloud's vendor profiles give it; a vendor this build does not know is "Assistant".
pub(crate) fn vendor_display_name(vendor: &str) -> &'static str {
    match vendor {
        "claude" => "Claude",
        "chatgpt" => "ChatGPT",
        "gemini" => "Gemini",
        "grok" => "Grok",
        "muse" | "meta-muse" => "Meta Muse",
        _ => "Assistant",
    }
}

impl Entry {
    /// Whether another install than `install` answers its calls: that one keeps the connection's board, not this.
    pub fn answered_elsewhere(&self, install: Option<&str>) -> bool {
        self.home.iter().flatten().any(|h| Some(h.install.as_str()) != install)
    }

    /// Whether the connection may be used now: ended and paused ones are not.
    pub fn active(&self) -> bool {
        self.status == "active"
    }

    /// The entry with the scopes the call itself carries: Cloud reads them from the connection at each call, so a change
    /// the person made a few seconds ago is in force here too, not only after the next list.
    pub fn with_scopes_of(mut self, call: &serde_json::Value) -> Entry {
        if let Some(scopes) = call.pointer("/connection/scopes").and_then(|v| v.as_array()) {
            self.scopes = scopes.iter().filter_map(|s| s.as_str().map(str::to_string)).collect();
        }
        self
    }

    /// Whether its vendor is limited to public work (Grok, Meta Muse), until the person marks its board as holding only that.
    pub fn public_only(&self) -> bool {
        super::public_mark::vendor_is_public_only(&self.vendor)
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

    /// The name the board shows: the label, not the vendor's own text.
    pub fn board_name(&self) -> String {
        format!("Assistant: {}", self.label())
    }

    /// The last four letters and digits of the connection's id, lower case: what tells two connections of one vendor apart.
    pub fn short_id(&self) -> String {
        let alnum: String = self.id.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        let last = &alnum[alnum.len().saturating_sub(4)..];
        // An id with no letter or digit (never one Cloud makes) still gives a suffix, so a label never reads "Claude ()".
        if last.is_empty() { "0000".to_string() } else { last.to_string() }
    }

    /// How an agent is shown the connection (the board, its first task, the Agents list, errors to a local agent): the vendor's
    /// fixed display name and a short suffix of the connection's id. The name the vendor sent when it connected (`name`) is free
    /// text, so it is shown to the person on the consent page and in Connectors, and to no agent.
    pub fn label(&self) -> String {
        format!("{} ({})", vendor_display_name(&self.vendor), self.short_id())
    }

    /// Who the audit names for what it does: the connection, never the person.
    pub fn actor(&self) -> String {
        format!("assistant:{}", self.id)
    }
}
