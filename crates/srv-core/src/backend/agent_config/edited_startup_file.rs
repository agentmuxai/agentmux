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

/// What a person put into a file written under `marker`: `None` when it is as written, or carries no record (an
/// older AgentMux wrote it). Their own words when the written text is still whole, else all below the header. Line
/// endings and blank lines at the end are not edits.
pub(super) fn persons_text(marker: &str, existing: &str) -> Option<String> {
    let text = existing.replace("\r\n", "\n");
    let rest = text.strip_prefix(marker)?;
    let (above, from_record) = rest.split_at(rest.find(WRITTEN)?);
    let (record, below) = from_record.split_once('\n').unwrap_or((from_record, ""));
    let below = below.strip_prefix('\n').unwrap_or(below);
    let whole = record
        .strip_prefix(WRITTEN)
        .and_then(|r| r.strip_suffix(" -->"))
        .and_then(|r| r.split_once(" sha256="))
        .and_then(|(len, hash)| {
            let len = len.parse::<usize>().ok()?;
            below.get(..len).filter(|written| digest(written) == hash).map(|_| len)
        });
    let added = below[whole.unwrap_or(0)..].trim();
    let theirs: Vec<&str> = [above.trim(), added].into_iter().filter(|t| !t.is_empty()).collect();
    (whole.is_none() || !theirs.is_empty()).then(|| theirs.join("\n\n"))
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
