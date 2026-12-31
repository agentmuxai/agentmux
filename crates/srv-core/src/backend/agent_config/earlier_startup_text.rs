// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Takes text AgentMux composed earlier out of an agent's folder. An agent on a limited provider is to find only what
//! it is given now, and it can search its folder. What may hold a person's words is saved first (`replaced_files_dir`).

use std::io;
use std::path::Path;

use super::edited_startup_file::{back_up, find_edit, holds_as_written, holds_what_it_records, keep_copy, managed_file, their_words, Found};
use super::managed_skill_files::WRITTEN_FILES;
use super::{AGENTMUX_MEMORY_FILENAME, CLAUDE_MD_MANAGED_MARKER, CLAUDE_MD_PRE_ADOPT_BACKUP, STARTUP_INSTRUCTIONS_MANAGED_MARKER};
use crate::backend::confined_read::read_regular_file;
use crate::backend::git_exclude::{keep_out_of_git, show_to_git};
use crate::backend::workdir_fs::Workdir;

fn save_first(base_path: &Path, filename: &str, content: &str) -> io::Result<()> {
    if back_up(base_path, filename, content) {
        return Ok(());
    }
    Err(io::Error::other("it could not be saved first"))
}

/// The first line of `text` that is a marker of ours and nothing else: which marker, and where.
fn first_marker(text: &str) -> Option<(&'static str, usize)> {
    let line_of = |marker: &'static str| {
        let alone = |at: &usize| (*at == 0 || text[..*at].ends_with('\n')) && matches!(text[at + marker.len()..].chars().next(), None | Some('\n'));
        text.match_indices(marker).map(|(at, _)| at).find(alone).map(|at| (marker, at))
    };
    [CLAUDE_MD_MANAGED_MARKER, STARTUP_INSTRUCTIONS_MANAGED_MARKER].into_iter().filter_map(line_of).min_by_key(|(_, at)| *at)
}

/// Leaves only `body` in the startup file `filename`, or nothing (`None`: it is no longer written), with the lines a
/// person put there where they can be told. A file without AgentMux's marker is a person's and stays.
pub fn replace_earlier_text(base_path: &Path, filename: &str, body: Option<&str>) -> io::Result<()> {
    let wd = Workdir::open(base_path)?;
    let existing = match read_regular_file(&wd.resolve(filename)?) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        read => read?,
    };
    let plain = existing.replace("\r\n", "\n");
    let text = plain.trim_start_matches('\u{feff}');
    let Some((marker, at)) = first_marker(text) else { return Ok(()) };
    // Up to the next marker: what follows that one is ours too, and older.
    let rest = &text[at..];
    let next = first_marker(&rest[marker.len()..]).map(|(_, next)| marker.len() + next);
    let ours = &rest[..next.unwrap_or(rest.len())];
    if at == 0 && next.is_none() && body.is_some_and(|body| holds_as_written(marker, ours, body)) {
        return Ok(());
    }
    // A text that is known to be ours and is only written anew needs no copy: each changed rule would leave one more.
    if body.is_none() || at > 0 || next.is_some() || !holds_what_it_records(marker, ours) {
        save_first(base_path, filename, &existing)?;
    }
    let below = match find_edit(base_path, &wd, marker, filename, ours) {
        Found::Lines(lines) => lines,
        // No edit, or nothing to tell their lines by: they are in the saved copy.
        Found::Ours | Found::Whole(_) | Found::Leave => String::new(),
    };
    let theirs = their_words(&text[..at], &below);
    let Some(body) = body else {
        if theirs.is_empty() {
            return wd.remove_file(filename);
        }
        show_to_git(base_path, &[filename]);
        return wd.write(filename, format!("{theirs}\n").as_bytes(), false);
    };
    let marker = if filename == "CLAUDE.md" { CLAUDE_MD_MANAGED_MARKER } else { STARTUP_INSTRUCTIONS_MANAGED_MARKER };
    let mut new = managed_file(marker, body);
    if !theirs.is_empty() {
        new = format!("{}\n\n{theirs}\n", new.trim_end());
    }
    keep_out_of_git(base_path, &[filename]);
    wd.write(filename, new.as_bytes(), false)?;
    keep_copy(base_path, &wd, filename, body);
    Ok(())
}

/// Clears every other file of the folder that may hold earlier text: each startup file AgentMux writes for any harness,
/// those this one `reads`, and the texts kept in `.claude/`. `current` is what was just composed, by file name. Each
/// file is tried; the answer names the ones that were not cleared, and why.
pub fn clear_other_earlier_texts(base_path: &Path, current: &[(&str, &str)], reads: &[&str]) -> Vec<(String, io::Error)> {
    let mut others: Vec<&str> = WRITTEN_FILES.iter().map(|(name, _)| *name).collect();
    others.extend(reads.iter().copied().filter(|name| WRITTEN_FILES.iter().all(|(known, _)| known != name)));
    let mut left: Vec<(String, io::Error)> = others
        .into_iter()
        .filter(|name| current.iter().all(|(now, _)| now != name))
        .filter_map(|name| replace_earlier_text(base_path, name, None).err().map(|e| (name.to_string(), e)))
        .collect();
    match kept_texts(base_path) {
        Ok(names) => left.extend(names.into_iter().filter_map(|name| take_kept_text(base_path, &name, current).err().map(|e| (name, e)))),
        Err(e) => left.push((".claude".to_string(), e)),
    }
    left
}

/// The files in `.claude/` in which AgentMux keeps a text: as written, as edited (an older AgentMux), as it was before
/// it was adopted, and the one a person's `CLAUDE.md` imports.
fn kept_texts(base_path: &Path) -> io::Result<Vec<String>> {
    let entries = match std::fs::read_dir(Workdir::open(base_path)?.resolve(".claude")?) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        read => read?,
    };
    let mut names = Vec::new();
    for entry in entries {
        let name = format!(".claude/{}", entry?.file_name().to_string_lossy());
        let copy = name.starts_with(".claude/.agentmux-written-") || name.starts_with(".claude/.agentmux-edited-");
        if copy || name == AGENTMUX_MEMORY_FILENAME || name == CLAUDE_MD_PRE_ADOPT_BACKUP {
            names.push(name);
        }
    }
    Ok(names)
}

/// Saves and removes the kept text `name`, unless it is one that was just composed, whatever its name says.
fn take_kept_text(base_path: &Path, name: &str, current: &[(&str, &str)]) -> io::Result<()> {
    let wd = Workdir::open(base_path)?;
    let text = read_regular_file(&wd.resolve(name)?)?;
    let plain = |text: &str| text.replace("\r\n", "\n").trim_end().to_string();
    if current.iter().any(|(_, body)| plain(body) == plain(&text)) {
        return Ok(());
    }
    save_first(base_path, name, &text)?;
    wd.remove_file(name)
}

#[cfg(test)]
#[path = "earlier_startup_text_tests.rs"]
mod tests;
