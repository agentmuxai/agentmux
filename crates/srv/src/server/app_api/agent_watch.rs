// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents watch` (`POST /api/v1/agent/watch`): replay the recent transcript of an agent, then tail it,
//! for a leader that supervises a worker without opening a pane
//! (docs/specs/SPEC_ALWAYS_AVAILABLE_AGENTS_2026_10_27.md §5.1). It reads the same output file a pane
//! reads, by the agent's block, so an agent with no pane (parked, or stopped) can be watched too.
//!
//! A call returns whole lines and `next`, a byte position. Pass `next` back as `after` to get what was
//! written since; with `wait_seconds` the call waits for a new line instead of answering empty. Without
//! `after` it is the replay: the last `max_lines` lines. The position is a byte offset into the file, so
//! a line being written is not returned until it is complete, and a read costs the new bytes, not the
//! whole transcript. If the file shrank (a fresh session) the answer says `reset` and replays.
//!
//! Who may watch: the same as `transcript` for an agent on this host, any agent on this machine; the
//! call is not an action on the watched agent and is not audited.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::agent_lifecycle::{actor_of, refuse, target_of, Refusal};
use crate::server::caller::Caller;
use crate::server::state::AppState;

/// The zone's file the transcript is.
const OUTPUT_FILE: &str = "output";
/// The most a replay reads back from the end of the file.
const REPLAY_BYTES: i64 = 256 * 1024;
/// The most one tail read takes.
const CHUNK_BYTES: i64 = 512 * 1024;
/// The most searched for the end of one line before it is given up on.
const MAX_SCAN_BYTES: i64 = if cfg!(test) { 1024 * 1024 } else { 16 * 1024 * 1024 };
const DEFAULT_LINES: usize = 100;
const MAX_LINES: usize = 500;
/// The longest a line is shown; a tool result can be much larger.
const MAX_LINE_CHARS: usize = 8 * 1024;
/// The longest a call waits for a new line.
const MAX_WAIT_SECONDS: u64 = 25;
const POLL_EVERY: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Debug, Deserialize)]
pub(crate) struct WatchRequest {
    agent: String,
    #[serde(default)]
    max_lines: Option<usize>,
    /// The `next` of the last answer: only lines after it.
    #[serde(default)]
    after: Option<u64>,
    /// The `gen` of the answer `after` came from. When the transcript was rewritten since (swapped for
    /// its compact form), `after` is moved to the same place in the new file; without it, a cursor
    /// that no longer fits is a replay.
    #[serde(default)]
    gen: Option<String>,
    #[serde(default)]
    wait_seconds: Option<u64>,
}

/// Whole lines read from a window of the file, and where the next read starts.
#[derive(Debug, PartialEq)]
struct Lines {
    lines: Vec<String>,
    /// Absolute byte position after the last line returned.
    next: u64,
    /// Older lines were left out (a replay) or newer ones are still to read (a tail).
    more: bool,
}

fn shown(line: &str) -> String {
    match line.char_indices().nth(MAX_LINE_CHARS) {
        Some((cut, _)) => format!("{}…[{} more characters]", &line[..cut], line[cut..].chars().count()),
        None => line.to_string(),
    }
}

/// The whole lines in `data`, which starts at byte `from` of the file. `mid_line`: `from` may fall inside
/// a line, so the first piece is dropped. `from_end`: keep the last `max` lines (a replay) rather than the
/// first (a tail). A last line with no newline yet is not returned and `next` stays before it.
fn lines_of(data: &[u8], from: u64, mid_line: bool, from_end: bool, max: usize) -> Lines {
    let mut start = 0;
    if mid_line {
        match data.iter().position(|&b| b == b'\n') {
            Some(i) => start = i + 1,
            None => return Lines { lines: Vec::new(), next: from, more: false },
        }
    }
    let Some(end) = data.iter().rposition(|&b| b == b'\n').map(|i| i + 1).filter(|&e| e > start) else {
        return Lines { lines: Vec::new(), next: from + start as u64, more: false };
    };
    // (end offset in `data`, text) of each non-blank line.
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut at = start;
    for piece in data[start..end].split_inclusive(|&b| b == b'\n') {
        at += piece.len();
        let text = String::from_utf8_lossy(piece);
        let text = text.trim();
        if !text.is_empty() {
            found.push((at, shown(&crate::backend::transcript::withhold::text(text))));
        }
    }
    let more_than_max = found.len() > max;
    let (kept, next_at): (Vec<(usize, String)>, usize) = if !more_than_max {
        (found, end)
    } else if from_end {
        let skip = found.len() - max;
        (found.split_off(skip), end)
    } else {
        found.truncate(max);
        let next_at = found.last().map_or(start, |(e, _)| *e);
        (found, next_at)
    };
    Lines { lines: kept.into_iter().map(|(_, t)| t).collect(), next: from + next_at as u64, more: more_than_max }
}

/// Whether the agent's zone is still the copy being written: false when the block's own copy is clearly newer
/// and holds the zone's last lines (the zone stopped receiving them), so a watch reads what the agent is writing now and agrees with
/// `Agents transcript` (`TranscriptSource::resolve`, the same rule), not hours-old lines from the zone.
fn zone_is_live(
    gfs: &crate::backend::storage::filestore::FileStore,
    zone: &str,
    own_fs: &crate::backend::storage::filestore::FileStore,
    block_id: &str,
    slack_ms: i64,
) -> bool {
    let stat = |fs: &crate::backend::storage::filestore::FileStore, zone: &str| fs.stat(zone, OUTPUT_FILE).ok().flatten().map(|f| (f.size, f.modts));
    use crate::backend::transcript::source::{holds_zone_tail, own_is_newer};
    !(own_is_newer(stat(own_fs, block_id), stat(gfs, zone), slack_ms) && holds_zone_tail(own_fs, block_id, gfs, zone))
}

/// The transcript, whole in memory (an archived session) or read in spans from the file store the pane
/// reads: the agent's own zone in the global transcript store when it has content, else the block's.
struct Source {
    fs: std::sync::Arc<crate::backend::storage::filestore::FileStore>,
    zone: String,
    whole: Option<Vec<u8>>,
    size: i64,
    /// The counted generation of the file (a different one is a rewritten file); `None` for an archive.
    gen: Option<String>,
}

impl Source {
    fn open(state: &AppState, block_id: &str) -> Result<Option<Source>, String> {
        let archived = state
            .mstore
            .get::<crate::backend::obj::Block>(block_id)
            .ok()
            .flatten()
            .and_then(|b| b.meta.get(crate::backend::session_archive::META_SESSION_ARCHIVED_AT).and_then(|v| v.as_i64()))
            .is_some_and(|at| at > 0);
        if archived {
            let (bytes, _) = crate::backend::session_archive::read_session_output(&state.mstore, &state.filestore, block_id)?;
            return Ok(Some(Source { fs: state.filestore.clone(), zone: block_id.to_string(), size: bytes.len() as i64, whole: Some(bytes), gen: None }));
        }
        let (fs, zone) = super::global_output_source(&state.filestore, &state.global_transcript_store, &state.mstore, block_id, OUTPUT_FILE)
            .filter(|(gfs, zone)| zone_is_live(gfs, zone, &state.filestore, block_id, crate::backend::transcript::source::OWN_NEWER_SLACK_MS))
            .unwrap_or_else(|| (state.filestore.clone(), block_id.to_string()));
        let gen = counted_gen(&fs, &zone);
        let stat = fs.stat(&zone, OUTPUT_FILE).map_err(|e| format!("filestore stat: {e}"))?;
        Ok(stat.map(|f| Source { fs, zone, whole: None, size: f.size, gen }))
    }

    /// The generation of the file now: not the one it was opened with when a swap came in between.
    fn gen_now(&self) -> Option<String> {
        match &self.whole {
            Some(_) => None,
            None => counted_gen(&self.fs, &self.zone),
        }
    }

    /// `len` bytes from `from`, and where they really start (a circular file may have dropped the front).
    fn span(&self, from: i64, len: i64) -> Result<(i64, Vec<u8>), String> {
        match &self.whole {
            Some(bytes) => {
                let end = ((from + len) as usize).min(bytes.len());
                Ok((from, bytes[(from as usize).min(end)..end].to_vec()))
            }
            None if len <= 0 => Ok((from, Vec::new())),
            None => self.fs.read_at(&self.zone, OUTPUT_FILE, from, len).map_err(|e| format!("filestore read: {e}")),
        }
    }

    /// The position just after the last line break in the file (0 with none): a place a cursor can
    /// stand without being inside a line, however long the line at the end is.
    fn last_boundary(&self) -> Result<i64, String> {
        let mut end = self.size;
        while end > 0 {
            let start = (end - CHUNK_BYTES).max(0);
            let (at, data) = self.span(start, end - start)?;
            if let Some(i) = data.iter().rposition(|&b| b == b'\n') {
                return Ok(at + i as i64 + 1);
            }
            if at >= end {
                break;
            }
            end = start;
        }
        Ok(0)
    }

    /// The position of the first line break at or after `from`, reading on in spans.
    fn find_newline(&self, mut from: i64) -> Result<Option<i64>, String> {
        while from < self.size {
            let (at, data) = self.span(from, CHUNK_BYTES)?;
            if let Some(i) = data.iter().position(|&b| b == b'\n') {
                return Ok(Some(at + i as i64));
            }
            if data.is_empty() {
                break;
            }
            from = at + data.len() as i64;
        }
        Ok(None)
    }
}

/// The counted generation of the transcript file, `None` when it has none.
fn counted_gen(fs: &crate::backend::storage::filestore::FileStore, zone: &str) -> Option<String> {
    fs.line_state(zone, OUTPUT_FILE).ok().flatten().and_then(|s| s.counted).map(|c| c.gen)
}

/// Times a read starts again because the file was swapped while it was read.
const READ_ATTEMPTS: usize = 3;

/// What one read of the transcript gave.
struct Read {
    /// The generation of the file the lines came from.
    gen: Option<String>,
    lines: Lines,
    /// The cursor asked for bytes the file no longer holds, or is past its end: this is a replay.
    reset: bool,
    /// A session that ended: its file never grows, so waiting for a line is pointless.
    archived: bool,
}

/// The lines after `after`, or the tail of the transcript when `after` is `None` or no longer valid.
/// A line longer than a read is searched for its end, up to [`MAX_SCAN_BYTES`], and a longer one is
/// skipped with a marker line, so a cursor never stops in front of a line or lands inside one.
///
/// The generation, the size and the bytes must be of one file: a swap that lands during the read
/// would pair a position in the new file with the old generation, so the generation is read again
/// afterwards and the read starts over when it changed.
fn read_lines(state: &AppState, block_id: &str, after: Option<u64>, gen: Option<&str>, max: usize) -> Result<Read, String> {
    let mut attempt = 1;
    loop {
        let Some(src) = Source::open(state, block_id)? else {
            let lines = Lines { lines: Vec::new(), next: 0, more: false };
            return Ok(Read { gen: None, lines, reset: after.is_some_and(|a| a > 0), archived: false });
        };
        let read = read_from(&src, after, gen, max)?;
        if attempt >= READ_ATTEMPTS || src.gen_now() == src.gen {
            return Ok(read);
        }
        attempt += 1;
    }
}

/// One read of an opened source.
fn read_from(src: &Source, after: Option<u64>, gen: Option<&str>, max: usize) -> Result<Read, String> {
    let archived = src.whole.is_some();
    let size = src.size;
    let mut reset = false;
    // The file was rewritten since the cursor was given out: the same place in the new file, or a replay.
    let after = match (after, gen, src.gen.as_deref()) {
        (Some(at), Some(then), Some(now)) if then != now => {
            let maps = crate::backend::transcript::consol::maps(&src.fs, &src.zone);
            let moved = crate::backend::transcript::consol::translate_byte(&maps, then, now, at as i64).filter(|b| *b >= 0);
            reset = moved.is_none();
            moved.map(|b| b as u64)
        }
        _ => after,
    };
    if let Some(after) = after.map(|a| a as i64) {
        if after <= size {
            let mut len = (size - after).min(CHUNK_BYTES);
            loop {
                let (at, data) = src.span(after, len)?;
                if at > after {
                    // A circular file dropped what the cursor pointed at.
                    reset = true;
                    break;
                }
                let mut lines = lines_of(&data, at as u64, false, false, max);
                if !lines.lines.is_empty() || lines.next > after as u64 || after + len >= size {
                    // Bytes past this window are still to read, even when it held few lines.
                    lines.more |= at + (data.len() as i64) < size;
                    return Ok(Read { gen: src.gen.clone(), lines, reset: false, archived });
                }
                if len >= MAX_SCAN_BYTES {
                    let lines = match src.find_newline(after + len)? {
                        Some(end) => Lines {
                            lines: vec![format!("[a line of {} bytes is too long to show and was skipped]", end + 1 - after)],
                            next: (end + 1) as u64,
                            more: true,
                        },
                        // Still being written: nothing to move past yet.
                        None => Lines { lines: Vec::new(), next: after as u64, more: false },
                    };
                    return Ok(Read { gen: src.gen.clone(), lines, reset: false, archived });
                }
                len = (len * 2).min(size - after);
            }
        } else {
            reset = true;
        }
    }
    // The replay: the last lines, from a window that grows until it holds a whole line.
    let mut window = REPLAY_BYTES;
    loop {
        let start = (size - window).max(0);
        let (at, data) = src.span(start, size - start)?;
        let lines = lines_of(&data, at as u64, at > 0, true, max);
        if !lines.lines.is_empty() || at == 0 {
            return Ok(Read { gen: src.gen.clone(), lines, reset, archived });
        }
        if window >= MAX_SCAN_BYTES {
            // The last line is longer than a replay looks back (and may still be written): the cursor
            // stands after the last line break before it, so the tail skips that line whole, or waits
            // for it to end, and never returns a piece of it.
            let skipped = Lines {
                lines: vec![format!("[no line break in the last {} bytes: older output was skipped]", size - at)],
                next: src.last_boundary()? as u64,
                more: true,
            };
            return Ok(Read { gen: src.gen.clone(), lines: skipped, reset, archived });
        }
        window *= 2;
    }
}

async fn watch(state: &AppState, req: &WatchRequest) -> Result<Value, Refusal> {
    let blocking = state.clone();
    let named = req.agent.clone();
    let target = tokio::task::spawn_blocking(move || target_of(&blocking, &named))
        .await
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents watch: {e}")))??;
    let Some(block_id) = target.block_id.clone() else {
        return Ok(json!({
            "agent": target.name, "agent_id": target.agent_id, "lines": [], "next": 0, "more": false,
            "runtime": { "state": target.state, "desired": target.desired },
            "note": "it has never run: there is no transcript yet; Agents start runs it",
        }));
    };
    let max = req.max_lines.unwrap_or(DEFAULT_LINES).clamp(1, MAX_LINES);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(req.wait_seconds.unwrap_or(0).min(MAX_WAIT_SECONDS));
    loop {
        let (reader, block) = (state.clone(), block_id.clone());
        let (after, gen, max_lines) = (req.after, req.gen.clone(), max);
        let read = tokio::task::spawn_blocking(move || read_lines(&reader, &block, after, gen.as_deref(), max_lines))
            .await
            .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents watch: {e}")))?
            .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Agents watch {}: {e}", target.name)))?;
        if !read.lines.lines.is_empty()
            || read.lines.more
            || read.reset
            || read.archived
            || tokio::time::Instant::now() >= deadline
            || req.after.is_none()
        {
            let turn_active = crate::backend::blockcontroller::get_block_controller_status(&block_id).is_some_and(|s| s.turn_active);
            let now = agentmux_common::time::now_ms_u64();
            let runtime = crate::server::agent_runtime::list(state, now).into_iter().find(|r| r.agent_id == target.agent_id);
            return Ok(json!({
                "agent": target.name, "agent_id": target.agent_id, "block_id": block_id,
                "lines": read.lines.lines, "next": read.lines.next, "gen": read.gen, "more": read.lines.more, "reset": read.reset,
                "turn_active": turn_active,
                "runtime": runtime.map(|r| json!({ "state": r.state, "desired": r.desired })),
            }));
        }
        tokio::time::sleep(POLL_EVERY).await;
    }
}

pub(crate) async fn handle_agent_watch(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Json(req): Json<WatchRequest>,
) -> Response {
    let caller = caller.map(|Extension(c)| c);
    let result = async {
        actor_of(&state, caller.as_ref(), "watch")?;
        watch(&state, &req).await
    }
    .await;
    match result {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

#[cfg(test)]
#[path = "tests/agent_watch_tests.rs"]
mod tests;
