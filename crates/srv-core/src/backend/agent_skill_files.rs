// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's bound skills, written to its working directory every time its controller starts.
//!
//! `agent.open` and the window's launch write the whole config set (startup file, `.mcp.json`, skill
//! files) when an agent is created. A controller that comes back later (a restart of AgentMux, an
//! upgrade, a resume of a parked agent, a pane that was only reattached) starts from the block as it
//! was, so a skill bound, or made to reach every agent, after that first launch never reached the
//! agent's files until it was launched fresh. Only the skill files are refreshed here: `.mcp.json`
//! carries the agent's keys, which a resume must not rewrite, and srv renews the startup file of an agent that isn't
//! Claude at the same moment (`startup_file_at_start.rs`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::backend::agent_config::{
    build_config_files, cleanup_stale_managed_skill_files, managed_skill_file_paths, write_managed_skill_file_manifest,
    MANAGED_SKILL_FILES_MANIFEST,
};
use crate::backend::git_exclude::{keep_out_of_git, keep_own_files_out_of_git};
use crate::backend::obj::{meta_get_string, MetaMapType};
use crate::backend::storage::store::Store;

const PROJECT_SETTINGS: &str = ".claude/settings.json";

/// The folder's lock. Each agent that starts in a folder reads the list of AgentMux's files there and writes it again, so
/// two at once would leave one's files out of it: never updated again, nor removed.
fn lock_folder(base_path: &Path) -> MutexGuard<'static, ()> {
    static LOCKS: Mutex<BTreeMap<PathBuf, &'static Mutex<()>>> = Mutex::new(BTreeMap::new());
    let folder = std::fs::canonicalize(base_path).unwrap_or_else(|_| base_path.to_path_buf());
    // One small lock per folder, kept for the life of the process.
    let lock: &'static Mutex<()> = LOCKS.lock().unwrap_or_else(PoisonError::into_inner).entry(folder).or_insert_with(|| Box::leak(Box::new(Mutex::new(()))));
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The skill files of one materialization in a working directory. A file that was there and is not AgentMux's is the
/// project's own skill or command of that name: it is never written, nor recorded as AgentMux's, which would delete it
/// once the skill is no longer bound.
pub struct SkillFiles {
    ours: BTreeSet<String>,
    theirs: BTreeSet<String>,
    /// The folder's Claude settings, if written, are AgentMux's making: there were none, or they read as these will.
    settings_ours: bool,
    /// Held until the files are recorded, or the materialization is given up.
    _folder: MutexGuard<'static, ()>,
}

impl SkillFiles {
    /// Removes what AgentMux wrote before and is not in `files` (path and content), then tells the rest apart. Call before
    /// writing any of them.
    pub fn prepare<'a>(base_path: &Path, files: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
        let folder = lock_folder(base_path);
        let files: HashMap<&str, &str> = files.collect();
        let wanted = managed_skill_file_paths(files.keys().copied());
        let before: BTreeSet<String> = std::fs::read_to_string(base_path.join(MANAGED_SKILL_FILES_MANIFEST))
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        cleanup_stale_managed_skill_files(base_path, &wanted);
        let settings_ours = files.get(PROJECT_SETTINGS).is_some_and(|content| {
            std::fs::read_to_string(base_path.join(PROJECT_SETTINGS))
                .map_or_else(|e| e.kind() == std::io::ErrorKind::NotFound, |now| now == *content)
        });
        // A skill's `SKILL.md` that reads exactly as it would be written is AgentMux's, from a launch whose manifest was
        // lost. Never a command file: it is the skill's raw text, so a person's own command that was copied into a skill
        // reads the same. Only a regular file is read: a link would be followed, and a pipe waited on.
        let is_theirs = |path: &str| {
            let at = base_path.join(path);
            let Ok(there) = at.symlink_metadata() else {
                return false;
            };
            let taken_back = path.starts_with(".claude/skills/")
                && path.ends_with("/SKILL.md")
                && there.is_file()
                && std::fs::read_to_string(&at).is_ok_and(|now| Some(now.as_str()) == files.get(path).copied());
            !before.contains(path) && !taken_back
        };
        let found: BTreeSet<&str> = wanted.iter().map(String::as_str).filter(|p| is_theirs(p)).collect();
        // Nothing is added to a skill folder of the project's.
        let folders: BTreeSet<&str> = found.iter().filter_map(|p| p.strip_suffix("SKILL.md")).filter(|f| f.starts_with(".claude/skills/")).collect();
        let (theirs, ours): (BTreeSet<String>, BTreeSet<String>) =
            wanted.iter().cloned().partition(|p| found.contains(p.as_str()) || folders.iter().any(|f| p.starts_with(f)));
        for path in &theirs {
            tracing::info!(work_dir = %base_path.display(), %path, "skill files: the project has its own file of that name; it is left as it is");
        }
        Self { ours, theirs, settings_ours, _folder: folder }
    }

    /// Whether `path` may be written: every file but the project's own skills.
    pub fn may_write(&self, path: &str) -> bool {
        !self.theirs.contains(path)
    }

    /// Records what is AgentMux's, for the next launch, and keeps it out of the folder's commits.
    /// Call after writing. A file that could not be written is not there and not recorded: one a person puts there later is
    /// theirs. It ends the materialization: the folder's next one may begin.
    pub fn record(self, base_path: &Path) {
        let there: BTreeSet<String> = self.ours.iter().filter(|p| base_path.join(p).symlink_metadata().is_ok()).cloned().collect();
        write_managed_skill_file_manifest(base_path, &there);
        let mut made: BTreeSet<&str> = there.iter().map(String::as_str).collect();
        if self.settings_ours && base_path.join(PROJECT_SETTINGS).is_file() {
            made.insert(PROJECT_SETTINGS);
        }
        keep_out_of_git(base_path, &made.into_iter().collect::<Vec<_>>());
        keep_own_files_out_of_git(base_path);
    }
}

/// Write the skill files the agent of a block with this `meta` is bound to, and remove the ones AgentMux
/// wrote earlier that it is no longer bound to. Best-effort: a block that is not an agent's, or whose
/// working directory is gone, is left alone, and a failure is logged, never raised: an agent must start.
/// Returns how many skill files it wrote.
pub fn refresh_for_block(meta: &MetaMapType, mstore: &Store, id_store: &Store, identity_store: &Store) -> usize {
    let uid = crate::backend::mcp_config_file::agent_of(meta);
    let raw_dir = meta_get_string(meta, "cmd:cwd", "");
    if uid.is_empty() || raw_dir.is_empty() {
        return 0;
    }
    // `agent.open` stores a default folder as `~/.agentmux/agents/<slug>`, unexpanded.
    let expanded = crate::backend::base::expand_home_dir_safe(&raw_dir);
    let work_dir = expanded.to_string_lossy().into_owned();
    let base_path = expanded.as_path();
    if !base_path.is_dir() {
        return 0;
    }
    let Some(agent) = mstore.agent_def_get(&uid).ok().flatten() else {
        return 0;
    };
    let slug = if agent.slug.is_empty() { agent.id.clone() } else { agent.slug.clone() };
    let skills = mstore.effective_skills(identity_store, id_store, &agent.id);
    // The same Omarchy shared skills `agent.open` wrote, or the next start would remove them as no longer bound.
    let skills = crate::backend::omarchy::with_shared_skills(
        &crate::backend::omarchy::Roots::here(),
        skills,
        &agent.id,
        !agent.runtime().is_container(),
    );
    // The same files `agent.open` would write for these skills; only the skill-derived ones are kept.
    // The name the pane was launched under fills `{{AGENT}}` in a skill, as it did when the files were first written.
    let launched_name = meta_get_string(meta, "agentName", "");
    let name = if launched_name.is_empty() { agent.name.as_str() } else { launched_name.as_str() };
    let mut all = build_config_files(&HashMap::new(), &skills, name, &agent.id, &slug, &work_dir, &agent.provider);
    all.extend(crate::backend::computer_use_skill::sibling_files(&skills, identity_store));
    let wanted = managed_skill_file_paths(all.iter().map(|f| f.filename.as_str()));
    let files: Vec<_> = all.iter().filter(|f| wanted.contains(&f.filename)).collect();

    // A host agent in a folder a container agent can write is given its skills from outside the folder: nothing here
    // is written into it.
    if crate::backend::mcp_folder_rule::folder_of(meta).is_some() {
        let given = files.iter().map(|f| (f.filename.as_str(), f.content.as_str()));
        if let Err(e) = crate::backend::host_agent_files::refresh_skills(&work_dir, &uid, given) {
            tracing::warn!(agent_id = %agent.id, error = %e, "skill files: could not refresh the skills kept outside the folder");
        }
        return 0;
    }
    let Ok(wd) = crate::backend::workdir_fs::Workdir::open(base_path) else {
        tracing::warn!(agent_id = %agent.id, work_dir = %work_dir, "skill files: could not open the working directory");
        return 0;
    };
    let skill_files = SkillFiles::prepare(base_path, files.iter().map(|f| (f.filename.as_str(), f.content.as_str())));
    let mut written = 0;
    for file in files.into_iter().filter(|f| skill_files.may_write(&f.filename)) {
        // Untouched when it already reads the same: the file is read by a CLI that may be about to start.
        if std::fs::read_to_string(base_path.join(&file.filename)).is_ok_and(|now| now == file.content) {
            continue;
        }
        match wd.write(&file.filename, file.content.as_bytes(), false) {
            Ok(_) => written += 1,
            Err(e) => tracing::warn!(agent_id = %agent.id, path = %file.filename, error = %e, "skill files: could not write"),
        }
    }
    skill_files.record(base_path);
    if written > 0 {
        tracing::info!(agent_id = %agent.id, written, "skill files: refreshed for a controller start");
    }
    written
}

#[cfg(test)]
#[path = "agent_skill_files_tests.rs"]
mod tests;
