// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// srv-side event log — a thin binding over the shared implementation in
// `agentmux_common::event_log`.
//
// This file used to be a 415-line byte-for-byte mirror of the launcher's
// event log, differing only in which logging sink warnings went to. Its own
// header carried the to-do ("Phase E.7 cleanup: lift the shared parts into
// agentmux-common and unify launcher + srv event logs. (reagent P2 #610.)");
// this is that lift. See `crates/common/src/event_log.rs` for the design.
//
// Two things are srv's own and are bound here, once: warnings go to
// `tracing::warn!` under the `event-log` target, and the writer is given the
// store, which takes out what may not be written.

pub use agentmux_common::event_log::EventLog;

/// srv's disk writer: the shared writer with srv's warning sink bound. What may not be written of an Incognito pane is
/// taken out of each event before the writer sees it.
pub async fn run_disk_writer(
    log: std::sync::Arc<EventLog>,
    mut events_rx: tokio::sync::broadcast::Receiver<agentmux_common::ipc::Event>,
    store: std::sync::Arc<crate::backend::storage::store::Store>,
) {
    use tokio::sync::broadcast::error::RecvError;
    let warn: agentmux_common::event_log::WarnSink =
        std::sync::Arc::new(|m: &str| tracing::warn!(target: "event-log", "{}", m));
    let (cut_tx, cut_rx) = tokio::sync::broadcast::channel(1024);
    let lagged = warn.clone();
    tokio::spawn(async move {
        loop {
            match events_rx.recv().await {
                Ok(event) => {
                    let _ = cut_tx.send(store.without_private(event));
                }
                Err(RecvError::Lagged(n)) => lagged(&format!("[event-log] {n} events not written: the writer fell behind")),
                Err(RecvError::Closed) => break,
            }
        }
    });
    agentmux_common::event_log::run_disk_writer(log, cut_rx, warn).await
}
