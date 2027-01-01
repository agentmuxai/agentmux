// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Putting a page back when a request is dropped part way. A caller that hangs up (its time ran out) drops the
//! handler at whatever it was waiting on, and the lines after it never run.

/// Runs its closure when dropped, unless [`Self::done`] came first.
pub(super) struct PutBack<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> PutBack<F> {
    pub(super) fn if_dropped(undo: F) -> Self {
        Self(Some(undo))
    }

    /// The page was put back the ordinary way.
    pub(super) fn done(mut self) {
        self.0 = None;
    }
}

impl<F: FnOnce()> Drop for PutBack<F> {
    fn drop(&mut self) {
        if let Some(undo) = self.0.take() {
            undo();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn a_request_dropped_part_way_is_undone_and_a_finished_one_is_not_undone_twice() {
        let undone = Cell::new(0);
        let dropped = tokio::time::timeout(Duration::from_millis(5), async {
            let _back = PutBack::if_dropped(|| undone.set(undone.get() + 1));
            std::future::pending::<()>().await
        })
        .await;
        assert!(dropped.is_err());
        assert_eq!(undone.get(), 1);
        PutBack::if_dropped(|| undone.set(undone.get() + 1)).done();
        assert_eq!(undone.get(), 1);
    }
}
