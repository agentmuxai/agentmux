// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The text of a command's output that the agent reads, kept apart from publishing it to the pane: a server that is
//! slow or doesn't answer must not leave the end of the output (often the test summary, or the error) out of it.

use std::sync::Arc;

use agentmux_common::client_events::ToolChunkKind;
use tokio::sync::{mpsc, Mutex};

use crate::bash_wrap::LineEvent;

/// The command ended and its lines were not all published in time: say so, in the log and in the agent's text.
pub(crate) async fn publisher_timed_out(tool_id: &str, buffered: &Mutex<Vec<u8>>) {
    tracing::warn!(target: "bashwrap", tool_id = %tool_id, "publisher drain timed out — proceeding without it");
    buffered
        .lock()
        .await
        .extend_from_slice(b"\n[bashwrap] not all of this output could be shown in the pane\n");
}

/// Appends every line to the model's text as it is read, then hands it on to be published.
pub(crate) async fn buffer_lines(
    mut rx: mpsc::Receiver<LineEvent>,
    buffered: Arc<Mutex<Vec<u8>>>,
    forward: mpsc::UnboundedSender<LineEvent>,
) {
    while let Some(event) = rx.recv().await {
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
        let _ = forward.send(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_publisher_that_never_takes_a_line_leaves_none_out_of_the_models_text() {
        let (tx, rx) = mpsc::channel::<LineEvent>(4);
        let (forward, _never_read) = mpsc::unbounded_channel();
        let buffered = Arc::new(Mutex::new(Vec::<u8>::new()));
        let stage = tokio::spawn(buffer_lines(rx, buffered.clone(), forward));
        for n in 1..=200 {
            tx.send(LineEvent { kind: ToolChunkKind::Stdout, bytes: format!("line {n}\n").into_bytes() })
                .await
                .unwrap();
        }
        drop(tx);
        stage.await.unwrap();

        assert!(String::from_utf8_lossy(&buffered.lock().await).ends_with("line 200\n"));
    }
}
