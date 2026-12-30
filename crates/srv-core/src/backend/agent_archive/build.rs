// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What goes into an agent archive, and from where (spec section 4): the definition through the allowlist, Personal
//! Memory refreshed from the live folder, and the conversation in the history store's compact form, newest first
//! under the cap of decision 12, plus the conversation as one readable file and the rolling state. A value srv holds
//! secret is withheld from every part that holds text from the store; `scrub_shape` also withholds anything shaped
//! like a key, which a saved file does and a move does not. Nothing here reads a provider's own session file.

use std::io::{Seek, Write};

use serde_json::Value;

use super::definition::{LeftOut, PortableDefinition, RouteChoice, MAX_INSTRUCTIONS_BYTES};
use super::manifest::{AgentInfo, Manifest, Source};
use super::writer::{ArchiveWriter, Signer};
use super::{transcript_md, ArchiveError, Limits};
use crate::backend::bundle_conversation::{compact_ndjson, conversations, line_start_at_or_after, read_live, read_segment, render, SEGMENT_BYTES};
use crate::backend::storage::error::StoreError;
use crate::backend::storage::agent_cli_source::{AgentCliSource, CLI_SOURCE_SYSTEM};
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;
use crate::backend::storage::AgentDefinition;
use crate::backend::transcript::withhold;

/// The most of the readable conversation file.
const MAX_TRANSCRIPT_BYTES: usize = 20 << 20;
/// The least of a session that is worth carrying as its newest part; a smaller room is left unused.
const MIN_TAIL_BYTES: i64 = 1 << 20;
/// What the archive keeps free beyond the conversation: the readable file, the continuity state, the manifest.
pub const HISTORY_RESERVE_BYTES: u64 = 64 << 20;

/// The room left for conversation after `already_written` bytes (the definition and memory files) and the
/// reserve for the readable conversation, continuity state and manifest are set aside.
pub fn conversation_room(limits: Limits, already_written: u64) -> i64 {
    limits.max_total_bytes.saturating_sub(already_written).saturating_sub(HISTORY_RESERVE_BYTES) as i64
}

/// What to put in.
#[derive(Debug, Clone)]
pub struct Options {
    pub memory: bool,
    pub history: bool,
    /// Also withhold anything shaped like a key or token (a saved file; not a move, which would change tool output
    /// the agent may rely on).
    pub scrub_shape: bool,
    /// A hand-over: the computer the agent is going to (`a file` when it goes by file). The file then carries the mark that says
    /// the agent does not run where it was made; absent, it is a copy of an agent that may keep running.
    pub hand_over_to: Option<String>,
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
    build_in_pieces(out, def, inputs, opts, limits, signer, SEGMENT_BYTES)
}

/// [`build`] with the size of one piece of a long conversation named (a test makes it small).
pub(crate) fn build_in_pieces<W: Write + Seek>(
    out: W,
    def: &AgentDefinition,
    inputs: &Inputs<'_>,
    opts: &Options,
    limits: Limits,
    signer: Option<Signer<'_>>,
    piece: i64,
) -> Result<(Report, W), ArchiveError> {
    let mut w = ArchiveWriter::new(out, limits);
    let mut warnings = Vec::new();

    // Export and move refuse a route that can't be read before they get here; a retirement still writes its file.
    let saved = crate::backend::model_gateway::launch::saved_choice(inputs.mstore, &def.id).unwrap_or_else(|e| {
        warnings.push(format!("the saved model route can't be read ({e}), so none is in the file"));
        None
    });
    let route = saved.map(|c| RouteChoice { route: c.route, model: c.model });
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
    let look = |content_type: &str| inputs.mstore.agent_content_get(&def.id, content_type).ok().flatten().map(|c| c.content.trim().to_string()).filter(|c| !c.is_empty());
    portable.color = look("ui:color");
    portable.backdrop = look(crate::backend::agent_backdrop::CONTENT_TYPE);
    // Text a person wrote into the definition is cleaned like memory and history: a held value or a key-shaped word in the
    // description does not leave in the file.
    portable.description = clean(&portable.description, opts);
    portable.branch_label = clean(&portable.branch_label, opts);
    // An agent made from a template has the template as its parent. That is no fork or worker: nothing is left behind.
    if inputs.mstore.agent_def_get(&portable.parent_id).ok().flatten().is_some_and(|parent| parent.is_seeded == 1) {
        portable.parent_id.clear();
    }
    add_instructions(&mut portable, def, inputs, opts, &mut warnings);
    w.add_bytes("agent.json", &portable.to_json()?)?;
    add_initiatives(&mut w, def, inputs, opts)?;
    if let Some(to) = &opts.hand_over_to {
        w.add_bytes(super::manifest::HANDOVER_PART, &serde_json::to_vec(&serde_json::json!({ "to": to })).map_err(|e| ArchiveError::Io(e.to_string()))?)?;
    }

    let memory_files = if opts.memory { add_memory(&mut w, def, inputs, opts, &mut warnings)? } else { 0 };
    let sessions = if opts.history { add_history(&mut w, def, inputs, opts, (limits, piece), &mut warnings)? } else { 0 };

    let info = AgentInfo { uid: def.id.clone(), name: def.name.clone(), slug: def.slug.clone() };
    let source = Source { instance_id: opts.instance_id.clone(), host_hint: opts.host_hint.clone(), app_version: opts.app_version.clone(), os: std::env::consts::OS.to_string() };
    let (manifest, out) = w.finish(info, source, agentmux_common::time::now_ms(), signer)?;
    Ok((Report { manifest, warnings, memory_files, sessions }, out))
}

/// Its initiatives are the agent's, so they go with it, their words cleaned like the rest of what a person wrote.
fn add_initiatives<W: Write + Seek>(w: &mut ArchiveWriter<W>, def: &AgentDefinition, inputs: &Inputs<'_>, opts: &Options) -> Result<(), ArchiveError> {
    use crate::backend::supervisor::initiative;
    let Some(mut carried) = initiative::carried(inputs.mstore, &def.id) else { return Ok(()) };
    for one in &mut carried {
        one.name = clean(&one.name, opts);
        one.aim = clean(&one.aim, opts);
        one.signs = clean(&one.signs, opts);
    }
    w.add_bytes(initiative::ARCHIVE_PART, &serde_json::to_vec(&carried).map_err(|e| ArchiveError::Io(e.to_string()))?)?;
    Ok(())
}

/// Puts the agent's own instructions into its definition, and names what it has that the file does not carry: an
/// agent that arrives without them no longer behaves as it did, and nobody would be told.
fn add_instructions(portable: &mut PortableDefinition, def: &AgentDefinition, inputs: &Inputs<'_>, opts: &Options, warnings: &mut Vec<String>) {
    match inputs.mstore.agent_content_get_all(&def.id) {
        Err(e) => warnings.push(format!("its own instructions could not be read and are not carried: {e}")),
        Ok(contents) => {
            for content in contents.iter().filter(|c| !c.content.trim().is_empty()) {
                let slot = match content.content_type.as_str() {
                    "soul" => &mut portable.soul,
                    "agentmd" => &mut portable.agentmd,
                    _ => continue,
                };
                let text = clean(&content.content, opts);
                if text.len() > MAX_INSTRUCTIONS_BYTES {
                    warnings.push(format!("its {} instructions are larger than 256 KiB and are not carried", content.content_type));
                } else {
                    *slot = Some(text);
                }
            }
        }
    }
    let left = LeftOut {
        skills: inputs.mstore.agent_skill_list(&def.id).map_or(0, |s| s.len()),
        instruction_sets: inputs.mstore.agent_bundle_ids(&def.id).map_or(0, |s| s.len()),
    };
    if let Some(what) = left.words() {
        warnings.push(format!("not carried: its {what}; add them again where it arrives"));
        portable.left_out = Some(left);
    }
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

fn add_history<W: Write + Seek>(w: &mut ArchiveWriter<W>, def: &AgentDefinition, inputs: &Inputs<'_>, opts: &Options, (limits, piece): (Limits, i64), warnings: &mut Vec<String>) -> Result<usize, ArchiveError> {
    let Some(store) = inputs.transcripts else {
        warnings.push("this install has no history store, so no conversation is saved".to_string());
        return Ok(0);
    };
    let io = |e: StoreError| ArchiveError::Io(e.to_string());
    let found = conversations(store, &def.id).map_err(io)?;
    // What the archive can still take, less what the readable file, the continuity state and the signature need. The whole
    // conversation goes in unless the archive's own ceiling stops it, and then the newest part does, said in the warnings.
    let mut room = conversation_room(limits, w.total_bytes());
    // One piece of a session is in memory at a time: it is rendered, written to the file and turned into its readable piece
    // (the newest piece only, for a long one), and dropped before the next is read.
    let mut pieces: Vec<String> = Vec::new();
    let mut carried = 0usize;
    for conv in found {
        let title = format!("Conversation of {} ({})", def.name, conv.path.trim_start_matches("history/").trim_end_matches(".jsonl"));
        if conv.size <= piece {
            if conv.size > room {
                warnings.push(format!("{} ({} MiB) was left out: the file holds at most {} GiB, newest conversations first", conv.path, conv.size >> 20, limits.max_total_bytes >> 30));
                continue;
            }
            let mut compact = render(store, &conv.zone).map_err(io)?;
            if opts.scrub_shape {
                compact = scrub_lines(compact);
            }
            room -= compact.len() as i64;
            w.add_bytes(&conv.path, compact.as_bytes())?;
            pieces.push(transcript_md::render(&title, &compact));
            carried += 1;
            continue;
        }
        // A long conversation goes in parts of one piece each, oldest first, whole lines, nothing cut inside a line. Its lines
        // are the store's own (a piece cannot tell a reply's fragments from a message cut by the piece's end), so they are
        // not compacted again here; the store already holds the compact form.
        if room < MIN_TAIL_BYTES {
            warnings.push(format!("{} ({} MiB) was left out: the file holds at most {} GiB, newest conversations first", conv.path, conv.size >> 20, limits.max_total_bytes >> 30));
            continue;
        }
        let skip = (conv.size - room).max(0);
        let mut at = line_start_at_or_after(store, &conv.zone, skip).map_err(io)?;
        if skip > 0 {
            warnings.push(format!("{} ({} MiB) is carried as its newest {} MiB: the file holds at most {} GiB, so the earlier part of it stays where it was", conv.path, conv.size >> 20, (conv.size - at) >> 20, limits.max_total_bytes >> 30));
        }
        let base = conv.path.trim_end_matches(".jsonl").to_string();
        let mut index = 0u32;
        loop {
            let seg = read_segment(store, &conv.zone, at, piece).map_err(io)?;
            if seg.bytes.is_empty() {
                break;
            }
            at = seg.next;
            let last = at >= seg.size;
            let mut text = withhold::text(&String::from_utf8_lossy(&seg.bytes)).into_owned();
            drop(seg);
            if last {
                // A reply in progress, kept as the one interrupted line the store would make of it.
                let live = read_live(store, &conv.zone).map_err(io)?;
                if !live.is_empty() {
                    text.push_str(&compact_ndjson(b"", &live));
                }
            }
            if opts.scrub_shape {
                text = scrub_lines(text);
            }
            index += 1;
            room -= text.len() as i64;
            w.add_bytes(&format!("{base}.part-{index:04}.jsonl"), text.as_bytes())?;
            if last {
                pieces.push(transcript_md::render(&title, &compact_ndjson(text.as_bytes(), b"")));
            }
        }
        if index > 0 {
            carried += 1;
        }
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
    Ok(carried)
}

/// Text from the store or a memory file with the values srv holds secret withheld, and, for a saved file, every
/// word shaped like a key.
fn clean(text: &str, opts: &Options) -> String {
    let text = withhold::text(text);
    if opts.scrub_shape {
        super::word_scrub::scrub(&text)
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
            Err(_) => out.push_str(&super::word_scrub::scrub(line)),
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
            let cleaned = super::word_scrub::scrub(s);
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
