// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Global **agent-definition** registry file format + per-row validation.
//!
//! Sibling of `schema.rs` (which describes the named *instance* record).
//! This record carries a full agent **definition** so the roster can be
//! reconstructed from any channel/version without joining the local
//! channel's SQLite — the foundation of cross-channel agent persistence
//! (`docs/specs/SPEC_CROSS_CHANNEL_AGENT_PERSISTENCE_2026-06-13.md`, P0.2).
//!
//! Layering: the `registry` module must NOT depend on `backend::storage`
//! (which already depends on `registry` — that would cycle). So the fields
//! of `AgentDefinition` are mirrored here as a self-contained struct; the
//! `AgentDefinition <-> DefinitionRecordV1` conversion lives in
//! `backend::storage` (the dependent side). Bumping
//! `DEF_MAX_SUPPORTED_SCHEMA` is the additive-evolution path, exactly like
//! the instance record.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Lowest envelope schema this binary will load. A definition below it is
/// skipped, not migrated: raise the repo's `UPGRADE_FLOOR` with it, as for
/// `MIN_SUPPORTED_SCHEMA`.
pub const DEF_MIN_SUPPORTED_SCHEMA: u32 = 1;
/// Highest envelope schema this binary will write or read. Bumped per
/// release that adds fields to the definition payload.
pub const DEF_MAX_SUPPORTED_SCHEMA: u32 = 1;

/// Serde default for `container_volumes` — preserves the db invariant that
/// an omitted value is the empty JSON array `"[]"`, not `""` (which would
/// surface via the read-path overlay). (reagent P2 on #1385.)
fn default_container_volumes() -> String {
    "[]".to_string()
}

/// On-disk envelope for a global agent-definition record. Stored at
/// `<shared>/agents/definitions/<id>.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DefinitionRecord {
    pub schema_version: u32,
    pub data: DefinitionRecordV1,
}

/// A content blob (system prompt / mcp / env / soul / startup) attached to
/// a definition — mirrors a `db_agent_content` row. Carried in the global
/// record so a cross-channel agent launches with its instructions even
/// though `db_agent_content` is per-version. (codex P1 on #1384.)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DefContentBlob {
    pub content_type: String,
    pub content: String,
}

/// A skill attached to a definition — mirrors a `db_agent_skills` row.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DefSkillBlob {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub trigger: String,
    #[serde(default)]
    pub skill_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub content: String,
}

/// A slug a definition answered to before a rename. Only the shared record
/// carries these (`SPEC_FORK_SLUG_MIGRATION_2026_10_22.md` §4); `retired_at`
/// is epoch ms, like the record's other timestamps.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct FormerSlug {
    pub slug: String,
    #[serde(default)]
    pub retired_at: i64,
}

/// An agent's seat: its role, whom it reports to and what it owns
/// (`SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md` §2). Set by the operator
/// (`agent.setSeat`) or by an agent (`Agents set_seat`); `backend::agent_seat` validates it. Every field but
/// `role` is optional, and `role` is kept as text, so a seat written by a
/// newer build with a role this one doesn't know still loads.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentSeat {
    #[serde(default)]
    #[ts(type = r#""foreman" | "leader" | "worker" | "specialist" | "platform_tester" | "analyst" | "super""#)]
    pub role: String,
    /// Shown after the role, e.g. "product".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub qualifier: Option<String>,
    /// The lead's agent uid; absent means the agent reports to the operator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub lead: Option<String>,
    /// Further leads (at most 4): each a local agent's uid, or `Name@host` for an agent on another machine. They assign and
    /// unblock the agent's work and show in the Atlas; only `lead` (the primary lead) has a lead's powers over the seat
    /// (`SPEC_AGENTS_WITH_MORE_THAN_ONE_LEAD_2026_12_20.md`). Left out when empty, so an older record reads as it did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<String>>", optional)]
    pub also_leads: Vec<String>,
    /// One line: what the agent owns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub area: Option<String>,
    /// Reserved for the organization's lanes; not shown yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub lane: Option<String>,
    /// The role this agent had before it became the super agent: what it goes
    /// back to when another agent takes the seat. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub prior_role: Option<String>,
    /// When the operator last set it (epoch ms). `0` on an effective seat,
    /// one computed for a spawned worker and never stored.
    #[serde(default)]
    #[ts(type = "number")]
    pub set_at_ms: i64,
}

/// `DefinitionRecordV1::seat`'s reader: a seat this build can't read is
/// dropped (logged) rather than failing the whole record, which would take
/// the agent off the roster.
fn lenient_seat<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<AgentSeat>, D::Error> {
    let raw = Option::<serde_json::Value>::deserialize(d)?;
    Ok(raw.and_then(|v| match serde_json::from_value::<AgentSeat>(v) {
        Ok(seat) => Some(seat),
        Err(e) => {
            tracing::warn!(error = %e, "def registry: unreadable seat ignored");
            None
        }
    }))
}

/// That an agent was handed to another computer (spec `SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md` section 5).
/// While it is set, no start path on any instance sharing this record launches the agent: the one admission gate every
/// start passes through refuses and says where the agent went.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Handover {
    /// [`Handover::HANDED_OVER`] (stopped here, on its way) or [`Handover::MOVED`] (final: it lives there now). Kept as text
    /// so a state a newer build writes still loads, and still refuses a start.
    #[serde(default)]
    pub state: String,
    /// Where it went: a computer's name, or `a file` when it was saved to one.
    #[serde(default)]
    pub to: String,
    /// When it was marked (epoch ms).
    #[serde(default)]
    pub at_ms: i64,
    /// The hash of the archive's manifest that was handed over, so a later `bring_back` or `resume` can tell which one.
    #[serde(default)]
    pub manifest_hash: String,
}

impl Handover {
    pub const HANDED_OVER: &'static str = "handed_over";
    pub const MOVED: &'static str = "moved";
    /// The agent was retired (stopped, archived, hidden): it starts nowhere until `Agents retire_restore` clears the mark. The one
    /// admission gate every start passes through refuses on it, so hiding the agent is not the only thing that keeps it from running.
    pub const RETIRED: &'static str = "retired";
}

/// `DefinitionRecordV1::handover`'s reader: a mark this build can't read is still a mark, so it is kept as a
/// `handed_over` to nowhere rather than dropped: an unreadable mark must never become permission to start the agent.
fn lenient_handover<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Handover>, D::Error> {
    let raw = Option::<serde_json::Value>::deserialize(d)?;
    Ok(raw.map(|v| match serde_json::from_value::<Handover>(v) {
        Ok(h) if !h.state.is_empty() => h,
        _ => {
            tracing::warn!("def registry: unreadable hand-over mark kept as a refusal to start");
            Handover { state: Handover::HANDED_OVER.to_string(), ..Handover::default() }
        }
    }))
}

/// v1 definition payload — a faithful mirror of `AgentDefinition`'s
/// columns, PLUS the per-definition content + skills blobs (which live in
/// separate per-version tables and must travel with the definition for a
/// cross-channel agent to launch with its instructions). New fields go
/// here under `#[serde(default)]` (so older files still deserialize)
/// paired with a `DEF_MAX_SUPPORTED_SCHEMA` bump.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DefinitionRecordV1 {
    pub id: String,
    #[serde(default)]
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    pub provider: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub working_directory: String,
    #[serde(default)]
    pub shell: String,
    #[serde(default)]
    pub provider_flags: String,
    #[serde(default)]
    pub auto_start: i64,
    #[serde(default)]
    pub restart_on_crash: i64,
    #[serde(default)]
    pub idle_timeout_minutes: i64,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub agent_type: String,
    #[serde(default)]
    pub environment: String,
    #[serde(default)]
    pub agent_bus_id: String,
    #[serde(default)]
    pub is_seeded: i64,
    #[serde(default)]
    pub accounts: String,
    #[serde(default)]
    pub parent_id: String,
    #[serde(default)]
    pub branch_label: String,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub user_hidden: i64,
    #[serde(default)]
    pub container_image: String,
    #[serde(default = "default_container_volumes")]
    pub container_volumes: String,
    #[serde(default)]
    pub container_name: String,
    /// Explicit per-agent opt-in to the CLI's global (ambient) login when
    /// no oauth-class account resolves at spawn (mirrors the SQLite v12
    /// column — SPEC_ACCOUNT_DELETE_DEAUTH_LAYERS_2_4_2026_07_14.md §2.3).
    /// Additive under `#[serde(default)]` (older files read as 0 =
    /// fail-by-default; older binaries ignore the extra field), same as
    /// the container_* fields — no envelope bump.
    #[serde(default)]
    pub use_ambient_login: i64,
    /// The slugs this agent had before its current one, oldest first. Never
    /// shortened: `DefinitionStore::upsert` keeps every entry already on disk,
    /// and a mirror write can't put one of them back as `slug` (see
    /// `merge_for_write`). Omitted when empty, so a writer that doesn't know
    /// the field leaves the file's copy alone (`merge_known`); additive like
    /// `use_ambient_login`, no envelope bump.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former_slugs: Vec<FormerSlug>,
    /// The agent's seat (`SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md` §2).
    /// Only `DefinitionStore::set_seat` writes or removes it: the mirror
    /// writes leave it out, so `merge_for_write` keeps the file's copy, as it
    /// does for a writer that doesn't know the field. Additive like
    /// `former_slugs`, no envelope bump.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient_seat")]
    pub seat: Option<AgentSeat>,
    /// Set while the agent is handed over to another computer. Only `DefinitionStore::set_handover` writes or removes it:
    /// the mirror writes leave it out, so `merge_for_write` keeps the file's copy, as it does for the seat.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient_handover")]
    pub handover: Option<Handover>,
    /// Set when the agent is this computer's steward: a duty beside its role, at most one on a computer
    /// (`backend::agent_seat::steward_holder`). Only `DefinitionStore::set_steward` writes or removes it, and the mirror
    /// writes leave it out, as for the seat. Beside `seat`, not in it: a build that does not know the field keeps it when it
    /// writes the seat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steward: Option<bool>,
    /// System-prompt / mcp / env / soul / startup blobs (db_agent_content),
    /// embedded so a cross-channel agent launches with its instructions.
    #[serde(default)]
    pub content: Vec<DefContentBlob>,
    /// Skills (db_agent_skills) attached to this definition.
    #[serde(default)]
    pub skills: Vec<DefSkillBlob>,
}

#[derive(Debug, Error)]
pub enum DefValidationError {
    #[error("schema_version {version} outside supported [{min}, {max}]")]
    UnsupportedSchema { version: u32, min: u32, max: u32 },
    #[error("filename {filename:?} does not match data.id {id:?}")]
    IdMismatch { filename: String, id: String },
    #[error("required field missing: {0}")]
    MissingField(&'static str),
}

/// Per-row validation. Mirrors `schema::validate`: reject anything that
/// would surface a malformed definition to the roster. Failures are
/// skipped (not auto-fixed), logged, and the file stays on disk for ops
/// triage.
pub fn validate(filename_stem: &str, rec: &DefinitionRecord) -> Result<(), DefValidationError> {
    if rec.schema_version < DEF_MIN_SUPPORTED_SCHEMA || rec.schema_version > DEF_MAX_SUPPORTED_SCHEMA
    {
        return Err(DefValidationError::UnsupportedSchema {
            version: rec.schema_version,
            min: DEF_MIN_SUPPORTED_SCHEMA,
            max: DEF_MAX_SUPPORTED_SCHEMA,
        });
    }
    let d = &rec.data;
    if d.id.is_empty() {
        return Err(DefValidationError::MissingField("id"));
    }
    if d.id != filename_stem {
        return Err(DefValidationError::IdMismatch {
            filename: filename_stem.to_string(),
            id: d.id.clone(),
        });
    }
    if d.name.is_empty() {
        return Err(DefValidationError::MissingField("name"));
    }
    if d.provider.is_empty() {
        return Err(DefValidationError::MissingField("provider"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(id: &str) -> DefinitionRecord {
        DefinitionRecord {
            schema_version: 1,
            data: DefinitionRecordV1 {
                id: id.to_string(),
                slug: id.to_string(),
                name: "Demo".to_string(),
                icon: "✦".to_string(),
                provider: "claude".to_string(),
                created_at: 1,
                agent_type: "host".to_string(),
                updated_at: 1,
                container_volumes: "[]".to_string(),
                ..Default::default()
            },
        }
    }

    /// `former_slugs` is optional both ways: a file without it reads as
    /// empty, and an empty list isn't written, so an older reader sees the
    /// same file it always did.
    #[test]
    fn former_slugs_default_empty_and_round_trip() {
        let raw = serde_json::json!({
            "schema_version": 1,
            "data": { "id": "abc", "name": "Demo", "provider": "claude" }
        });
        let parsed: DefinitionRecord = serde_json::from_value(raw).unwrap();
        assert!(parsed.data.former_slugs.is_empty());
        let written = serde_json::to_value(&parsed).unwrap();
        assert!(written.pointer("/data/former_slugs").is_none(), "an empty list is not written");

        let mut r = rec("abc");
        r.data.former_slugs = vec![FormerSlug { slug: "loap-loap-2".into(), retired_at: 7 }];
        let back: DefinitionRecord = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
        assert_eq!(back, r);
    }

    /// A seat round-trips; a record from before seats reads as none and is
    /// written without the key; a seat this build can't read is dropped
    /// without losing the record.
    #[test]
    fn seat_round_trips_and_defaults_to_none() {
        let raw = serde_json::json!({
            "schema_version": 1,
            "data": { "id": "abc", "name": "Demo", "provider": "claude" }
        });
        let parsed: DefinitionRecord = serde_json::from_value(raw).unwrap();
        assert!(parsed.data.seat.is_none());
        assert!(serde_json::to_value(&parsed).unwrap().pointer("/data/seat").is_none());

        let mut r = rec("abc");
        r.data.seat = Some(AgentSeat {
            role: "leader".into(),
            qualifier: Some("product".into()),
            lead: None,
            also_leads: vec!["lead-2".into()],
            area: Some("agent pane".into()),
            lane: None,
            prior_role: None,
            set_at_ms: 7,
        });
        let written = serde_json::to_value(&r).unwrap();
        assert_eq!(written.pointer("/data/seat/role"), Some(&serde_json::json!("leader")));
        assert!(written.pointer("/data/seat/lead").is_none(), "an absent lead is not written");
        assert_eq!(written.pointer("/data/seat/also_leads"), Some(&serde_json::json!(["lead-2"])));
        let back: DefinitionRecord = serde_json::from_value(written).unwrap();
        assert_eq!(back, r);

        // A role this build doesn't know still loads (seats inform, a newer
        // build may add roles); a seat of the wrong shape is dropped.
        let newer = serde_json::json!({
            "schema_version": 1,
            "data": { "id": "abc", "name": "Demo", "provider": "claude", "seat": { "role": "reviewer", "set_at_ms": 1 } }
        });
        let parsed: DefinitionRecord = serde_json::from_value(newer).unwrap();
        assert_eq!(parsed.data.seat.map(|s| s.role).as_deref(), Some("reviewer"));
        let broken = serde_json::json!({
            "schema_version": 1,
            "data": { "id": "abc", "name": "Demo", "provider": "claude", "seat": "leader" }
        });
        let parsed: DefinitionRecord = serde_json::from_value(broken).unwrap();
        assert!(parsed.data.seat.is_none());
        assert_eq!(parsed.data.name, "Demo");
    }

    #[test]
    fn happy_path() {
        validate("abc", &rec("abc")).unwrap();
    }

    #[test]
    fn unsupported_schema_is_rejected() {
        let mut r = rec("abc");
        r.schema_version = 999;
        assert!(matches!(
            validate("abc", &r).unwrap_err(),
            DefValidationError::UnsupportedSchema { .. }
        ));
    }

    #[test]
    fn filename_mismatch_is_rejected() {
        assert!(matches!(
            validate("xyz", &rec("abc")).unwrap_err(),
            DefValidationError::IdMismatch { .. }
        ));
    }

    #[test]
    fn missing_name_is_rejected() {
        let mut r = rec("abc");
        r.data.name = String::new();
        assert!(matches!(
            validate("abc", &r).unwrap_err(),
            DefValidationError::MissingField("name")
        ));
    }

    #[test]
    fn missing_provider_is_rejected() {
        let mut r = rec("abc");
        r.data.provider = String::new();
        assert!(matches!(
            validate("abc", &r).unwrap_err(),
            DefValidationError::MissingField("provider")
        ));
    }

    #[test]
    fn unknown_fields_survive_round_trip() {
        // A future field this binary doesn't know must deserialize cleanly
        // (serde ignores unknown keys) so a newer writer's record still loads.
        let raw = serde_json::json!({
            "schema_version": 1,
            "data": {
                "id": "abc", "name": "Demo", "provider": "claude",
                "future_field": "ignored"
            }
        });
        let parsed: DefinitionRecord = serde_json::from_value(raw).unwrap();
        assert_eq!(parsed.data.id, "abc");
        assert_eq!(parsed.data.provider, "claude");
        // Defaulted field absent from JSON now uses the "[]" db invariant.
        assert_eq!(parsed.data.container_volumes, "[]");
    }
}
