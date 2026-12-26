// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Earlier edits to a built-in entry, moved into a workspace rule
//! (`docs/specs/SPEC_FACTORY_RULES_2026_12_24.md` section 6.4). AgentMux's rules are not edited, so what someone had
//! changed becomes an ordinary Global Memory entry that stays on this computer, and the built-in entry goes back to the
//! shipped text. The whole edited text stays in that entry's history.

use std::collections::HashSet;
use std::sync::Arc;

use super::{shipped_bundle, SeedEntry, SeedManifest, SEEDED_SOURCE, WRITTEN_BY};
use crate::backend::audience::Audience;
use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::storage::bundles::Bundle;
use crate::backend::storage::store::Store;
use crate::backend::storage::StoreError;

/// The window's own writer name: the person's edit.
const PERSON: &str = "armory-ui";
/// What every built-in entry's name starts with.
const BUILT_IN_PREFIX: &str = "AgentMux Operator Config: ";
/// The most of a removed line that is quoted to say which it was.
const REMOVED_QUOTE_CHARS: usize = 60;

/// Move every edited built-in entry. One that can't be moved is left as it is and tried again at the next start.
pub(super) fn move_them(store: &Arc<Store>, manifest: &SeedManifest) {
    for entry in &manifest.entries {
        if let Err(e) = move_one(store, entry, manifest.version) {
            tracing::warn!(id = %entry.id, error = %e, "operator config: an edited built-in entry was not moved");
        }
    }
}

fn move_one(store: &Arc<Store>, entry: &SeedEntry, manifest_version: u32) -> Result<(), StoreError> {
    let Some(row) = store.bundle_get(&entry.id)?.filter(|b| b.is_system) else { return Ok(()) };
    let versions = store.bundle_version_list(&entry.id)?;
    let Some(latest) = versions.first().filter(|v| v.written_by != WRITTEN_BY) else { return Ok(()) };
    // What AgentMux last wrote; the list has no text, so the version is read.
    let seeded = match versions.iter().find(|v| v.written_by == WRITTEN_BY) {
        Some(v) => store.bundle_version_get(&v.id)?.map(|v| v.instructions),
        None => None,
    };
    let before = seeded.as_deref().unwrap_or(&entry.instructions);

    // Everyone who wrote it since AgentMux did: any of them may have written the lines that move.
    let writers: Vec<&str> = versions.iter().map(|v| v.written_by.as_str()).take_while(|w| *w != WRITTEN_BY).collect();
    if let Some(changes) = changes_of(entry, before, &row.instructions, &writers) {
        keep(store, entry, &changes, &latest.written_by)?;
    }
    // Only after the changes are kept.
    let source_detail = format!(r#"{{"manifest_version":{manifest_version}}}"#);
    let shipped = shipped_bundle(entry, agentmux_common::time::now_ms());
    store.bundle_upsert_system_with_version(&shipped, WRITTEN_BY, SEEDED_SOURCE, &source_detail)?;
    Ok(())
}

/// The workspace rule's text for what `now` changed in `before`, or `None` when no line differs.
fn changes_of(entry: &SeedEntry, before: &str, now: &str, writers: &[&str]) -> Option<String> {
    let lines = |text: &'_ str| -> Vec<String> {
        text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
    };
    let (before, now) = (lines(before), lines(now));
    let had: HashSet<&String> = before.iter().collect();
    let has: HashSet<&String> = now.iter().collect();
    let added: Vec<&str> = now.iter().filter(|l| !had.contains(l)).map(String::as_str).collect();
    let removed: Vec<String> = before
        .iter()
        .filter(|l| !has.contains(l))
        .map(|l| match l.char_indices().nth(REMOVED_QUOTE_CHARS) {
            Some((end, _)) => format!("\"{}...\"", &l[..end]),
            None => format!("\"{l}\""),
        })
        .collect();
    if added.is_empty() && removed.is_empty() {
        return None;
    }

    let mut text = format!(
        "Changed here in the built-in entry \"{}\". AgentMux rules can't be edited, so this is a workspace rule now: \
         where it contradicts an AgentMux rule, the AgentMux rule holds.",
        entry.name
    );
    if matches!(entry.audience(), Some(Audience::NativeOnly(..))) {
        text.push_str(" The entry was for agents that run on this computer.");
    }
    let mut others: Vec<String> = Vec::new();
    for name in writers.iter().filter(|w| **w != PERSON).map(|w| quote_in_system_note(w)) {
        if !others.contains(&name) {
            others.push(name);
        }
    }
    if !others.is_empty() {
        let changed = if writers.contains(&PERSON) { "Also changed" } else { "Changed" };
        text.push_str(&format!(" {changed} by {}, not by the operator.", others.join(", ")));
    }
    if !added.is_empty() {
        text.push_str(&format!("\n\n{}", added.join("\n")));
    }
    if !removed.is_empty() {
        text.push_str(&format!("\n\nBuilt-in lines that had been removed apply again: {}.", removed.join("; ")));
    }
    Some(text)
}

/// Add `changes` to the entry's workspace rule, making it when there is none. It stays on this computer, as the
/// built-in entry's edits did.
fn keep(store: &Arc<Store>, entry: &SeedEntry, changes: &str, writer: &str) -> Result<(), StoreError> {
    let id = format!("moved-{}", entry.id);
    let now = agentmux_common::time::now_ms();
    let kept = store.bundle_get(&id)?;
    let instructions = match &kept {
        Some(kept) if kept.instructions.contains(changes) && kept.is_global => return Ok(()),
        Some(kept) => format!("{}\n\n{changes}", kept.instructions),
        None => changes.to_string(),
    };
    let last = store.bundle_list_global()?.iter().map(|b| b.sort_order).max().unwrap_or(0);
    // The entry's own words first: a tile shows only the start of a name.
    let own = entry.name.strip_prefix(BUILT_IN_PREFIX).unwrap_or(&entry.name);
    let bundle = Bundle {
        id: id.clone(),
        name: format!("{own}: moved changes"),
        instructions,
        is_system: false,
        is_global: true,
        sort_order: kept.as_ref().map_or(last + 1, |k| k.sort_order),
        created_at: kept.as_ref().map_or(now, |k| k.created_at),
        updated_at: now,
        ..shipped_bundle(entry, now)
    };
    store.bundle_scope_set(&id, "machine")?;
    store.bundle_upsert_with_version(&bundle, writer, "", "moved", "{}")?;
    Ok(())
}

#[cfg(test)]
#[path = "moved_edits_tests.rs"]
mod tests;
