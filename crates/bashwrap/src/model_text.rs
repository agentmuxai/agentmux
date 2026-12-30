// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The text of a command's output that the agent reads, kept ahead of publishing it to the pane: a server that is slow
//! or doesn't answer must not leave the end of the output (often the test summary, or the error) out of it. While the
//! pane takes lines, a command that prints faster than it can waits; while it takes none, the command runs on and the
//! lines that find no room are left out of the pane only.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;

use agentmux_common::client_events::ToolChunkKind;
use tokio::sync::{mpsc, Mutex, Notify};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::bash_wrap::LineEvent;

/// How many lines may wait for the publisher before a command that prints faster has to wait too.
const PANE_QUEUE: usize = 64;
/// The longest a line waits for room before it is skipped, and the lines after it are tried without waiting until the
/// pane takes one again.
const ROOM_WAIT: Duration = Duration::from_secs(1);
/// How long a command that has ended waits for its lines to reach the pane.
pub(crate) const PANE_DRAIN: Duration = Duration::from_secs(5);
/// Said in the agent's text when some lines never reached the pane.
const NOT_ALL_SHOWN: &[u8] = b"\n[bashwrap] not all of this output could be shown in the pane\n";

/// What has reached the pane and what has not.
#[derive(Default)]
pub(crate) struct PaneLines {
    /// Offered to the publisher and not yet published.
    waiting: AtomicUsize,
    /// Set once a line was not offered.
    left_out: AtomicBool,
    /// Set to offer no more lines.
    closed: AtomicBool,
    closing: Notify,
}

impl PaneLines {
    /// The publisher is done with one line.
    pub(crate) fn published(&self) {
        self.waiting.fetch_sub(1, SeqCst);
    }

    fn close(&self) {
        self.closed.store(true, SeqCst);
        self.closing.notify_one();
    }

    fn some_missing(&self) -> bool {
        self.left_out.load(SeqCst) || self.waiting.load(SeqCst) > 0
    }
}

/// The stage that keeps the model's text, ahead of the publisher.
pub(crate) struct TextStage {
    pub(crate) pane: Arc<PaneLines>,
    text: JoinHandle<()>,
}

/// A command's lines on their way to the model's text and to the pane.
pub(crate) struct Publisher {
    stage: TextStage,
    publish: JoinHandle<()>,
}

/// Starts keeping the model's text of the lines in `rx`, and returns the queue the publisher takes them from.
pub(crate) fn keep_text(rx: mpsc::Receiver<LineEvent>, buffered: Arc<Mutex<Vec<u8>>>) -> (mpsc::Receiver<LineEvent>, TextStage) {
    let (forward, to_publish) = mpsc::channel(PANE_QUEUE);
    let pane = Arc::new(PaneLines::default());
    let text = tokio::spawn(buffer_lines(rx, buffered, forward, pane.clone()));
    (to_publish, TextStage { pane, text })
}

impl TextStage {
    /// With the task that publishes the queued lines.
    pub(crate) fn publishing(self, publish: JoinHandle<()>) -> Publisher {
        Publisher { stage: self, publish }
    }
}

impl Publisher {
    /// The command has ended: waits `drain` for its lines to reach the pane, lets the model's text take the rest, and
    /// says there when some of them never reached the pane.
    pub(crate) async fn finish(self, tool_id: &str, buffered: &Mutex<Vec<u8>>, drain: Duration) {
        let Publisher { stage: TextStage { pane, mut text }, publish } = self;
        if timeout(drain, publish).await.is_err() {
            tracing::warn!(target: "bashwrap", tool_id = %tool_id, "publisher drain timed out — proceeding without it");
            pane.close();
            // Bounded: a process left running keeps the output open, and the stage with it.
            let _ = timeout(ROOM_WAIT, &mut text).await;
        }
        if pane.some_missing() {
            buffered.lock().await.extend_from_slice(NOT_ALL_SHOWN);
        }
    }
}

/// Appends every line to the model's text as it is read, then waits for room to hand it on to be published.
async fn buffer_lines(
    mut rx: mpsc::Receiver<LineEvent>,
    buffered: Arc<Mutex<Vec<u8>>>,
    forward: mpsc::Sender<LineEvent>,
    pane: Arc<PaneLines>,
) {
    // The last line found no room: until one goes in, no other waits for it.
    let mut stalled = false;
    while let Some(event) = rx.recv().await {
        // A preview is for the pane alone: its line comes again, finished, and that one is the agent's. It never waits.
        if event.preview {
            if !pane.closed.load(SeqCst) {
                pane.waiting.fetch_add(1, SeqCst);
                if forward.try_send(event).is_err() {
                    pane.waiting.fetch_sub(1, SeqCst);
                }
            }
            continue;
        }
        {
            let mut buf = buffered.lock().await;
            if event.kind == ToolChunkKind::Stderr {
                buf.extend_from_slice(b"[stderr] ");
            }
            // Strip a single leading `\r` carried by a collapsed leading-\r spinner frame (e.g. a final "\r✔ done\n"),
            // matching the MPS live path's `strip_prefix('\r')`, so the model-visible blob and the live log agree
            // byte-for-byte. The trailing `\n` is preserved here — it separates lines in the blob.
            let body: &[u8] = match event.bytes.first() {
                Some(&b'\r') => &event.bytes[1..],
                _ => &event.bytes,
            };
            buf.extend_from_slice(body);
        }
        if pane.closed.load(SeqCst) {
            pane.left_out.store(true, SeqCst);
            continue;
        }
        pane.waiting.fetch_add(1, SeqCst);
        let offered = if stalled {
            forward.try_send(event).is_ok()
        } else {
            tokio::select! {
                sent = forward.send_timeout(event, ROOM_WAIT) => sent.is_ok(),
                () = pane.closing.notified() => false,
            }
        };
        if !offered {
            pane.waiting.fetch_sub(1, SeqCst);
            pane.left_out.store(true, SeqCst);
        }
        stalled = !offered;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: u32) -> LineEvent {
        LineEvent { kind: ToolChunkKind::Stdout, bytes: format!("line {n}\n").into_bytes(), preview: false }
    }

    /// Runs `count` lines through, with a publisher that takes `per_line` for each (`None`: it takes none), then ends
    /// the command. Returns the model's text and how many lines the publisher took.
    async fn run(count: u32, per_line: Option<Duration>, drain: Duration, left_open: bool) -> (String, usize) {
        let (tx, rx) = mpsc::channel::<LineEvent>(1024);
        let buffered = Arc::new(Mutex::new(Vec::<u8>::new()));
        let (mut to_publish, stage) = keep_text(rx, buffered.clone());
        let taken = Arc::new(AtomicUsize::new(0));
        let (pane, counted) = (stage.pane.clone(), taken.clone());
        let publisher = stage.publishing(tokio::spawn(async move {
            match per_line {
                None => {
                    std::future::pending::<()>().await;
                    to_publish.close();
                }
                Some(per_line) => {
                    while to_publish.recv().await.is_some() {
                        tokio::time::sleep(per_line).await;
                        counted.fetch_add(1, SeqCst);
                        pane.published();
                    }
                }
            }
        }));
        for n in 1..=count {
            tx.send(line(n)).await.unwrap();
        }
        // A process the command left running keeps the output open.
        let _held = left_open.then(|| tx.clone());
        drop(tx);
        timeout(Duration::from_secs(10), publisher.finish("t", &buffered, drain)).await.expect("ends in bounded time");
        let text = String::from_utf8_lossy(&buffered.lock().await).into_owned();
        (text, taken.load(SeqCst))
    }

    fn says_not_all_shown(text: &str) -> bool {
        text.ends_with(&String::from_utf8_lossy(NOT_ALL_SHOWN)[..])
    }

    #[tokio::test]
    async fn a_publisher_that_never_takes_a_line_leaves_none_out_of_the_models_text() {
        let (text, _) = run(200, None, Duration::from_secs(3), false).await;
        assert!(text.contains("line 200\n"));
        assert!(says_not_all_shown(&text));
    }

    #[tokio::test]
    async fn a_slow_publisher_that_keeps_moving_gets_every_line() {
        let (text, taken) = run(200, Some(Duration::from_millis(2)), Duration::from_secs(8), false).await;
        assert_eq!(taken, 200);
        assert!(!says_not_all_shown(&text));
    }

    #[tokio::test]
    async fn a_pane_still_behind_when_the_drain_time_is_up_leaves_the_models_text_whole() {
        let (text, taken) = run(200, Some(Duration::from_millis(50)), Duration::from_millis(100), false).await;
        assert!(taken < 200);
        assert!(text.contains("line 200\n"));
        assert!(says_not_all_shown(&text));
    }

    #[tokio::test]
    async fn a_pane_that_stalls_and_goes_on_gets_the_later_lines() {
        let (tx, rx) = mpsc::channel::<LineEvent>(1024);
        let buffered = Arc::new(Mutex::new(Vec::<u8>::new()));
        let (mut to_publish, stage) = keep_text(rx, buffered.clone());
        let taken = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let (pane, seen) = (stage.pane.clone(), taken.clone());
        let publisher = stage.publishing(tokio::spawn(async move {
            // Takes nothing for longer than a line waits for room, then goes on.
            tokio::time::sleep(ROOM_WAIT * 2).await;
            while let Some(event) = to_publish.recv().await {
                seen.lock().await.push(event.bytes);
                pane.published();
            }
        }));
        for n in 1..=200 {
            tx.send(line(n)).await.unwrap();
        }
        tokio::time::sleep(ROOM_WAIT * 3).await;
        for n in 201..=400 {
            tx.send(line(n)).await.unwrap();
        }
        drop(tx);
        publisher.finish("t", &buffered, Duration::from_secs(8)).await;

        let taken = taken.lock().await;
        assert!(taken.len() < 400, "some were skipped during the stall");
        assert!(taken.contains(&line(201).bytes) && taken.contains(&line(400).bytes));
        let text = String::from_utf8_lossy(&buffered.lock().await).into_owned();
        assert!(text.contains("line 150\n") && says_not_all_shown(&text));
    }

    #[tokio::test]
    async fn a_preview_reaches_the_pane_and_not_the_models_text() {
        let (tx, rx) = mpsc::channel::<LineEvent>(8);
        let buffered = Arc::new(Mutex::new(Vec::<u8>::new()));
        let (mut to_publish, stage) = keep_text(rx, buffered.clone());
        let pane = stage.pane.clone();
        let publisher = stage.publishing(tokio::spawn(async move {
            let mut previews = 0;
            while let Some(event) = to_publish.recv().await {
                previews += usize::from(event.preview);
                pane.published();
            }
            assert_eq!(previews, 1);
        }));
        tx.send(LineEvent { kind: ToolChunkKind::Stdout, bytes: b"\r 45%".to_vec(), preview: true }).await.unwrap();
        tx.send(line(1)).await.unwrap();
        drop(tx);
        publisher.finish("t", &buffered, Duration::from_secs(8)).await;
        assert_eq!(buffered.lock().await.as_slice(), b"line 1\n");
    }

    #[tokio::test]
    async fn output_left_open_after_every_line_was_shown_adds_nothing() {
        let (text, taken) = run(3, Some(Duration::ZERO), Duration::from_millis(500), true).await;
        assert_eq!(taken, 3);
        assert!(text.ends_with("line 3\n"));
    }
}
