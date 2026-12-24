// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The live file of a streaming reply (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 4).
//!
//! While a reply streams, its fragments (`stream_event` lines) go to `output.live`, a second file in
//! the agent's zone, and to the pane's feed as events with no position, as the pane takes them today.
//! `output` never receives a fragment unless it cannot be proven redundant (see
//! [`compact::LiveReply`]). When a message has stopped and every block of it is in a complete line,
//! its fragments leave `output.live`. At a turn boundary, what is left of a cut-off reply becomes
//! one interrupted `assistant` line in `output`, before the boundary line.
//!
//! A kill leaves `output.live` behind. The first write to a block after a start looks at it: the
//! leftovers are reassembled against the last complete lines of `output`, appended, and the file is
//! emptied.
//!
//! Readers of `output` see no fragments. A pane opened mid-reply gets the rest of the reply from the
//! feed and the whole of it from `output` once the block completes.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use super::compact::{recover_live, LiveReply};
use crate::backend::agent_session::OUTPUT_FILE;
use crate::backend::storage::error::StoreError;
use crate::backend::storage::filestore::{FileOpts, FileStore};

/// The file in an agent's zone that holds the fragments of the reply in progress.
pub const LIVE_FILE: &str = "output.live";

/// How much of the end of `output` a recovery reads to find the complete lines of a cut-off reply.
const RECOVERY_TAIL_BYTES: i64 = 4 << 20;

#[derive(Default)]
struct State {
    reply: LiveReply,
    /// The live file has been looked at since this process started, or since the block went to another conversation.
    looked: bool,
    /// The shared store and zone the block last wrote to: all that is here belongs to the conversation in it.
    at: Option<(Arc<FileStore>, String)>,
    /// The shared zone that `unshared` and `held_live` were kept for, and the store it is in.
    held_zone: String,
    held_shared: Option<Arc<FileStore>>,
    /// Complete lines only the block's own copy of `output` holds, because the append to the shared transcript failed:
    /// the next shared append sends them first (see `append.rs`).
    unshared: Vec<u8>,
    /// Fragment lines only the block's own live file holds, because the append to the shared live file failed: the next
    /// fragment append sends them first, and the block's own live file is then emptied.
    held_live: Vec<u8>,
    /// The block's own live file those fragments were written to.
    held_live_own: Option<(Arc<FileStore>, String)>,
}

/// The most lines (or fragments) held back this way for one block. Past it the shared transcript is not caught up from
/// memory: the block's own copy has them all, and the copies pass reconciles it later.
const UNSHARED_CAP: usize = 16 << 20;

/// The block's next lines belong to the conversation in the shared zone `global`. When that is another one than it last
/// wrote to (the pane went from one agent to another), the reply in progress and the lines held back are the other one's
/// and are dropped, with the block's own live file that kept its fragments: nothing of one conversation is ever written
/// into another. The zone left keeps its live file, for its own recovery. A write that names no shared zone changes
/// nothing: it says nothing about whose it is.
pub(crate) fn enter(block_id: &str, filestore: Option<&Arc<FileStore>>, global: Option<(&Arc<FileStore>, &str)>) {
    let Some((fs, zone)) = global else { return };
    let left = {
        let mut states = STATES.lock().unwrap_or_else(|e| e.into_inner());
        let st = states.entry(block_id.to_string()).or_default();
        let left = st.at.as_ref().is_some_and(|(was_fs, was)| was != zone || !Arc::ptr_eq(was_fs, fs));
        if left {
            *st = State::default();
        }
        st.at = Some((fs.clone(), zone.to_string()));
        left
    };
    if let Some(own) = filestore.filter(|_| left) {
        let _ = own.delete_file(block_id, LIVE_FILE);
    }
}

/// Take the lines the shared transcript lacks, in order; empty when it has everything.
pub(crate) fn take_unshared(block_id: &str) -> Vec<u8> {
    let mut states = STATES.lock().unwrap_or_else(|e| e.into_inner());
    states.get_mut(block_id).map(|st| std::mem::take(&mut st.unshared)).unwrap_or_default()
}

/// Remember the lines the shared transcript `zone` still lacks (empty: it lacks none).
pub(crate) fn put_unshared(block_id: &str, shared: &Arc<FileStore>, zone: &str, lines: Vec<u8>) {
    let mut states = STATES.lock().unwrap_or_else(|e| e.into_inner());
    if lines.is_empty() {
        if let Some(st) = states.get_mut(block_id) {
            st.unshared = Vec::new();
        }
    } else if lines.len() > UNSHARED_CAP {
        tracing::warn!(block = %block_id, bytes = lines.len(), "transcript: too much is held only in the block's own copy to send it from memory");
    } else {
        let st = states.entry(block_id.to_string()).or_default();
        st.held_zone = zone.to_string();
        st.held_shared = Some(shared.clone());
        st.unshared = lines;
    }
}

/// Send the lines only the block's own copy holds to the shared transcript `shared` now, instead of with the next
/// append, for a caller about to take the zone as the whole conversation. Kept for that append if this fails too.
pub(crate) fn send_unshared(block_id: &str, shared: &FileStore) {
    let taken = {
        let mut states = STATES.lock().unwrap_or_else(|e| e.into_inner());
        states
            .get_mut(block_id)
            .filter(|st| !st.unshared.is_empty())
            .and_then(|st| {
                let held_in = st.held_shared.clone().filter(|held_in| std::ptr::eq(Arc::as_ptr(held_in), shared))?;
                Some((held_in, st.held_zone.clone(), std::mem::take(&mut st.unshared)))
            })
    };
    let Some((gfs, zone, lines)) = taken else { return };
    if super::append::mirror_append_to_global(&gfs, &zone, &lines).is_none() {
        put_unshared(block_id, &gfs, &zone, lines);
    }
}

/// Take the fragments the shared live file lacks, and the block's own live file that holds them.
fn take_held_live(block_id: &str) -> (Vec<u8>, Option<(Arc<FileStore>, String)>) {
    let mut states = STATES.lock().unwrap_or_else(|e| e.into_inner());
    states.get_mut(block_id).map_or_else(Default::default, |st| (std::mem::take(&mut st.held_live), st.held_live_own.take()))
}

fn put_held_live(block_id: &str, shared: &Arc<FileStore>, zone: &str, held: Vec<u8>, own: Option<(Arc<FileStore>, String)>) {
    let mut states = STATES.lock().unwrap_or_else(|e| e.into_inner());
    if held.is_empty() {
        if let Some(st) = states.get_mut(block_id) {
            st.held_live = Vec::new();
            st.held_live_own = None;
        }
    } else if held.len() > UNSHARED_CAP {
        tracing::warn!(block = %block_id, bytes = held.len(), "transcript live file: too much is held only in the block's own copy to send it from memory");
    } else {
        let st = states.entry(block_id.to_string()).or_default();
        st.held_zone = zone.to_string();
        st.held_shared = Some(shared.clone());
        st.held_live = held;
        st.held_live_own = own.or(st.held_live_own.take());
    }
}

/// The live files were just emptied: nothing is held for them any more.
pub(crate) fn clear_held_live(block_id: &str) {
    let mut states = STATES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(st) = states.get_mut(block_id) {
        st.held_live = Vec::new();
        st.held_live_own = None;
    }
}

/// A zone's conversation is about to leave it (an archive): what was held in memory for it belongs to that conversation.
/// The lines the zone lacks are appended to it, so the archive has them. The fragments of a reply that did not finish
/// are returned (the shared live file lacks them): `settle` reassembles them after the shared file's own, and the
/// block's own live file that kept them is removed. Without this the next conversation's first append would receive
/// the old one's lines.
fn release_held(fs: &FileStore, zone: &str) -> Vec<u8> {
    let drained: Vec<(Vec<u8>, Vec<u8>, Option<(Arc<FileStore>, String)>)> = {
        let mut states = STATES.lock().unwrap_or_else(|e| e.into_inner());
        // The reply in progress belongs to the conversation that is leaving: the live file gives it to the archive, and
        // what is in memory must not be written again into the next conversation.
        for st in states.values_mut().filter(|st| st.at.as_ref().is_some_and(|(at_fs, at)| at == zone && std::ptr::eq(Arc::as_ptr(at_fs), fs))) {
            st.reply.reset();
        }
        states
            .values_mut()
            .filter(|st| st.held_zone == zone && st.held_shared.as_ref().is_some_and(|held_in| std::ptr::eq(Arc::as_ptr(held_in), fs)))
            .map(|st| (std::mem::take(&mut st.unshared), std::mem::take(&mut st.held_live), st.held_live_own.take()))
            .collect()
    };
    let mut fragments = Vec::new();
    for (lines, held, own) in drained {
        if !lines.is_empty() {
            if let Err(e) = fs.append_data(zone, OUTPUT_FILE, &lines) {
                tracing::warn!(zone = %zone, error = %e, "transcript: lines held for the zone could not be added before its archive");
            }
        }
        fragments.extend_from_slice(&held);
        if let Some((own_fs, own_zone)) = own {
            let _ = own_fs.delete_file(&own_zone, LIVE_FILE);
        }
    }
    fragments
}

static STATES: LazyLock<Mutex<HashMap<String, State>>> = LazyLock::new(Default::default);

/// One step of an append, in order.
pub(crate) enum Run {
    /// Fragment lines, for the live file and an unpositioned event.
    Fragments(Vec<u8>),
    /// Complete lines, for `output`.
    Lines(Vec<u8>),
    /// The held fragments are redundant now: empty the live file.
    ClearLive,
}

fn push(runs: &mut Vec<Run>, fragment: bool, line: &[u8]) {
    match runs.last_mut() {
        Some(Run::Fragments(b)) if fragment => {
            b.extend_from_slice(line);
            b.push(b'\n');
        }
        Some(Run::Lines(b)) if !fragment => {
            b.extend_from_slice(line);
            b.push(b'\n');
        }
        _ => {
            let mut b = line.to_vec();
            b.push(b'\n');
            runs.push(if fragment { Run::Fragments(b) } else { Run::Lines(b) });
        }
    }
}

/// Split `records` (complete lines, each ending in a newline) into the runs to write, feeding the
/// block's reply tracker in line order. Not UTF-8 is not JSON: such a line is a complete line.
pub(crate) fn plan(block_id: &str, records: &[u8]) -> Vec<Run> {
    let mut states = STATES.lock().unwrap_or_else(|e| e.into_inner());
    let st = states.entry(block_id.to_string()).or_default();
    let mut runs = Vec::new();
    for line in records.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let Ok(text) = std::str::from_utf8(line) else {
            push(&mut runs, false, line);
            continue;
        };
        let before = st.reply.before(text);
        for e in &before.emits {
            push(&mut runs, false, e.line().as_bytes());
        }
        push(&mut runs, before.fragment, line);
        if before.ended {
            runs.push(Run::ClearLive);
        } else if st.reply.holds_fragments() && st.reply.settled() {
            st.reply.reset();
            runs.push(Run::ClearLive);
        }
    }
    runs
}

/// Forget what this process knows of a block, as a new process would.
#[cfg(test)]
pub(crate) fn forget(block_id: &str) {
    STATES.lock().unwrap_or_else(|e| e.into_inner()).remove(block_id);
}

/// The files a block's live fragments are read from and cleared from: the shared zone first, then the block's own
/// copy. A fragment is written to the block's own only when the shared write failed ([`append_fragments`]), so it
/// is empty in the ordinary case, and a restart still finds what a refused shared write would have lost.
pub(crate) fn targets(
    block_id: &str,
    filestore: Option<&Arc<FileStore>>,
    global: Option<(&Arc<FileStore>, &str)>,
) -> Vec<(Arc<FileStore>, String)> {
    let mut out = Vec::new();
    if let Some((gfs, zone)) = global {
        out.push((gfs.clone(), zone.to_string()));
    }
    if let Some(fs) = filestore {
        out.push((fs.clone(), block_id.to_string()));
    }
    out
}

/// Append fragment lines to one live file, creating it on first write.
fn append_live(fs: &FileStore, zone: &str, bytes: &[u8]) -> Result<(), StoreError> {
    let put = || fs.append_data(zone, LIVE_FILE, bytes);
    match put() {
        Err(StoreError::NotFound) => match fs.make_file(zone, LIVE_FILE, HashMap::new(), FileOpts::default()) {
            Ok(()) | Err(StoreError::AlreadyExists) => put().map(|_| ()),
            Err(e) => Err(e),
        },
        other => other.map(|_| ()),
    }
}

/// Append fragment lines to the live file of the targets, creating it on first write. With `single_copy` (a defined
/// agent's stream) the shared zone (the first target) keeps the only copy, and the block's own live file is written
/// only when the shared one refused: a reply that streams while the shared store is failing is still on disk if the
/// process dies. What only the block's own file holds is sent to the shared one ahead of the next fragments, in order,
/// and the block's own file is then emptied, so the shared live file is whole again as soon as it takes writes.
pub(crate) fn append_fragments(block_id: &str, targets: &[(Arc<FileStore>, String)], bytes: &[u8], single_copy: bool) {
    if !single_copy {
        for (fs, zone) in targets {
            if let Err(e) = append_live(fs, zone, bytes) {
                tracing::warn!(zone = %zone, error = %e, "transcript live file: append failed");
            }
        }
        return;
    }
    let Some((shared_fs, shared_zone)) = targets.first() else { return };
    let (mut held, held_own) = take_held_live(block_id);
    let mut shared_took = true;
    if !held.is_empty() {
        shared_took = append_live(shared_fs, shared_zone, &held).is_ok();
        if shared_took {
            held.clear();
            if let Some((own_fs, own_zone)) = held_own.as_ref() {
                let _ = own_fs.delete_file(own_zone, LIVE_FILE);
            }
        }
    }
    if shared_took {
        shared_took = match append_live(shared_fs, shared_zone, bytes) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(zone = %shared_zone, error = %e, "transcript live file: append failed");
                false
            }
        };
    }
    let mut own = held_own.filter(|_| !held.is_empty());
    if !shared_took {
        held.extend_from_slice(bytes);
        if let Some((fs, zone)) = targets.get(1) {
            if let Err(e) = append_live(fs, zone, bytes) {
                tracing::warn!(zone = %zone, error = %e, "transcript live file: the fallback append failed");
            }
            own = Some((fs.clone(), zone.clone()));
        }
    }
    put_held_live(block_id, shared_fs, shared_zone, held, own);
}

/// Empty the live file of every target.
pub(crate) fn clear(targets: &[(Arc<FileStore>, String)]) {
    for (fs, zone) in targets {
        match fs.delete_file(zone, LIVE_FILE) {
            Ok(()) | Err(StoreError::NotFound) => {}
            Err(e) => tracing::warn!(zone = %zone, error = %e, "transcript live file: clearing failed"),
        }
    }
}

/// The lines of `bytes`, without a first line that may be cut by where the read began.
fn lines_of(bytes: &[u8], cut_head: bool) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut it = text.split('\n');
    if cut_head {
        it.next();
    }
    it.filter(|l| !l.is_empty()).map(str::to_string).collect()
}

/// What a leftover live file of `zone` (and `extra`, fragments that came after it and are kept elsewhere) leaves for
/// `output`, as lines ending in newlines; `None` when there is no live file or nothing in it.
fn leftovers_of(fs: &FileStore, zone: &str, extra: &[u8]) -> Option<Vec<u8>> {
    let mut live = fs.read_file(zone, LIVE_FILE).ok().flatten().unwrap_or_default();
    if !live.is_empty() && !live.ends_with(b"\n") && !extra.is_empty() {
        live.push(b'\n');
    }
    live.extend_from_slice(extra);
    if live.is_empty() {
        return None;
    }
    let size = fs.stat(zone, OUTPUT_FILE).ok().flatten().map_or(0, |f| f.size);
    let start = (size - RECOVERY_TAIL_BYTES).max(0);
    let tail = if size > start { fs.read_bytes_db(zone, OUTPUT_FILE, start, size - start).unwrap_or_default() } else { Vec::new() };
    let emits = recover_live(&lines_of(&tail, start > 0), &lines_of(&live, false));
    let mut out = Vec::new();
    for e in emits {
        out.extend_from_slice(e.line().as_bytes());
        out.push(b'\n');
    }
    Some(out)
}

/// Settle a zone's live file before its conversation leaves the zone (an archive moves `output` away): what a kill
/// left becomes lines of `output`, and the file is emptied. A leftover left in place would be recovered into the next
/// conversation's `output` as a cut-off reply it never had. `false` when the leftover could not be appended: the
/// live file is then left as it is, and the archive takes it along with the conversation it belongs to.
pub(crate) fn settle(fs: &FileStore, zone: &str) -> bool {
    let held = release_held(fs, zone);
    let Some(left) = leftovers_of(fs, zone, &held) else { return true };
    if !left.is_empty() {
        if let Err(e) = fs.append_data(zone, OUTPUT_FILE, &left) {
            tracing::warn!(zone = %zone, error = %e, "transcript live file: settling before archive failed");
            return false;
        }
    }
    match fs.delete_file(zone, LIVE_FILE) {
        Ok(()) | Err(StoreError::NotFound) => true,
        Err(e) => {
            tracing::warn!(zone = %zone, error = %e, "transcript live file: clearing failed");
            false
        }
    }
}

/// The first call for a block in this process: what a kill left in its live file, as lines for
/// `output` (possibly none), after which the live files are emptied. `None` on every later call,
/// and when there is nothing to recover. The first target (the shared zone, when there is one) is read first.
/// A copy in a later target counts only while the first still holds its conversation: after an archive the
/// shared zone holds none, and what a later target has left is stale (the old conversation's), so it is only
/// emptied. A cut-off reply the shared zone failed to keep is still recovered from the other copy.
pub(crate) fn recover_once(block_id: &str, targets: &[(Arc<FileStore>, String)], single_copy: bool) -> Option<Vec<u8>> {
    {
        let mut states = STATES.lock().unwrap_or_else(|e| e.into_inner());
        let st = states.entry(block_id.to_string()).or_default();
        if std::mem::replace(&mut st.looked, true) {
            return None;
        }
    }
    let (fs, zone) = targets.first()?;
    let holds = fs.stat(zone, OUTPUT_FILE).ok().flatten().is_some_and(|f| f.size > 0);
    let found = if single_copy {
        // A defined agent's stream: the block's own live file holds only what the shared file lacks, the fragments the
        // shared write refused (the later part of the reply when the shared file has the earlier part, the whole of it
        // when it has none), so both are reassembled together. It counts only while the shared zone still holds its
        // conversation (after an archive what it has left is the old conversation's). A kill between the catch-up (the held
        // fragments were appended to the shared file) and the deletion of the block's own file leaves both holding them: the
        // shared file then already ends with the block's, which is not added again.
        let own_live = if holds && targets.len() > 1 {
            targets[1..].iter().find_map(|(own_fs, own_zone)| own_fs.read_file(own_zone, LIVE_FILE).ok().flatten().filter(|b| !b.is_empty()))
        } else {
            None
        };
        let shared_live = fs.read_file(zone, LIVE_FILE).ok().flatten().unwrap_or_default();
        let extra = own_live.filter(|own| !shared_live.ends_with(own)).unwrap_or_default();
        leftovers_of(fs, zone, &extra)
    } else {
        // Every target is written the same (a quick-launch pane's, or a writer with one copy): the shared file is the
        // whole reply, and a copy that lacks the end of it (its write was refused) is a prefix, not more fragments.
        leftovers_of(fs, zone, &[]).or_else(|| {
            if holds { targets[1..].iter().find_map(|(own_fs, own_zone)| leftovers_of(own_fs, own_zone, &[])) } else { None }
        })
    };
    clear(targets);
    clear_held_live(block_id);
    found
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
