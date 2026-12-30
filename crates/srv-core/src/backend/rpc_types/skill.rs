// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire types for the v1 standalone Skill primitive (`skill.*` and
//! `skill.catalog.*`).
//!
//! These previously existed only as function-local anonymous `struct Req`
//! declarations inside each handler closure in `server/app_api/skill.rs` —
//! sixteen of them — so there was nothing for the bindings generator to read
//! and the frontend's inline request shapes were hand-maintained against types
//! it could not see.
//!
//! Several commands genuinely share a shape, so they share a type here rather
//! than getting sixteen near-identical ones. The names describe the *shape*
//! (what is being addressed) rather than any single command, because that is
//! what makes the sharing honest: `skill.bind` and `skill.catalog.unbind` take
//! the same pair for the same reason.

use serde::{Deserialize, Serialize};

/// `skill.list`, `skill.catalog.list_for_agent` — everything scoped to one
/// agent. Both are `check_s1`-gated on this field.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillAgentScopeData {
    pub agent_id: String,
}

/// `skill.get`, `skill.delete` — one skill row addressed within an agent.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillAgentItemData {
    pub agent_id: String,
    pub id: String,
}

/// `skill.bind`, `skill.unbind`, `skill.catalog.bind`, `skill.catalog.unbind` —
/// attach/detach a catalog skill to an agent. `skill_id` rather than `id`
/// because the row being addressed is the skill, not the binding.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillAgentBindingData {
    pub agent_id: String,
    pub skill_id: String,
}

/// `skill.catalog.set_reach` — window-scoped. Who a catalog skill reaches beyond its binds:
/// `all_agents` gives it to every agent, `new_agents` to every agent created from now on.
/// `skill.catalog.upsert` leaves both as they are, except that a skill it creates starts with
/// `new_agents` on.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillCatalogSetReachData {
    pub skill_id: String,
    pub all_agents: bool,
    pub new_agents: bool,
}

/// `skill.learned.list` — window-scoped. The skills AgentMux learned from finished tasks, archived ones too.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillLearnedListData {}

/// One learned skill: its catalog entry's name and what is kept about it outside the `SKILL.md`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LearnedSkillItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub scope: crate::backend::learned_skills::record::Scope,
    pub state: crate::backend::learned_skills::record::State,
    /// The id of the agent it was learned from.
    pub agent: String,
    /// The numbers of the tasks that taught it, oldest first.
    #[ts(type = "Array<number>")]
    pub taught_by: Vec<u64>,
    #[ts(type = "number")]
    pub use_count: u64,
    #[ts(type = "number | null")]
    pub last_used_ms: Option<i64>,
}

/// `skill.learned.set_archived` — window-scoped. Take a learned skill out of every index, or bring it back.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillLearnedSetArchivedData {
    pub skill_id: String,
    pub archived: bool,
}

/// `changed` is false when the skill was not learned or was already where asked.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillLearnedChanged {
    pub changed: bool,
}

/// `skill.catalog.set_opt_out` — window-scoped. One agent opts out of a catalog skill that reaches
/// it through "every agent" or "new agents" (or comes back in). It cancels the reach only: an
/// explicit bind to the agent still gives it the skill.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillCatalogSetOptOutData {
    pub skill_id: String,
    pub agent_id: String,
    pub opted_out: bool,
}

/// `skill.catalog.bind_all` — window-scoped. Binds a catalog skill to every agent that exists now (a
/// bind each, so the skill stays with the agent when "all agents" is switched off). Agents created
/// later get it only through `skill.catalog.set_reach`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillCatalogBindAllData {
    pub skill_id: String,
}

/// Result of `skill.catalog.bind_all`: how many agents hold the bind now.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillBindAllResult {
    #[ts(type = "number")]
    pub bound: u64,
}

/// `skill.catalog.bind_to_bundle`, `skill.catalog.unbind_from_bundle`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillBundleBindingData {
    pub bundle_id: String,
    pub skill_id: String,
}

/// `skill.catalog.list_for_bundle`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillBundleScopeData {
    pub bundle_id: String,
}

/// `skill.catalog.delete` — window-scoped, so no agent or bundle key.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillCatalogItemData {
    pub id: String,
}

/// `skill.catalog.list` — window-scoped with no parameters. Still a struct
/// rather than `()`: the stub calls it with `{}` and serde deserializes `()`
/// only from JSON `null`, so a unit Req would reject every real call while
/// compiling and passing every CI gate (the `bookmarks.list` bug).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillCatalogListData {}

fn default_skill_type() -> String {
    "prompt".to_string()
}

/// `skill.upsert` — agent-scoped create-or-update.
///
/// Every field except `agent_id` and `name` is `#[serde(default)]`, so all of
/// them are omittable on the wire. ts-rs generates them as **required**,
/// because it cannot express an optional property for a non-`Option` field.
/// That is not papered over here: the frontend derives the accurate shape from
/// this generated type with
/// `Pick<…, "agent_id" | "name"> & Partial<Omit<…, "agent_id" | "name">>`,
/// the same approach `BundleUpsertInput` uses. Deriving it rather than
/// hand-listing the optional fields means a new field added below flows
/// through automatically.
///
/// Changing these to `Option<String>` instead would alter handler behaviour —
/// `default_skill_type` exists so an omitted `skill_type` becomes `"prompt"`,
/// and the rest treat `""` as "not provided".
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillUpsertData {
    pub agent_id: String,
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub trigger: String,
    #[serde(default = "default_skill_type")]
    pub skill_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub content: String,
}

/// `skill.catalog.upsert` — window-scoped, so no agent key. Same field rules as
/// `CommandSkillUpsertData`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillCatalogUpsertData {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub trigger: String,
    #[serde(default = "default_skill_type")]
    pub skill_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub content: String,
}

/// `skill.catalog.import_preview` — window-scoped. Read what a source holds, and how each skill in
/// it compares with the catalog, without writing anything. For an import give `source`; to check an
/// imported skill for changes give `skill_id` and leave `source` out (its recorded source is read).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillCatalogImportPreviewData {
    #[serde(default)]
    pub source: Option<crate::backend::storage::skill_source::SkillSource>,
    #[serde(default)]
    pub skill_id: String,
}

/// One skill found by `skill.catalog.import_preview`, with the catalog skill it would replace.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillImportItem {
    pub key: String,
    pub name: String,
    pub description: String,
    pub content: String,
    /// `new`, `changed` or `same` against the catalog skill it matches (by recorded source, then by name).
    pub status: String,
    /// The matching catalog skill's id and text; empty for `new`.
    pub existing_id: String,
    pub existing_description: String,
    pub existing_content: String,
    /// For a computer-use skill: its manifest, the files beside `SKILL.md` (scripts are not approved) and its pass records.
    #[serde(default)]
    pub app: Option<crate::backend::storage::skill_app::SkillApp>,
    /// The content hash of that folder; the commit sends it back and writes what was previewed. Empty for a plain skill.
    #[serde(default)]
    pub app_hash: String,
}

/// Result of `skill.catalog.import_preview`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillImportPreview {
    pub source: crate::backend::storage::skill_source::SkillSource,
    pub items: Vec<SkillImportItem>,
    pub warnings: Vec<String>,
}

/// What the person approved for one skill in `skill.catalog.import_commit`: the text they saw.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillImportCommitItem {
    pub key: String,
    pub name: String,
    pub description: String,
    pub content: String,
    /// The catalog skill to update; empty to create one.
    #[serde(default)]
    pub existing_id: String,
    /// The `app_hash` the preview gave a computer-use skill; empty for a plain one.
    #[serde(default)]
    pub app_hash: String,
}

/// `skill.catalog.import_commit` — window-scoped. Write the approved skills into the catalog and
/// record where they came from. A new one starts unbound and outside "new agents get it".
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillCatalogImportCommitData {
    pub source: crate::backend::storage::skill_source::SkillSource,
    pub items: Vec<SkillImportCommitItem>,
}

/// Result of `skill.catalog.import_commit`: the ids written, in order.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillImportCommitResult {
    pub saved: Vec<String>,
}

/// `skill.catalog.upsert_for_bundle` — bundle-scoped. Same field rules again.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillCatalogUpsertForBundleData {
    pub bundle_id: String,
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub trigger: String,
    #[serde(default = "default_skill_type")]
    pub skill_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub content: String,
}

/// Result of `skill.delete` and `skill.catalog.delete`. Both were an inline
/// `json!({ "deleted": .. })`.
///
/// `deleted` is false when no row with that id existed — the delete is
/// idempotent, so this is "was something actually removed", not an error flag.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillDeleteResult {
    pub deleted: bool,
}

/// Result of the three bind commands. Was an inline `json!({ "bound": true })`
/// — a literal `true`, never computed, because binding is idempotent and any
/// real failure returns `Err`. The field is kept (rather than making these
/// return nothing) because the frontend already reads it.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillBindResult {
    pub bound: bool,
}

/// Result of the three unbind commands. Unlike `bound` above this one IS
/// computed: false means there was no binding to remove.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillUnbindResult {
    pub unbound: bool,
}

// Request-shape tests for the sixteen `skill.*` / `skill.catalog.*` commands.
//
// These shapes were function-local anonymous structs until now, so the
// frontend's inline copies were hand-maintained against types it could not see.
#[cfg(test)]
mod req_shape_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_shared_scope_shapes_accept_their_payloads() {
        serde_json::from_value::<SkillAgentScopeData>(json!({"agent_id": "a1"}))
            .expect("skill.list / catalog.list_for_agent");
        serde_json::from_value::<SkillAgentItemData>(json!({"agent_id": "a1", "id": "s1"}))
            .expect("skill.get / skill.delete");
        serde_json::from_value::<SkillAgentBindingData>(
            json!({"agent_id": "a1", "skill_id": "s1"}),
        )
        .expect("the four agent bind/unbind commands");
        serde_json::from_value::<SkillBundleBindingData>(
            json!({"bundle_id": "b1", "skill_id": "s1"}),
        )
        .expect("the two bundle bind/unbind commands");
        serde_json::from_value::<SkillBundleScopeData>(json!({"bundle_id": "b1"}))
            .expect("catalog.list_for_bundle");
        serde_json::from_value::<SkillCatalogItemData>(json!({"id": "s1"}))
            .expect("catalog.delete");
    }

    // `skill.catalog.list` is called with `{}`. A unit Req would reject that.
    #[test]
    fn catalog_list_accepts_the_empty_object_the_stub_sends() {
        serde_json::from_value::<SkillCatalogListData>(json!({})).expect("catalog.list");
        assert!(serde_json::from_value::<()>(json!({})).is_err());
    }

    // THE POINT OF THIS DOMAIN. Every upsert field except the scope key and
    // `name` is `#[serde(default)]`, so a minimal payload must parse. The
    // generated binding marks them required because ts-rs cannot express an
    // optional non-`Option` property -- the frontend derives the accurate
    // shape from it (`SkillUpsertInput`). This pins the wire half of that
    // arrangement, which is the half TypeScript cannot check.
    #[test]
    fn upsert_requires_only_its_scope_key_and_name() {
        let minimal: CommandSkillUpsertData =
            serde_json::from_value(json!({"agent_id": "a1", "name": "n"}))
                .expect("skill.upsert must accept just agent_id and name");
        assert_eq!(minimal.id, "");
        assert_eq!(minimal.trigger, "");
        assert_eq!(minimal.description, "");
        assert_eq!(minimal.content, "");
        // default_skill_type, not the empty string -- an omitted skill_type is
        // "prompt", which is why these cannot become Option<String>.
        assert_eq!(minimal.skill_type, "prompt");

        assert!(
            serde_json::from_value::<CommandSkillUpsertData>(json!({"agent_id": "a1"})).is_err(),
            "name has no default and must be required"
        );
        assert!(
            serde_json::from_value::<CommandSkillUpsertData>(json!({"name": "n"})).is_err(),
            "agent_id has no default and must be required"
        );
    }

    #[test]
    fn the_other_two_upserts_have_the_same_defaulting_rules() {
        let catalog: CommandSkillCatalogUpsertData =
            serde_json::from_value(json!({"name": "n"})).expect("catalog.upsert is window-scoped");
        assert_eq!(catalog.skill_type, "prompt");

        let for_bundle: CommandSkillCatalogUpsertForBundleData =
            serde_json::from_value(json!({"bundle_id": "b1", "name": "n"}))
                .expect("catalog.upsert_for_bundle");
        assert_eq!(for_bundle.skill_type, "prompt");
        assert!(
            serde_json::from_value::<CommandSkillCatalogUpsertForBundleData>(json!({"name": "n"}))
                .is_err(),
            "bundle_id has no default"
        );
    }

    // The three result shapes were inline json! literals. Pin their serialized
    // form so they cannot drift from what the frontend reads.
    #[test]
    fn the_result_shapes_serialize_as_the_frontend_expects() {
        assert_eq!(
            serde_json::to_value(SkillDeleteResult { deleted: false }).unwrap(),
            json!({"deleted": false})
        );
        assert_eq!(
            serde_json::to_value(SkillBindResult { bound: true }).unwrap(),
            json!({"bound": true})
        );
        assert_eq!(
            serde_json::to_value(SkillUnbindResult { unbound: false }).unwrap(),
            json!({"unbound": false})
        );
    }
}

/// `skill.catalog.app_file` — window-scoped. One text file beside a computer-use skill's `SKILL.md`, to read before approving it.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillCatalogAppFileData {
    pub skill_id: String,
    pub path: String,
}

/// A file of a computer-use skill: its text, or for a reference crop (a PNG) the image as a data URL and no text.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillAppFile {
    pub path: String,
    pub text: String,
    /// `data:image/png;base64,...` for a reference crop; `None` for a text file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub image_data_url: Option<String>,
}

/// `skill.catalog.app_script` — window-scoped. Approve or revoke one script of a computer-use skill. A script is
/// written to an agent's folder only while it is approved.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillCatalogAppScriptData {
    pub skill_id: String,
    pub path: String,
    pub approved: bool,
    /// The SHA-256 of the script the person read. Approving applies only to that text, so a script replaced
    /// since is refused; revoking ignores it.
    pub sha256: String,
}

/// Result of `skill.catalog.app_script`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillAppScriptResult {
    pub approved: bool,
}

/// `skill.catalog.export` — window-scoped. Write a computer-use skill as a `.skill` file into the person's
/// Downloads folder (never over a file that is there).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSkillCatalogExportData {
    pub skill_id: String,
}

/// Result of `skill.catalog.export`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillExportResult {
    /// Where the file was written.
    pub path: String,
    /// Whether it carries the publisher's signature (it does only while the skill is exactly what was signed).
    pub signed: bool,
}

/// `app_skills.catalog` — window-scoped. Fetch the public catalog of computer-use skills and say what is installed here.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAppSkillsCatalogData {}

/// The catalog as Browse lists it. An unreachable or unverifiable catalog is an error, not an empty list.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AppSkillsCatalog {
    pub items: Vec<crate::backend::skill_catalog::AppSkillCatalogItem>,
}

/// `app_skills.here` — window-scoped. For each installed computer-use skill that lists an executable for this
/// computer, whether its application is here and which version (SPEC_PACKS §8: a lookup per skill, no inventory scan).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAppSkillsHereData {}

/// The answer of `app_skills.here`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AppSkillsHere {
    pub items: Vec<crate::backend::skill_catalog::AppSkillHere>,
}

/// `app_skills.catalog.install` — window-scoped. Install or update one skill from the catalog, by its id
/// (`<publisher>.<id>`). The catalog is fetched again and checked first; the skill arrives with its scripts unapproved.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAppSkillsCatalogInstallData {
    pub id: String,
}

/// Result of `app_skills.catalog.install`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AppSkillInstallResult {
    pub skill_id: String,
    pub name: String,
    pub version: String,
    /// An earlier version was replaced.
    pub updated: bool,
}
