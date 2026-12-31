// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A startup file AgentMux wrote stays its own only while it is as it was written: what a person (or their agent)
//! put in it is theirs, and is never replaced.

use sha2::{Digest, Sha256};

use super::{
    ClaudeMdOwnershipMarker, AGENTMUX_MEMORY_FILENAME, CLAUDE_MD_IMPORT_MARKER_COMMENT, CLAUDE_MD_OWNERSHIP_MARKER_PATH,
};
use crate::backend::workdir_fs::Workdir;

/// The line under the marker that records the length and digest of the text as written.
const WRITTEN: &str = "<!-- agentmux:written bytes=";

fn digest(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// `body` as AgentMux writes it: the marker line, the record of what was written, then the text.
pub fn managed_file(marker: &str, body: &str) -> String {
    let compared = body.replace("\r\n", "\n");
    let written = compared.trim_end();
    format!("{marker}\n{WRITTEN}{} sha256={} -->\n\n{body}", written.len(), digest(written))
}

/// A written file split at its record line: what was put above it, what is below, and the length and digest it records.
struct Split<'a> {
    above: &'a str,
    below: &'a str,
    record: Option<(usize, &'a str)>,
}

/// `text` (its line endings plain) split; `None` without the marker or the record line (an older AgentMux wrote it).
fn split<'a>(marker: &str, text: &'a str) -> Option<Split<'a>> {
    let rest = text.strip_prefix(marker)?;
    let (above, from_record) = rest.split_at(rest.find(WRITTEN)?);
    let (line, below) = from_record.split_once('\n').unwrap_or((from_record, ""));
    let record = line
        .strip_prefix(WRITTEN)
        .and_then(|r| r.strip_suffix(" -->"))
        .and_then(|r| r.split_once(" sha256="))
        .and_then(|(len, hash)| Some((len.parse::<usize>().ok()?, hash)));
    Some(Split { above, below: below.strip_prefix('\n').unwrap_or(below), record })
}

/// The length of the written text at the start of `below`, while it is whole and ends on a line of its own.
fn whole(below: &str, record: Option<(usize, &str)>) -> Option<usize> {
    let (len, hash) = record?;
    let written = below.get(..len)?;
    let rest = &below[len..];
    ((rest.is_empty() || rest.starts_with('\n')) && digest(written) == hash).then_some(len)
}

/// Is what AgentMux wrote under `marker` still there as written? (A file with no record counts.)
pub(super) fn written_text_whole(marker: &str, existing: &str) -> bool {
    let text = existing.replace("\r\n", "\n");
    split(marker, &text).is_none_or(|s| whole(s.below, s.record).is_some())
}

/// Does `existing` record what was written under `marker`, and still hold it whole?
pub(super) fn holds_what_it_records(marker: &str, existing: &str) -> bool {
    split(marker, existing).is_some_and(|s| whole(s.below, s.record).is_some())
}

/// Does `existing` record `body` as what was written under `marker`, and still hold it whole?
pub(super) fn holds_as_written(marker: &str, existing: &str, body: &str) -> bool {
    let body = body.replace("\r\n", "\n");
    let body = body.trim_end();
    split(marker, existing).is_some_and(|s| s.record == Some((body.len(), digest(body).as_str())) && whole(s.below, s.record).is_some())
}

/// What stands in a startup file AgentMux wrote.
pub(super) enum Found {
    /// Nothing of a person's to keep: it is written over.
    Ours,
    /// A person's own lines, told apart from ours.
    Lines(String),
    /// Edited, with nothing to tell their lines by: all of it is theirs.
    Whole(String),
    /// Edited, and it could not be saved first: it is left as it is.
    Leave,
}

/// Where AgentMux keeps something about `filename`, beside the agent's config and out of git.
fn kept_path(what: &str, filename: &str) -> String {
    format!(".claude/.agentmux-{what}-{}", filename.replace('/', "-"))
}

/// Keeps `body`, just written to `filename`, to tell a later edit from it line by line.
pub(super) fn keep_copy(base_path: &std::path::Path, wd: &Workdir, filename: &str, body: &str) {
    let path = kept_path("written", filename);
    crate::backend::git_exclude::keep_out_of_git(base_path, &[&path]);
    if let Err(e) = wd.write(&path, body.as_bytes(), false) {
        tracing::warn!(work_dir = %base_path.display(), error = %e, "could not keep a copy of {filename} as written");
    }
}

/// The copy kept of `filename` as written. An agent can write in the folder, so only a regular file inside it is read.
fn kept_copy(wd: &Workdir, filename: &str) -> Option<String> {
    let path = wd.resolve(&kept_path("written", filename)).ok()?;
    crate::backend::confined_read::read_regular_file(&path).ok()
}

/// Where the files AgentMux replaced in `base_path` are saved: outside the folder, where its agent does not search.
/// One folder for each, in the shared folder, so an upgrade leaves it.
pub fn replaced_files_dir(base_path: &std::path::Path) -> Option<std::path::PathBuf> {
    #[cfg(any(test, feature = "test-support"))]
    let root = Some(std::env::temp_dir().join(format!("agentmux-replaced-startup-files-{}", std::process::id())));
    #[cfg(not(any(test, feature = "test-support")))]
    let root = crate::registry::paths::resolve_shared_replaced_startup_files_dir();
    let real = base_path.canonicalize().unwrap_or_else(|_| base_path.to_path_buf());
    let name = real.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Some(root?.join(format!("{name}-{}", &digest(&real.to_string_lossy())[..12])))
}

/// Saves a file whole, before any of it is written over. `false`: it could not be saved.
pub(super) fn back_up(base_path: &std::path::Path, filename: &str, content: &str) -> bool {
    let name = format!("{}-{}.bak", filename.replace('/', "-"), &digest(content)[..8]);
    let saved = match replaced_files_dir(base_path).map(|dir| dir.join(name)) {
        Some(path) => crate::backend::mcp_config_file::write_relocated(&path, content).map(|()| path),
        None => Err(std::io::Error::other("there is no shared folder")),
    };
    match saved {
        Ok(path) => {
            tracing::info!(work_dir = %base_path.display(), saved = %path.display(), "{filename} is saved whole before it is replaced");
            true
        }
        Err(e) => {
            tracing::warn!(work_dir = %base_path.display(), error = %e, "{filename} could not be saved; leaving it as it is");
            false
        }
    }
}

/// The most cells the comparison of two texts may take.
const MOST_CELLS: usize = 4_000_000;

/// The lines of `now` that are not in `written` in that order (a longest common subsequence), each run of them apart
/// from the next; `None` when the two are too long to compare.
fn added_lines(written: &str, now: &str) -> Option<String> {
    let a: Vec<&str> = written.lines().map(str::trim_end).collect();
    let b: Vec<&str> = now.lines().map(str::trim_end).collect();
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let cols = b.len() + 1;
    let cells = (a.len() + 1).checked_mul(cols).filter(|cells| *cells <= MOST_CELLS)?;
    // common[i * cols + j]: the length of the longest common subsequence of a[i..] and b[j..].
    let mut common = vec![0u32; cells];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i * cols + j] = if a[i] == b[j] {
                common[(i + 1) * cols + j + 1] + 1
            } else {
                common[(i + 1) * cols + j].max(common[i * cols + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut runs: Vec<Vec<&str>> = vec![Vec::new()];
    while j < b.len() {
        if i < a.len() && a[i] == b[j] {
            runs.push(Vec::new());
            i += 1;
            j += 1;
        } else if i < a.len() && common[(i + 1) * cols + j] >= common[i * cols + j + 1] {
            i += 1;
        } else {
            if let Some(run) = runs.last_mut() {
                run.push(b[j]);
            }
            j += 1;
        }
    }
    let runs: Vec<String> = runs
        .iter()
        .map(|run| run.join("\n").trim_matches('\n').to_string())
        .filter(|run| !run.trim().is_empty())
        .collect();
    Some(runs.join("\n\n"))
}

/// What was put above the record line and what was added below, as one text; line endings and blank lines around it
/// are not part of it.
pub(super) fn their_words(above: &str, added: &str) -> String {
    [above, added]
        .into_iter()
        .map(|t| t.trim_start_matches('\n').trim_end())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// What a person put into `filename`, written under `marker` and now reading `existing`. An edit inside the written
/// text is compared with the copy kept of it, and the file is saved whole first.
pub(super) fn find_edit(base_path: &std::path::Path, wd: &Workdir, marker: &str, filename: &str, existing: &str) -> Found {
    let text = existing.replace("\r\n", "\n");
    let Some(file) = split(marker, &text) else {
        return Found::Ours;
    };
    let lines = |theirs: String| if theirs.is_empty() { Found::Ours } else { Found::Lines(theirs) };
    if let Some(len) = whole(file.below, file.record) {
        return lines(their_words(file.above, &file.below[len..]));
    }
    let added = kept_copy(wd, filename)
        .map(|copy| copy.replace("\r\n", "\n"))
        // Only the copy of this very text: another agent in the folder may have written since.
        .filter(|copy| file.record == Some((copy.trim_end().len(), digest(copy.trim_end()).as_str())))
        .and_then(|copy| added_lines(copy.trim_end(), file.below));
    match added {
        None => Found::Whole(their_words(file.above, file.below)),
        Some(_) if !back_up(base_path, filename, existing) => Found::Leave,
        Some(added) => lines(their_words(file.above, &added)),
    }
}

/// The text to write over a startup file of ours that has no side file to import (`AGENTS.md` and the like): a
/// person's own lines are kept under it. `None` leaves the file as it is.
fn rewritten(
    base_path: &std::path::Path,
    wd: &Workdir,
    marker: &str,
    filename: &str,
    existing: &str,
    body: &str,
) -> Option<String> {
    // Without a record nothing tells a person's lines from ours: the file is saved first. Once, as the new one has a record.
    let no_record = split(marker, &existing.replace("\r\n", "\n")).is_none();
    if no_record && !back_up(base_path, filename, existing) {
        return None;
    }
    match find_edit(base_path, wd, marker, filename, existing) {
        Found::Ours => Some(managed_file(marker, body)),
        Found::Lines(theirs) => Some(format!("{}\n\n{theirs}\n", managed_file(marker, body).trim_end())),
        // Theirs, and git shows it again. The agent goes on with the old text, so say so.
        Found::Whole(_) => {
            tracing::warn!(file = filename, "startup file: edited in a way AgentMux's own text can't be told apart from, so it is left as it is");
            crate::backend::git_exclude::show_to_git(base_path, &[filename]);
            None
        }
        Found::Leave => {
            tracing::warn!(file = filename, "startup file: edited, and it could not be saved first, so it is left as it is");
            None
        }
    }
}

/// Writes a startup file of ours that has no side file, over `old` when one is there. Through the workdir: never
/// written through a symlink (dangling or not), nor under a folder that links out of it (`.pi/` for pi).
pub(super) fn write_ours(
    base_path: &std::path::Path,
    marker: &str,
    filename: &str,
    old: Option<&str>,
    body: &str,
) -> std::io::Result<()> {
    let wd = Workdir::open(base_path)?;
    let text = match old {
        Some(old) => rewritten(base_path, &wd, marker, filename, old, body),
        None => Some(managed_file(marker, body)),
    };
    let Some(text) = text else {
        return Ok(());
    };
    crate::backend::git_exclude::keep_out_of_git(base_path, &[filename]);
    wd.write(filename, text.as_bytes(), false)?;
    keep_copy(base_path, &wd, filename, body);
    Ok(())
}

/// `CLAUDE.md` becomes the person's: what they put in it stays there, the composed text goes to the side file it
/// imports, and git shows the file again.
pub(super) fn hand_over_claude_md(base_path: &std::path::Path, wd: &Workdir, theirs: &str, generated: &str) -> std::io::Result<()> {
    crate::backend::git_exclude::show_to_git(base_path, &["CLAUDE.md"]);
    crate::backend::git_exclude::keep_out_of_git(base_path, &[AGENTMUX_MEMORY_FILENAME]);
    // The side file first: without it their file is left as it is, to be tried again.
    if let Err(e) = wd.write(AGENTMUX_MEMORY_FILENAME, generated.as_bytes(), false) {
        tracing::warn!(work_dir = %base_path.display(), error = %e, "CLAUDE.md was edited, and the side file could not be written; leaving both as they are");
        return Ok(());
    }
    let needle = format!("@{AGENTMUX_MEMORY_FILENAME}");
    let import = format!("{CLAUDE_MD_IMPORT_MARKER_COMMENT}\n{needle}\n");
    let content = match theirs {
        "" => import,
        _ if theirs.contains(&needle) => format!("{theirs}\n"),
        _ => format!("{theirs}\n\n{import}"),
    };
    wd.write("CLAUDE.md", content.as_bytes(), false)?;
    // The import line is offered: removing it later opts out.
    let _ = wd.create_new(CLAUDE_MD_OWNERSHIP_MARKER_PATH, br#"{"import_line_offered":true}"#);
    tracing::info!(work_dir = %base_path.display(), "CLAUDE.md was edited since AgentMux wrote it: it is the person's now");
    Ok(())
}

/// The `CLAUDE.md` there is the person's: the composed text goes to the side file, and the line that imports it is
/// offered to their file once.
pub(super) fn offer_side_file(
    base_path: &std::path::Path,
    wd: &Workdir,
    existing: Option<std::io::Result<String>>,
    generated_content: &str,
) -> std::io::Result<()> {
    let claude_md_path = base_path.join("CLAUDE.md");
    // Foreign (or unreadable) file — CLAUDE.md's own content is never
    // written to from here on. Everything from here down is best-effort
    // (see doc comment): a failure must not fail the whole agent launch.
    // One AgentMux made, whose marker the person removed, is shown to git again, once.
    if !base_path.join(CLAUDE_MD_OWNERSHIP_MARKER_PATH).exists() {
        crate::backend::git_exclude::show_to_git(base_path, &["CLAUDE.md"]);
    }
    crate::backend::git_exclude::keep_out_of_git(base_path, &[AGENTMUX_MEMORY_FILENAME]);
    if let Err(e) = wd.write(AGENTMUX_MEMORY_FILENAME, generated_content.as_bytes(), false) {
        tracing::warn!(work_dir = %base_path.display(), error = %e, "write_claude_md_respecting_ownership: failed to write AGENTMUX_MEMORY.md this launch");
        return Ok(());
    }

    // Unreadable (not just "no marker") — nothing safe to check
    // idempotency against or append to. Skip the @import offer this
    // launch; the side file above is still fresh and ready whenever the
    // file becomes readable again.
    let Some(Ok(existing_content)) = existing else {
        tracing::warn!(path = %claude_md_path.display(), "write_claude_md_respecting_ownership: existing CLAUDE.md unreadable; treating as foreign, skipping @import offer this launch");
        return Ok(());
    };

    // Atomic "am I the first to offer this" gate, not a read-then-write
    // check: `create_new` reports an existing marker if another concurrent
    // call already won this race. Two agents sharing a working directory
    // (agent_open.rs's shared-workdir fallback, `~/.agentmux/agents/<slug>`,
    // launching concurrently) previously could both read "not yet offered"
    // and both append the import line, duplicating it (reagent P2, second
    // review round on PR #2747). Only the caller that creates the marker
    // proceeds to append; every other caller skips straight past.
    let marker_json = serde_json::to_string(&ClaudeMdOwnershipMarker { import_line_offered: true })
        .unwrap_or_default();
    match wd.create_new(CLAUDE_MD_OWNERSHIP_MARKER_PATH, marker_json.as_bytes()) {
        Ok(true) => {
            let import_needle = format!("@{AGENTMUX_MEMORY_FILENAME}");
            // Idempotent even having won the race: don't duplicate if
            // the import somehow already appears (e.g. a user copied it
            // in by hand before AgentMux ever ran here).
            if !existing_content.contains(&import_needle) {
                let import_block = format!("\n\n{CLAUDE_MD_IMPORT_MARKER_COMMENT}\n{import_needle}\n");
                // True append (never a read-modify-write of the whole
                // file) — an edit racing this function's earlier read is
                // preserved (codex P2 on PR #2747).
                if let Err(e) = wd.append("CLAUDE.md", import_block.as_bytes()) {
                    tracing::warn!(path = %claude_md_path.display(), error = %e, "write_claude_md_respecting_ownership: failed to append the @import line this launch");
                    // Roll back the marker we just created — winning the
                    // race doesn't mean the offer completed; a marker left
                    // behind would record "offered" forever with no retry
                    // (reagent P1 + codex, third review round on PR #2747).
                    let _ = wd.remove_file(CLAUDE_MD_OWNERSHIP_MARKER_PATH);
                }
            }
        }
        Ok(false) => {
            // Already offered — by us on a prior launch, or a concurrent
            // racer that won just now. Nothing to do.
        }
        Err(e) => {
            tracing::warn!(work_dir = %base_path.display(), error = %e, "write_claude_md_respecting_ownership: failed to create ownership marker");
        }
    }

    Ok(())
}
