// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Keeps the files AgentMux writes for an agent out of the commits of the folder they are written into: the startup
//! files (below), the skill, command and settings files it makes, its own records, and a container agent's attachments.
//!
//! An agent's working folder can be a git repository, and the startup file AgentMux composes for it (`CLAUDE.md`
//! and the other harnesses' equivalents, or `.claude/AGENTMUX_MEMORY.md` beside a `CLAUDE.md` that is the
//! person's own) holds the agent's instructions and the memory it is given: it is not part of the project. So each
//! time AgentMux writes one of these files, it first adds the file's path to the repository's own
//! `.git/info/exclude`. That file is local to the clone: it is never committed or pushed, and it changes no tracked
//! file. A file the project already tracks stays tracked, as an exclude entry does not apply to it.
//!
//! The check is made at every write, so a folder that becomes a repository after the file was first written is
//! covered by the next launch. It looks for the repository from the folder upward, as git does, and understands a
//! linked worktree or a submodule (`.git` a file that points to the real git folder). It is best effort: a folder
//! that is no repository is left alone, and a failure to write the exclude is logged and never stops a launch.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// How far above the folder the repository is looked for.
const MOST_PARENTS: usize = 64;
const COMMENT: &str = "# AgentMux: the startup files it writes for an agent, kept out of commits";

/// Adds each of `names`, files AgentMux writes in `work_dir` (a path relative to it, with `/`), to the exclude list of
/// the git repository `work_dir` is in, if it is in one and the entry is not there yet.
pub fn keep_out_of_git(work_dir: &Path, names: &[&str]) {
    let Some((exclude, patterns)) = entries_for(work_dir, names) else {
        return;
    };
    if let Err(e) = add_patterns(&exclude, &patterns) {
        tracing::warn!(exclude = %exclude.display(), error = %e, "git_exclude: could not keep the startup file out of commits");
    }
}

/// Keeps what AgentMux records about itself in `work_dir` (the `.claude/.agentmux-*` files: its lists, its lock and its
/// copies of what it wrote) out of the repository's commits, under one pattern.
pub fn keep_own_files_out_of_git(work_dir: &Path) {
    let Some((exclude, mut patterns)) = entries_for(work_dir, &[".claude/.agentmux-"]) else {
        return;
    };
    patterns.iter_mut().for_each(|p| p.push('*'));
    if let Err(e) = add_patterns(&exclude, &patterns) {
        tracing::warn!(exclude = %exclude.display(), error = %e, "git_exclude: could not keep AgentMux's own files out of commits");
    }
}

/// Takes the entries for `names` off the exclude list again: the files are the person's now, and git shows them. Only
/// in a list AgentMux has added to.
pub fn show_to_git(work_dir: &Path, names: &[&str]) {
    let Some((exclude, patterns)) = entries_for(work_dir, names) else {
        return;
    };
    if let Err(e) = remove_patterns(&exclude, &patterns) {
        tracing::warn!(exclude = %exclude.display(), error = %e, "git_exclude: could not show the file to git again");
    }
}

/// The exclude list of the repository `work_dir` is in, and the line in it for each of `names`.
fn entries_for(work_dir: &Path, names: &[&str]) -> Option<(PathBuf, Vec<String>)> {
    // The folder as the filesystem names it: a link to a folder in a repository is searched from where it leads, not from
    // the link's own parents. Falls back to the path as given when it cannot be resolved.
    let resolved = fs::canonicalize(work_dir).unwrap_or_else(|_| work_dir.to_path_buf());
    let work_dir = resolved.as_path();
    let (root, exclude) = find_exclude(work_dir)?;
    let under_root = work_dir.strip_prefix(&root).ok()?;
    let patterns = names
        .iter()
        .map(|name| pattern_for(under_root, name))
        .collect();
    Some((exclude, patterns))
}

fn remove_patterns(exclude: &Path, patterns: &[String]) -> std::io::Result<()> {
    // Never through a link: the file is the repository's own.
    if !fs::symlink_metadata(exclude).is_ok_and(|m| m.is_file()) {
        return Ok(());
    }
    let existing = fs::read_to_string(exclude)?;
    if !existing.lines().any(|l| l == COMMENT) {
        return Ok(());
    }
    let kept: String = existing
        .split_inclusive('\n')
        .filter(|line| !patterns.iter().any(|p| line.trim_end() == p.as_str()))
        .collect();
    if kept == existing {
        return Ok(());
    }
    fs::write(exclude, kept)
}

/// The repository root above `work_dir` (or `work_dir` itself) and the path of its `info/exclude`.
fn find_exclude(work_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    for dir in work_dir.ancestors().take(MOST_PARENTS) {
        let dot_git = dir.join(".git");
        let meta = match fs::symlink_metadata(&dot_git) {
            Ok(m) => m,
            Err(_) => continue,
        };
        let git_dir = if meta.is_dir() {
            dot_git
        } else if meta.is_file() {
            git_dir_from_file(dir, &dot_git)?
        } else {
            return None;
        };
        return Some((
            dir.to_path_buf(),
            common_dir(&git_dir).join("info").join("exclude"),
        ));
    }
    None
}

/// The git folder a `.git` file (a linked worktree, a submodule) names with `gitdir: <path>`; a relative path is
/// relative to the folder that holds the file.
fn git_dir_from_file(dir: &Path, dot_git: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(dot_git).ok()?;
    let target = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    if target.is_empty() {
        return None;
    }
    Some(dir.join(target))
}

/// A linked worktree's git folder points to the main one with `commondir`, and `info/exclude` is read from there.
fn common_dir(git_dir: &Path) -> PathBuf {
    match fs::read_to_string(git_dir.join("commondir")) {
        Ok(text) if !text.trim().is_empty() => git_dir.join(text.trim()),
        _ => git_dir.to_path_buf(),
    }
}

/// The exclude line for `name` in the folder `under_root` (the folder's path below the repository root): anchored at the
/// root with a leading `/`, and with the characters git reads as a pattern escaped.
fn pattern_for(under_root: &Path, name: &str) -> String {
    let mut parts: Vec<String> = under_root
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts.extend(
        name.split('/')
            .filter(|p| !p.is_empty())
            .map(str::to_string),
    );
    format!("/{}", escape(&parts.join("/")))
}

fn escape(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if matches!(c, '\\' | '*' | '?' | '[') {
            out.push('\\');
        }
        out.push(c);
    }
    if out.ends_with(' ') {
        out.insert(out.len() - 1, '\\');
    }
    out
}

fn add_patterns(exclude: &Path, patterns: &[String]) -> std::io::Result<()> {
    // Never through a link: the file is the repository's own.
    if let Ok(m) = fs::symlink_metadata(exclude) {
        if !m.is_file() {
            return Ok(());
        }
    }
    let existing = fs::read_to_string(exclude).unwrap_or_default();
    let missing: Vec<&String> = patterns
        .iter()
        .filter(|p| !existing.lines().any(|l| l.trim_end() == p.as_str()))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    if let Some(parent) = exclude.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut add = String::new();
    if !existing.is_empty() && !existing.ends_with('\n') {
        add.push('\n');
    }
    if !existing.lines().any(|l| l == COMMENT) {
        add.push_str(COMMENT);
        add.push('\n');
    }
    for p in missing {
        add.push_str(p);
        add.push('\n');
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(exclude)?
        .write_all(add.as_bytes())
}

#[cfg(test)]
#[path = "git_exclude_tests.rs"]
mod tests;
