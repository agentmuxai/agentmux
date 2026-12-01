// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `GET /agentmux/viewer/agents/:name/history?before=<gen:line>&limit=`: older lines of an agent's transcript than a
//! paired device has, for a remote pane scrolled up past the feed's snapshot
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §2, §7 "Large history").
//!
//! `before` is a line of the feed's own numbering: the snapshot's `from_line` (or an earlier page's) with the
//! snapshot's `gen`. A page is the `limit` lines (at most 2,000) just before it, read and vetted the same way as the
//! feed's (`FeedSource::read`: origin-vetted, withheld values out, `viewer::filter` applied), framed the same way, and
//! at most [`PAGE_BYTES`] on the wire: when the lines are larger the oldest are left for the next page. A transcript
//! that is another generation now answers `409 gen_changed`, and the device starts again from a snapshot.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;

use super::http_viewer::{agent_hidden, not_found, FeedSource, ViewerCaller};
use crate::backend::viewer::feed;
use crate::server::AppState;

/// The most lines one page holds.
pub(crate) const MAX_PAGE_LINES: u64 = 2_000;
/// The most a page's lines take on the wire. A remote pane keeps at most 20 MiB of history (§2), so a page is a
/// tenth of that; a page always holds at least one line (a frame is at most 64 KiB, `feed::device_frame`).
pub(crate) const PAGE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Deserialize)]
pub(crate) struct HistoryQuery {
    before: String,
    #[serde(default)]
    limit: Option<u64>,
}

/// The lines a page asks for: `limit`, 1 to [`MAX_PAGE_LINES`], all of them when not given.
fn page_lines(limit: Option<u64>) -> u64 {
    limit.unwrap_or(MAX_PAGE_LINES).clamp(1, MAX_PAGE_LINES)
}

/// How many of `frames`, oldest first, to leave for the next page so the rest fit in `budget` bytes on the wire. The
/// newest frame always stays.
fn oldest_left_out(frames: &[String], budget: usize) -> usize {
    let mut kept = 0;
    let mut bytes = 0;
    for frame in frames.iter().rev() {
        let size = feed::wire_size(frame.as_bytes());
        if kept > 0 && bytes + size > budget {
            break;
        }
        bytes += size;
        kept += 1;
    }
    frames.len() - kept
}

fn refuse(status: StatusCode, reason: &str, error: &str) -> Response {
    (status, Json(json!({ "error": error, "reason": reason }))).into_response()
}

fn gen_changed() -> Response {
    refuse(StatusCode::CONFLICT, "gen_changed", "the conversation was replaced since: open the feed again")
}

/// `GET /agentmux/viewer/agents/:name/history?before=<gen:line>&limit=`: `{gen, from_line, before, lines, more}`, the
/// lines `from_line..before`; `more` when there are older ones. 404 for an agent that isn't this channel's or is
/// hidden, 400 for a malformed `before` or one past the end, 409 `gen_changed`. A computer's read is signed as its
/// feed open is (`http_viewer_computers::refuse_unsigned_open`), over the path and the query, so a page asked for is
/// the page signed for; its token alone reads nothing.
pub(crate) async fn handle_viewer_history(
    State(state): State<AppState>,
    Extension(caller): Extension<ViewerCaller>,
    Path(name): Path<String>,
    Query(q): Query<HistoryQuery>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
) -> Response {
    let Some(agent) = state.reactive_handler.get_agent(&name) else {
        return not_found();
    };
    if agent_hidden(&state, &agent.block_id) {
        return not_found();
    }
    let signed_path = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    if let Some(refused) = super::http_viewer_computers::refuse_unsigned_open(&state, &caller.device_id, signed_path, &headers) {
        return refused;
    }
    let Some((gen, before)) = feed::parse_event_id(&q.before) else {
        return refuse(StatusCode::BAD_REQUEST, "bad_cursor", "before is <gen>:<line>");
    };
    let source = FeedSource::of(&state, &agent.block_id);
    let Some((_, current, total)) = source.position().await else {
        return gen_changed();
    };
    if current != gen {
        return gen_changed();
    }
    if before > total {
        return refuse(StatusCode::BAD_REQUEST, "bad_cursor", "before is past the end of the conversation");
    }
    let from = before.saturating_sub(page_lines(q.limit));
    let lines = if from == before {
        Vec::new()
    } else {
        match source.read(from, before - from, &gen, false).await {
            // A shorter read than asked: the transcript moved under the read.
            Some(result) if result.lines.len() as u64 == before - from => result.lines,
            _ => return gen_changed(),
        }
    };
    let mut frames = feed::device_frames(lines);
    let left_out = oldest_left_out(&frames, PAGE_BYTES);
    frames.drain(..left_out);
    let from_line = from + left_out as u64;
    tracing::debug!(device = %caller.device_id, agent = %name, from_line, before, "viewer history: a page");
    Json(json!({ "gen": gen, "from_line": from_line, "before": before, "lines": frames, "more": from_line > 0 }))
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_asks_for_one_to_two_thousand_lines() {
        assert_eq!(page_lines(None), 2_000);
        assert_eq!(page_lines(Some(0)), 1);
        assert_eq!(page_lines(Some(50)), 50);
        assert_eq!(page_lines(Some(1_000_000)), 2_000);
    }

    #[test]
    fn the_oldest_lines_are_left_for_the_next_page_and_the_newest_always_stays() {
        let frames: Vec<String> = (0..10).map(|i| format!("{i}{}", "x".repeat(99))).collect();
        let size = feed::wire_size(frames[0].as_bytes());
        assert_eq!(oldest_left_out(&frames, size * 10), 0);
        assert_eq!(oldest_left_out(&frames, size * 3), 7);
        assert_eq!(oldest_left_out(&frames, size * 3 + size / 2), 7);
        assert_eq!(oldest_left_out(&frames, 1), 9, "one line however large");
        assert_eq!(oldest_left_out(&[], 1), 0);
    }
}
