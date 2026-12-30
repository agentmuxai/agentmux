// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Writing an agent's transcript: the line appends to the block's `output` and
//! the agent's global zone, the order lock that keeps one block's events in line
//! order, and the announcements of a replaced or deleted transcript.
//!
//! These lived in `blockcontroller/shell/file_ops.rs` next to the terminal output
//! path, which made the store-lock warnings (`site=`) and a reader's search for
//! "where does a transcript get written" point at the terminal code. Terminal
//! output (`handle_append_block_file` for `term`) stays in `shell/`.

use std::sync::Arc;

use base64::Engine as _;

use super::{live, origin_sig, withhold};
use crate::backend::message_origin::RecordOrigin;
use crate::backend::mps;
use crate::backend::storage::filestore::off_worker::off_worker;
use crate::backend::storage::filestore::{AppendPos, FileStore};

use crate::backend::blockcontroller::shell::handle_append_block_file;

// A defined agent's transcript is written to the agent's zone in the global store only, not also to the
// block's own store (SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md §3 row 2, SPEC_AGENT_TRANSCRIPT_SINGLE_COPY_2026_10_19.md).
// There is no setting: the per-channel copy is not written for new data. Copies that already exist are not touched here.

/// Whether `zone` is a defined agent's own zone (`agent:<id>:current`), whose
/// transcript is one conversation, and not a quick-launch provider's, which
/// every pane of that provider shares.
fn is_defined_agent_zone(zone: &str) -> bool {
    zone.strip_prefix("agent:")
        .and_then(|z| z.strip_suffix(":current"))
        .is_some_and(|id| crate::backend::providers::get_provider(id).is_none())
}

/// Persist a user message the controller wrote to the agent's stdin, so
/// `parseHistoryLines` can reconstruct its `user_message` node on reopen.
///
/// A transcript record like any other (Phase 5a-3c): written to the block's
/// file and the global zone with positions, and published — so a pane reading
/// the stream by line never sees a gap where this record sits — but marked
/// `echo: "stdin"`, because the pane already shows the message (its
/// `agent-message-accepted` node) and must not add a second one. Before 5a-3c
/// this write published nothing at all.
///
/// A message a paired device sent is the exception: no pane typed it, so it
/// is stored with who sent it (`viewer::origin`) and published as a plain
/// record, which the open pane shows.
#[track_caller]
pub fn persist_user_line(
    broker: Option<&mps::Broker>,
    block_id: &str,
    data: &[u8],
    filestore: Option<&Arc<FileStore>>,
    global_output_zone: Option<&str>,
    record: Option<&RecordOrigin>,
) {
    persist_user_line_as(broker, block_id, data, filestore, global_output_zone, true, record);
}

/// [`persist_user_line`] for a message no pane typed (a jekt, a broadcast, a
/// schedule, the app API): the record is published as a plain one, which an
/// open pane shows, because no `agent-message-accepted` node stands for it.
#[track_caller]
pub fn persist_injected_user_line(
    broker: Option<&mps::Broker>,
    block_id: &str,
    data: &[u8],
    filestore: Option<&Arc<FileStore>>,
    global_output_zone: Option<&str>,
    record: Option<&RecordOrigin>,
) {
    persist_user_line_as(broker, block_id, data, filestore, global_output_zone, false, record);
}

#[track_caller]
fn persist_user_line_as(
    broker: Option<&mps::Broker>,
    block_id: &str,
    data: &[u8],
    filestore: Option<&Arc<FileStore>>,
    global_output_zone: Option<&str>,
    shown_by_pane: bool,
    record: Option<&RecordOrigin>,
) {
    // A message sent again (a retry, a usage limit's resend) is already in the transcript from its first send: one copy.
    if record.is_some_and(|r| r.resend) {
        return;
    }
    // What srv holds secret is never stored, and the record is signed over what is stored (below).
    let data = withhold::lines(data);
    let data: &[u8] = &data;
    let global = global_output_zone.and_then(|zone| {
        crate::backend::agent_session::global_transcript_store().map(|gfs| (gfs, zone))
    });
    // A message a paired device sent says so (`viewer::origin`); every one
    // says where it came from and which notes went with it.
    let from_device = crate::backend::viewer::origin::stamp(block_id, data);
    let echo = if from_device.is_none() && shown_by_pane { Some("stdin") } else { None };
    let data = from_device.as_deref().unwrap_or(data);
    let stamped;
    let data = match record {
        Some(record) => {
            stamped = crate::backend::message_origin::stamp_bytes(data, record);
            stamped.as_slice()
        }
        None => data,
    };
    // Signed last, over everything in the `amx`, for the agent (or block) the record belongs to.
    let owner = origin_sig::owner_of_zone(global_output_zone.unwrap_or(block_id));
    let signed = origin_sig::sign_line(owner, data, agentmux_common::time::now_ms());
    let data = signed.as_slice();
    append_transcript(broker, block_id, data, filestore, global, global_output_zone, echo);
}

/// `line` stored as the record of a prompt srv delivered, when it is the provider echoing one: with
/// the origin the ledger holds, signed. The echo's own `amx`, if it has one, is dropped first: only
/// srv says where a message came from (a paired device that sent it, `viewer::origin`, among it).
fn origin_of_echo(block_id: &str, line: &str, global_output_zone: Option<&str>) -> Option<String> {
    let text = origin_sig::echoed_prompt(line)?;
    let record = super::origin_ledger::take(block_id, &text)?;
    let mut value: serde_json::Value = serde_json::from_str(line).ok()?;
    value.as_object_mut()?.remove("amx");
    crate::backend::viewer::origin::stamp_record(block_id, &mut value, &text);
    let stored = format!("{value}\n");
    let stamped = crate::backend::message_origin::stamp_bytes(withhold::text(&stored).as_bytes(), &record);
    let owner = origin_sig::owner_of_zone(global_output_zone.unwrap_or(block_id));
    String::from_utf8(origin_sig::sign_line(owner, &stamped, agentmux_common::time::now_ms())).ok()
}

/// Appends one NDJSON stdout line, plus the newline the frontend's line
/// splitter needs, to the block's `output` file and `global_output_zone`.
///
/// A line that is the provider echoing a prompt srv delivered (`origin_ledger`) is stored with
/// that message's origin, signed like a record srv writes itself; any other line is stored as it is.
#[track_caller]
pub fn append_output_line(
    broker: &mps::Broker,
    block_id: &str,
    line: &str,
    filestore: Option<&Arc<FileStore>>,
    global_output_zone: Option<&str>,
) {
    append_output_line_by(broker, block_id, line, filestore, global_output_zone, None);
}

/// [`append_output_line`] for a line an agent's process wrote: besides an echo's origin, it is stored with which
/// runtime wrote it (`origin_sig::stamp_writer`), so a reader decides what the message may name by who wrote it.
#[track_caller]
pub fn append_agent_output_line(
    broker: &mps::Broker,
    block_id: &str,
    line: &str,
    filestore: Option<&Arc<FileStore>>,
    global_output_zone: Option<&str>,
    runtime: origin_sig::WriterRuntime,
) {
    append_output_line_by(broker, block_id, line, filestore, global_output_zone, Some(runtime));
}

#[track_caller]
fn append_output_line_by(
    broker: &mps::Broker,
    block_id: &str,
    line: &str,
    filestore: Option<&Arc<FileStore>>,
    global_output_zone: Option<&str>,
    writer: Option<origin_sig::WriterRuntime>,
) {
    // The echo is looked up by the words as the provider wrote them; what is stored, and signed, has nothing srv holds secret.
    let line_with_newline = origin_of_echo(block_id, line, global_output_zone)
        .or_else(|| {
            let owner = origin_sig::owner_of_zone(global_output_zone.unwrap_or(block_id));
            let stamped = origin_sig::stamp_writer(owner, &withhold::text(line), writer?, agentmux_common::time::now_ms())?;
            Some(format!("{stamped}\n"))
        })
        .unwrap_or_else(|| format!("{}\n", withhold::text(line)));
    handle_append_block_file(
        broker,
        block_id,
        crate::backend::agent_session::OUTPUT_FILE,
        line_with_newline.as_bytes(),
        filestore,
        global_output_zone,
    );
}

/// Append `data` to the global transcript zone's `output` file, creating it
/// lazily on first write, and return where it landed. Mirrors the
/// per-channel write-through in [`crate::backend::blockcontroller::shell::handle_append_block_file`]; all errors are
/// logged and swallowed (`None`) so the hot stdout path is never blocked by
/// the global store.
pub(crate) fn mirror_append_to_global(gfs: &Arc<FileStore>, zone: &str, data: &[u8]) -> Option<AppendPos> {
    use crate::backend::agent_session::OUTPUT_FILE;
    // Global zones are agent transcripts by construction — always stamp
    // (§4.4), keyed at the offset this append actually landed at (codex P2 on
    // PR #2508), in the same transaction as the append.
    let landed = append_transcript_lines(gfs, zone, OUTPUT_FILE, data, true, "global transcripts", true);
    if landed.is_some() {
        // The History pane's agent list: its size and last-active time moved.
        crate::backend::history_changed::mark();
    }
    landed
}

/// Lines moved into an agent's global zone from another copy of the conversation, with the receive times they had
/// there (`(offset in `data`, ms)`), for an agent that has no conversation in the store: decided in the transaction
/// that writes, `Ok(None)` when its current zone or an archive holds a line by then, and nothing is written.
pub(crate) fn mirror_seed_with_stamps(gfs: &Arc<FileStore>, def: &str, data: &[u8], stamps: &[(i64, i64)]) -> Result<Option<AppendPos>, String> {
    use crate::backend::agent_session::{agent_current_zone, OUTPUT_FILE, TSIDX_FILE};
    use crate::backend::storage::error::StoreError;
    use crate::backend::storage::filestore::{FileMeta, FileOpts};
    let zone = agent_current_zone(def);
    let archives = format!("agent:{def}:archive:");
    let seed = || gfs.append_lines_with_stamps_if_unused(&zone, OUTPUT_FILE, data, TSIDX_FILE, stamps, &archives);
    let landed = match seed() {
        Err(StoreError::NotFound) => {
            match gfs.make_file(&zone, OUTPUT_FILE, FileMeta::default(), FileOpts::default()) {
                Ok(()) | Err(StoreError::AlreadyExists) => {}
                Err(e) => return Err(format!("make_file: {e}")),
            }
            seed()
        }
        other => other,
    }
    .map_err(|e| format!("seed: {e}"))?;
    if landed.is_some() {
        crate::backend::history_changed::mark();
    }
    Ok(landed)
}

/// `append_lines` on a transcript file, creating it on first write (or if
/// another instance deleted it since). Whole non-blank lines only: a torn
/// last line is closed, not continued (`filestore/counter.rs`). With `stamp`,
/// the `output.tsidx` receive-time record is written in the same transaction
/// (one commit, not two). Errors are logged and swallowed.
///
/// `shared` is a write to the shared store's zone: one found corrupt (here or
/// by a reader) is not written to again in this process
/// ([`damage`](crate::backend::transcript::damage)), and the first corrupt error
/// is an incident, not only a WARN line.
fn append_transcript_lines(fs: &Arc<FileStore>, zone: &str, name: &str, data: &[u8], stamp: bool, what: &str, shared: bool) -> Option<AppendPos> {
    use crate::backend::agent_session::TSIDX_FILE;
    let append = || {
        if stamp {
            fs.append_lines_stamped(zone, name, data, TSIDX_FILE)
        } else {
            fs.append_lines(zone, name, data)
        }
    };
    append_transcript_with(fs, zone, name, what, shared, &append)
}

/// [`append_transcript_lines`] with the write itself given: it is made, and made again once the file exists.
fn append_transcript_with(
    fs: &Arc<FileStore>,
    zone: &str,
    name: &str,
    what: &str,
    shared: bool,
    append: &dyn Fn() -> Result<AppendPos, crate::backend::storage::error::StoreError>,
) -> Option<AppendPos> {
    use crate::backend::storage::error::StoreError;
    use crate::backend::transcript::damage;
    if shared && damage::is_damaged(zone) {
        return None;
    }
    let failed = |e: &StoreError| {
        if shared && damage::note_corrupt(zone, "append", e) {
            return;
        }
        tracing::warn!(zone = %zone, error = %e, "{what}: append failed");
    };
    match append() {
        Ok(pos) => return Some(pos),
        Err(StoreError::NotFound) => {}
        Err(e) => {
            failed(&e);
            return None;
        }
    }
    if let Err(e) = fs.make_file(
        zone,
        name,
        std::collections::HashMap::new(),
        crate::backend::storage::filestore::FileOpts::default(),
    ) {
        if !matches!(e, StoreError::AlreadyExists) {
            if !(shared && damage::note_corrupt(zone, "append", &e)) {
                tracing::warn!(zone = %zone, error = %e, "{what}: make_file failed; skipping write");
            }
            return None;
        }
    }
    append().map_err(|e| failed(&e)).ok()
}

/// The agent-transcript half of [`crate::backend::blockcontroller::shell::handle_append_block_file`] (Phase 5a-3,
/// SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md §6.3.7 item 5).
///
/// The block's `output` and the agent's global zone are written FIRST, and
/// the event goes out after, carrying where the records landed in each stream
/// (`pos`) and the exact byte offset in the block's file. The block's order
/// lock is held from the first write to the publish, so one block's events
/// leave in line order. Only transcripts come here: publishing after a
/// database write would add that write to every terminal keystroke echo.
///
/// `zone` is the agent's zone, given even if no global store is installed: it
/// makes this an agent stream (only those get the receive-time sidecar), and it
/// names the agent whose signature counts for what the open pane is shown
/// (`origin_sig::shown_live`: the same check a reader's lines go through).
///
/// A defined agent's line goes to the global zone only. The block's own copy is
/// still written when there is no global write to rely on: a fenced writer (it
/// passes no global zone), a quick-launch pane (a provider's shared zone), or a
/// global write that failed (the line must not be lost).
///
/// The event carries each line as `shown_live` gives it: a signed `amx` marked
/// `verified`, any other taken out. A new caller still vets or signs its lines
/// first (`origin_sig`), so that nothing unsigned is stored.
#[track_caller]
pub(crate) fn append_transcript(
    broker: Option<&mps::Broker>,
    block_id: &str,
    data: &[u8],
    filestore: Option<&Arc<FileStore>>,
    global: Option<(&Arc<FileStore>, &str)>,
    zone: Option<&str>,
    echo: Option<&str>,
) {
    let stamp_tsidx = zone.is_some();
    let owner = origin_sig::owner_of_zone(zone.unwrap_or(block_id));
    // The records exactly as they are written (`append_lines` normalizes to
    // complete, non-blank lines): the event carries the same lines as a read
    // gives them, and its `offset` is where they landed in the file (review of
    // #3635). Nothing to write, nothing to announce.
    // The last guard, for a writer that did not go through the ones above: a line already withheld has nothing to change,
    // so a signed record stays as it was signed.
    let data = withhold::lines(data);
    let records = crate::backend::storage::filestore::normalized_records(&data);
    if records.is_empty() {
        return;
    }
    let _order = transcript_order_lock(block_id);
    live::enter(block_id, filestore, global);
    if !stamp_tsidx {
        append_lines_run(broker, block_id, owner, &records, filestore, global, stamp_tsidx, echo);
        return;
    }
    // An agent stream: the fragments of a reply in progress are held in `output.live`, not in `output`.
    let global_only = global.is_some_and(|(_, zone)| is_defined_agent_zone(zone));
    let targets = live::targets(block_id, filestore, global);
    if let Some(left) = live::recover_once(block_id, &targets, global_only) {
        if !left.is_empty() {
            append_lines_run(broker, block_id, owner, &left, filestore, global, stamp_tsidx, None);
        }
    }
    for run in live::plan(block_id, &records) {
        match run {
            live::Run::Lines(lines) => append_lines_run(broker, block_id, owner, &lines, filestore, global, stamp_tsidx, echo),
            live::Run::Fragments(lines) => {
                live::append_fragments(block_id, &targets, &lines, global_only);
                publish_fragments(broker, block_id, owner, &lines);
                if let Some((_, zone)) = global {
                    crate::backend::token_ledger::note_fragments(zone, &lines);
                }
            }
            live::Run::ClearLive => {
                live::clear(&targets);
                live::clear_held_live(block_id);
            }
        }
    }
}

/// A line AgentMux puts into a transcript from a pane that need not be the one running the agent (a turn it refused).
/// The line is added and nothing else: the reply in progress in the agent's shared live file may be another pane's, or
/// another AgentMux's, still streaming, so it is neither recovered as cut off nor cleared.
#[track_caller]
pub fn append_note_line(
    broker: &mps::Broker,
    block_id: &str,
    line: &str,
    filestore: Option<&Arc<FileStore>>,
    global_output_zone: Option<&str>,
) {
    let global = global_output_zone
        .and_then(|zone| crate::backend::agent_session::global_transcript_store().map(|gfs| (gfs, zone)));
    let data = format!("{line}\n");
    let data = origin_sig::drop_unsigned_amx(global_output_zone.unwrap_or(block_id), data.as_bytes());
    append_note(Some(broker), block_id, &data, filestore, global, global_output_zone);
}

#[track_caller]
pub(crate) fn append_note(
    broker: Option<&mps::Broker>,
    block_id: &str,
    data: &[u8],
    filestore: Option<&Arc<FileStore>>,
    global: Option<(&Arc<FileStore>, &str)>,
    zone: Option<&str>,
) {
    let owner = origin_sig::owner_of_zone(zone.unwrap_or(block_id));
    let data = withhold::lines(data);
    let records = crate::backend::storage::filestore::normalized_records(&data);
    if records.is_empty() {
        return;
    }
    let _order = transcript_order_lock(block_id);
    live::enter(block_id, filestore, global);
    append_lines_run(broker, block_id, owner, &records, filestore, global, zone.is_some(), None);
}

/// Tell the block's panes of fragment lines held in the live file. The event names no position: the
/// pane's cursor takes an event it cannot place as it did before positions, so the feed is as it was.
fn publish_fragments(broker: Option<&mps::Broker>, block_id: &str, owner: &str, records: &[u8]) {
    let Some(broker) = broker else { return };
    let event_data = mps::WSFileEventData {
        zoneid: block_id.to_string(),
        filename: crate::backend::agent_session::OUTPUT_FILE.to_string(),
        fileop: mps::FILE_OP_APPEND.to_string(),
        data64: base64::engine::general_purpose::STANDARD.encode(origin_sig::shown_live(owner, records)),
        offset: None,
        pos: Vec::new(),
        echo: None,
    };
    broker.publish_event::<crate::backend::mps_events::BlockFile>(&event_data, vec![format!("block:{block_id}")], 0);
}

/// Write complete lines to the block's `output` and the agent's global zone, then announce them with
/// where they landed. The caller holds the block's order lock and has put the lines in order.
#[allow(clippy::too_many_arguments)]
fn append_lines_run(
    broker: Option<&mps::Broker>,
    block_id: &str,
    owner: &str,
    records: &[u8],
    filestore: Option<&Arc<FileStore>>,
    global: Option<(&Arc<FileStore>, &str)>,
    stamp_tsidx: bool,
    echo: Option<&str>,
) {
    use crate::backend::agent_session::OUTPUT_FILE;
    let mut offset = None;
    let mut pos = Vec::new();
    // Whether any copy was written (a copy in a file that isn't counted has no position).
    let mut stored = false;
    // The agent's zone first; the block's copy only if that failed.
    let global_only = global.is_some_and(|(_, zone)| is_defined_agent_zone(zone));
    let mut global_pos = None;
    if global_only {
        if let Some((gfs, zone)) = global {
            // Lines only the block's own copy holds (an earlier shared append failed) go to the shared transcript
            // first, in order, so it is never missing a line the block's copy has once it takes appends again.
            let mut held = live::take_unshared(block_id);
            let mut caught_up = true;
            if !held.is_empty() {
                caught_up = mirror_append_to_global(gfs, zone, &held).is_some();
                if caught_up {
                    held.clear();
                }
            }
            global_pos = Some(if caught_up { mirror_append_to_global(gfs, zone, &records) } else { None });
            if global_pos.as_ref().is_some_and(Option::is_none) {
                // The block's own copy takes this line below.
                held.extend_from_slice(&records);
            }
            live::put_unshared(block_id, gfs, zone, held);
        }
    }
    let write_block_copy = !global_only || global_pos.as_ref().is_some_and(Option::is_none);
    if let Some(fs) = filestore.filter(|_| write_block_copy) {
        if let Some(p) = append_transcript_lines(fs, block_id, OUTPUT_FILE, &records, stamp_tsidx, "filestore", false) {
            // Past the `\n` that closed a torn last line, if one was written.
            offset = Some(p.records_offset.max(0) as u64);
            stored = true;
            if let Some(c) = p.counted {
                pos.push(mps::StreamPos { stream: format!("b:{block_id}"), gen: c.gen, line: c.first_line, lines: c.lines });
            }
        }
    }
    if let Some((gfs, zone)) = global {
        let landed = match global_pos {
            Some(done) => done,
            None => mirror_append_to_global(gfs, zone, &records),
        };
        // The Audit's index of tool calls and turns, for what the agent wrote (not srv's echo of a message it sent).
        if echo.is_none() {
            let at = landed.as_ref().map(|p| p.records_offset.max(0) as u64);
            crate::backend::audit_activity::note_records(block_id, zone, &records, at);
            // What its calls used, against the task it held (the per-task token ledger).
            crate::backend::token_ledger::note_records(zone, &records);
            // Which learned skills it used, for when an unused one goes stale.
            crate::backend::learned_skills::usage::note_records(zone, &records);
        } else {
            // A prompt srv delivered: its origin is the cause of the call that answers it.
            crate::backend::token_ledger::note_prompt(zone, &records);
        }
        stored |= landed.is_some();
        if let Some(c) = landed.and_then(|p| p.counted) {
            pos.push(mps::StreamPos { stream: format!("g:{zone}"), gen: c.gen, line: c.first_line, lines: c.lines });
        }
    }
    // A paired device's message gets its Audit row, with where its line landed.
    crate::backend::viewer::audit::note_landed(block_id, &records, &pos, stored);

    let event_data = mps::WSFileEventData {
        zoneid: block_id.to_string(),
        filename: OUTPUT_FILE.to_string(),
        fileop: mps::FILE_OP_APPEND.to_string(),
        data64: base64::engine::general_purpose::STANDARD.encode(origin_sig::shown_live(owner, records)),
        offset,
        pos,
        echo: echo.map(str::to_string),
    };
    // No broker (a controller built without one): written, not announced.
    if let Some(broker) = broker {
        broker.publish_event::<crate::backend::mps_events::BlockFile>(&event_data, vec![format!("block:{block_id}")], 0);
    }
}

/// Run `f` holding `block_id`'s transcript order lock — the lock every append
/// holds from its first write to its publish (see [`append_transcript`]).
/// A replace or delete of the block's transcript, and its announcement
/// ([`publish_transcript_changed`]), run inside it, so no append's write and
/// event can interleave with them and one block's events stay in order
/// (review of #3636). `f` must not append to the same block: the lock isn't
/// reentrant.
#[track_caller]
pub fn with_transcript_order<T>(block_id: &str, f: impl FnOnce() -> T) -> T {
    let _order = transcript_order_lock(block_id);
    f()
}

/// Tell a block's panes that its transcript `output` was replaced or deleted
/// as a whole (Phase 5a-3), so an open pane resyncs at once instead of on its
/// next read. `fileop` is [`mps::FILE_OP_REPLACE`] — with the new generation
/// and line count read from `filestore` — or [`mps::FILE_OP_DELETE`]. Call it,
/// with the replace or delete itself, inside [`with_transcript_order`].
pub fn publish_transcript_changed(
    broker: &mps::Broker,
    block_id: &str,
    fileop: &str,
    filestore: &FileStore,
    mstore: &crate::backend::storage::store::Store,
) {
    let source = crate::backend::transcript::source::TranscriptSource::resolve(filestore, mstore, block_id);
    publish_transcript_changed_from(broker, block_id, fileop, filestore, &source);
}

/// [`publish_transcript_changed`] with the transcript's source resolved. The
/// position names the block's own stream when it has a counted copy, the
/// agent's zone otherwise (a defined agent written to the zone only, which is
/// the stream its pane follows).
pub(crate) fn publish_transcript_changed_from(
    broker: &mps::Broker,
    block_id: &str,
    fileop: &str,
    filestore: &FileStore,
    source: &crate::backend::transcript::source::TranscriptSource<'_>,
) {
    use crate::backend::agent_session::OUTPUT_FILE;
    let pos_in = |fs: &FileStore, zone: &str, stream: String| match fs.line_state(zone, OUTPUT_FILE) {
        Ok(Some(state)) => state
            .counted
            .map(|c| vec![mps::StreamPos { stream, gen: c.gen, line: 0, lines: c.lines }])
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut pos = pos_in(filestore, block_id, format!("b:{block_id}"));
    if pos.is_empty() && source.global {
        pos = pos_in(source.fs, &source.zone, format!("g:{}", source.zone));
    }
    let event_data = mps::WSFileEventData {
        zoneid: block_id.to_string(),
        filename: OUTPUT_FILE.to_string(),
        fileop: fileop.to_string(),
        data64: String::new(),
        offset: None,
        pos,
        echo: None,
    };
    broker.publish_event::<crate::backend::mps_events::BlockFile>(&event_data, vec![format!("block:{block_id}")], 0);
}

/// A wait for the order lock this long is logged, with who asked.
const SLOW_ORDER_LOCK: std::time::Duration = std::time::Duration::from_millis(500);

/// Serializes one block's transcript appends with their publish (see
/// [`append_transcript`]). Striped rather than per block: bounded memory and
/// nothing to clean up; two blocks that share a stripe only wait for each
/// other's append.
///
/// The holder writes to the store under it, so while one write is slow every later
/// append on the stripe waits here. That wait is made off the runtime's workers, as
/// the store's own is (`FileStore::lock_conn`): waiters left on them stall the runtime.
#[track_caller]
fn transcript_order_lock(block_id: &str) -> std::sync::MutexGuard<'static, ()> {
    use std::hash::{Hash, Hasher};
    const STRIPES: usize = 64;
    static LOCKS: [std::sync::Mutex<()>; STRIPES] = [const { std::sync::Mutex::new(()) }; STRIPES];
    let mut h = std::collections::hash_map::DefaultHasher::new();
    block_id.hash(&mut h);
    let lock = &LOCKS[(h.finish() % STRIPES as u64) as usize];
    let asked = std::time::Instant::now();
    let guard = match lock.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => off_worker(|| lock.lock().unwrap_or_else(|e| e.into_inner())),
    };
    let waited = asked.elapsed();
    if waited >= SLOW_ORDER_LOCK {
        let site = std::panic::Location::caller();
        tracing::warn!(site = %site, waited_ms = waited.as_millis() as u64, "transcript: slow to get the order lock");
    }
    guard
}

/// Resolve a block's GLOBAL transcript zone (`agent:<defId>:current`) from its
/// `agentId` meta, looking the block up in `mstore`. Returns `None` for
/// non-agent blocks, when there's no store, or when the block can't be loaded —
/// the caller then passes `None` and no global mirror happens. Shared by the
/// subprocess / persistent / acp agent controllers.
pub fn resolve_global_output_zone(
    mstore: &Option<Arc<crate::backend::storage::store::Store>>,
    block_id: &str,
) -> Option<String> {
    resolve_global_output_zone_with(
        mstore,
        block_id,
        crate::backend::agent_session::global_transcript_store().is_some(),
        RESYNC_BROKER.get().map(|b| b.as_ref()),
    )
}

/// [`resolve_global_output_zone`] with whether the global transcript store opened. Without it nothing is written to the
/// agent's zone and a pane reads its own copy, which an archive deleted: the marker is then what keeps Restore reachable.
pub(crate) fn resolve_global_output_zone_with(
    mstore: &Option<Arc<crate::backend::storage::store::Store>>,
    block_id: &str,
    store_available: bool,
    broker: Option<&mps::Broker>,
) -> Option<String> {
    let store = mstore.as_ref()?;
    let block = store
        .must_get::<crate::backend::obj::Block>(block_id)
        .ok()?;
    let zone = crate::backend::agent_session::agent_zone_for_block_meta(&block.meta);
    // Every writer of a defined agent's transcript asks for its zone first, so this is where a session that writes output
    // again stops being an archived one: a marker left from an earlier archive would hide its output behind an ARCHIVED badge
    // and make the pane read the block's own (empty) copy instead of the agent's transcript. Only for a pane that reads that
    // zone: a pane without a defined agent (a quick launch's provider key, no agent) keeps its history only in the block's
    // own copy, which an archive deletes, so its marker is what keeps Restore reachable; a Restore clears it when the pane
    // has newer output (`session_archive::restore_session_output`).
    let reads_zone = zone.is_some()
        && store_available
        && crate::backend::providers::get_provider(&crate::backend::obj::meta_get_string(&block.meta, "agentId", "")).is_none();
    let archived = block
        .meta
        .get(crate::backend::session_archive::META_SESSION_ARCHIVED_AT)
        .and_then(|v| v.as_i64())
        .is_some_and(|v| v > 0);
    if reads_zone && archived {
        match crate::backend::session_archive::clear_archive_marker(store, block_id) {
            Ok(()) => {
                tracing::info!(block_id = %block_id, "session:archived_at cleared: the session is writing output again");
                if let Some(broker) = broker {
                    publish_resync(broker, block_id);
                    publish_block_changed(broker, store, block_id);
                }
            }
            Err(e) => tracing::warn!(block_id = %block_id, error = %e, "could not clear the archive marker of a session that is writing output"),
        }
    }
    zone
}

/// Tells every window the block's meta changed: a pane reads its ARCHIVED strip from `session:archived_at`, and a change of
/// it made by srv itself (a session writing again, an archive, a Restore) reaches an open pane only through this.
pub fn publish_block_changed(broker: &mps::Broker, store: &crate::backend::storage::store::Store, block_id: &str) {
    if let Ok(oref) = crate::backend::oref::ORef::parse(&format!("block:{block_id}")) {
        crate::backend::wcore::event::send_mux_obj_update(broker, store, &oref);
    }
}

static RESYNC_BROKER: std::sync::OnceLock<Arc<mps::Broker>> = std::sync::OnceLock::new();

/// The broker open panes are told through when a transcript's source changes from code that has none at hand (the archive
/// marker cleared by a writer). Set once, at srv start.
pub fn install_resync_broker(broker: Arc<mps::Broker>) {
    let _ = RESYNC_BROKER.set(broker);
}

/// Tells the block's open panes to read the transcript again, from where it is now (a `replace` event with no position:
/// the pane resets and joins the stream afresh). Without it a pane that was reading the block's empty copy would keep
/// showing it until it reloaded.
fn publish_resync(broker: &mps::Broker, block_id: &str) {
    let event_data = mps::WSFileEventData {
        zoneid: block_id.to_string(),
        filename: crate::backend::agent_session::OUTPUT_FILE.to_string(),
        fileop: mps::FILE_OP_REPLACE.to_string(),
        data64: String::new(),
        offset: None,
        pos: Vec::new(),
        echo: None,
    };
    broker.publish_event::<crate::backend::mps_events::BlockFile>(&event_data, vec![format!("block:{block_id}")], 0);
}

#[cfg(test)]
mod damage_tests {
    use super::*;
    use crate::backend::storage::filestore::{FileMeta, FileOpts};
    use crate::backend::transcript::damage::{self, test_support};

    const LINE: &[u8] = b"{\"type\":\"user\"}
";

    fn own_copy(own: &FileStore, block: &str) -> Vec<u8> {
        own.read_file(block, "output").unwrap().unwrap_or_default()
    }

    #[test]
    fn a_corrupt_error_on_the_shared_zone_marks_it_and_the_blocks_copy_keeps_the_line() {
        for n in [1, 2] {
            let (own, gfs) = (Arc::new(FileStore::open_in_memory().unwrap()), Arc::new(FileStore::open_in_memory().unwrap()));
            test_support::corrupt(&gfs);
            let (block, zone) = (format!("blk-damage-append-{n}"), format!("agent:damage-append-{n}:current"));
            assert!(!damage::is_damaged(&zone));
            append_transcript(None, &block, LINE, Some(&own), Some((&gfs, zone.as_str())), Some(&zone), None);
            assert!(damage::is_damaged(&zone), "attempt {n}: the first corrupt error marks the zone");
            assert_eq!(own_copy(&own, &block), LINE, "attempt {n}: the block's copy has the line, so nothing is lost");
        }
    }

    #[test]
    fn a_damaged_zone_is_not_written_to_again_but_the_blocks_copy_is() {
        let (own, gfs) = (Arc::new(FileStore::open_in_memory().unwrap()), Arc::new(FileStore::open_in_memory().unwrap()));
        let (block, zone) = ("blk-damage-append-3", "agent:damage-append-3:current");
        // The shared store is healthy again (or was never what failed): the zone stays out of it.
        damage::note_corrupt(zone, "append", &StoreError::Sqlite(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            None,
        )));
        use crate::backend::storage::error::StoreError;
        append_transcript(None, block, LINE, Some(&own), Some((&gfs, zone)), Some(zone), None);
        append_transcript(None, block, LINE, Some(&own), Some((&gfs, zone)), Some(zone), None);
        assert!(gfs.stat(zone, "output").unwrap().is_none(), "nothing was sent to the shared store");
        assert_eq!(own_copy(&own, block), [LINE, LINE].concat());
        assert!(mirror_append_to_global(&gfs, zone, LINE).is_none());
    }

    #[test]
    fn a_zone_that_is_not_damaged_is_written_as_before() {
        let (own, gfs) = (Arc::new(FileStore::open_in_memory().unwrap()), Arc::new(FileStore::open_in_memory().unwrap()));
        let (block, zone) = ("blk-damage-append-4", "agent:damage-append-4:current");
        gfs.make_file(zone, "output", FileMeta::default(), FileOpts::default()).unwrap();
        append_transcript(None, block, LINE, Some(&own), Some((&gfs, zone)), Some(zone), None);
        assert_eq!(gfs.read_file(zone, "output").unwrap().unwrap(), LINE);
        assert!(!damage::is_damaged(zone));
    }
}

/// An append waiting for the order lock leaves the runtime's workers free.
#[cfg(test)]
mod order_lock_tests {
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};

    use super::{append_output_line, with_transcript_order};
    use crate::backend::mps;
    use crate::backend::storage::filestore::FileStore;

    const HOLD: Duration = Duration::from_millis(600);
    const CALLERS: usize = 6;

    /// Runs `hold` on a plain thread (it says when it holds, then keeps it for `HOLD`) and `call` in more tasks than
    /// there are workers meanwhile. The longest gap between ticks of an unrelated task that sleeps 10 ms at a time.
    async fn longest_tick_gap(
        hold: impl FnOnce(mpsc::Sender<()>) + Send + 'static,
        call: impl Fn() + Send + Sync + 'static,
    ) -> Duration {
        let (held_tx, held_rx) = mpsc::channel();
        let holder = std::thread::spawn(move || hold(held_tx));
        tokio::task::spawn_blocking(move || held_rx.recv().unwrap()).await.unwrap();

        let call = Arc::new(call);
        let tasks: Vec<_> = (0..CALLERS)
            .map(|_| {
                let call = call.clone();
                tokio::spawn(async move { call() })
            })
            .collect();

        let started = Instant::now();
        let mut last = Instant::now();
        let mut longest = Duration::ZERO;
        while started.elapsed() < HOLD {
            tokio::time::sleep(Duration::from_millis(10)).await;
            longest = longest.max(last.elapsed());
            last = Instant::now();
        }
        for t in tasks {
            t.await.unwrap();
        }
        holder.join().unwrap();
        longest
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn appends_queued_behind_a_held_store_do_not_stall_the_runtime() {
        const BLOCK: &str = "blk-order-lock-store";
        let fs = Arc::new(FileStore::open_in_memory().unwrap());
        let (held, written) = (fs.clone(), fs.clone());
        let gap = longest_tick_gap(
            move |holding| {
                let _conn = held.lock_conn();
                holding.send(()).unwrap();
                std::thread::sleep(HOLD);
            },
            move || append_output_line(&mps::Broker::new(), BLOCK, r#"{"type":"a"}"#, Some(&written), None),
        )
        .await;
        assert!(gap < Duration::from_millis(250), "the runtime stalled for {gap:?} while appends queued on one block");
        let stored = fs.read_file(BLOCK, "output").unwrap().unwrap();
        assert_eq!(stored.iter().filter(|b| **b == b'\n').count(), CALLERS, "every queued append was written");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn waiters_on_the_order_lock_itself_do_not_stall_the_runtime() {
        const BLOCK: &str = "blk-order-lock-held";
        let gap = longest_tick_gap(
            |holding| {
                with_transcript_order(BLOCK, || {
                    holding.send(()).unwrap();
                    std::thread::sleep(HOLD);
                })
            },
            || with_transcript_order(BLOCK, || ()),
        )
        .await;
        assert!(gap < Duration::from_millis(250), "the runtime stalled for {gap:?} while waiting on the order lock");
    }
}

#[cfg(test)]
#[path = "live_origin_tests.rs"]
pub(crate) mod live_origin_tests;

/// The canary: a value srv holds secret is seeded, written every way srv writes a transcript line, and read back.
#[cfg(test)]
mod withhold_tests {
    use super::*;
    use crate::backend::message_origin::{MessageOrigin, RecordOrigin};
    use crate::backend::storage::store::Store;
    use serde_json::json;

    const KEY: &str = "canary-instance-key-7741-QzXw";
    const TOKEN: &str = "canary-agent-token-9082-LmNo";
    const VAULT: &str = "canary-vault-value-5513-RsTu";

    fn seed() {
        for value in [KEY, TOKEN, VAULT] {
            withhold::register(value);
        }
    }

    fn user_line(text: &str) -> Vec<u8> {
        format!("{}\n", json!({ "type": "user", "message": { "role": "user", "content": text } })).into_bytes()
    }

    fn stored(fs: &FileStore, zone: &str) -> String {
        String::from_utf8(fs.read_file(zone, "output").unwrap().unwrap_or_default()).unwrap()
    }

    #[test]
    fn nothing_srv_holds_secret_reaches_a_stored_transcript_by_any_writer() {
        seed();
        let (own, gfs) = (Arc::new(FileStore::open_in_memory().unwrap()), Arc::new(FileStore::open_in_memory().unwrap()));
        let (block, zone) = ("blk-withhold-all", "agent:withhold-all:current");
        let broker = mps::Broker::new();
        // The agent's process: a tool result that printed its environment, its own text, a streamed delta.
        for line in [
            json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": format!("AUTH={KEY}\nAGENT={TOKEN}") }] } }),
            json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": format!("the key is {VAULT}") }] } }),
            json!({ "type": "stream_event", "event": { "delta": { "text": VAULT } } }),
        ] {
            append_agent_output_line(&broker, block, &line.to_string(), Some(&own), Some(zone), origin_sig::WriterRuntime::Host);
        }
        // What srv writes for a person: a typed message and an injected one.
        let origin = RecordOrigin::new(MessageOrigin::user());
        persist_user_line(None, block, &user_line(&format!("use {KEY}")), Some(&own), Some(zone), Some(&origin));
        persist_injected_user_line(None, block, &user_line(&format!("note {TOKEN}")), Some(&own), Some(zone), Some(&origin));
        // A writer that goes straight to the append, and the agent's zone.
        append_transcript(None, block, &user_line(&format!("raw {VAULT}")), Some(&own), Some((&gfs, zone)), Some(zone), None);

        for (what, text) in [("the block's copy", stored(&own, block)), ("the agent's zone", stored(&gfs, zone))] {
            for canary in [KEY, TOKEN, VAULT] {
                assert!(!text.contains(canary), "{what} holds {canary}");
            }
        }
        let text = stored(&gfs, zone);
        assert!(text.contains(withhold::MARK), "the agent's zone has the marks: {text}");
    }

    #[test]
    fn a_record_srv_signed_still_verifies_with_a_value_withheld_from_its_words() {
        seed();
        let (fs, ms) = (Arc::new(FileStore::open_in_memory().unwrap()), Arc::new(Store::open_in_memory().unwrap()));
        let block = "blk-withhold-sig";
        let record = RecordOrigin::new(MessageOrigin::from_sender("agent1"));
        persist_injected_user_line(None, block, &user_line(&format!("note {TOKEN}")), Some(&fs), None, Some(&record));
        let read = crate::backend::transcript::tail::tail_lines(&ms, &fs, block, 10).unwrap().lines;
        assert_eq!(read.len(), 1);
        let line: serde_json::Value = serde_json::from_str(&read[0]).unwrap();
        assert_eq!(line["amx"]["verified"], true, "the signature covers what is stored: {line}");
        assert_eq!(line["message"]["content"], format!("note {}", withhold::MARK));
    }

    #[test]
    fn a_line_with_nothing_to_withhold_is_stored_byte_for_byte() {
        seed();
        let (own, gfs) = (Arc::new(FileStore::open_in_memory().unwrap()), Arc::new(FileStore::open_in_memory().unwrap()));
        let (block, zone) = ("blk-withhold-none", "agent:withhold-none:current");
        let line = b"{\"type\":\"assistant\",\"message\":{\"content\":\"nothing secret\"}}\n";
        append_transcript(None, block, line, Some(&own), Some((&gfs, zone)), Some(zone), None);
        assert_eq!(stored(&own, block), "", "a defined agent's line is not also written to the block");
        assert_eq!(stored(&gfs, zone).as_bytes(), line);
    }
}
