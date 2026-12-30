// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The editor's writes of one file, one after another in the order they came in. Requests run side by side, and a page
//! that lost its connection saves again while the write it asked for before is still under way: on a disk that is slow to
//! take it, the older text would land last.
//!
//! A write to an SSH host can outlive its request, whose time runs out: the host's helper still takes one connection's
//! writes in the order they were sent, so the next one may go then.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

/// Fair: whoever waits first goes first.
type Line = Arc<tokio::sync::Mutex<()>>;

/// By file: its line, for as long as a write is in it.
static LINES: LazyLock<Mutex<HashMap<String, Line>>> = LazyLock::new(Default::default);

fn lines() -> MutexGuard<'static, HashMap<String, Line>> {
    LINES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One write's place in its file's line. Given up when dropped, also by a request whose time ran out while it waited.
struct Place {
    file: String,
    line: Line,
}

impl Place {
    fn in_line_for(file: String) -> Self {
        let line = lines().entry(file.clone()).or_default().clone();
        Self { file, line }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut lines = lines();
        // The map's and this one: nobody else is in the line, and joining it takes the lock held here.
        if Arc::strong_count(&self.line) == 2 {
            lines.remove(&self.file);
        }
    }
}

/// Runs `write` once the writes of `file` that came in before it have ended.
pub(super) async fn in_turn<T>(file: String, write: impl Future<Output = T>) -> T {
    let place = Place::in_line_for(file);
    let _turn = place.line.lock().await;
    write.await
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;
    use tokio::sync::oneshot;

    fn has_a_line(file: &str) -> bool {
        lines().contains_key(file)
    }

    #[tokio::test]
    async fn writes_of_one_file_run_in_the_order_they_came_in_and_other_files_do_not_wait() {
        let done = Mutex::new(Vec::new());
        let note = |text: &'static str| done.lock().unwrap().push(text);
        let (disk_ready, slow_disk) = oneshot::channel::<()>();
        let mut first = Box::pin(in_turn("order/a".into(), async {
            slow_disk.await.unwrap();
            note("a1");
        }));
        let mut second = Box::pin(in_turn("order/a".into(), async { note("a2") }));
        let mut third = Box::pin(in_turn("order/a".into(), async { note("a3") }));
        assert!((&mut first).now_or_never().is_none());
        assert!((&mut second).now_or_never().is_none());
        assert!((&mut third).now_or_never().is_none());
        in_turn("order/b".into(), async { note("b") }).await;
        disk_ready.send(()).unwrap();
        tokio::join!(third, second, first);
        assert_eq!(*done.lock().unwrap(), ["b", "a1", "a2", "a3"]);
        assert!(!has_a_line("order/a") && !has_a_line("order/b"), "no line is kept for a file nobody writes");
    }

    #[tokio::test]
    async fn a_write_given_up_while_it_waited_holds_up_nobody() {
        let (disk_ready, slow_disk) = oneshot::channel::<()>();
        let mut first = Box::pin(in_turn("gone/a".into(), async { slow_disk.await.unwrap() }));
        assert!((&mut first).now_or_never().is_none());
        let mut given_up = Box::pin(in_turn("gone/a".into(), async { panic!("it was given up") }));
        assert!((&mut given_up).now_or_never().is_none());
        drop(given_up);
        let mut last = Box::pin(in_turn("gone/a".into(), async { "written" }));
        assert!((&mut last).now_or_never().is_none(), "the first still runs");
        disk_ready.send(()).unwrap();
        first.await;
        assert_eq!(last.await, "written");
        assert!(!has_a_line("gone/a"));
    }
}
