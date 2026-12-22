// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an account's config folder holds besides its sign-in: the agents' conversations and, for some harnesses,
//! what the agent learned. Deleting an account (or merging two logins) removes the login and leaves these.
//!
//! The list names what to keep, not what to remove, so a file nobody listed goes, as a credential file must.

use std::path::{Path, PathBuf};

use crate::backend::providers::ProviderConfig;

/// The paths kept under a provider's config folder, `/` between parts.
pub(super) struct Kept {
    paths: Vec<&'static str>,
    /// Kept folders with one home per agent in them, whose own copy of the sign-in goes like the account's.
    homes: &'static [&'static str],
    /// The sign-in files inside one such home.
    sign_in: &'static [&'static str],
}

/// What a delete keeps for `provider`: its history folder (`history_native_subdir`), and for a harness with none,
/// where that harness keeps its sessions under the folder AgentMux moves it to.
pub(super) fn kept_for(provider: &ProviderConfig) -> Kept {
    let (paths, homes, sign_in): (&[&str], &[&str], &[&str]) = match provider.id {
        "grok" | "pi" | "dsh" => (&["sessions"], &[], &[]),
        "opencode" => (
            &["opencode/opencode.db", "opencode/opencode.db-wal", "opencode/opencode.db-shm", "opencode/storage", "opencode/snapshot"],
            &[],
            &[],
        ),
        // `profiles/<agent>` is each agent's own home (`hermes_home`); `agents/<agent>` is where an earlier build put it.
        "hermes" => (
            &["memories", "skills", "sessions", "state.db", "state.db-wal", "state.db-shm", "profiles", "agents"],
            &["profiles", "agents"],
            &["auth.json", ".env"],
        ),
        "copilot" => (&["session-state", "session-store.db", "session-store.db-wal", "session-store.db-shm"], &[], &[]),
        // `agents/<agent>` is the home of an agent that runs on an API key (`agy_home`).
        "agy" => (
            &["antigravity-cli/brain", "antigravity-cli/conversations", "antigravity/brain", "antigravity/conversations", "antigravity/knowledge", "agents"],
            &["agents"],
            &["antigravity-cli/antigravity-oauth-token"],
        ),
        _ => (&[], &[], &[]),
    };
    let mut paths = paths.to_vec();
    paths.extend(provider.history_native_subdir);
    Kept { paths, homes, sign_in }
}

fn join(dir: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(dir.to_path_buf(), |p, part| p.join(part))
}

/// Whether `rel` holds something of its own under `dir`: a file, or a folder that is not empty, reached through real
/// folders only. A link (a symlink, or a Windows junction, as an older build's redirect of the history to a shared
/// folder) holds nothing itself.
fn holds_something(dir: &Path, rel: &str) -> bool {
    let mut at = dir.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for (i, part) in parts.iter().enumerate() {
        at.push(part);
        let Ok(meta) = std::fs::symlink_metadata(&at) else {
            return false;
        };
        let last = i + 1 == parts.len();
        if meta.file_type().is_symlink() || (!last && !meta.is_dir()) {
            return false;
        }
        if last && meta.is_dir() {
            return std::fs::read_dir(&at).is_ok_and(|mut it| it.next().is_some());
        }
    }
    true
}

/// The first failure of a run that goes on after one, so one locked file doesn't leave the rest behind.
#[derive(Default)]
struct Failures(Option<std::io::Error>);

impl Failures {
    fn note(&mut self, path: &Path, result: std::io::Result<()>) {
        if let Err(e) = result {
            if e.kind() != std::io::ErrorKind::NotFound && self.0.is_none() {
                self.0 = Some(std::io::Error::new(e.kind(), format!("{}: {e}", path.display())));
            }
        }
    }
}

/// A file or a link: `remove_file` for files and Unix links, `remove_dir` for Windows directory links and junctions.
fn remove_any(path: &Path, is_real_dir: bool) -> std::io::Result<()> {
    if is_real_dir {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))
    }
}

/// What a removal did.
pub(super) struct Removal {
    /// The first kept path, or `None` when there was nothing to keep and the whole folder went.
    pub kept: Option<PathBuf>,
    /// Whether anything was deleted: a second run over the same folder deletes nothing.
    pub removed_any: bool,
}

/// Remove `dir` except what `kept` names that holds something.
pub(super) fn remove_keeping(dir: &Path, kept: Option<&Kept>) -> std::io::Result<Removal> {
    let present: Vec<&str> = kept.map(|k| k.paths.iter().copied().filter(|p| holds_something(dir, p)).collect()).unwrap_or_default();
    let (Some(kept), false) = (kept, present.is_empty()) else {
        std::fs::remove_dir_all(dir)?;
        return Ok(Removal { kept: None, removed_any: true });
    };
    let mut failures = Failures::default();
    let mut removed_any = false;
    remove_except(dir, "", &present, &mut failures, &mut removed_any)?;
    for home in kept.homes.iter().filter(|h| present.contains(h)) {
        for agent in std::fs::read_dir(join(dir, home))? {
            let agent = agent?;
            if !agent.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            for file in kept.sign_in {
                let path = join(&agent.path(), file);
                if std::fs::symlink_metadata(&path).is_ok() {
                    removed_any = true;
                    failures.note(&path, remove_any(&path, false));
                }
            }
        }
    }
    match failures.0 {
        Some(e) => Err(e),
        None => Ok(Removal { kept: Some(join(dir, present[0])), removed_any }),
    }
}

/// Remove every entry of `dir` (at `at` under the account folder) that is neither kept nor on the way to a kept one.
fn remove_except(dir: &Path, at: &str, present: &[&str], failures: &mut Failures, removed_any: &mut bool) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if at.is_empty() { name } else { format!("{at}/{name}") };
        if present.contains(&rel.as_str()) {
            continue;
        }
        let is_real_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        let on_the_way = present.iter().any(|p| p.strip_prefix(rel.as_str()).is_some_and(|rest| rest.starts_with('/')));
        if on_the_way && is_real_dir {
            failures.note(&path, remove_except(&path, &rel, present, failures, removed_any));
        } else {
            *removed_any = true;
            failures.note(&path, remove_any(&path, is_real_dir));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "kept_data_tests.rs"]
mod tests;
