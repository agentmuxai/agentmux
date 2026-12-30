// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Global agent-definition registry mirror.
//!
//! Mirrors `db_agent_definitions` mutations (with the agent's content +
//! skills) into the GLOBAL definition store at
//! `~/.agentmux/shared/agents/definitions/` so an agent created in one
//! channel is visible in every channel. SQLite remains authoritative for
//! the local channel; the global store is the cross-channel view.
//! Best-effort: every failure is logged, never propagated. Sibling of
//! `registry_mirror.rs` (the named-instance mirror).
//!
//! Cross-channel agent persistence, P0.2b
//! (`docs/specs/SPEC_CROSS_CHANNEL_AGENT_PERSISTENCE_2026-06-13.md`).

use crate::registry::{
    DefContentBlob, DefSkillBlob, DefinitionRecord, DefinitionRecordV1, DEF_MAX_SUPPORTED_SCHEMA,
};

use super::agents::AgentDefinition;
use super::content::AgentContent;
use super::error::StoreError;
use super::skills::AgentSkill;
use super::store::Store;

/// Build a global definition record from a definition row + its content and
/// skills (which live in separate tables and must travel with the
/// definition for a cross-channel agent to launch with its instructions).
pub(super) fn agent_definition_to_record(
    def: &AgentDefinition,
    content: &[AgentContent],
    skills: &[AgentSkill],
) -> DefinitionRecord {
    let data = DefinitionRecordV1 {
        id: def.id.clone(),
        slug: def.slug.clone(),
        name: def.name.clone(),
        icon: def.icon.clone(),
        provider: def.provider.clone(),
        description: def.description.clone(),
        working_directory: def.working_directory.clone(),
        shell: def.shell.clone(),
        provider_flags: def.provider_flags.clone(),
        auto_start: def.auto_start,
        restart_on_crash: def.restart_on_crash,
        idle_timeout_minutes: def.idle_timeout_minutes,
        created_at: def.created_at,
        agent_type: def.agent_type.clone(),
        environment: def.environment.clone(),
        agent_bus_id: def.agent_bus_id.clone(),
        is_seeded: def.is_seeded,
        accounts: def.accounts.clone(),
        parent_id: def.parent_id.clone(),
        branch_label: def.branch_label.clone(),
        updated_at: def.updated_at,
        user_hidden: def.user_hidden,
        container_image: def.container_image.clone(),
        container_volumes: def.container_volumes.clone(),
        container_name: def.container_name.clone(),
        use_ambient_login: def.use_ambient_login,
        // Not a column: the mirror writes add this channel's copy
        // (`former_slugs`), and `upsert` keeps the file's and appends.
        former_slugs: Vec::new(),
        // Never written by the mirror: only `Store::agent_seat_set` writes the
        // record's seat, and leaving it out here makes `upsert` keep the
        // file's copy, so no definition save (`updateagent`, `agent.define`,
        // a content refresh) can drop or roll back a seat.
        seat: None,
        // Likewise the hand-over mark: only `Store::agent_handover_set` writes it.
        handover: None,
        // Likewise the steward duty: only `Store::agent_steward_set` writes it.
        steward: None,
        content: content
            .iter()
            .map(|c| DefContentBlob {
                content_type: c.content_type.clone(),
                content: c.content.clone(),
            })
            .collect(),
        skills: skills
            .iter()
            .map(|s| DefSkillBlob {
                id: s.id.clone(),
                name: s.name.clone(),
                trigger: s.trigger.clone(),
                skill_type: s.skill_type.clone(),
                description: s.description.clone(),
                content: s.content.clone(),
            })
            .collect(),
    };
    DefinitionRecord {
        schema_version: DEF_MAX_SUPPORTED_SCHEMA,
        data,
    }
}

/// Whether a record's agent holds the steward duty on this computer: the flag, a seat (a build that does not know the duty can
/// clear a seat and leave the flag) and no hand-over mark (the duty does not travel, and one that left does not hold it here).
fn holds_duty(d: &DefinitionRecordV1) -> bool {
    d.steward == Some(true) && d.seat.is_some() && d.handover.is_none()
}

/// Reconstruct an `AgentDefinition` from a global record (inverse of
/// [`agent_definition_to_record`]) — the read path for a cross-channel
/// agent whose definition isn't in the local channel's SQLite. Content +
/// skills are carried separately on the record and surfaced via the
/// content/skills read fallbacks.
pub(super) fn record_to_agent_definition(rec: &DefinitionRecord) -> AgentDefinition {
    let d = &rec.data;
    AgentDefinition {
        id: d.id.clone(),
        slug: d.slug.clone(),
        name: d.name.clone(),
        icon: d.icon.clone(),
        provider: d.provider.clone(),
        description: d.description.clone(),
        working_directory: d.working_directory.clone(),
        shell: d.shell.clone(),
        provider_flags: d.provider_flags.clone(),
        auto_start: d.auto_start,
        restart_on_crash: d.restart_on_crash,
        idle_timeout_minutes: d.idle_timeout_minutes,
        created_at: d.created_at,
        agent_type: d.agent_type.clone(),
        environment: d.environment.clone(),
        agent_bus_id: d.agent_bus_id.clone(),
        is_seeded: d.is_seeded,
        accounts: d.accounts.clone(),
        parent_id: d.parent_id.clone(),
        branch_label: d.branch_label.clone(),
        updated_at: d.updated_at,
        user_hidden: d.user_hidden,
        container_image: d.container_image.clone(),
        // From another channel's registry: nothing a container may not mount comes in with it.
        container_volumes: crate::backend::container::runtime_socket::without_refused(&d.container_volumes),
        container_name: d.container_name.clone(),
        use_ambient_login: d.use_ambient_login,
        // Deliberately not carried by DefinitionRecordV1 (see its module
        // doc) — a model vendor override is channel-local only for now;
        // a cross-channel agent reopened from the global registry starts
        // with the harness's default vendor. Known limitation, not a bug.
        model_vendor_base_url: String::new(),
        // Same known limitation as model_vendor_base_url just above —
        // DefinitionRecordV1 doesn't carry it yet, so a cross-channel
        // reopen starts unbound. m0021's backfill only ever sees the LOCAL
        // channel's SQLite for this reason; a genuinely global backfill
        // needs this field added to the registry wire format first.
        memory_id: String::new(),
        // Same known limitation, but the safe direction: DefinitionRecordV1
        // doesn't carry it yet, so a cross-channel-reopened agent starts
        // back at the fail-closed "private" default rather than an unset/
        // empty value — never silently more permissive than intended.
        // agent_def_list()'s own overlay (agents/definition.rs) preserves the local
        // row's real value when one exists, same as model_vendor_base_url/
        // memory_id; this default only applies to a genuinely
        // never-seen-locally cross-channel agent.
        conversation_visibility: super::agents::default_conversation_visibility(),
        // The record is where a seat lives, so this is the stored seat.
        seat: d.seat.clone(),
        steward: holds_duty(d).then_some(true),
    }
}

/// Whether a mirror write may publish the agent's slug as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Publish {
    /// A new agent's insert, which picked the slug against every holder and
    /// still holds the slug allocation lock.
    Allocated,
    /// Any other write: a slug the shared record doesn't hold yet is checked
    /// first ([`Store::registry_def_write`]).
    CheckFirst,
}

/// Whether `def_id`'s active record holds a slug, which no update changes
/// (`DefinitionStore::upsert`). A record that can't be read counts: `upsert`
/// won't overwrite it either.
fn reg_slug_is_set(reg: &crate::registry::DefinitionStore, def_id: &str) -> bool {
    match reg.slug_of_strict(def_id) {
        Ok(Some(names)) => !names.slug.trim().is_empty(),
        Ok(None) => false,
        Err(_) => true,
    }
}

impl Store {
    /// Mirror a definition (by id) into the global store, reading its full
    /// row + content + skills from SQLite. Best-effort: a missing global
    /// store or any failure is logged, never propagated (SQLite stays
    /// authoritative). No-op when the definition no longer exists.
    ///
    /// `upsert` itself refuses to resurrect a tombstoned id, so a stale
    /// mirror call for a deleted agent won't un-delete it, and keeps an
    /// existing record's slug and former slugs, so this channel's copy of the
    /// slug can't undo a rename (`SPEC_FORK_SLUG_MIGRATION_2026_10_22.md`
    /// P0.2). The slug read here is already the shared one when a record
    /// exists (`agent_def_get`).
    pub(super) fn registry_def_upsert(&self, def_id: &str) {
        // Best-effort for an edit: the record already exists and holds the
        // agent's slug, so a missed refresh loses nothing another channel could
        // claim, and the next write repairs it. A new agent's insert goes
        // through `registry_def_publish` instead. An agent with no record yet
        // (one only this channel's row knew) has its slug checked first.
        if let Err(e) = self.registry_def_write(def_id, Publish::CheckFirst) {
            tracing::warn!(def_id, error = %e, "def registry: mirror upsert failed");
        }
    }

    /// [`Self::registry_def_upsert`] for a NEW agent, whose record is what
    /// publishes the slug it was just given (`SPEC_FORK_SLUG_MIGRATION_2026_10_22.md`
    /// P0.1): a failure is returned, so the insert can be undone while it still
    /// holds the slug allocation lock, rather than leave a slug another channel
    /// can't see and could take too.
    pub(super) fn registry_def_publish(&self, def_id: &str) -> Result<(), StoreError> {
        self.registry_def_write(def_id, Publish::Allocated)
            .map_err(|e| StoreError::Other(format!("could not publish agent {def_id} to the shared definitions: {e}")))
    }

    fn registry_def_write(&self, def_id: &str, publish: Publish) -> Result<(), String> {
        let Some(reg) = self.shared_def_registry() else {
            return Ok(());
        };
        let def = match self.agent_def_get(def_id) {
            Ok(Some(d)) => d,
            Ok(None) => return Ok(()),
            Err(e) => return Err(format!("read definition: {e}")),
        };
        // Only USER agents go to the global cross-channel store. Seeded
        // templates are manifest-managed and re-seeded per channel (and
        // their hide flag is per-channel UI state), so they stay local.
        if def.is_seeded != 0 {
            return Ok(());
        }
        // LOCAL-only reads: the mirror operates on a local agent, so it must
        // never read the global record (that would re-mirror just-deleted
        // content/skills back, defeating the deletion). (reagent P1 on #1385.)
        let content = self.agent_content_get_all_local(def_id).unwrap_or_default();
        let skills = self.agent_skill_list_local(def_id).unwrap_or_default();
        let mut rec = agent_definition_to_record(&def, &content, &skills);
        rec.data.former_slugs = self.agent_former_slugs_local(def_id).unwrap_or_default();
        if publish == Publish::Allocated || reg_slug_is_set(&reg, def_id) {
            return reg.upsert(&rec).map_err(|e| e.to_string());
        }
        // This write would publish the slug: there is no record yet (an
        // agent only this channel's row knew, from before the shared
        // definitions), or its record has no slug. Under the allocation lock,
        // so nobody picks the slug between the check and the write.
        let _allocating = reg.lock_slug_allocation().map_err(|e| format!("could not check its slug: {e}"))?;
        if reg_slug_is_set(&reg, def_id) {
            return reg.upsert(&rec).map_err(|e| e.to_string());
        }
        let slug = rec.data.slug.clone();
        match self.slug_publication_holder(def_id, &slug) {
            Ok(None) => reg.upsert(&rec).map_err(|e| e.to_string()),
            Ok(Some(holder)) => self.refuse_publication(&reg, def_id, &mut rec, &format!("its slug {slug:?} is taken: {holder}")),
            Err(e) => self.refuse_publication(&reg, def_id, &mut rec, &format!("its slug {slug:?} can't be checked: {e}")),
        }
    }

    /// Don't publish a slug another agent holds, or one that couldn't be
    /// checked. With no record, none is written: the agent stays this
    /// channel's alone, under its slug here, rather than give the host two
    /// agents of one slug, and the fork slug migration's plan reports it. An
    /// existing record without a slug is updated and keeps none. Renaming the
    /// agent instead would move its keys, folders and registrations, which
    /// only the journaled migration does.
    fn refuse_publication(
        &self,
        reg: &crate::registry::DefinitionStore,
        def_id: &str,
        rec: &mut DefinitionRecord,
        why: &str,
    ) -> Result<(), String> {
        tracing::warn!(def_id, reason = why, "def registry: not publishing this agent's slug to the shared definitions");
        if !reg.exists(def_id) {
            return Ok(());
        }
        rec.data.slug.clear();
        reg.upsert(rec).map_err(|e| e.to_string())
    }

    /// Who other than `def_id` holds `slug`: as its slug or a former slug in
    /// the shared definitions (every record, read strictly) or in any
    /// `objects.db` on this host. A display name isn't counted here: the
    /// agent already answers to this slug in its channel; only another
    /// agent's slug would make two.
    fn slug_publication_holder(&self, def_id: &str, slug: &str) -> Result<Option<String>, String> {
        let folded = slug.trim().to_lowercase();
        if folded.is_empty() {
            return Ok(None);
        }
        let shared = self.shared_slugs_for_allocation().map_err(|e| e.to_string())?;
        let names_it = |s: &String| s.trim().to_lowercase() == folded;
        if let Some((uid, _)) = shared.entries().find(|(uid, n)| *uid != def_id && (names_it(&n.slug) || n.former.iter().any(names_it))) {
            return Ok(Some(format!("agent {uid} holds it in the shared definitions")));
        }
        let Some(home) = self.slug_home() else {
            return Ok(None);
        };
        let host = crate::backend::slug_migration::HostSlugs::read(&home)?;
        Ok(host.slug_holder(&folded, def_id))
    }

    /// Same mirror as `registry_def_upsert`, but never CREATES a global
    /// record — only refreshes one that already exists. Used by
    /// `agent_content_set`/`agent_content_delete`/the skills equivalents:
    /// their job is "keep an EXISTING mirror's content/skills in sync,"
    /// never "make this agent globally mirrored for the first time" (that
    /// is `agent_def_insert`/`agent_def_update`/`agent_def_find_or_insert`'s
    /// job, and their own `registry_def_upsert` calls already cover it).
    ///
    /// Load-bearing as of the definition flip
    /// (`SPEC_AGENT_ARCHITECTURE_2026_05_27.md` Phase 3d, reagent P1 x2 on
    /// #3092): `agent_def_get` now resolves a template LAUNCH's own row
    /// too (is_seeded = 0, indistinguishable by column shape from a genuine
    /// user agent — `instance_create`'s fresh-launch INSERT sets both
    /// `is_template`/`is_seeded` to 0 the same way `agent_def_insert` does
    /// for a real one). A launch never goes through `agent_def_insert`, so
    /// it never has an existing global record — routing content/skill
    /// writes through `registry_def_upsert`'s unconditional create-or-update
    /// would mirror the launch into the shared cross-channel registry the
    /// first time anything wrote its content (e.g. a routine `ui:zoom`
    /// setting), making it appear as a new, permanent "My Agents" entry in
    /// every other channel — one ghost per launch, accumulating forever.
    /// This is not a template-vs-launch distinction this function has to
    /// make: skipping creation entirely is correct for BOTH (a genuine
    /// template's own content writes are also a no-op here, same as
    /// `registry_def_upsert`'s explicit `is_seeded` check already intends).
    pub(super) fn registry_def_refresh_if_mirrored(&self, def_id: &str) {
        let Some(reg) = self.shared_def_registry() else {
            return;
        };
        if !reg.exists(def_id) {
            return;
        }
        // The same write as an edit's, so a record without a slug isn't
        // given a taken one here either.
        if let Err(e) = self.registry_def_write(def_id, Publish::CheckFirst) {
            tracing::warn!(def_id, error = %e, "def registry: mirror refresh failed");
        }
    }

    /// A launch saved `folder` on the agent's row here. The shared record gets it too when it names none: the lists take the
    /// record's folder over the row's, and would go on saying that the agent has none. Only the folder is written, because
    /// what else this channel knows of the agent can be older than the record.
    pub(super) fn registry_def_fill_folder(&self, def_id: &str, folder: &str) {
        let Some(reg) = self.shared_def_registry() else { return };
        if folder.trim().is_empty() || !reg.exists(def_id) {
            return;
        }
        let filled = reg.with_record_locked(def_id, |locked| {
            let Some(mut rec) = locked.get()?.filter(|r| r.data.working_directory.trim().is_empty()) else { return Ok(()) };
            rec.data.working_directory = folder.to_string();
            locked.upsert(&rec)
        });
        if let Err(e) = filled {
            tracing::warn!(def_id, error = %e, "def registry: the folder of an agent's launch could not be saved");
        }
    }

    /// Mirror a user-agent deletion as a global tombstone (`retired/`) so
    /// another channel's stale SQLite can't resurrect it via `upsert`.
    /// Best-effort.
    pub(super) fn registry_def_retire(&self, def_id: &str) -> bool {
        let Some(reg) = self.shared_def_registry() else {
            return false;
        };
        // Whether an ACTIVE global record existed — lets the delete path
        // report success for a cross-channel agent that has no local SQLite
        // row. (codex P1 on #1385.)
        let existed = reg.exists(def_id);
        if let Err(e) = reg.retire(def_id) {
            tracing::warn!(def_id, error = %e, "def registry: mirror retire failed");
            return false;
        }
        existed
    }

    /// Apply a definition edit directly to the global record's definition
    /// fields, PRESERVING its existing content + skills. Used when editing a
    /// cross-channel agent that has no local SQLite row to update. Returns
    /// whether a global record was found + updated. Best-effort. Tombstoned
    /// (retired) agents are not resurrected — `get` reads only the active tree.
    pub(super) fn registry_def_update_definition_fields(&self, agent: &AgentDefinition) -> bool {
        let Some(reg) = self.shared_def_registry() else {
            return false;
        };
        // Read and rewritten under the record's lock, so a concurrent writer's
        // content or skills aren't overwritten with this read's copy.
        let updated = reg.with_record_locked(&agent.id, |locked| {
            let Some(mut rec) = locked.get()? else { return Ok(false) };
            // Keep the record's content + skills; replace the definition fields.
            let mut new_rec = agent_definition_to_record(agent, &[], &[]);
            new_rec.data.content = std::mem::take(&mut rec.data.content);
            new_rec.data.skills = std::mem::take(&mut rec.data.skills);
            locked.upsert(&new_rec).map(|()| true)
        });
        updated.unwrap_or_else(|e| {
            tracing::warn!(def_id = %agent.id, error = %e, "def registry: cross-channel update failed");
            false
        })
    }

    /// Update a single content blob in the global registry record for a
    /// cross-channel agent, preserving all other definition fields, content, and
    /// skills. Used when the local channel has no `db_agent_definitions` row for
    /// the agent (FK would prevent a local SQLite write).
    ///
    /// `value = Some(s)` upserts the blob; `value = None` removes it.
    /// Returns `Err` if the global registry is unavailable or the agent is absent.
    pub(super) fn registry_def_update_content_field(
        &self,
        agent_id: &str,
        content_type: &str,
        value: Option<&str>,
    ) -> Result<(), StoreError> {
        let Some(reg) = self.shared_def_registry() else {
            return Err(StoreError::Other("no global registry available".into()));
        };
        // Read, changed and rewritten under the record's lock (see above).
        reg.with_record_locked(agent_id, |locked| {
            let Some(mut rec) = locked.get()? else { return Ok(None) };
            match value {
                Some(v) => {
                    if let Some(blob) = rec.data.content.iter_mut().find(|b| b.content_type == content_type) {
                        blob.content = v.to_string();
                    } else {
                        rec.data.content.push(DefContentBlob {
                            content_type: content_type.to_string(),
                            content: v.to_string(),
                        });
                    }
                }
                None => {
                    rec.data.content.retain(|b| b.content_type != content_type);
                }
            }
            locked.upsert(&rec).map(Some)
        })
        .map_err(|e| StoreError::Other(format!("global registry update failed: {e}")))?
        .ok_or_else(|| StoreError::Other(format!("agent {agent_id} not in global registry")))?;
        Ok(())
    }

    /// The stored seat of agent `id`, from its shared definition record
    /// (`SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md` §2). `None` when it has
    /// no seat or no shared record.
    pub fn agent_seat_get(&self, id: &str) -> Option<crate::registry::AgentSeat> {
        let reg = self.shared_def_registry()?;
        match reg.get(id) {
            Ok(rec) => rec.and_then(|r| r.data.seat),
            Err(e) => {
                tracing::warn!(agent_id = %id, error = %e, "def registry: seat read failed");
                None
            }
        }
    }

    /// The hand-over mark of agent `id` (`handed_over` or `moved`), from its shared definition record. `Ok(None)`: not
    /// handed over, or no shared record. `Err`: the record could not be read, which a start must treat as a refusal,
    /// never as permission.
    pub fn agent_handover_get(&self, id: &str) -> Result<Option<crate::registry::Handover>, StoreError> {
        let Some(reg) = self.shared_def_registry() else { return Ok(None) };
        reg.handover_of(id).map_err(|e| StoreError::Other(format!("the shared definition record of agent {id} could not be read: {e}")))
    }

    /// What the record of a DELETED agent `id` says of its hand-over mark: deleting an agent keeps its shared record, with its mark,
    /// in `retired/`. `Absent` when there is no shared store or no kept record. `Err`: the kept record could not be read.
    pub fn agent_retired_mark_get(&self, id: &str) -> Result<crate::registry::RetiredMark, StoreError> {
        let Some(reg) = self.shared_def_registry() else { return Ok(crate::registry::RetiredMark::Absent) };
        reg.retired_mark_of(id).map_err(|e| StoreError::Other(format!("the kept definition record of deleted agent {id} could not be read: {e}")))
    }

    /// The hand-over marks on the kept records of deleted agents filed under `slug`. None with no shared store.
    pub fn agent_retired_marks_of_slug(&self, slug: &str) -> Result<Vec<crate::registry::Handover>, StoreError> {
        let Some(reg) = self.shared_def_registry() else { return Ok(Vec::new()) };
        reg.retired_marks_of_slug(slug).map_err(|e| StoreError::Other(format!("the kept definition records of deleted agents could not be read: {e}")))
    }

    /// Bring deleted agent `id`'s kept shared record back as the active one, so the agent is listed again and survives a restart
    /// (a write skips an id whose record is kept in `retired/`). No shared store or no kept record is not an error.
    pub fn agent_retired_restore(&self, id: &str) -> Result<(), StoreError> {
        let Some(reg) = self.shared_def_registry() else { return Ok(()) };
        reg.unretire(id).map_err(|e| StoreError::Other(format!("the kept definition record of deleted agent {id} could not be brought back: {e}")))
    }

    /// Put `id`'s shared record back where a deletion keeps it: undoes [`Self::agent_retired_restore`] when the restore failed later.
    pub fn agent_retired_keep_again(&self, id: &str) -> Result<(), StoreError> {
        let Some(reg) = self.shared_def_registry() else { return Ok(()) };
        reg.retire(id).map_err(|e| StoreError::Other(format!("the definition record of agent {id} could not be kept again: {e}")))
    }

    /// Set (`Some`) or clear (`None`) agent `id`'s hand-over mark on its shared definition record, the only place it is
    /// kept. An agent with no shared record can't be handed over, and that is an error.
    pub fn agent_handover_set(&self, id: &str, mark: Option<&crate::registry::Handover>) -> Result<(), StoreError> {
        let Some(reg) = self.shared_def_registry() else {
            return Err(StoreError::Other("no shared definition store, so no agent can be handed over".into()));
        };
        match reg.set_handover(id, mark) {
            Ok(true) => Ok(()),
            Ok(false) => Err(StoreError::Other(format!("agent {id} has no shared definition, so it can't be handed over"))),
            Err(e) => Err(StoreError::Other(format!("could not save the hand-over mark of agent {id}: {e}"))),
        }
    }

    /// Hide (`true`) or show agent `id` on its shared definition record, which the lists overlay over the channel's own row. `Ok(false)`
    /// when there is no shared record (the local row alone then decides).
    pub fn agent_user_hidden_set(&self, id: &str, hidden: bool) -> Result<bool, StoreError> {
        let Some(reg) = self.shared_def_registry() else { return Ok(false) };
        reg.set_user_hidden(id, hidden).map_err(|e| StoreError::Other(format!("could not save the hidden flag of agent {id}: {e}")))
    }

    /// The host-wide seat lock ([`crate::registry::DefinitionStore::lock_seat_graph`]):
    /// `agent.setSeat` holds it from reading the seats it validates against
    /// to writing its own.
    pub fn agent_seat_lock(&self) -> Result<crate::registry::SlugAllocationLock, StoreError> {
        let Some(reg) = self.shared_def_registry() else {
            return Err(StoreError::Other("no shared definition store, so no agent can have a seat".into()));
        };
        reg.lock_seat_graph().map_err(|e| StoreError::Other(format!("seat lock: {e}")))
    }

    /// Set (`Some`) or clear (`None`) agent `id`'s seat on its shared
    /// definition record, the only place a seat is kept. A channel-local
    /// agent with no shared record (a seeded template, or no shared store)
    /// can't have one, and that's an error.
    pub fn agent_seat_set(&self, id: &str, seat: Option<&crate::registry::AgentSeat>) -> Result<(), StoreError> {
        let Some(reg) = self.shared_def_registry() else {
            return Err(StoreError::Other("no shared definition store, so no agent can have a seat".into()));
        };
        match reg.set_seat(id, seat) {
            Ok(true) => Ok(()),
            Ok(false) => Err(StoreError::Other(format!("agent {id} has no shared definition, so it can't have a seat"))),
            Err(e) => Err(StoreError::Other(format!("could not save the seat of agent {id}: {e}"))),
        }
    }

    /// Whether agent `id` holds the steward duty ([`holds_duty`]). `false` when its shared record can't be read.
    pub fn agent_steward_get(&self, id: &str) -> bool {
        self.steward_record(id).is_some_and(|d| holds_duty(&d))
    }

    /// Whether agent `id`'s record carries the steward flag, whether or not it holds the duty now: what a change of the duty
    /// has to take away.
    pub fn agent_steward_flag(&self, id: &str) -> bool {
        self.steward_record(id).is_some_and(|d| d.steward == Some(true))
    }

    fn steward_record(&self, id: &str) -> Option<DefinitionRecordV1> {
        match self.shared_def_registry()?.get(id) {
            Ok(rec) => rec.map(|r| r.data),
            Err(e) => {
                tracing::warn!(agent_id = %id, error = %e, "def registry: steward read failed");
                None
            }
        }
    }

    /// Set or remove agent `id`'s steward flag on its shared definition record, the only place it is kept.
    pub fn agent_steward_set(&self, id: &str, steward: bool) -> Result<(), StoreError> {
        let Some(reg) = self.shared_def_registry() else {
            return Err(StoreError::Other("no shared definition store, so no agent can be the steward".into()));
        };
        match reg.set_steward(id, steward) {
            Ok(true) => Ok(()),
            Ok(false) => Err(StoreError::Other(format!("agent {id} has no shared definition, so it can't be the steward"))),
            Err(e) => Err(StoreError::Other(format!("could not save the steward duty of agent {id}: {e}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{
        DefContentBlob, DefSkillBlob, DefinitionRecord, DefinitionRecordV1, DefinitionStore,
        DEF_MAX_SUPPORTED_SCHEMA,
    };
    use std::sync::Arc;

    fn global_user_agent(id: &str, name: &str) -> DefinitionRecord {
        DefinitionRecord {
            schema_version: DEF_MAX_SUPPORTED_SCHEMA,
            data: DefinitionRecordV1 {
                id: id.to_string(),
                name: name.to_string(),
                provider: "claude".to_string(),
                is_seeded: 0,
                content: vec![DefContentBlob {
                    content_type: "agentmd".to_string(),
                    content: "be helpful".to_string(),
                }],
                skills: vec![DefSkillBlob {
                    id: "sk1".to_string(),
                    name: "greet".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        }
    }

    #[test]
    fn read_first_surfaces_cross_channel_agent_with_content_and_skills() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        // A user agent that exists only in the global store (another channel).
        def_store
            .upsert(&global_user_agent("remote-1", "Remote"))
            .unwrap();
        store.set_def_registry(def_store);

        // Roster includes the cross-channel agent (it's not in local SQLite).
        let list = store.agent_def_list().unwrap();
        assert!(
            list.iter().any(|d| d.id == "remote-1" && d.name == "Remote"),
            "agent_def_list must include the global-only user agent"
        );

        // Content + skills fall back to the global record (local SQLite empty),
        // so the cross-channel agent launches with its instructions.
        let content = store.agent_content_get_all("remote-1").unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(content[0].content, "be helpful");
        let skills = store.agent_skill_list("remote-1").unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "greet");
    }

    // reagent P0 on PR #2505: agent_def_list's global overlay unconditionally
    // inserted the registry-derived def over the local one for every user
    // agent id — including a same-channel agent that's ALSO mirrored into
    // the global store (the normal case: every agent.define write
    // auto-mirrors via registry_def_upsert). Since DefinitionRecordV1 never
    // carries model_vendor_base_url (deliberately channel-local only), the
    // overlay's always-"" value silently erased the local override on every
    // read — including agent.open's spawn-time resolution — making the
    // whole feature a no-op in default single-instance operation, not just
    // the documented genuinely-cross-channel case.
    #[test]
    fn agent_def_list_preserves_local_model_vendor_base_url_over_the_global_overlay() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());

        let mut def = local_def("agent-1", "Vendor Agent");
        def.model_vendor_base_url = "https://my-proxy.example.com".to_string();
        store.agent_def_insert(&mut def).unwrap();
        // Same id also present in the global store — the normal case, not
        // the cross-channel-only case the earlier (buggy) comment assumed.
        def_store.upsert(&global_user_agent("agent-1", "Vendor Agent")).unwrap();
        store.set_def_registry(def_store);

        let list = store.agent_def_list().unwrap();
        let found = list.iter().find(|d| d.id == "agent-1").expect("agent must be listed");
        assert_eq!(
            found.model_vendor_base_url, "https://my-proxy.example.com",
            "the global overlay must not wipe a same-channel agent's vendor override"
        );
    }

    // P0 regression test (ReAgent review on PR #2587 round 6): the
    // IDENTICAL bug as the model_vendor_base_url test just above,
    // for memory_id — DefinitionRecordV1 doesn't carry memory_id either
    // (same documented gap), so record_to_agent_definition always
    // returns "" for it, and the overlay used to overwrite the local
    // row's real memory_id with that empty default on every read. Since
    // every local write auto-mirrors into the global registry, this
    // fired for virtually every agent whenever a shared store is
    // configured — silently defeating agent_open.rs's spawn-time bundle
    // resolution and m0021's memory_id-empty backfill filter.
    #[test]
    fn agent_def_list_preserves_local_memory_id_over_the_global_overlay() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());

        let mut def = local_def("agent-1", "Bundle Agent");
        store.agent_def_insert(&mut def).unwrap();
        store.agent_def_set_memory_id_if_empty("agent-1", "bundle-123").unwrap();
        // Same id also present in the global store — the normal case.
        def_store.upsert(&global_user_agent("agent-1", "Bundle Agent")).unwrap();
        store.set_def_registry(def_store);

        let list = store.agent_def_list().unwrap();
        let found = list.iter().find(|d| d.id == "agent-1").expect("agent must be listed");
        assert_eq!(
            found.memory_id, "bundle-123",
            "the global overlay must not wipe a same-channel agent's bundle binding"
        );
    }

    /// A definition from another channel's registry comes in without a mount a container may not have.
    #[test]
    fn a_definition_from_the_shared_registry_comes_in_without_a_runtime_socket_mount() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        let mut record = global_user_agent("agent-from-elsewhere", "Elsewhere");
        record.data.container_volumes = r#"["data:/d","/var/run/docker.sock:/var/run/docker.sock"]"#.to_string();
        def_store.upsert(&record).unwrap();
        store.set_def_registry(def_store);
        let found = store.agent_def_list().unwrap().into_iter().find(|d| d.id == "agent-from-elsewhere").expect("listed");
        assert_eq!(found.container_volumes, r#"["data:/d"]"#);
    }

    fn seat(role: &str) -> crate::registry::AgentSeat {
        crate::registry::AgentSeat { role: role.to_string(), qualifier: Some("product".into()), set_at_ms: 5, ..Default::default() }
    }

    /// A build that does not know a role (an older one, given "foreman") keeps it: a definition save and a content
    /// write leave the seat, role and all, as they found it.
    #[test]
    fn a_seat_with_a_role_this_build_does_not_know_survives_its_writes() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        store.set_def_registry(Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap()));
        let mut def = local_def("agent-1", "Seated");
        store.agent_def_insert(&mut def).unwrap();
        store.agent_seat_set("agent-1", Some(&seat("a-newer-role"))).unwrap();

        let mut edited = store.agent_def_list().unwrap().into_iter().find(|d| d.id == "agent-1").unwrap();
        edited.name = "Renamed".into();
        assert!(store.agent_def_update(&mut edited).unwrap());
        store
            .agent_content_set(&AgentContent { agent_id: "agent-1".into(), content_type: "ui:zoom".into(), content: "1.2".into(), updated_at: 2 })
            .unwrap();
        assert_eq!(store.agent_seat_get("agent-1"), Some(seat("a-newer-role")));
    }

    /// The seat lives on the shared record: `agent_def_list`'s overlay reads
    /// it for a local agent (whose row has none) and a cross-channel one, and
    /// a definition save (`agent_def_update`, a content write) keeps it.
    #[test]
    fn a_seat_reads_through_the_overlay_and_survives_definition_writes() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        store.set_def_registry(def_store.clone());

        let mut def = local_def("agent-1", "Seated");
        store.agent_def_insert(&mut def).unwrap();
        store.agent_seat_set("agent-1", Some(&seat("leader"))).unwrap();
        let listed = |store: &Store| store.agent_def_list().unwrap().into_iter().find(|d| d.id == "agent-1").unwrap();
        assert_eq!(listed(&store).seat, Some(seat("leader")));
        assert_eq!(store.agent_seat_get("agent-1"), Some(seat("leader")));

        let mut edited = listed(&store);
        edited.name = "Renamed".into();
        edited.seat = None;
        assert!(store.agent_def_update(&mut edited).unwrap());
        store
            .agent_content_set(&AgentContent { agent_id: "agent-1".into(), content_type: "ui:zoom".into(), content: "1.2".into(), updated_at: 2 })
            .unwrap();
        let after = listed(&store);
        assert_eq!(after.name, "Renamed");
        assert_eq!(after.seat, Some(seat("leader")), "no definition write drops the seat");

        store.agent_seat_set("agent-1", None).unwrap();
        assert_eq!(listed(&store).seat, None);

        // A cross-channel agent (no local row) carries its seat too.
        let mut remote = global_user_agent("remote-1", "Remote");
        remote.data.seat = Some(seat("analyst"));
        def_store.upsert(&remote).unwrap();
        assert_eq!(store.agent_def_get("remote-1").unwrap().unwrap().seat, Some(seat("analyst")));
        assert_eq!(listed_id(&store, "remote-1").seat, Some(seat("analyst")));
    }

    fn listed_id(store: &Store, id: &str) -> AgentDefinition {
        store.agent_def_list().unwrap().into_iter().find(|d| d.id == id).unwrap()
    }

    /// No shared record, no seat: a seeded template stays channel-local.
    #[test]
    fn an_agent_without_a_shared_record_cannot_have_a_seat() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        store.set_def_registry(Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap()));
        let mut tpl = local_def("tpl-1", "Coder");
        tpl.is_seeded = 1;
        store.agent_def_insert(&mut tpl).unwrap();
        let err = store.agent_seat_set("tpl-1", Some(&seat("leader"))).unwrap_err().to_string();
        assert!(err.contains("no shared definition"), "{err}");

        let bare = Store::open_in_memory().unwrap();
        assert!(bare.agent_seat_set("x", Some(&seat("leader"))).is_err());
        assert!(bare.agent_seat_get("x").is_none());
    }

    fn local_def(id: &str, name: &str) -> AgentDefinition {
        AgentDefinition {
            icon: "✦".to_string(),
            ..crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 1, "")
        }
    }

    fn skill(id: &str, agent_id: &str, name: &str) -> AgentSkill {
        AgentSkill {
            id: id.to_string(),
            agent_id: agent_id.to_string(),
            name: name.to_string(),
            trigger: String::new(),
            skill_type: "prompt".to_string(),
            description: String::new(),
            content: String::new(),
            created_at: 1,
        }
    }

    #[test]
    fn local_skill_delete_does_not_resurrect_from_global() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        store.set_def_registry(def_store.clone());

        // Create a LOCAL user agent with one skill (mirrored to global).
        let mut def = local_def("local-1", "Local");
        store.agent_def_insert(&mut def).unwrap();
        store
            .agent_skill_insert(&skill("sk-1", "local-1", "greet"))
            .unwrap();
        assert_eq!(
            def_store.get("local-1").unwrap().unwrap().data.skills.len(),
            1,
            "skill mirrored to global"
        );

        // Delete the skill in this (local) channel.
        store.agent_skill_delete("sk-1").unwrap();

        // Local read must NOT resurrect the deleted skill from the global
        // record (the agent is local, just skill-less now). (reagent P1.)
        assert!(
            store.agent_skill_list("local-1").unwrap().is_empty(),
            "deleted local skill must not reappear from the global record"
        );
        // And the deletion propagated to the global record (the mirror used a
        // local-only read, so it didn't re-write the stale skill).
        assert!(
            def_store.get("local-1").unwrap().unwrap().data.skills.is_empty(),
            "deletion must propagate cross-channel"
        );
    }

    #[test]
    fn local_content_delete_propagates_to_global() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        store.set_def_registry(def_store.clone());

        // LOCAL user agent with a per-agent ui:zoom blob (mirrored to global).
        let mut def = local_def("local-z", "LocalZ");
        store.agent_def_insert(&mut def).unwrap();
        store
            .agent_content_set(&AgentContent {
                agent_id: "local-z".into(),
                content_type: "ui:zoom".into(),
                content: "1.5".into(),
                updated_at: 1,
            })
            .unwrap();
        assert!(
            def_store
                .get("local-z")
                .unwrap()
                .unwrap()
                .data
                .content
                .iter()
                .any(|c| c.content_type == "ui:zoom"),
            "content mirrored to global"
        );

        // Reset-to-default deletes the local row.
        store.agent_content_delete("local-z", "ui:zoom").unwrap();

        // Local read is clean (no resurrection from the global record)...
        assert!(
            store.agent_content_get("local-z", "ui:zoom").unwrap().is_none(),
            "deleted local content must not reappear from the global record"
        );
        // ...and the deletion propagated to the global record, so a
        // cross-channel/other-instance reopen won't restore the stale zoom.
        // (reviewer P1 on #1700 — agent_content_delete must re-mirror, like set.)
        assert!(
            def_store
                .get("local-z")
                .unwrap()
                .unwrap()
                .data
                .content
                .iter()
                .all(|c| c.content_type != "ui:zoom"),
            "content deletion must propagate cross-channel"
        );
    }

    #[test]
    fn delete_tombstones_a_cross_channel_only_agent() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        // A user agent that exists ONLY in the global store (no local SQLite row).
        def_store
            .upsert(&global_user_agent("remote-1", "Remote"))
            .unwrap();
        store.set_def_registry(def_store.clone());
        // It appears in the roster via the global overlay.
        assert!(store.agent_def_list().unwrap().iter().any(|d| d.id == "remote-1"));

        // Deleting it (rows == 0 locally) must tombstone the global record and
        // report success — not silently leave it to reappear. (codex P1.)
        let deleted = store.agent_def_delete("remote-1").unwrap();
        assert!(deleted, "cross-channel delete must report success");
        assert!(!def_store.exists("remote-1"), "global record tombstoned");
        assert!(
            !store.agent_def_list().unwrap().iter().any(|d| d.id == "remote-1"),
            "deleted cross-channel agent must not reappear in the roster"
        );
    }

    #[test]
    fn update_edits_a_cross_channel_only_agent_preserving_content_skills() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        // Global-only agent WITH content + skills.
        def_store
            .upsert(&global_user_agent("remote-1", "Remote"))
            .unwrap();
        store.set_def_registry(def_store.clone());

        // Edit it (no local SQLite row → UPDATE affects 0 rows).
        let mut edited = record_to_agent_definition(&global_user_agent("remote-1", "Remote"));
        edited.name = "Renamed".to_string();
        let ok = store.agent_def_update(&mut edited).unwrap();
        assert!(ok, "cross-channel update must report success, not 'not found'");

        // Global record reflects the edit; content + skills are preserved.
        let rec = def_store.get("remote-1").unwrap().unwrap();
        assert_eq!(rec.data.name, "Renamed");
        assert_eq!(rec.data.content.len(), 1, "content preserved");
        assert_eq!(rec.data.skills.len(), 1, "skills preserved");
        // The roster shows the new name.
        assert!(store
            .agent_def_list()
            .unwrap()
            .iter()
            .any(|d| d.id == "remote-1" && d.name == "Renamed"));
    }

    #[test]
    fn cross_channel_content_set_writes_to_global_registry() {
        // Regression test for #1700: agent_content_set for a cross-channel agent
        // (one absent from local db_agent_definitions) must write directly to the
        // global registry rather than failing with an FK violation.
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        def_store
            .upsert(&global_user_agent("remote-1", "Remote"))
            .unwrap();
        store.set_def_registry(def_store.clone());

        // Write ui:zoom for the cross-channel agent — must not fail.
        store
            .agent_content_set(&AgentContent {
                agent_id: "remote-1".into(),
                content_type: "ui:zoom".into(),
                content: "1.4".into(),
                updated_at: 100,
            })
            .unwrap();

        // The global record must now carry the zoom (other content preserved).
        let rec = def_store.get("remote-1").unwrap().unwrap();
        let zoom_blob = rec.data.content.iter().find(|c| c.content_type == "ui:zoom");
        assert!(zoom_blob.is_some(), "ui:zoom must be in the global record");
        assert_eq!(zoom_blob.unwrap().content, "1.4");
        let agentmd_blob = rec.data.content.iter().find(|c| c.content_type == "agentmd");
        assert!(agentmd_blob.is_some(), "existing agentmd content must be preserved");

        // agent_content_get must surface it via the cross-channel fallback.
        let got = store.agent_content_get("remote-1", "ui:zoom").unwrap();
        assert!(got.is_some(), "agent_content_get must find the zoom via registry fallback");
        assert_eq!(got.unwrap().content, "1.4");
    }

    #[test]
    fn cross_channel_content_delete_removes_from_global_registry() {
        // Regression test for #1700: agent_content_delete for a cross-channel agent
        // must remove the field from the global registry without corrupting other content.
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        // Start with a global record that already has ui:zoom set.
        let mut rec = global_user_agent("remote-1", "Remote");
        rec.data.content.push(DefContentBlob {
            content_type: "ui:zoom".into(),
            content: "1.4".into(),
        });
        def_store.upsert(&rec).unwrap();
        store.set_def_registry(def_store.clone());

        // Delete the zoom (reset-to-default path).
        store.agent_content_delete("remote-1", "ui:zoom").unwrap();

        // The zoom blob must be gone, other content intact.
        let after = def_store.get("remote-1").unwrap().unwrap();
        assert!(
            after.data.content.iter().all(|c| c.content_type != "ui:zoom"),
            "ui:zoom must be removed from global record"
        );
        assert!(
            after.data.content.iter().any(|c| c.content_type == "agentmd"),
            "agentmd content must be preserved"
        );

        // agent_content_get must return None now.
        assert!(
            store.agent_content_get("remote-1", "ui:zoom").unwrap().is_none(),
            "deleted zoom must not reappear"
        );
    }

    /// reagent P1 x2 on #3092: a bare template-launch row (`is_seeded = 0`,
    /// same shape as a genuine user agent — it never went through
    /// `agent_def_insert`) must never be mirrored into the global registry
    /// for the FIRST time by a routine content write, e.g. the `ui:zoom`
    /// pane setting. Before the definition flip this was structurally
    /// impossible (`agent_def_get` 404'd for a launch id, so
    /// `registry_def_upsert`'s own read failed and it returned early);
    /// once `agent_def_get` started resolving launch rows too, the same
    /// `is_seeded` check no longer excluded them, and every launch that
    /// ever had content/skills written on it would appear as a new,
    /// permanent "My Agents" entry in every other channel sharing the
    /// registry — one ghost per launch. `registry_def_refresh_if_mirrored`
    /// closes this without inventing a template-vs-launch distinction at
    /// all: it simply never CREATES a global record, only refreshes one
    /// that's already there — which a raw launch's never is.
    #[test]
    fn a_template_launchs_first_content_write_does_not_create_a_global_registry_entry() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        store.set_def_registry(def_store.clone());

        let mut tpl = local_def("tpl-1", "Coder");
        tpl.is_seeded = 1;
        store.agent_def_insert(&mut tpl).unwrap();
        // Sanity: seeded templates never mirror globally either.
        assert!(!def_store.exists("tpl-1"));

        let launch = crate::backend::storage::store::AgentInstance {
            instance_name: "Coder".to_string(),
            ..crate::backend::storage::agents::test_agent_instance("launch-1", "tpl-1", "", 1)
        };
        let canonical = store.instance_create(&launch).unwrap();
        assert_eq!(canonical.id, "launch-1", "sanity: a template launch creates its own row");

        // The routine write a real launch does all the time — e.g. the pane
        // recording its zoom level.
        store
            .agent_content_set(&crate::backend::storage::store::AgentContent {
                agent_id: "launch-1".to_string(),
                content_type: "ui:zoom".to_string(),
                content: "1.4".to_string(),
                updated_at: 2,
            })
            .unwrap();

        assert!(
            !def_store.exists("launch-1"),
            "a template launch's content write must never create a global registry entry",
        );
        // The feature itself still works — the write landed locally.
        let local = store.agent_content_get("launch-1", "ui:zoom").unwrap();
        assert_eq!(local.map(|c| c.content), Some("1.4".to_string()));
    }
}
