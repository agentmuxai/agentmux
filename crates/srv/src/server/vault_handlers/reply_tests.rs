// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A reply that knows whether it went out (`reply_then`), over a real connection.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// How often a reply was sent, and how often one was given up.
#[derive(Clone, Default)]
struct Seen {
    sent: Arc<AtomicUsize>,
    ended: Arc<AtomicUsize>,
}

impl Seen {
    fn now(&self) -> (usize, usize) {
        (self.sent.load(Ordering::SeqCst), self.ended.load(Ordering::SeqCst))
    }

    /// Waits until `n` replies are over, one way or the other.
    async fn over(&self, n: usize) -> (usize, usize) {
        for _ in 0..200 {
            if self.now().1 >= n {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        self.now()
    }
}

/// Counts its end, run or dropped.
struct Ends(Seen);

impl Drop for Ends {
    fn drop(&mut self) {
        self.0.ended.fetch_add(1, Ordering::SeqCst);
    }
}

fn reply(seen: &Seen) -> Response {
    let ends = Ends(seen.clone());
    reply_then(&json!({ "status": "declined" }), move || {
        ends.0.sent.fetch_add(1, Ordering::SeqCst);
    })
}

/// A server whose one route replies after `wait`, and its address.
async fn serving(seen: Seen, wait: Duration) -> std::net::SocketAddr {
    let route = axum::routing::get(move || async move {
        // What the reply is about is held while the call waits, as an answer is.
        let ready = reply(&seen);
        tokio::time::sleep(wait).await;
        ready
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, axum::Router::new().route("/", route)).await });
    addr
}

/// A caller that asks, and keeps its connection unless `more` says otherwise.
async fn call(addr: std::net::SocketAddr, more: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(format!("GET / HTTP/1.1\r\nHost: test\r\n{more}\r\n").as_bytes()).await.unwrap();
    stream
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_caller_that_reads_the_reply_gets_all_of_it_and_it_counts_as_sent_once() {
    let seen = Seen::default();
    let mut stream = call(serving(seen.clone(), Duration::ZERO).await, "Connection: close\r\n").await;
    let mut text = String::new();
    stream.read_to_string(&mut text).await.unwrap();
    assert!(text.starts_with("HTTP/1.1 200") && text.contains("content-type: application/json"), "{text}");
    assert!(text.contains(r#"{"status":"declined"}"#) && text.ends_with("0\r\n\r\n"), "whole: {text}");
    assert_eq!(seen.over(1).await, (1, 1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_caller_that_is_gone_before_the_reply_never_counts_as_told() {
    let seen = Seen::default();
    let stream = call(serving(seen.clone(), Duration::from_millis(600)).await, "").await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(seen.now(), (0, 0), "it waits");
    drop(stream);
    assert_eq!(seen.over(1).await, (0, 1));
}

#[tokio::test]
async fn a_reply_given_up_after_its_first_part_does_not_count_as_sent() {
    use futures_util::StreamExt;
    let seen = Seen::default();
    let mut parts = reply(&seen).into_body().into_data_stream();
    let first = parts.next().await.unwrap().unwrap();
    assert_eq!(&first[..], br#"{"status":"declined"}"#);
    drop(parts);
    assert_eq!(seen.now(), (0, 1));
}
