// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The record of the skill files AgentMux wrote into a working directory, so it replaces and removes only its
//! own.

/// Hidden manifest (relative to the agent working directory) tracking which
/// skill-derived paths (`.claude/commands/*.md`, `.claude/skills/*/SKILL.md`)
/// AgentMux itself wrote on the last materialization, so a subsequent one
/// can delete ones that are no longer current without touching any
/// user-authored `.claude/commands`/`.claude/skills` content.
pub const MANAGED_SKILL_FILES_MANIFEST: &str = ".claude/.agentmux-managed-skill-files.json";

/// Compute the subset of `filenames` that are skill-derived managed paths
/// (the ones tracked in [`MANAGED_SKILL_FILES_MANIFEST`]) — everything else
/// (`CLAUDE.md`, `.mcp.json`, `.claude/settings.json`, ...) is always fully
/// regenerated at a fixed path every launch, so it has no staleness problem
/// to track.
pub fn managed_skill_file_paths<'a>(
    filenames: impl Iterator<Item = &'a str>,
) -> std::collections::BTreeSet<String> {
    filenames.filter(|f| is_skill_path(f)).map(|f| f.to_string()).collect()
}

fn is_skill_path(path: &str) -> bool {
    path.starts_with(".claude/commands/") || path.starts_with(".claude/skills/")
}

fn is_skill_md(path: &str) -> bool {
    path.starts_with(".claude/skills/") && path.ends_with("/SKILL.md")
}

/// What the last materialization recorded as its own; empty when there is no readable manifest.
fn read_managed_skill_file_manifest(base_path: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(base_path.join(MANAGED_SKILL_FILES_MANIFEST))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// The skill files of `files` (path and text) AgentMux may write: those on the manifest of what it wrote last,
/// those with nothing there, and a skill's `SKILL.md` that already reads exactly as it would write it (the manifest
/// was lost). Any other is the person's own: it is neither replaced nor listed, so
/// [`cleanup_stale_managed_skill_files`] never deletes it. Call before writing, and record only what this returns.
/// (A command file is never taken back by its text: it is the skill's raw text, so a person's own command that was
/// copied into a skill reads the same.)
pub fn writable_skill_file_paths<'a>(
    base_path: &std::path::Path,
    files: impl Iterator<Item = (&'a str, &'a str)>,
) -> std::collections::BTreeSet<String> {
    let listed = read_managed_skill_file_manifest(base_path);
    files
        .filter(|(path, _)| is_skill_path(path))
        .filter(|(path, text)| {
            let there = base_path.join(path);
            listed.iter().any(|l| l == path)
                || match std::fs::symlink_metadata(&there) {
                    Err(_) => true,
                    Ok(meta) => {
                        is_skill_md(path) && meta.is_file() && std::fs::read_to_string(&there).is_ok_and(|now| now == *text)
                    }
                }
        })
        .map(|(path, _)| path.to_string())
        .collect()
}

/// Delete skill-derived files a PREVIOUS materialization wrote (per the
/// on-disk manifest) but that are no longer part of `new_managed_paths` --
/// e.g. a skill's format switched between `"prompt"`/`"agent-skill"`, or it
/// was renamed/removed. Without this, the stale file stays on disk and
/// Claude keeps treating it as active alongside the newly selected format
/// (reagent P1 + Codex P1/P2, PR #2322).
///
/// MUST be called before writing the new files (so a deletion never races a
/// write to the same path); callers must call
/// [`write_managed_skill_file_manifest`] after writing to record the new
/// set for the next materialization. Best-effort: any individual read/parse
/// failure is treated as "no prior manifest" (nothing to clean up yet)
/// rather than propagated, since a missing/corrupt manifest must never
/// block the write that follows.
///
/// Every path is resolved through [`crate::backend::base::safe_join_within_base`]
/// before deletion — defense in depth against a manifest path that somehow
/// escapes the working directory (e.g. a future bypass of trigger
/// sanitization upstream, or manual tampering with the manifest file
/// itself); such a path is skipped with a warning, never followed.
pub fn cleanup_stale_managed_skill_files(
    base_path: &std::path::Path,
    new_managed_paths: &std::collections::BTreeSet<String>,
) {
    let old_paths = read_managed_skill_file_manifest(base_path);
    let Ok(wd) = crate::backend::workdir_fs::Workdir::open(base_path) else {
        return;
    };
    for old in &old_paths {
        if new_managed_paths.contains(old) {
            continue;
        }
        // Through the workdir: a manifest path outside it, or under a
        // `.claude` that links out of it, is refused, never deleted.
        match wd.remove_file(old) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                tracing::warn!(
                    work_dir = %base_path.display(),
                    path = %old,
                    error = %e,
                    "cleanup_stale_managed_skill_files: refusing to delete a manifest path outside the working directory"
                );
                continue;
            }
            _ => {}
        }
        // Agent Skills format nests under .claude/skills/<slug>/ -- clean up
        // the now-empty slug directory too (no-op/fails silently if
        // anything else still lives there, e.g. a future scripts/ dir).
        if let Some(parent) = std::path::Path::new(old).parent().and_then(|p| p.to_str()).filter(|p| !p.is_empty()) {
            let _ = wd.remove_dir(parent);
        }
    }
}

/// Record `new_managed_paths` as the manifest for the NEXT call to
/// [`cleanup_stale_managed_skill_files`]. Best-effort: a write failure is
/// logged, not propagated — losing this write only means the next
/// materialization's stale-file cleanup is skipped once, not a correctness
/// issue for the current one.
pub fn write_managed_skill_file_manifest(
    base_path: &std::path::Path,
    new_managed_paths: &std::collections::BTreeSet<String>,
) {
    if let Ok(manifest_json) = serde_json::to_string(new_managed_paths) {
        let written = crate::backend::workdir_fs::Workdir::open(base_path)
            .and_then(|wd| wd.write(MANAGED_SKILL_FILES_MANIFEST, manifest_json.as_bytes(), false));
        if let Err(e) = written {
            tracing::warn!(
                work_dir = %base_path.display(),
                error = %e,
                "write_managed_skill_file_manifest: failed to write manifest; \
                 stale file cleanup may be skipped on the next materialization"
            );
        }
    }
}
