// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The write-stall bound and its tracking at the shared send boundary, with no real socket whose
//! buffers depend on the OS.

use std::convert::Infallible;
use std::task::{Context, Poll};

use axum::extract::ws::Message;
use futures_util::Sink;

use super::websocket::{send_message, EGRESS_WRITE_STALL};
use super::ws_stall::{StallPolicy, StallReason, WindowLiveness};

/// A sink that never accepts anything: what a client that stopped reading looks like to a write.
struct NeverAccepts;

impl Sink<Message> for NeverAccepts {
    type Error = Infallible;
    fn poll_ready(self: std::pin::Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Pending
    }
    fn start_send(self: std::pin::Pin<&mut Self>, _item: Message) -> Result<(), Self::Error> {
        Ok(())
    }
    fn poll_flush(self: std::pin::Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Pending
    }
    fn poll_close(self: std::pin::Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Pending
    }
}

/// A sink the peer reads: every write completes. Same hand-rolled shape as `NeverAccepts`, so the
/// test needs no `futures-util` feature beyond the crate's own.
struct AlwaysAccepts;

impl Sink<Message> for AlwaysAccepts {
    type Error = Infallible;
    fn poll_ready(self: std::pin::Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }
    fn start_send(self: std::pin::Pin<&mut Self>, _item: Message) -> Result<(), Self::Error> {
        Ok(())
    }
    fn poll_flush(self: std::pin::Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: std::pin::Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn a_write_the_peer_never_accepts_gives_up_at_the_bound() {
    let started = std::time::Instant::now();
    assert!(!send_message(&mut NeverAccepts, Message::Text(String::from("x").into()), "conn-never-reads", None).await);
    assert!(started.elapsed() >= EGRESS_WRITE_STALL, "the bound fired early");
}

#[tokio::test]
async fn a_stalled_send_is_tracked_by_the_window_liveness_it_belongs_to() {
    let liveness = WindowLiveness::for_test(
        agentmux_common::time::now_ms_u64(),
        StallPolicy {
            silence_ms: u64::MAX,
            write_ms: 0,
            check_ms: 1,
            report_every_ms: 1,
        },
    );
    // A write in flight is tracked, so the watchdog sees a peer that stopped reading.
    let mut sink = NeverAccepts;
    let _ = tokio::time::timeout(
        std::time::Duration::from_millis(10),
        send_message(&mut sink, Message::Pong(Vec::new().into()), "conn-stalled-pong", Some(&liveness)),
    )
    .await;
    // The timeout dropped the send future while the write was pending (a cancelled `select!`
    // branch, an aborted task). The guard must have cleared the mark: a write that is no longer
    // happening is not a stalled write.
    assert_eq!(liveness.poll_for_test(agentmux_common::time::now_ms_u64()), None);

    // And while a send is genuinely in flight, the watchdog sees it.
    let liveness = std::sync::Arc::new(liveness);
    let in_flight = liveness.clone();
    let mut sink = NeverAccepts;
    let task = tokio::spawn(async move {
        send_message(&mut sink, Message::Pong(Vec::new().into()), "conn-stalled-pong", Some(in_flight.as_ref())).await
    });
    tokio::task::yield_now().await;
    assert!(!task.is_finished(), "the peer never accepts the pong");
    let mut report = None;
    for _ in 0..100 {
        if let Some(found) = liveness.poll_for_test(agentmux_common::time::now_ms_u64()) {
            report = Some(found);
            break;
        }
        tokio::task::yield_now().await;
    }
    let report = report.expect("an unfinished write is in flight");
    assert_eq!(report.reason, StallReason::WriteStalled);
    // The task was still in the write when the test saw it; stop it, as a dropped `select!`
    // branch stops its send.
    task.abort();

    // A write the peer accepts clears the mark: a healthy connection is not reported.
    let mut healthy = AlwaysAccepts;
    assert!(send_message(&mut healthy, Message::Text(String::from("ok").into()), "conn-reads", Some(liveness.as_ref())).await);
    assert_eq!(liveness.poll_for_test(agentmux_common::time::now_ms_u64()), None);
}