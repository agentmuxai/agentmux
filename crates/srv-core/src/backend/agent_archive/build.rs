// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What goes into an agent archive, and from where (spec section 4): the definition through the allowlist, Personal
//! Memory refreshed from the live folder, and the conversation in the history store's compact form, newest first
//! under the cap of decision 12, plus the conversation as one readable file and the rolling state. A value srv holds
//! secret is withheld from every part that holds text from the store; `scrub_shape` also withholds anything shaped
//! like a key, which a saved file does and a move does not. Nothing here reads a provider's own session file.

use std::io::{Seek, Write};

use serde_json::Value;

use super::definition::{PortableDefinition, RouteChoice};
use super::manifest::{AgentInfo, Manifest, Source};
use super::writer::{ArchiveWriter, Signer};
use super::{transcript_md, ArchiveError, Limits};
use crate::backend::bundle_conversation::{conversations, render, render_tail};
use crate::backend::storage::agent_cli_source::{AgentCliSource, CLI_SOURCE_SYSTEM};
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;
use crate::backend::storage::AgentDefinition;
use crate::backend::transcript::withhold;

/// The most raw conversation a saved file takes until the store's compact form is the only form (decision 12): the
/// newest sessions that fit. A session that does not fit is left out and said so.
pub const MAX_HISTORY_RAW_BYTES: i64 = 200 << 20;
/// The most of the readable conversation file.
const MAX_TRANSCRIPT_BYTES: usize = 20 << 20;
/// The least of a session that is worth carrying as its newest part; a smaller room is left unused.
const MIN_TAIL_BYTES: i64 = 1 << 20;

/// What to put in.
#[derive(Debug, Clone)]
pub struct Options {
    pub memory: bool,
    pub history: bool,
    /// Also withhold anything shaped like a key or token (a saved file; not a move, which would change tool output
    /// the agent may rely on).
    pub scrub_shape: bool,
    pub app_version: String,
    pub instance_id: String,
    pub host_hint: String,
}

/// Where it comes from.
pub struct Inputs<'a> {
    /// The channel's own store: definitions and the model route.
    pub mstore: &'a Store,
    /// The identity store: Personal Memory's mirror.
    pub id_store: &'a Store,
    /// The shared transcript store, when this install has one.
    pub transcripts: Option<&'a FileStore>,
}

/// What was written and what was not.
#[derive(Debug, Clone)]
pub struct Report {
    pub manifest: Manifest,
    /// What the person should know: a file that was cut, a session left out, a name skipped.
    pub warnings: Vec<String>,
    pub memory_files: usize,
    pub sessions: usize,
}

/// Writes the archive of `def` to `out`. On an error `out` holds a partial file, which the caller discards.
pub fn build<W: Write + Seek>(
    out: W,
    def: &AgentDefinition,
    inputs: &Inputs<'_>,
    opts: &Options,
    limits: Limits,
    signer: Option<Signer<'_>>,
) -> Result<(Report, W), ArchiveError> {
    let mut w = ArchiveWriter::new(out, limits);
    let mut warnings = Vec::new();

    let route = crate::backend::model_gateway::launch::choice_of(inputs.mstore, &def.id).map(|c| RouteChoice { route: c.route, model: c.model });
    // The seat lives in the shared definition record, not in the row a channel's store returns.
    let mut stored = def.clone();
    if stored.seat.is_none() {
        stored.seat = inputs.mstore.agent_seat_get(&def.id);
    }
    let mut portable = PortableDefinition::from_definition(&stored, route);
    // Only the computer's own copy is a word in the file; an agent on AgentMux's own copy, which is every agent that was never
    // made from the Omarchy group, writes the file it always did.
    if inputs.mstore.agent_cli_source_get(&def.id) == AgentCliSource::System {
        portable.cli_source = Some(CLI_SOURCE_SYSTEM.to_string());
    }
    // Text a person wrote into the definition is cleaned like memory and history: a held value or a key-shaped word in the
    // description does not leave in the file.
    portable.description = clean(&portable.description, opts);
    portable.branch_label = clean(&portable.branch_label, opts);
    w.add_bytes("agent.json", &portable.to_json()?)?;

    let memory_files = if opts.memory { add_memory(&mut w, def, inputs, opts, &mut warnings)? } else { 0 };
    let sessions = if opts.history { add_history(&mut w, def, inputs, opts, &mut warnings)? } else { 0 };

    let info = AgentInfo { uid: def.id.clone(), name: def.name.clone(), slug: def.slug.clone() };
    let source = Source { instance_id: opts.instance_id.clone(), host_hint: opts.host_hint.clone(), app_version: opts.app_version.clone(), os: std::env::consts::OS.to_string() };
    let (manifest, out) = w.finish(info, source, agentmux_common::time::now_ms(), signer)?;
    Ok((Report { manifest, warnings, memory_files, sessions }, out))
}

fn add_memory<W: Write + Seek>(w: &mut ArchiveWriter<W>, def: &AgentDefinition, inputs: &Inputs<'_>, opts: &Options, warnings: &mut Vec<String>) -> Result<usize, ArchiveError> {
    // The mirror is refreshed from the live folder first: it is as old as the last time someone looked at it.
    if let Some(dir) = crate::backend::memory::native_files::memory_dir_for_agent_by_id(inputs.mstore, def) {
        match crate::backend::memory::native_files::refresh_memory_mirror_from_live_fs(&def.id, &dir, inputs.id_store) {
            Ok(truncated) => warnings.extend(truncated.into_iter().map(|f| format!("{f}: larger than the memory size limit and cut; the saved copy is incomplete"))),
            Err(e) => warnings.push(format!("Personal Memory could not be refreshed from its folder; the last mirrored copy is saved: {e}")),
        }
    }
    let rows = inputs.id_store.agent_native_memory_list_meta(&def.id).map_err(|e| ArchiveError::Io(e.to_string()))?;
    let mut count = 0;
    for row in rows {
        let path = format!("memory/{}", row.filename);
        if !super::manifest::valid_part_path(&path) {
            warnings.push(format!("a memory file named {:?} was left out: its name is not a plain file name", row.filename));
            continue;
        }
        match inputs.id_store.agent_native_memory_read(&def.id, &row.filename) {
            Ok(Some(content)) => {
                let text = clean(&content, opts);
                w.add_bytes(&path, text.as_bytes())?;
                count += 1;
            }
            Ok(None) => {}
            Err(e) => warnings.push(format!("memory file {} could not be read and was left out: {e}", row.filename)),
        }
    }
    Ok(count)
}

fn add_history<W: Write + Seek>(w: &mut ArchiveWriter<W>, def: &AgentDefinition, inputs: &Inputs<'_>, opts: &Options, warnings: &mut Vec<String>) -> Result<usize, ArchiveError> {
    let Some(store) = inputs.transcripts else {
        warnings.push("this install has no history store, so no conversation is saved".to_string());
        return Ok(0);
    };
    let found = conversations(store, &def.id).map_err(|e| ArchiveError::Io(e.to_string()))?;
    let mut taken = 0i64;
    let mut kept = Vec::new();
    for conv in found {
        let room = MAX_HISTORY_RAW_BYTES - taken;
        if conv.size <= room {
            taken += conv.size;
            kept.push((conv, None));
        } else if room >= MIN_TAIL_BYTES {
            // A session larger than what is left is not dropped: its newest part is carried, from a whole line, so a very long
            // conversation still arrives with its recent history.
            warnings.push(format!("{} ({} MiB) is carried as its newest {} MiB: the earlier part is not in the file, which holds at most {} MiB of conversation", conv.path, conv.size >> 20, room >> 20, MAX_HISTORY_RAW_BYTES >> 20));
            taken += room;
            kept.push((conv, Some(room)));
        } else {
            warnings.push(format!("{} ({} MiB) was left out: the file holds at most {} MiB of conversation, newest first", conv.path, conv.size >> 20, MAX_HISTORY_RAW_BYTES >> 20));
        }
    }
    // One session is in memory at a time: it is rendered, written to the file and turned into its readable piece, and
    // the session is dropped before the next is read. The pieces are small.
    let mut pieces: Vec<String> = Vec::new();
    for (conv, tail) in &kept {
        let rendered = match tail {
            Some(bytes) => render_tail(store, &conv.zone, *bytes),
            None => render(store, &conv.zone),
        };
        let mut compact = rendered.map_err(|e| ArchiveError::Io(e.to_string()))?;
        if opts.scrub_shape {
            compact = scrub_lines(compact);
        }
        w.add_bytes(&conv.path, compact.as_bytes())?;
        let title = format!("Conversation of {} ({})", def.name, conv.path.trim_start_matches("history/").trim_end_matches(".jsonl"));
        pieces.push(transcript_md::render(&title, &compact));
    }
    // The readable file keeps the newest sessions: they are what a fresh thread needs most. The budget is filled from the
    // newest, each piece is checked before it is added, and the kept pieces are written oldest first.
    let (chosen, cut) = choose_pieces(&pieces, MAX_TRANSCRIPT_BYTES);
    if cut {
        warnings.push("the readable conversation file holds the newest sessions up to 20 MiB; the session files hold all of it".to_string());
    }
    let readable: String = chosen.iter().rev().map(|p| format!("{p}
")).collect();
    if !readable.is_empty() {
        w.add_bytes("history/transcript.md", readable.as_bytes())?;
    }
    let zone = crate::backend::agent_session::agent_current_zone(&def.id);
    if let Ok(mut files) = store.read_files_consistent(&zone, &[crate::backend::continuity_state::STATE_FILE]) {
        if let Some(Some(state)) = files.pop() {
            let text = clean(&String::from_utf8_lossy(&state), opts);
            w.add_bytes("history/continuity.state.jsonl", text.as_bytes())?;
        }
    }
    Ok(kept.len())
}

/// Text from the store or a memory file with the values srv holds secret withheld, and, for a saved file, every
/// word shaped like a key.
fn clean(text: &str, opts: &Options) -> String {
    let text = withhold::text(text);
    if opts.scrub_shape {
        agentmux_common::secret_shape::scrub(&text)
    } else {
        text.into_owned()
    }
}

/// Every JSON string of every line scrubbed for key shapes. A line that is not JSON is scrubbed as text. A line is
/// never left as it was when scrubbing it would break it: the scrub works on the strings, not the syntax.
pub fn scrub_lines(compact: String) -> String {
    let mut out = String::with_capacity(compact.len());
    for line in compact.lines() {
        match serde_json::from_str::<Value>(line) {
            Ok(mut v) => {
                scrub_value(&mut v);
                out.push_str(&v.to_string());
            }
            Err(_) => out.push_str(&agentmux_common::secret_shape::scrub(line)),
        }
        out.push_str("\n");
    }
    out
}

/// The pieces (newest first) that fit in `max` bytes, newest first, and whether any was left out. The newest piece alone
/// over the budget is cut to its last sections rather than dropped.
fn choose_pieces(pieces: &[String], max: usize) -> (Vec<&str>, bool) {
    let mut chosen: Vec<&str> = Vec::new();
    let mut size = 0usize;
    for piece in pieces {
        if size + piece.len() > max {
            if chosen.is_empty() {
                chosen.push(tail_of(piece, max));
            }
            return (chosen, true);
        }
        size += piece.len();
        chosen.push(piece);
    }
    (chosen, false)
}

/// The last `max` bytes of `piece`, from the start of a section.
pub(super) fn tail_of(piece: &str, max: usize) -> &str {
    if piece.len() <= max {
        return piece;
    }
    let mut start = piece.len() - max;
    while !piece.is_char_boundary(start) {
        start += 1;
    }
    match piece[start..].find("
## ") {
        Some(at) => &piece[start + at + 1..],
        None => &piece[start..],
    }
}

fn scrub_value(v: &mut Value) {
    match v {
        Value::String(s) => {
            let cleaned = agentmux_common::secret_shape::scrub(s);
            if cleaned != *s {
                *s = cleaned;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(scrub_value),
        Value::Object(m) => m.values_mut().for_each(scrub_value),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readable_file_keeps_the_newest_sessions_when_the_budget_runs_out() {
        let pieces = ["# newest

## Person

aaaa
".to_string(), "# middle
bbbbbbbbbbbb
".to_string(), "# oldest
cccccccccccc
".to_string()];
        let (fits, cut) = choose_pieces(&pieces, 1000);
        assert_eq!((fits.len(), cut), (3, false));
        let (kept, cut) = choose_pieces(&pieces, pieces[0].len() + pieces[1].len());
        assert!(cut);
        assert_eq!(kept, [pieces[0].as_str(), pieces[1].as_str()], "the oldest is the one left out, and no piece passes the budget");
        let (kept, cut) = choose_pieces(&pieces, 10);
        assert!(cut && kept.len() == 1 && kept[0].len() <= 10, "{kept:?}");
        let big = format!("# s

## Person

{}

## Agent

the end
", "x".repeat(100));
        assert!(tail_of(&big, 40).starts_with("## Agent"), "cut at a section: {:?}", tail_of(&big, 40));
    }

    #[test]
    fn a_key_in_a_json_string_is_withheld_and_the_line_stays_json() {
        let key = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0");
        let line = serde_json::json!({ "type": "user", "message": { "content": format!("use {key} for the push") } }).to_string();
        let out = scrub_lines(format!("{line}\nnot json {key} here\n"));
        assert!(!out.contains(&key), "{out}");
        let first: Value = serde_json::from_str(out.lines().next().unwrap()).expect("still one JSON value");
        assert!(first["message"]["content"].as_str().unwrap().contains("for the push"));
        assert_eq!(out.lines().count(), 2);
    }
}
