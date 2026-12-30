// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The definition an archive carries: an allowlist, not a denylist (spec section 4.1). A definition is instructions
//! for a process that runs commands, so a field an archive could set that widens what the agent may do at the
//! destination (permission mode, extra directories, shell, remote connections, MCP servers, environment, hooks,
//! auto-approve rules, accounts, the working directory, the container's image and volumes) is not a field of
//! [`PortableDefinition`] at all. Reading an archive keeps the fields below, drops every other key and lists what it
//! dropped, so the arrival note can say so.

use serde::{Deserialize, Serialize};

use super::ArchiveError;
use crate::backend::agent_backdrop::is_valid_stored;
use crate::backend::agent_color::is_valid_agent_color;
use crate::backend::agent_session::is_valid_definition_id;
use crate::backend::storage::agent_cli_source::{AgentCliSource, CLI_SOURCE_SYSTEM};
use crate::backend::storage::AgentDefinition;
use crate::registry::AgentSeat;

/// The route and model the agent runs on, as ids. The destination checks them against its own catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteChoice {
    pub route: String,
    pub model: String,
}

/// The largest of each of the agent's own instructions that travels with its definition: applied when a file is
/// written, and again when one is read, since a file need not come from this program.
pub const MAX_INSTRUCTIONS_BYTES: usize = 256 * 1024;

/// The most `agent.json` may be when it is read: both instruction texts at their limit with every byte escaped as long
/// as JSON escapes one (six bytes), and a mebibyte for the rest of the definition.
pub const MAX_DEFINITION_BYTES: u64 = (2 * 6 * MAX_INSTRUCTIONS_BYTES + (1 << 20)) as u64;

/// What the agent had that the file does not hold, so the computer it arrives on can say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeftOut {
    pub skills: usize,
    pub instruction_sets: usize,
}

impl LeftOut {
    /// "1 skill and 2 picked instruction sets"; `None` when nothing was left out.
    pub fn words(&self) -> Option<String> {
        let count = |n: usize, one: &str| (n > 0).then(|| format!("{n} {one}{}", if n == 1 { "" } else { "s" }));
        let left: Vec<String> = [count(self.skills, "skill"), count(self.instruction_sets, "picked instruction set")].into_iter().flatten().collect();
        (!left.is_empty()).then(|| left.join(" and "))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableDefinition {
    pub uid: String,
    pub slug: String,
    pub name: String,
    pub icon: String,
    pub description: String,
    /// The harness (`provider`): fixed for an agent's life.
    pub harness: String,
    pub agent_type: String,
    pub auto_start: i64,
    pub restart_on_crash: i64,
    pub idle_timeout_minutes: i64,
    pub parent_id: String,
    pub branch_label: String,
    pub conversation_visibility: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<RouteChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<AgentSeat>,
    /// Which copy of its harness's CLI the agent runs: only `system` (the copy already on the computer it was made on, an
    /// agent made from the picker's Omarchy group) is written; an agent on AgentMux's own copy carries no word. The
    /// destination decides whether it can honour it (`Agents import`, `Agents move`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_source: Option<String>,
    /// Its border colour and backdrop (`ui:color`, `ui:backdrop`), so it looks the same where it arrives. An older
    /// build drops the keys and says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop: Option<String>,
    /// The agent's own instructions, both kinds. An older build drops the keys and says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soul: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agentmd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<LeftOut>,
    /// The kind of computer it was exported from (`windows`, `linux`, `macos`), for the arrival note: the paths in the
    /// conversation refer to it.
    pub source_os: String,
}

/// The keys of `agent.json` this build reads. Every other key is dropped.
pub const ALLOWED_KEYS: &[&str] = &[
    "uid",
    "slug",
    "name",
    "icon",
    "description",
    "harness",
    "agent_type",
    "auto_start",
    "restart_on_crash",
    "idle_timeout_minutes",
    "parent_id",
    "branch_label",
    "conversation_visibility",
    "route",
    "seat",
    "cli_source",
    "soul",
    "agentmd",
    "color",
    "backdrop",
    "left_out",
    "source_os",
];

/// Which copy of its harness's CLI an arriving agent runs here, and what to tell the person when it is not the one it had.
/// `system` (the computer's own copy) is honoured only on Omarchy, the one place the picker offers it; anywhere else the agent
/// arrives on AgentMux's own copy, with one sentence saying so. A word this build does not know is the managed copy too.
pub fn arriving_cli_source(word: Option<&str>, harness: &str, omarchy_here: bool) -> (AgentCliSource, Option<String>) {
    match word {
        None | Some("managed") => (AgentCliSource::Managed, None),
        Some(CLI_SOURCE_SYSTEM) if omarchy_here => (AgentCliSource::System, None),
        Some(CLI_SOURCE_SYSTEM) => (
            AgentCliSource::Managed,
            Some(format!(
                "on the computer it came from it ran the {harness} already installed there; this computer is not Omarchy, so it runs AgentMux's own copy of {harness}. Nothing else about it changed"
            )),
        ),
        Some(other) => (AgentCliSource::Managed, Some(format!("its cli_source {other:?} is not one this version of AgentMux knows, so it runs AgentMux's own copy of {harness}"))),
    }
}

/// What reading `agent.json` gave.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedDefinition {
    pub definition: PortableDefinition,
    /// The keys the archive had that are not on the allowlist, sorted.
    pub dropped: Vec<String>,
    /// A seat role that was not carried (`super` is never carried: it is given on the destination, by its own route).
    pub seat_role_dropped: Option<String>,
    /// The kinds of the agent's own instructions (`soul`, `agentmd`) that were over the limit and not taken.
    pub oversize_instructions: Vec<&'static str>,
}

impl PortableDefinition {
    /// The portable form of a definition read from the store, with the route its owner chose.
    pub fn from_definition(def: &AgentDefinition, route: Option<RouteChoice>) -> Self {
        Self {
            uid: def.id.clone(),
            slug: def.slug.clone(),
            name: def.name.clone(),
            icon: def.icon.clone(),
            description: def.description.clone(),
            harness: def.provider.clone(),
            agent_type: def.agent_type.clone(),
            auto_start: def.auto_start,
            restart_on_crash: def.restart_on_crash,
            idle_timeout_minutes: def.idle_timeout_minutes,
            parent_id: def.parent_id.clone(),
            branch_label: def.branch_label.clone(),
            conversation_visibility: def.conversation_visibility.clone(),
            route,
            seat: def.seat.clone(),
            // Read from the side table by the builder, which has the store: a definition row does not carry it.
            cli_source: None,
            // Read and cleaned by the builder too.
            color: None,
            backdrop: None,
            soul: None,
            agentmd: None,
            left_out: None,
            source_os: std::env::consts::OS.to_string(),
        }
    }

    pub fn to_json(&self) -> Result<Vec<u8>, ArchiveError> {
        serde_json::to_vec_pretty(self).map_err(|e| ArchiveError::Io(e.to_string()))
    }

    /// Reads `agent.json` through the allowlist and checks each carried value.
    pub fn parse(bytes: &[u8]) -> Result<ParsedDefinition, ArchiveError> {
        let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| ArchiveError::Malformed(format!("agent.json: {e}")))?;
        let serde_json::Value::Object(map) = value else {
            return Err(ArchiveError::Malformed("agent.json is not an object".to_string()));
        };
        let mut dropped: Vec<String> = map.keys().filter(|k| !ALLOWED_KEYS.contains(&k.as_str())).cloned().collect();
        dropped.sort();
        let kept: serde_json::Map<String, serde_json::Value> = map.into_iter().filter(|(k, _)| ALLOWED_KEYS.contains(&k.as_str())).collect();
        let mut definition: PortableDefinition =
            serde_json::from_value(serde_json::Value::Object(kept)).map_err(|e| ArchiveError::Malformed(format!("agent.json: {e}")))?;
        let mut seat_role_dropped = None;
        if let Some(seat) = &mut definition.seat {
            if seat.role.eq_ignore_ascii_case("super") {
                seat_role_dropped = Some(seat.role.clone());
                definition.seat = None;
            }
        }
        let mut oversize_instructions = Vec::new();
        for (kind, text) in [("soul", &mut definition.soul), ("agentmd", &mut definition.agentmd)] {
            if text.as_ref().is_some_and(|t| t.len() > MAX_INSTRUCTIONS_BYTES) {
                *text = None;
                oversize_instructions.push(kind);
            }
        }
        // A look this build can't read is left behind: it is no reason to refuse the agent.
        definition.color = definition.color.filter(|c| is_valid_agent_color(c));
        definition.backdrop = definition.backdrop.filter(|b| is_valid_stored(b));
        definition.check()?;
        Ok(ParsedDefinition { definition, dropped, seat_role_dropped, oversize_instructions })
    }

    fn check(&self) -> Result<(), ArchiveError> {
        let bad = |what: &str| Err(ArchiveError::Malformed(format!("agent.json: {what}")));
        if !is_valid_definition_id(&self.uid) || self.uid.len() > 64 {
            return bad("uid is not an agent id");
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 64 || self.name.chars().any(char::is_control) {
            return bad("name is empty, longer than 64 characters or not on one line");
        }
        if self.slug.is_empty() || self.slug.chars().count() > 64 || self.slug.chars().any(|c| c.is_control() || c == '/' || c == '\\') {
            return bad("slug is not a plain name");
        }
        if self.icon.chars().count() > 64 || self.icon.chars().any(char::is_control) {
            return bad("icon is too long");
        }
        if self.description.chars().count() > 4000 {
            return bad("description is longer than 4000 characters");
        }
        for (field, value) in [("harness", &self.harness), ("agent_type", &self.agent_type), ("conversation_visibility", &self.conversation_visibility)] {
            if value.is_empty() || value.len() > 32 || !value.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
                return bad(&format!("{field} is not a plain lowercase word"));
            }
        }
        if !(0..=1).contains(&self.auto_start) || !(0..=1).contains(&self.restart_on_crash) {
            return bad("auto_start and restart_on_crash are 0 or 1");
        }
        if !(0..=1_000_000).contains(&self.idle_timeout_minutes) {
            return bad("idle_timeout_minutes is out of range");
        }
        for (field, value) in [("parent_id", &self.parent_id), ("branch_label", &self.branch_label)] {
            if value.chars().count() > 128 || value.chars().any(char::is_control) {
                return bad(&format!("{field} is too long"));
            }
        }
        if let Some(r) = &self.route {
            if r.route.len() > 64 || r.model.len() > 128 || r.route.chars().chain(r.model.chars()).any(char::is_control) {
                return bad("route is malformed");
            }
        }
        if let Some(word) = &self.cli_source {
            if word.is_empty() || word.len() > 32 || !word.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
                return bad("cli_source is not a plain lowercase word");
            }
        }
        if self.source_os.len() > 16 || !self.source_os.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) {
            return bad("source_os is not a plain word");
        }
        Ok(())
    }
}
