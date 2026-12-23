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
    /// Settings files of one such home, by the start of their name: copies of the account's, which may have a key written in.
    settings: Option<&'static str>,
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
    // Hermes: an agent's `config.yaml` starts as a copy of the account's, which may hold `model.api_key` itself.
    let settings = (provider.id == "hermes").then_some("config.yaml");
    Kept { paths, homes, sign_in, settings }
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
            let Some(start) = kept.settings else { continue };
            for file in std::fs::read_dir(agent.path())? {
                let file = file?;
                if file.file_name().to_string_lossy().starts_with(start) && file.file_type().is_ok_and(|t| t.is_file()) {
                    let path = file.path();
                    match drop_written_keys(&path) {
                        Ok(dropped) => removed_any |= dropped,
                        Err(e) => failures.note(&path, Err(e)),
                    }
                }
            }
        }
    }
    match failures.0 {
        Some(e) => Err(e),
        None => Ok(Removal { kept: Some(join(dir, present[0])), removed_any }),
    }
}

/// What follows each `api_key` in `text`, past a closing quote and blanks: a `:` there makes it a key.
fn after_api_key(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("api_key").map(move |(at, name)| text[at + name.len()..].trim_start_matches(['"', '\'']).trim_start())
}

/// The column a line's text starts in.
fn column(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// `text` with every key written into an `api_key` blanked and every commented-out one dropped (a `${NAME}` reference
/// stays), and whether anything changed. `None` when one is written in a way a line can't be edited for (a map, a block,
/// an anchor, a quoted name, a value on the lines below), so the file must go.
fn without_written_keys(text: &str) -> Option<(String, bool)> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    for (i, line) in lines.iter().enumerate() {
        let body = line.trim_end_matches(['\r', '\n']);
        let entry = body.trim_start();
        let entry = entry.strip_prefix("- ").unwrap_or(entry).trim_start();
        let comment = entry.starts_with('#');
        // The key `api_key` itself, bare or quoted: `api_key_env` names a variable and holds no key.
        let Some(rest) = after_api_key(entry).find(|rest| rest.starts_with(':')) else {
            // The name with nothing after it: its value may be written elsewhere.
            if !comment && after_api_key(entry).any(|rest| rest.is_empty()) {
                return None;
            }
            out.push_str(line);
            continue;
        };
        let value = rest[1..].trim();
        let bare = value.trim_start_matches(['"', '\'']);
        let unset = matches!(value, "" | "\"\"" | "''");
        let mut below = lines[i + 1..].iter().map(|l| l.trim_end_matches(['\r', '\n'])).filter(|l| !l.trim().is_empty());
        if comment {
            // A commented key with its value on a commented line below can't be told from any other comment.
            if unset && below.next().is_some_and(|l| l.trim_start().starts_with('#')) {
                return None;
            }
            if unset || bare.starts_with('$') {
                out.push_str(line);
            } else {
                changed = true;
            }
            continue;
        }
        // Only a bare `api_key` at the start of its line is edited.
        if !entry.strip_prefix("api_key").is_some_and(|after| after.trim_start().starts_with(':')) {
            return None;
        }
        // A value that starts, or goes on, on the lines below.
        let key_column = body.len() - entry.len();
        let next = below.find(|l| !l.trim_start().starts_with('#'));
        if next.is_some_and(|l| column(l) > key_column || (column(l) == key_column && l.trim_start().starts_with("- "))) {
            return None;
        }
        if unset || bare.starts_with('$') {
            out.push_str(line);
        } else if bare.is_empty() || value.starts_with(['|', '>', '{', '[', '&', '*']) {
            return None;
        } else {
            let key_end = key_column + entry.find(':')? + 1;
            out.push_str(&body[..key_end]);
            out.push_str(" \"\"");
            out.push_str(&line[body.len()..]);
            changed = true;
        }
    }
    Some((out, changed))
}

/// Blank the written keys of the settings file at `path`, or remove it when that can't be done. Whether anything changed.
fn drop_written_keys(path: &Path) -> std::io::Result<bool> {
    let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
    match without_written_keys(&text) {
        Some((_, false)) => Ok(false),
        Some((new, true)) => std::fs::write(path, new).map(|()| true),
        None => std::fs::remove_file(path).map(|()| true),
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
            let result = remove_except(&path, &rel, present, failures, removed_any);
            failures.note(&path, result);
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
