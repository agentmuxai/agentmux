// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The line a reader has not finished: held across the quiet window, flushed when its stream ends, and shown
//! meanwhile. A progress line redrawn with `\r` doesn't end, so each new frame replaces the one before, and only
//! the last reaches the agent's text. The pane still shows the latest frame while the command runs, as a preview:
//! its text behind a `\r`, which there means "this replaces the open line".

use std::time::{Duration, Instant};

use agentmux_common::client_events::ToolChunkKind;

/// The least time between two previews of one stream, often enough to read as live. srv keeps none of them
/// (mps_client.rs), so a long download doesn't push the rest of the output out of the chunks it does keep.
pub(crate) const PREVIEW_EVERY: Duration = Duration::from_millis(500);

/// How long frames may follow each other without a pause before one is shown as it stands, perhaps half written.
const UNPAUSED_LIMIT: Duration = Duration::from_secs(2);

/// One per stream reader.
#[derive(Default)]
pub(crate) struct FramePreview {
    shown: Vec<u8>,
    at: Option<Instant>,
    unfinished_since: Option<Instant>,
    /// Part of the open line was overwritten, so it is a redrawn one though no `\r` is left in it.
    redrawn: bool,
}

impl FramePreview {
    /// [`collapse_cr`] on what has been read, noting what that says of the open line.
    pub(crate) fn collapse(&mut self, pending: &mut Vec<u8>) {
        let redrawn = collapse_cr(pending);
        if pending.contains(&b'\n') {
            self.line_ended();
        }
        self.redrawn |= redrawn;
    }

    /// `line` is going out as it is, finished.
    pub(crate) fn ended(&mut self, line: Vec<u8>) -> Vec<u8> {
        self.line_ended();
        line
    }

    /// The open line went out finished: the next starts afresh, even with the same text.
    fn line_ended(&mut self) {
        self.shown.clear();
        self.unfinished_since = None;
        self.redrawn = false;
    }

    /// The preview to send now, if any, of the line being redrawn: what is being read (`pending`), or else what a
    /// quiet window set aside for the next read (`held`, `deferred`). With none of the three, no line is open.
    ///
    /// A frame in `pending` with no `\r` after it may be half written (a program can write one in pieces). It is
    /// shown once it is held after a quiet window, or when no pause has come for [`UNPAUSED_LIMIT`].
    pub(crate) fn due(
        &mut self,
        pending: &[u8],
        held: Option<&[u8]>,
        deferred: Option<&[u8]>,
        now: Instant,
    ) -> Option<Vec<u8>> {
        let line = if pending.is_empty() {
            self.unfinished_since = None;
            let Some(line) = held.or(deferred) else {
                self.line_ended();
                return None;
            };
            line
        } else {
            pending
        };
        if !self.redrawn && line.first() != Some(&b'\r') && line.last() != Some(&b'\r') {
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

/// Collapse lone carriage-returns in the `pending` byte buffer, simulating
/// terminal overwrite: each `\r` NOT followed by `\n` discards the current
/// visual line back to column 0.
///
/// **Why here and not in `strip_ansi`:** real spinner animations emit each
/// frame as a separate `write()` syscall, so the preceding frame content and
/// the overwriting `\r` arrive in different PTY reads. Running collapse on
/// the `pending` accumulator (which spans reads for the current visual line)
/// catches those cross-read overwrites.
///
/// **Leading `\r` is preserved — including through mid-buffer overwrites.**
/// When a lone `\r` appears at the very start of a visual line, it is emitted
/// as-is rather than discarded. When a subsequent lone `\r` overwrites a line
/// that *itself* started with `\r` (e.g. `"\rframe1\rframe2"`), the leading
/// `\r` is preserved in the result (`"\rframe2"`, not `"frame2"`). This lets
/// the caller's `pending_cr_override` slot chain-collapse throttled spinner
/// frames on successive reads: the collapsed result still starts with `\r`, so
/// the slot engages again on the next quiet-window expiry.
///
/// **Trailing `\r` is left in place.** A `\r` at the very end of `pending`
/// might be the first byte of a CRLF pair split across reads. Collapsing it
/// immediately would discard the line's content before the `\n` arrives,
/// causing silent data loss. The caller suppresses the eager partial-line
/// flush when `pending` ends with `\r` so the next read can disambiguate.
///
/// True when part of the last, unfinished line was overwritten: what is left of it may have no `\r` to say so.
pub(crate) fn collapse_cr(pending: &mut Vec<u8>) -> bool {
    if !pending.contains(&b'\r') {
        return false; // fast-path: no CR at all
    }
    let mut out: Vec<u8> = Vec::with_capacity(pending.len());
    let mut line_start = 0usize;
    let mut redrawn = false;
    let mut i = 0;
    while i < pending.len() {
        let b = pending[i];
        if b == b'\n' {
            out.push(b);
            line_start = out.len();
            redrawn = false;
            i += 1;
        } else if b == b'\r' {
            if i + 1 < pending.len() {
                if pending[i + 1] == b'\n' {
                    // CRLF → LF (strip_ansi already handles this for
                    // within-chunk pairs, but CRLF can straddle reads).
                    out.push(b'\n');
                    line_start = out.len();
                    redrawn = false;
                    i += 2;
                } else if out.len() == line_start {
                    // Leading \r: nothing to overwrite on this line.
                    // Preserve it so the caller's pending_cr_override slot
                    // can recognise and hold leading-\r spinner frames
                    // ("\rframe", npm/ora/tqdm style).
                    out.push(b);
                    i += 1;
                } else {
                    // Lone \r mid-buffer: discard current line back to column 0.
                    // If the line opened with a leading \r (spinner convention),
                    // preserve that leading \r so the pending_cr_override slot in
                    // the reader can still recognise the result as a spinner frame
                    // after collapsing "\rframe1\rframe2" → "\rframe2".
                    let keep =
                        usize::from(out.len() > line_start && out[line_start] == b'\r');
                    redrawn |= out.len() > line_start + keep;
                    out.truncate(line_start + keep);
                    i += 1;
                }
            } else {
                // Trailing \r — can't disambiguate yet; leave for next read.
                out.push(b);
                i += 1;
            }
        } else {
            out.push(b);
            i += 1;
        }
    }
    *pending = out;
    redrawn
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
            assert_eq!(FramePreview::default().due(line, None, None, now), Some(b"\r 45%".to_vec()));
        }
        assert_eq!(FramePreview::default().due(b"", Some(&b"\r 45%"[..]), None, now), Some(b"\r 45%".to_vec()));
    }

    #[test]
    fn a_frame_that_may_be_half_written_waits_for_a_pause_but_not_for_ever() {
        let start = Instant::now();
        let mut preview = FramePreview::default();
        assert_eq!(preview.due(b"\r####", None, None, start), None);
        let whole = preview.due(b"", Some(&b"\r####### 34%"[..]), None, start + Duration::from_millis(50));
        assert_eq!(whole, Some(b"\r####### 34%".to_vec()));
        // Frames with no pause between them: one is shown anyway after a while.
        let busy = start + Duration::from_secs(10);
        assert_eq!(preview.due(b"\r50%", None, None, busy), None);
        assert_eq!(preview.due(b"\r60%", None, None, busy + UNPAUSED_LIMIT / 2), None);
        assert_eq!(preview.due(b"\r70%", None, None, busy + UNPAUSED_LIMIT), Some(b"\r70%".to_vec()));
    }

    #[test]
    fn a_line_nothing_redraws_has_no_preview() {
        let now = Instant::now();
        for line in [&b"Building"[..], b"\r", b""] {
            assert_eq!(FramePreview::default().due(line, None, None, now), None);
        }
    }

    #[test]
    fn previews_are_spaced_and_a_frame_is_shown_once() {
        let start = Instant::now();
        let mut preview = FramePreview::default();
        let mut held = |frame: &[u8], after: Duration| preview.due(b"", Some(frame), None, start + after);
        assert!(held(b"\r1%", Duration::ZERO).is_some());
        assert_eq!(held(b"\r2%", PREVIEW_EVERY / 2), None);
        assert_eq!(held(b"\r2%", PREVIEW_EVERY), Some(b"\r2%".to_vec()), "the skipped one, later");
        assert_eq!(held(b"\r2%", PREVIEW_EVERY * 3), None);
    }

    #[test]
    fn collapsing_says_whether_the_open_line_was_overwritten() {
        let overwritten = |read: &[u8]| collapse_cr(&mut read.to_vec());
        assert!(overwritten(b"Downloading\r 10%"));
        assert!(overwritten(b"\r 10%\r 20%"));
        for read in [&b"Downloading"[..], b"Downloading\r", b"\r 10%", b"done\r\n", b"a\rb\nc"] {
            assert!(!overwritten(read), "{read:?}");
        }
    }

    #[test]
    fn a_line_redrawn_over_its_label_is_previewed_with_no_cr_left_in_it() {
        let now = Instant::now();
        let mut frames = FramePreview::default();
        let mut pending = b"Downloading".to_vec();
        frames.collapse(&mut pending);
        pending.extend_from_slice(b"\r 10%");
        frames.collapse(&mut pending);
        assert_eq!(pending, b" 10%");
        assert_eq!(frames.due(&pending, None, None, now), None, "may be half written");
        assert_eq!(frames.due(b"", None, Some(&pending), now), Some(b"\r 10%".to_vec()), "set aside by a quiet window");
        // The line ends: what comes next is not a redrawn one.
        assert_eq!(frames.due(b"", None, None, now), None);
        assert_eq!(frames.due(b"", None, Some(b"Unpacking"), now + PREVIEW_EVERY), None);
    }

    #[test]
    fn the_same_frame_on_a_later_line_is_shown_again() {
        let start = Instant::now();
        let mut frames = FramePreview::default();
        let frame = Some(&b"\rWaiting"[..]);
        assert!(frames.due(b"", frame, None, start).is_some());
        // Ended within one read.
        let mut read = b"\rWaiting\nx\n\rWaiting".to_vec();
        frames.collapse(&mut read);
        assert!(frames.due(b"", frame, None, start + PREVIEW_EVERY).is_some());
        // Ended with nothing left over.
        assert_eq!(frames.due(b"", None, None, start + PREVIEW_EVERY), None);
        assert!(frames.due(b"", frame, None, start + PREVIEW_EVERY * 2).is_some());
    }

    /// A label, then frames with no pause between them: the reader still shows one while they run.
    #[tokio::test]
    async fn a_labelled_line_redrawn_without_a_pause_is_still_shown() {
        let (mut child, output) = tokio::io::duplex(1024);
        let (tx, mut rx) = mpsc::channel(64);
        let activity = Arc::new(Mutex::new(Instant::now()));
        let reader = tokio::spawn(crate::bash_wrap::stream_reader(output, ToolChunkKind::Stdout, tx, activity));
        let writer = tokio::spawn(async move {
            child.write_all(b"Downloading").await.unwrap();
            for n in 0u32.. {
                if child.write_all(format!("\r {n}%").as_bytes()).await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        let shown = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let event = rx.recv().await.unwrap();
                if event.preview {
                    break event.bytes;
                }
            }
        })
        .await
        .expect("shown while running");
        assert!(shown.starts_with(b"\r "), "{shown:?}");
        writer.abort();
        reader.abort();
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
