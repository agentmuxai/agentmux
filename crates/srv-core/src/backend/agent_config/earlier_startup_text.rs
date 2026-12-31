// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Takes text AgentMux composed earlier out of an agent's folder. An agent on a limited provider is to find only what
//! it is given now, and it can search its folder. Whatever is taken is saved first (`replaced_files_dir`).

use std::io;
use std::path::Path;

use super::edited_startup_file::{back_up, find_edit, keep_copy, kept_path, managed_file, their_words, Found};
use super::{AGENTMUX_MEMORY_FILENAME, CLAUDE_MD_MANAGED_MARKER, CLAUDE_MD_PRE_ADOPT_BACKUP, STARTUP_INSTRUCTIONS_MANAGED_MARKER};
use crate::backend::git_exclude::{keep_out_of_git, show_to_git};
use crate::backend::workdir_fs::Workdir;

fn save_first(base_path: &Path, filename: &str, content: &str) -> io::Result<()> {
    if back_up(base_path, filename, content) {
        return Ok(());
    }
    Err(io::Error::other("it could not be saved first"))
}

/// Where `marker` stands in `text` as a line of its own.
fn marker_line(text: &str, marker: &str) -> Option<usize> {
    let alone = |at: &usize| (*at == 0 || text[..*at].ends_with('\n')) && matches!(text[at + marker.len()..].chars().next(), None | Some('\n'));
    text.match_indices(marker).map(|(at, _)| at).find(alone)
}

/// Leaves only `body` in the startup file `filename`, or nothing (`None`: it is no longer written), with the lines a
/// person put there where they can be told. A file without AgentMux's marker is a person's and stays.
pub fn replace_earlier_text(base_path: &Path, filename: &str, body: Option<&str>) -> io::Result<()> {
    let wd = Workdir::open(base_path)?;
    let Ok(existing) = std::fs::read_to_string(wd.resolve(filename)?) else { return Ok(()) };
    let plain = existing.replace("\r\n", "\n");
    let text = plain.trim_start_matches('\u{feff}');
    let markers = [CLAUDE_MD_MANAGED_MARKER, STARTUP_INSTRUCTIONS_MANAGED_MARKER];
    let Some((marker, at)) = markers.into_iter().find_map(|m| marker_line(text, m).map(|at| (m, at))) else { return Ok(()) };
    if at == 0 && body.is_some_and(|b| text.contains(b.replace("\r\n", "\n").trim_end())) {
        return Ok(());
    }
    save_first(base_path, filename, &existing)?;
    let below = match find_edit(base_path, &wd, marker, filename, &text[at..]) {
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

/// Takes away what else AgentMux keeps of earlier texts in `.claude/`: the copies of files other than `current`, the
/// ones saved there by an older AgentMux, and the text a `CLAUDE.md` imports.
pub fn take_away_kept_texts(base_path: &Path, current: &[&str]) -> io::Result<()> {
    let wd = Workdir::open(base_path)?;
    let now: Vec<String> = current.iter().map(|filename| kept_path("written", filename)).collect();
    let Ok(entries) = std::fs::read_dir(wd.resolve(".claude")?) else { return Ok(()) };
    for entry in entries.flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file())) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = format!(".claude/{name}");
        let kept = name.starts_with(".agentmux-written-") || name.starts_with(".agentmux-edited-");
        if now.contains(&path) || !(kept || path == AGENTMUX_MEMORY_FILENAME || path == CLAUDE_MD_PRE_ADOPT_BACKUP) {
            continue;
        }
        save_first(base_path, &name, &std::fs::read_to_string(entry.path())?)?;
        wd.remove_file(&path)?;
    }
    Ok(())
}
