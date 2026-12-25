// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent seed engine: preloads agents from an embedded manifest on first launch.
//! Seeds agents with identity + content. Provider, agent_type, and environment
//! are NOT baked into the manifest — they default to sensible values and are
//! user-configurable via the Agent settings UI after seeding.

use std::sync::Arc;

use serde::Deserialize;

use super::storage::bundles::Bundle;
use super::storage::store::{AgentDefinition, AgentContent, AgentSkill, Store};
use super::storage::StoreError;

/// Report returned after seeding.
pub struct SeedReport {
    pub created: usize,
    pub skipped: usize,
}

/// Top-level seed manifest structure.
#[derive(Debug, Deserialize)]
struct SeedManifest {
    #[allow(dead_code)]
    version: u32,
    agents: Vec<SeedAgent>,
    #[serde(default)]
    memories: Vec<SeedMemory>,
}

/// A bundle in the seed manifest.
#[derive(Debug, Deserialize)]
struct SeedMemory {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    /// When true this bundle is injected into every agent's CLAUDE.md at
    /// launch (Memory → Global tier). When false it is available in the
    /// Bundle manager but must be selected per-agent.
    #[serde(default)]
    is_global: bool,
    #[serde(default)]
    instructions: String,
    /// SHA-256 (hex) of instructions this bundle shipped with before. A bundle
    /// that still holds exactly one of them was never edited, so the seed
    /// replaces it with `instructions`; a bundle a user changed is left alone.
    #[serde(default)]
    replaces_instructions_sha256: Vec<String>,
}

/// An agent definition in the seed manifest.
#[derive(Debug, Deserialize)]
struct SeedAgent {
    id: String,
    name: String,
    #[serde(default = "default_icon")]
    icon: String,
    /// Defaults to "claude" when absent. User can change in Agent settings UI.
    #[serde(default = "default_provider")]
    provider: String,
    /// Defaults to "host" when absent. User can change in Agent settings UI.
    #[serde(default = "default_agent_type")]
    agent_type: String,
    /// Defaults to the current OS when absent.
    #[serde(default = "default_environment")]
    environment: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    working_directory: String,
    #[serde(default)]
    shell: String,
    #[serde(default)]
    agent_bus_id: String,
    #[serde(default)]
    auto_start: bool,
    #[serde(default)]
    restart_on_crash: bool,
    /// Container image to pull and run when agent_type == "container".
    /// Omit for host-only providers. Matches cli-catalog.ts `containerImage`.
    #[serde(default)]
    container_image: String,
    #[serde(default)]
    content: SeedContent,
    #[serde(default)]
    skills: Vec<SeedSkill>,
}

fn default_icon() -> String {
    "\u{2726}".to_string()
}

fn default_provider() -> String {
    "claude".to_string()
}

fn default_agent_type() -> String {
    "host".to_string()
}

fn default_environment() -> String {
    std::env::consts::OS.to_string()
}

/// Content blobs to seed for an agent.
#[derive(Debug, Default, Deserialize)]
struct SeedContent {
    #[serde(default)]
    agentmd: Option<String>,
    #[serde(default)]
    mcp: Option<String>,
    #[serde(default)]
    env: Option<String>,
    #[serde(default)]
    soul: Option<String>,
    #[serde(default)]
    startup: Option<String>,
}

/// A skill definition in the seed manifest.
#[derive(Debug, Deserialize)]
struct SeedSkill {
    name: String,
    #[serde(default)]
    trigger: String,
    #[serde(default = "default_skill_type")]
    skill_type: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    content: String,
    /// SHA-256 (hex) of the `content` this skill shipped with before. An agent whose skill
    /// still holds exactly one of them never had it edited, so the seed replaces it with
    /// `content`; a skill a user changed is left alone.
    #[serde(default)]
    replaces_content_sha256: Vec<String>,
}

fn default_skill_type() -> String {
    "prompt".to_string()
}

/// The embedded seed manifest JSON.
const SEED_MANIFEST: &str = include_str!("../../agent-seed.json");

/// Seed agent definitions from the embedded manifest.
/// Skips agents whose ID already exists in the database.
pub fn seed_agents(mstore: &Arc<Store>) -> Result<SeedReport, StoreError> {
    let manifest: SeedManifest = serde_json::from_str(SEED_MANIFEST)
        .map_err(|e| StoreError::Other(format!("agent seed: parse manifest: {e}")))?;

    let existing = mstore.agent_def_list()?;
    let existing_ids: std::collections::HashSet<String> =
        existing.iter().map(|a| a.id.clone()).collect();

    let now = agentmux_common::time::now_ms();

    let mut created = 0usize;
    let mut skipped = 0usize;

    for agent_def in &manifest.agents {
        if existing_ids.contains(&agent_def.id) {
            skipped += 1;
            continue;
        }

        // Insert agent. For seeded agents, the manifest `id` is already
        // a human-readable slug-form string (agentx, agent1, etc.), so
        // reuse it as the slug. agent_def_insert collision-resolves if
        // needed and mutates the slug field in place.
        let mut agent = AgentDefinition {
            id: agent_def.id.clone(),
            slug: agent_def.id.clone(),
            name: agent_def.name.clone(),
            icon: agent_def.icon.clone(),
            provider: agent_def.provider.clone(),
            description: agent_def.description.clone(),
            working_directory: agent_def.working_directory.clone(),
            shell: agent_def.shell.clone(),
            provider_flags: String::new(),
            auto_start: if agent_def.auto_start { 1 } else { 0 },
            restart_on_crash: if agent_def.restart_on_crash { 1 } else { 0 },
            idle_timeout_minutes: 0,
            created_at: now,
            agent_type: agent_def.agent_type.clone(),
            environment: agent_def.environment.clone(),
            agent_bus_id: agent_def.agent_bus_id.clone(),
            is_seeded: 1,
            accounts: String::new(),
            parent_id: String::new(),
            branch_label: String::new(),
            updated_at: now,
            // First seeding always lands templates visible. Phase 2
            // user_hidden is set by `agent_def_set_hidden` after the
            // user explicitly hides; new template ids in re-seed are
            // force-reset to 0 below (see `reseed_if_needed`).
            user_hidden: 0,
            container_image: agent_def.container_image.clone(),
            container_volumes: "[]".to_string(),
            container_name: String::new(),
            use_ambient_login: 0,
            model_vendor_base_url: String::new(), // manifest doesn't declare this yet
            memory_id: String::new(),
            seat: None,
            steward: None,
            conversation_visibility: crate::backend::storage::agents::default_conversation_visibility(),
        };
        mstore.agent_def_insert(&mut agent)?;

        // Insert content blobs
        let content_pairs = [
            ("agentmd", &agent_def.content.agentmd),
            ("mcp", &agent_def.content.mcp),
            ("env", &agent_def.content.env),
            ("soul", &agent_def.content.soul),
            ("startup", &agent_def.content.startup),
        ];
        for (content_type, maybe_content) in &content_pairs {
            if let Some(content) = maybe_content {
                if !content.is_empty() {
                    mstore.agent_content_set(&AgentContent {
                        agent_id: agent_def.id.clone(),
                        content_type: content_type.to_string(),
                        content: content.clone(),
                        updated_at: now,
                    })?;
                }
            }
        }

        // Insert skills
        for skill_def in &agent_def.skills {
            let skill = AgentSkill {
                id: uuid::Uuid::new_v4().to_string(),
                agent_id: agent_def.id.clone(),
                name: skill_def.name.clone(),
                trigger: skill_def.trigger.clone(),
                skill_type: skill_def.skill_type.clone(),
                description: skill_def.description.clone(),
                content: skill_def.content.clone(),
                created_at: now,
            };
            mstore.agent_skill_insert(&skill)?;
        }

        created += 1;
    }

    Ok(SeedReport { created, skipped })
}

/// Seed bundles from the manifest. Skips any bundle whose ID already
/// exists — this is a one-time seed, not an upsert on every startup.
fn seed_memories(mstore: &Arc<Store>, manifest: &SeedManifest) -> Result<usize, StoreError> {
    let existing = mstore.bundle_list()?;
    let existing_by_id: std::collections::HashMap<String, Bundle> =
        existing.into_iter().map(|m| (m.id.clone(), m)).collect();

    let now = agentmux_common::time::now_ms();

    let mut created = 0usize;
    for (idx, mem_def) in manifest.memories.iter().enumerate() {
        if let Some(current) = existing_by_id.get(&mem_def.id) {
            if is_untouched_earlier_seed(current, mem_def) {
                let mut refreshed = current.clone();
                refreshed.instructions = mem_def.instructions.clone();
                refreshed.updated_at = now;
                match mstore.bundle_upsert(&refreshed) {
                    Ok(()) => created += 1,
                    Err(e) => tracing::warn!(id = %mem_def.id, error = %e, "agent seed: refreshing an untouched bundle failed"),
                }
            }
            continue;
        }
        let memory = Bundle {
            id: mem_def.id.clone(),
            name: mem_def.name.clone(),
            description: mem_def.description.clone(),
            is_blank: false,
            is_global: mem_def.is_global,
            provider: String::new(),
            model: String::new(),
            instructions: mem_def.instructions.clone(),
            instructions_by_provider: "{}".to_string(),
            context_files: "[]".to_string(),
            mcp_servers: "[]".to_string(),
            skills: "[]".to_string(),
            // Seed initial global-bundle order by manifest position so seeded
            // sections start in a deterministic order; users reorder later.
            sort_order: idx as i64,
            created_at: now,
            updated_at: now,
            is_system: false,
        };
        // Use warn-and-skip rather than ? so a user bundle whose name
        // collides with the seeded name (UNIQUE constraint on name) does
        // not abort the remainder of the seed loop.
        match mstore.bundle_upsert(&memory) {
            Ok(()) => { created += 1; }
            Err(e) => {
                tracing::warn!(
                    id = %mem_def.id,
                    name = %mem_def.name,
                    error = %e,
                    "agent seed: skipping bundle due to upsert error (name collision?)"
                );
            }
        }
    }

    Ok(created)
}

/// Refresh the seeded skills that agents still hold exactly as an earlier version shipped them
/// (`replaces_content_sha256`): seeding creates an agent's skills once, so without this an agent
/// that already exists keeps the old text for ever. Returns how many were replaced. A skill the
/// user edited, renamed or deleted is never touched or recreated.
fn refresh_seeded_skills(mstore: &Arc<Store>, manifest: &SeedManifest) -> Result<usize, StoreError> {
    use sha2::{Digest, Sha256};
    let mut refreshed = 0;
    for agent_def in &manifest.agents {
        let wanted: Vec<&SeedSkill> = agent_def.skills.iter().filter(|s| !s.replaces_content_sha256.is_empty()).collect();
        if wanted.is_empty() {
            continue;
        }
        for mut installed in mstore.agent_skill_list(&agent_def.id)? {
            let Some(seed) = wanted.iter().find(|s| s.name == installed.name && s.trigger == installed.trigger) else {
                continue;
            };
            if installed.content == seed.content {
                continue;
            }
            let digest = hex::encode(Sha256::digest(installed.content.as_bytes()));
            if seed.replaces_content_sha256.iter().any(|h| h.eq_ignore_ascii_case(&digest)) {
                installed.content = seed.content.clone();
                if mstore.agent_skill_update(&installed)? {
                    refreshed += 1;
                }
            }
        }
    }
    Ok(refreshed)
}

/// Is `current` exactly an earlier text of this seeded bundle, i.e. never edited?
fn is_untouched_earlier_seed(current: &Bundle, mem_def: &SeedMemory) -> bool {
    use sha2::{Digest, Sha256};
    if mem_def.replaces_instructions_sha256.is_empty() || current.instructions == mem_def.instructions {
        return false;
    }
    let digest = hex::encode(Sha256::digest(current.instructions.as_bytes()));
    mem_def.replaces_instructions_sha256.iter().any(|h| h.eq_ignore_ascii_case(&digest))
}

/// Run auto-seed on startup. Seeds if empty, or re-seeds if manifest version changed.
/// Re-seeding updates existing seeded agents and removes seeded agents not in the manifest.
pub fn auto_seed_on_startup(mstore: &Arc<Store>) {
    let manifest: SeedManifest = match serde_json::from_str(SEED_MANIFEST) {
        Ok(m) => m,
        Err(e) => {
            tracing::error!("agent seed: failed to parse seed manifest: {e}");
            return;
        }
    };

    match mstore.agent_def_count() {
        Ok(0) => {
            tracing::info!("agent seed: no agents found, seeding from manifest v{}...", manifest.version);
            match seed_agents(mstore) {
                Ok(report) => {
                    tracing::info!(
                        "agent seed: seeded {} agents ({} skipped)",
                        report.created,
                        report.skipped
                    );
                }
                Err(e) => tracing::error!("agent seed: failed: {e}"),
            }
        }
        Ok(count) => {
            // Check if we need to re-seed (manifest version changed)
            match reseed_if_needed(mstore, &manifest) {
                Ok(Some(report)) => {
                    tracing::info!(
                        "agent seed: re-seeded from manifest v{}: {} created, {} updated, {} removed",
                        manifest.version, report.created, report.updated, report.removed,
                    );
                }
                Ok(None) => {
                    tracing::info!("agent seed: {} agents exist, manifest up to date", count);
                }
                Err(e) => tracing::error!("agent seed: re-seed failed: {e}"),
            }
        }
        Err(e) => tracing::error!("agent seed: failed to count agents: {e}"),
    }

    // Skills are created with their agent, once; one an agent still holds as an earlier
    // version shipped it is refreshed (`replaces_content_sha256`).
    match refresh_seeded_skills(mstore, &manifest) {
        Ok(0) => {}
        Ok(n) => tracing::info!("agent seed: refreshed {n} seeded skills"),
        Err(e) => tracing::error!("agent seed: failed to refresh seeded skills: {e}"),
    }

    // Seed bundles once — an existing ID is skipped, unless it still holds an
    // earlier seeded text exactly (`replaces_instructions_sha256`): that one
    // is refreshed.
    if !manifest.memories.is_empty() {
        match seed_memories(mstore, &manifest) {
            Ok(0) => {}
            Ok(n) => tracing::info!("agent seed: seeded or refreshed {n} bundles"),
            Err(e) => tracing::error!("agent seed: failed to seed memories: {e}"),
        }
    }
}

/// Report from a re-seed operation.
pub struct ReseedReport {
    pub created: usize,
    pub updated: usize,
    pub removed: usize,
}

/// A seeded agent the manifest no longer lists goes with the reseed, unless it uses a harness AgentMux no longer offers
/// (`providers::retired_reason`): that agent stays, with its history, and shows as unavailable instead of vanishing. One on a
/// harness that is only superseded (`providers::superseded_by`) stays too, and keeps working: a new install is not seeded with
/// it, and an existing one is not taken away.
fn is_removed_by_reseed(agent: &AgentDefinition, manifest_ids: &std::collections::HashSet<&str>) -> bool {
    agent.is_seeded == 1
        && !manifest_ids.contains(agent.id.as_str())
        && crate::backend::providers::retired_reason(&agent.provider).is_none()
        && crate::backend::providers::superseded_by(&agent.provider).is_none()
}

/// What an earlier manifest called a seeded agent, by id: a seeded agent that still has that name is given the manifest's.
/// A name the person chose is theirs and is kept.
const EARLIER_SEED_NAMES: &[(&str, &str)] = &[("claude", "Claude"), ("codex", "Codex"), ("copilot", "Copilot")];

/// Whether the seeded agent `id` still has the name an earlier manifest gave it, and the manifest names it otherwise now.
fn has_earlier_seed_name(id: &str, name: &str, manifest_name: &str) -> bool {
    name != manifest_name && EARLIER_SEED_NAMES.iter().any(|(earlier_id, earlier)| *earlier_id == id && *earlier == name)
}

/// The name a reseed gives a seeded agent: the manifest's for a new one or one that has the name an earlier manifest gave it,
/// otherwise the one it has.
fn seeded_name(existing: Option<&AgentDefinition>, def: &SeedAgent) -> String {
    match existing {
        Some(e) if !has_earlier_seed_name(&def.id, &e.name, &def.name) => e.name.clone(),
        _ => def.name.clone(),
    }
}

/// Whether a manifest pass must rewrite the seeded agents: a new one, one whose description, icon or earlier seed's
/// name the manifest changed, or one the manifest no longer lists.
fn manifest_needs_reseed(
    existing: &[AgentDefinition],
    existing_map: &std::collections::HashMap<&str, &AgentDefinition>,
    manifest: &SeedManifest,
    manifest_ids: &std::collections::HashSet<&str>,
) -> bool {
    for agent_def in &manifest.agents {
        match existing_map.get(agent_def.id.as_str()) {
            None => return true,
            Some(existing_agent) => {
                // Only compare identity fields, NOT provider/agent_type/environment
                // which the user may have changed via the Agent settings UI.
                // The icon is manifest-owned (the upsert sets it on every reseed), so an icon-only change must
                // reach an existing install too: otherwise a seeded agent keeps a stale glyph forever (#49876).
                if existing_agent.description != agent_def.description
                    || existing_agent.icon != agent_def.icon
                    || has_earlier_seed_name(&agent_def.id, &existing_agent.name, &agent_def.name)
                {
                    return true;
                }
            }
        }
    }
    existing.iter().any(|agent| is_removed_by_reseed(agent, manifest_ids))
}

/// Re-seed if the manifest version is newer than what's in the DB.
/// Updates seeded agents, adds new ones, removes seeded agents not in the manifest.
fn reseed_if_needed(
    mstore: &Arc<Store>,
    manifest: &SeedManifest,
) -> Result<Option<ReseedReport>, StoreError> {
    let existing = mstore.agent_def_list()?;

    // What the manifest lists, and what this install has, by id.
    let manifest_ids: std::collections::HashSet<&str> =
        manifest.agents.iter().map(|a| a.id.as_str()).collect();
    let existing_map: std::collections::HashMap<&str, &AgentDefinition> =
        existing.iter().map(|a| (a.id.as_str(), a)).collect();

    if !manifest_needs_reseed(&existing, &existing_map, manifest, &manifest_ids) {
        return Ok(None);
    }

    let now = agentmux_common::time::now_ms();

    let mut created = 0usize;
    let mut updated = 0usize;
    let mut removed = 0usize;

    // Upsert agents from manifest
    for agent_def in &manifest.agents {
        let mut agent = AgentDefinition {
            id: agent_def.id.clone(),
            slug: agent_def.id.clone(),
            name: seeded_name(existing_map.get(agent_def.id.as_str()).copied(), agent_def),
            icon: agent_def.icon.clone(),
            provider: agent_def.provider.clone(),
            description: agent_def.description.clone(),
            working_directory: agent_def.working_directory.clone(),
            shell: agent_def.shell.clone(),
            provider_flags: String::new(),
            auto_start: if agent_def.auto_start { 1 } else { 0 },
            restart_on_crash: if agent_def.restart_on_crash { 1 } else { 0 },
            idle_timeout_minutes: 0,
            created_at: now,
            agent_type: agent_def.agent_type.clone(),
            environment: agent_def.environment.clone(),
            agent_bus_id: agent_def.agent_bus_id.clone(),
            is_seeded: 1,
            accounts: String::new(),
            parent_id: String::new(),
            branch_label: String::new(),
            updated_at: now,
            // Newly-added template ids start visible (overwritten below
            // when the row already exists). Phase 2 of the two-tier
            // picker spec (Q2 Decision Y) requires NEW template ids
            // surface once even if a same-named template was previously
            // hidden — the `else` branch below honours that by lining
            // up against existing ids only.
            user_hidden: 0,
            container_image: agent_def.container_image.clone(),
            container_volumes: "[]".to_string(),
            container_name: String::new(),
            use_ambient_login: 0,
            model_vendor_base_url: String::new(), // manifest doesn't declare this yet
            memory_id: String::new(),
            seat: None,
            steward: None,
            conversation_visibility: crate::backend::storage::agents::default_conversation_visibility(),
        };

        if let Some(existing_agent) = existing_map.get(agent_def.id.as_str()) {
            // Preserve user-modified runtime config — only update identity
            // fields (name, icon, description). Everything the user can
            // change in the Agent settings UI stays as-is.
            agent.provider = existing_agent.provider.clone();
            agent.agent_type = existing_agent.agent_type.clone();
            agent.environment = existing_agent.environment.clone();
            agent.model_vendor_base_url = existing_agent.model_vendor_base_url.clone();
            agent.shell = if existing_agent.shell.is_empty() {
                agent_def.shell.clone()
            } else {
                existing_agent.shell.clone()
            };
            agent.auto_start = existing_agent.auto_start;
            agent.restart_on_crash = existing_agent.restart_on_crash;
            agent.created_at = existing_agent.created_at;
            agent.accounts = existing_agent.accounts.clone();
            // Phase 2: preserve the user's hide preference across a
            // manifest re-sync for templates that already exist on disk
            // (the user may have explicitly hidden this one). The
            // newly-added branch below keeps user_hidden = 0 so a never-
            // before-seen template id always surfaces at least once.
            agent.user_hidden = existing_agent.user_hidden;
            mstore.agent_def_update(&mut agent)?;
            updated += 1;
        } else {
            mstore.agent_def_insert(&mut agent)?;
            created += 1;
        }
    }

    // Remove seeded agents not in manifest (e.g., agent4, agent5)
    for agent in &existing {
        if is_removed_by_reseed(agent, &manifest_ids) {
            mstore.agent_def_delete(&agent.id)?;
            removed += 1;
            tracing::info!("agent seed: removed seeded agent '{}'", agent.id);
        }
    }

    Ok(Some(ReseedReport { created, updated, removed }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::store::{AgentDefinition, Store};

    /// Helper to build a manifest in-memory with a fixed set of agents.
    /// `reseed_if_needed` reads `manifest.agents`; we construct the
    /// struct directly so the test doesn't have to round-trip JSON.
    fn manifest_with(ids_and_descriptions: &[(&str, &str)]) -> SeedManifest {
        SeedManifest {
            version: 999,
            agents: ids_and_descriptions
                .iter()
                .map(|(id, desc)| SeedAgent {
                    id: id.to_string(),
                    name: id.to_string(),
                    icon: default_icon(),
                    provider: default_provider(),
                    agent_type: default_agent_type(),
                    environment: default_environment(),
                    description: desc.to_string(),
                    working_directory: String::new(),
                    shell: String::new(),
                    agent_bus_id: String::new(),
                    container_image: String::new(),
                    auto_start: false,
                    restart_on_crash: false,
                    content: SeedContent::default(),
                    skills: Vec::new(),
                })
                .collect(),
            memories: Vec::new(),
        }
    }

    fn insert_tpl(mstore: &Arc<Store>, id: &str, name: &str, hidden: i64) {
        let mut def = AgentDefinition {
            icon: "✦".to_string(),
            description: "v1 desc".to_string(),
            is_seeded: 1,
            user_hidden: hidden,
            ..crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 1_700_000_000_000, "")
        };
        mstore.agent_def_insert(&mut def).unwrap();
    }

    #[test]
    fn a_seeded_agent_on_a_retired_harness_is_kept_when_the_manifest_stops_listing_it() {
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        insert_tpl(&mstore, "tpl-claude", "Claude", 0);
        insert_tpl(&mstore, "old-seeded", "Old", 0);
        insert_tpl(&mstore, "retired-seeded", "Retired", 0);
        let mut retired = mstore.agent_def_get("retired-seeded").unwrap().unwrap();
        retired.provider = "antigravity".to_string();
        mstore.agent_def_update(&mut retired).unwrap();
        let manifest = manifest_with(&[("tpl-claude", "v1 desc")]);
        let report = reseed_if_needed(&mstore, &manifest).unwrap().expect("old-seeded is no longer listed, so it reseeds");
        assert_eq!(report.removed, 1, "only the agent on a harness that is still offered goes");
        let left: Vec<String> = mstore.agent_def_list().unwrap().into_iter().map(|a| a.id).collect();
        assert!(left.contains(&"retired-seeded".to_string()), "{left:?}");
        assert!(!left.contains(&"old-seeded".to_string()), "{left:?}");
    }

    #[test]
    fn a_seeded_agent_on_a_superseded_harness_is_kept_when_the_manifest_stops_listing_it() {
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        insert_tpl(&mstore, "tpl-claude", "Claude", 0);
        insert_tpl(&mstore, "gemini", "Gemini", 0);
        let mut gemini = mstore.agent_def_get("gemini").unwrap().unwrap();
        gemini.provider = "gemini".to_string();
        mstore.agent_def_update(&mut gemini).unwrap();
        let manifest = manifest_with(&[("tpl-claude", "v1 desc")]);
        assert!(reseed_if_needed(&mstore, &manifest).unwrap().is_none(), "nothing is removed, so nothing reseeds");
        let left: Vec<String> = mstore.agent_def_list().unwrap().into_iter().map(|a| a.id).collect();
        assert!(left.contains(&"gemini".to_string()), "{left:?}");
    }

    #[test]
    fn reseed_preserves_user_hidden_on_existing_templates() {
        // The user previously hid `tpl-claude`. A description-only
        // manifest change triggers a re-seed; the user's hide preference
        // MUST survive (it's a per-user UI flag, not manifest-managed).
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        insert_tpl(&mstore, "tpl-claude", "Claude", 1);
        // Manifest carries a *different* description so reseed_if_needed
        // sees a change and runs the upsert path.
        let manifest = manifest_with(&[("tpl-claude", "v2 desc")]);

        let report = reseed_if_needed(&mstore, &manifest)
            .expect("reseed succeeds")
            .expect("reseed runs because description changed");
        assert_eq!(report.created, 0);
        assert_eq!(report.updated, 1);

        let after = mstore.agent_def_list().unwrap();
        let tpl = after.iter().find(|a| a.id == "tpl-claude").unwrap();
        assert_eq!(tpl.user_hidden, 1, "hide preference must survive reseed");
        assert_eq!(tpl.description, "v2 desc", "description must update");
    }

    #[test]
    fn the_earlier_name_of_a_seeded_agent_is_replaced_and_a_name_the_person_chose_is_kept() {
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        insert_tpl(&mstore, "claude", "Claude", 1);
        insert_tpl(&mstore, "codex", "My Codex", 0);
        let mut manifest = manifest_with(&[("claude", "v1 desc"), ("codex", "v1 desc")]);
        manifest.agents[0].name = "Claude Code".to_string();
        manifest.agents[1].name = "Codex CLI".to_string();

        let report = reseed_if_needed(&mstore, &manifest).unwrap().expect("the earlier name reseeds");
        assert_eq!((report.created, report.updated), (0, 2));
        let claude = mstore.agent_def_get("claude").unwrap().unwrap();
        assert_eq!(claude.name, "Claude Code");
        assert_eq!(claude.user_hidden, 1, "the person's hide preference survives");
        assert_eq!(mstore.agent_def_get("codex").unwrap().unwrap().name, "My Codex", "the person's own name is kept");
        assert!(reseed_if_needed(&mstore, &manifest).unwrap().is_none(), "a second pass, and a person's own name, change nothing");
    }

    #[test]
    fn an_icon_only_change_to_the_manifest_reaches_an_existing_install() {
        // #49876: the agy seed's letter glyph became "", which must clear the "A" an install already has.
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        insert_tpl(&mstore, "agy", "Antigravity CLI", 0);
        let mut existing = mstore.agent_def_get("agy").unwrap().unwrap();
        existing.icon = "A".to_string();
        mstore.agent_def_update(&mut existing).unwrap();
        let mut manifest = manifest_with(&[("agy", "v1 desc")]);
        manifest.agents[0].icon = String::new();

        let report = reseed_if_needed(&mstore, &manifest)
            .unwrap()
            .expect("the icon-only change reseeds");
        assert_eq!((report.created, report.updated), (0, 1));
        let after = mstore.agent_def_get("agy").unwrap().unwrap();
        assert_eq!(after.icon, "", "the stale letter is cleared");
        assert_eq!(after.name, "Antigravity CLI", "the person's own name is kept");
        assert!(
            reseed_if_needed(&mstore, &manifest).unwrap().is_none(),
            "a second pass changes nothing"
        );
    }

    #[test]
    fn reseed_resets_user_hidden_on_newly_added_template_id() {
        // The user previously hid `tpl-claude`. A manifest update
        // introduces a brand-new id `tpl-codex`. The new id MUST land
        // with user_hidden = 0 — Phase 2 spec invariant so users always
        // see new templates at least once.
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        insert_tpl(&mstore, "tpl-claude", "Claude", 1);
        let manifest = manifest_with(&[
            ("tpl-claude", "v1 desc"), // unchanged — won't fire upsert on its own
            ("tpl-codex", "Codex CLI"),  // NEW id — forces reseed
        ]);

        let report = reseed_if_needed(&mstore, &manifest)
            .expect("reseed succeeds")
            .expect("reseed runs because tpl-codex is new");
        assert!(report.created >= 1, "tpl-codex should be inserted");

        let after = mstore.agent_def_list().unwrap();
        let codex = after
            .iter()
            .find(|a| a.id == "tpl-codex")
            .expect("tpl-codex should now exist");
        assert_eq!(
            codex.user_hidden, 0,
            "newly-added template must start visible (Phase 2 spec invariant)",
        );
        // And the previously-hidden one stays hidden.
        let claude = after.iter().find(|a| a.id == "tpl-claude").unwrap();
        assert_eq!(claude.user_hidden, 1);
    }

    // --- refreshing an untouched seeded bundle -----------------------------

    fn sha_hex(text: &str) -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(text.as_bytes()))
    }

    fn bundle_manifest(new_text: &str, replaces: &[String]) -> SeedManifest {
        serde_json::from_value(serde_json::json!({
            "version": 1,
            "agents": [],
            "memories": [{
                "id": "seed-test-bundle",
                "name": "Test Bundle",
                "instructions": new_text,
                "replaces_instructions_sha256": replaces,
            }],
        }))
        .unwrap()
    }

    fn instructions_of(mstore: &Arc<Store>) -> String {
        mstore.bundle_get("seed-test-bundle").unwrap().unwrap().instructions
    }

    #[test]
    fn an_untouched_earlier_seed_text_is_replaced() {
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        seed_memories(&mstore, &bundle_manifest("old text", &[])).unwrap();
        let n = seed_memories(&mstore, &bundle_manifest("new text", &[sha_hex("old text")])).unwrap();
        assert_eq!(n, 1);
        assert_eq!(instructions_of(&mstore), "new text");
    }

    #[test]
    fn an_edited_bundle_is_left_alone() {
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        seed_memories(&mstore, &bundle_manifest("old text, edited by the user", &[])).unwrap();
        let n = seed_memories(&mstore, &bundle_manifest("new text", &[sha_hex("old text")])).unwrap();
        assert_eq!(n, 0);
        assert_eq!(instructions_of(&mstore), "old text, edited by the user");
    }

    #[test]
    fn without_earlier_hashes_an_existing_bundle_is_never_touched() {
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        seed_memories(&mstore, &bundle_manifest("old text", &[])).unwrap();
        assert_eq!(seed_memories(&mstore, &bundle_manifest("new text", &[])).unwrap(), 0);
        assert_eq!(instructions_of(&mstore), "old text");
    }

    // --- refreshing an untouched seeded skill ------------------------------

    fn skill_manifest(new_text: &str, replaces: &[String]) -> SeedManifest {
        serde_json::from_value(serde_json::json!({
            "version": 1,
            "agents": [{
                "id": "tpl-a",
                "name": "A",
                "provider": "claude",
                "skills": [{
                    "name": "Startup Verification",
                    "trigger": "startup",
                    "content": new_text,
                    "replaces_content_sha256": replaces,
                }],
            }],
            "memories": [],
        }))
        .unwrap()
    }

    fn skill_text(mstore: &Arc<Store>) -> String {
        mstore.agent_skill_list("tpl-a").unwrap().remove(0).content
    }

    fn agent_with_skill(old_text: &str) -> Arc<Store> {
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        insert_tpl(&mstore, "tpl-a", "A", 0);
        mstore
            .agent_skill_insert(&AgentSkill {
                id: "s1".to_string(),
                agent_id: "tpl-a".to_string(),
                name: "Startup Verification".to_string(),
                trigger: "startup".to_string(),
                skill_type: "prompt".to_string(),
                description: String::new(),
                content: old_text.to_string(),
                created_at: 1,
            })
            .unwrap();
        mstore
    }

    #[test]
    fn an_untouched_earlier_skill_text_is_replaced() {
        let mstore = agent_with_skill("old text");
        let n = refresh_seeded_skills(&mstore, &skill_manifest("new text", &[sha_hex("old text")])).unwrap();
        assert_eq!(n, 1);
        assert_eq!(skill_text(&mstore), "new text");
        // And once it is current there is nothing left to do.
        assert_eq!(refresh_seeded_skills(&mstore, &skill_manifest("new text", &[sha_hex("old text")])).unwrap(), 0);
    }

    #[test]
    fn an_edited_skill_is_left_alone() {
        let mstore = agent_with_skill("old text, edited by the user");
        assert_eq!(refresh_seeded_skills(&mstore, &skill_manifest("new text", &[sha_hex("old text")])).unwrap(), 0);
        assert_eq!(skill_text(&mstore), "old text, edited by the user");
    }

    #[test]
    fn without_earlier_hashes_an_existing_skill_is_never_touched() {
        let mstore = agent_with_skill("old text");
        assert_eq!(refresh_seeded_skills(&mstore, &skill_manifest("new text", &[])).unwrap(), 0);
        assert_eq!(skill_text(&mstore), "old text");
    }

    #[test]
    fn a_skill_the_user_deleted_is_not_recreated() {
        let mstore = agent_with_skill("old text");
        mstore.agent_skill_delete("s1").unwrap();
        assert_eq!(refresh_seeded_skills(&mstore, &skill_manifest("new text", &[sha_hex("old text")])).unwrap(), 0);
        assert!(mstore.agent_skill_list("tpl-a").unwrap().is_empty());
    }

    #[test]
    fn the_shipped_manifest_lists_the_earlier_text_of_every_seeded_skill() {
        let manifest: SeedManifest = serde_json::from_str(SEED_MANIFEST).unwrap();
        for agent in &manifest.agents {
            for skill in &agent.skills {
                assert!(!skill.replaces_content_sha256.is_empty(), "{} / {}", agent.id, skill.name);
                assert!(
                    !skill.replaces_content_sha256.contains(&sha_hex(&skill.content)),
                    "the current text must not be listed as an earlier one ({})",
                    agent.id
                );
            }
        }
    }

    #[test]
    fn the_shipped_manifest_refreshes_the_old_reagent_text_of_the_dev_bundle() {
        let manifest: SeedManifest = serde_json::from_str(SEED_MANIFEST).unwrap();
        let dev = manifest.memories.iter().find(|m| m.id == "seed-agentmux-dev").unwrap();
        assert!(!dev.replaces_instructions_sha256.is_empty());
        assert!(dev.instructions.contains("### Automated review"));
        assert!(!dev.instructions.contains("muxreview"), "a bot of ours is not named in text every user gets");
        assert!(!dev.replaces_instructions_sha256.contains(&sha_hex(&dev.instructions)),
            "the current text must not be listed as an earlier one");
    }
}
