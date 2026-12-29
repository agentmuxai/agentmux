// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The line a reader has not finished: held across the quiet window, flushed when its stream ends, and shown
//! meanwhile. A progress line redrawn with `\r` doesn't end, so each new frame replaces the one before, and only
//! the last reaches the agent's text. The pane still shows the latest frame while the command runs, as a preview:
//! its text behind a `\r`, which there means "this replaces the open line".

use std::time::{Duration, Instant};

use agentmux_common::client_events::ToolChunkKind;

/// The least time between two previews of one stream: often enough to read as live, seldom enough that a long
/// download doesn't push the rest of the output out of the chunks the pane keeps.
pub(crate) const PREVIEW_EVERY: Duration = Duration::from_millis(500);

/// How long frames may follow each other without a pause before one is shown as it stands, perhaps half written.
const UNPAUSED_LIMIT: Duration = Duration::from_secs(2);

/// One per stream reader.
#[derive(Default)]
pub(crate) struct FramePreview {
    shown: Vec<u8>,
    at: Option<Instant>,
    unfinished_since: Option<Instant>,
}

impl FramePreview {
    /// The preview to send now, if any, of the line being redrawn: what is being read (`pending`), or else the frame
    /// held for the next read to overwrite (`held`).
    ///
    /// A frame in `pending` with no `\r` after it may be half written (a program can write one in pieces). It is
    /// shown once it is held after a quiet window, or when no pause has come for [`UNPAUSED_LIMIT`].
    pub(crate) fn due(&mut self, pending: &[u8], held: Option<&[u8]>, now: Instant) -> Option<Vec<u8>> {
        let line = if pending.is_empty() {
            self.unfinished_since = None;
            held?
        } else {
            pending
        };
        if line.first() != Some(&b'\r') && line.last() != Some(&b'\r') {
            return None;
        }
        if !pending.is_empty() && line.last() != Some(&b'\r') {
            let since = *self.unfinished_since.get_or_insert(now);
            if now.duration_since(since) < UNPAUSED_LIMIT {
                return None;
            }
        }
        let frame = line.strip_prefix(b"\r").unwrap_or(line);
        let frame = frame.strip_suffix(b"\r").unwrap_or(frame);
        let too_soon = self.at.is_some_and(|at| now.duration_since(at) < PREVIEW_EVERY);
        if frame.is_empty() || frame == self.shown.as_slice() || too_soon {
            return None;
        }
        self.shown = frame.to_vec();
        self.at = Some(now);
        self.unfinished_since = None;
        Some([b"\r".as_slice(), frame].concat())
    }
}

/// The quiet window ran out with no more to read: the line to send now, if any.
///
/// A frame that starts with `\r` is held in `held`, for the next read to overwrite. A line that ends with `\r` stays
/// in `pending`: a `\n` may follow. Any other partial line waits one window in `deferred`, in case a `\r` frame
/// overwrites it (a label printed once, then redrawn), and is sent by the next one. See
/// docs/specs/SPEC_TOOL_LOG_UNIVERSAL_ANIMATION_COLLAPSE_2026_07_27.md §A1.
pub(crate) fn quiet_window(
    pending: &mut Vec<u8>,
    held: &mut Option<Vec<u8>>,
    deferred: &mut Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let due = deferred.take();
    if pending.first() == Some(&b'\r') {
        *held = Some(std::mem::take(pending));
    } else if !pending.is_empty() && pending.last() != Some(&b'\r') {
        *deferred = Some(std::mem::take(pending));
    }
    due
}

/// The chunks still owed at EOF or a disconnected reader: the held CR override, the deferred line and
/// the pending bytes, each with a dangling trailing `\r` dropped.
pub(crate) fn flush_eof_chunks(
    pending_cr_override: &mut Option<Vec<u8>>,
    deferred_pending: &mut Option<Vec<u8>>,
    pending: &mut Vec<u8>,
) -> Vec<Vec<u8>> {
    let mut chunks = Vec::new();
    if let Some(mut held) = pending_cr_override.take() {
        if held.last() == Some(&b'\r') {
            held.pop();
        }
        if !held.is_empty() {
            chunks.push(held);
        }
    }
    if let Some(deferred) = deferred_pending.take() {
        chunks.push(deferred);
    }
    if !pending.is_empty() {
        if pending.last() == Some(&b'\r') {
            pending.pop();
        }
        if !pending.is_empty() {
            chunks.push(std::mem::take(pending));
        }
    }
    chunks
}

/// Per stream (stdout, stderr): whether a preview shows the open line, so that what comes next replaces it.
#[derive(Default)]
pub(crate) struct Replaces([bool; 2]);

impl Replaces {
    /// Puts `\r` before a preview, and before what follows one. True for a frame that the next may still overwrite;
    /// one that ends its line, and a preview, go out at once.
    pub(crate) fn mark(&mut self, line: &mut String, kind: ToolChunkKind, preview: bool, is_frame: bool) -> bool {
        let shown = &mut self.0[usize::from(kind == ToolChunkKind::Stderr)];
        if preview || *shown {
            line.insert(0, '\r');
        }
        *shown = preview;
        is_frame && !preview && !line.ends_with('\n')
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::AsyncWriteExt;
    use tokio::sync::mpsc;

    #[test]
    fn a_frame_redrawn_either_way_is_shown_behind_a_cr() {
        let now = Instant::now();
        for line in [&b" 45%\r"[..], b"\r 45%\r"] {
            assert_eq!(FramePreview::default().due(line, None, now), Some(b"\r 45%".to_vec()));
        }
        assert_eq!(FramePreview::default().due(b"", Some(&b"\r 45%"[..]), now), Some(b"\r 45%".to_vec()));
    }

    #[test]
    fn a_frame_that_may_be_half_written_waits_for_a_pause_but_not_for_ever() {
        let start = Instant::now();
        let mut preview = FramePreview::default();
        assert_eq!(preview.due(b"\r####", None, start), None);
        let whole = preview.due(b"", Some(&b"\r####### 34%"[..]), start + Duration::from_millis(50));
        assert_eq!(whole, Some(b"\r####### 34%".to_vec()));
        // Frames with no pause between them: one is shown anyway after a while.
        let busy = start + Duration::from_secs(10);
        assert_eq!(preview.due(b"\r50%", None, busy), None);
        assert_eq!(preview.due(b"\r60%", None, busy + UNPAUSED_LIMIT / 2), None);
        assert_eq!(preview.due(b"\r70%", None, busy + UNPAUSED_LIMIT), Some(b"\r70%".to_vec()));
    }

    #[test]
    fn a_line_nothing_redraws_has_no_preview() {
        let now = Instant::now();
        for line in [&b"Building"[..], b"\r", b""] {
            assert_eq!(FramePreview::default().due(line, None, now), None);
        }
    }

    #[test]
    fn previews_are_spaced_and_a_frame_is_shown_once() {
        let start = Instant::now();
        let mut preview = FramePreview::default();
        let mut held = |frame: &[u8], after: Duration| preview.due(b"", Some(frame), start + after);
        assert!(held(b"\r1%", Duration::ZERO).is_some());
        assert_eq!(held(b"\r2%", PREVIEW_EVERY / 2), None);
        assert_eq!(held(b"\r2%", PREVIEW_EVERY), Some(b"\r2%".to_vec()), "the skipped one, later");
        assert_eq!(held(b"\r2%", PREVIEW_EVERY * 3), None);
    }

    #[test]
    fn what_follows_a_preview_on_its_stream_replaces_it() {
        let mut replaces = Replaces::default();
        let mut mark = |text: &str, kind, preview, is_frame| {
            let mut line = text.to_string();
            let park = replaces.mark(&mut line, kind, preview, is_frame);
            (line, park)
        };
        let (out, err) = (ToolChunkKind::Stdout, ToolChunkKind::Stderr);
        assert_eq!(mark("45%", out, true, true), ("\r45%".to_string(), false));
        assert_eq!(mark("note\n", err, false, false), ("note\n".to_string(), false));
        assert_eq!(mark("done\n", out, false, false), ("\rdone\n".to_string(), false));
        assert_eq!(mark("next\n", out, false, false), ("next\n".to_string(), false));
        assert_eq!(mark("50%", out, false, true), ("50%".to_string(), true), "may still be overwritten");
        assert_eq!(mark("100%\n", out, false, true), ("100%\n".to_string(), false), "nothing can overwrite it");
    }

    /// The reader, on a command that redraws one line and ends it later: the frame is sent while nothing has ended it,
    /// and the finished line follows.
    #[tokio::test]
    async fn a_held_frame_reaches_the_pane_before_its_line_ends() {
        let (mut child, output) = tokio::io::duplex(1024);
        let (tx, mut rx) = mpsc::channel(16);
        let activity = Arc::new(Mutex::new(Instant::now()));
        let reader = tokio::spawn(crate::bash_wrap::stream_reader(output, ToolChunkKind::Stdout, tx, activity));

        child.write_all(b"\rDownloading  10%").await.unwrap();
        let first = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("shown while running").unwrap();
        assert_eq!((first.preview, first.bytes), (true, b"\rDownloading  10%".to_vec()));

        child.write_all(b"\rDownloading 100%\n").await.unwrap();
        drop(child);
        let last = rx.recv().await.unwrap();
        assert_eq!((last.preview, last.bytes), (false, b"\rDownloading 100%\n".to_vec()));
        reader.await.unwrap();
    }
}
