// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! macOS: who takes a window tab that was let go.
//!
//! Three parties see the release: the mouse hook, which knows the window under the pointer; that window's page, which
//! knows whether the point is on its tab strip; and the source window's page, which tears the tab off unless another
//! window takes it. A tab can leave its workspace only once, so without this the join and the tear-off would race.
//! The hook reports the release, the window under the pointer answers for it, and the source waits for the answer.

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// The hook sees the release before the source page hears of its drag's end; this is for a busy computer.
const RELEASE_WAIT: Duration = Duration::from_millis(300);
/// How long the window under the pointer has to answer. One without a tab strip never does.
const ANSWER_WAIT: Duration = Duration::from_millis(700);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    Dragging,
    /// Released over another AgentMux window, which has not answered yet.
    Asked,
    Settled {
        taken: bool,
    },
}

/// The last window-tab drag that the hook followed.
pub(super) struct Handover {
    drag: Mutex<Option<(String, Stage)>>,
    changed: Condvar,
}

impl Handover {
    pub(super) const fn new() -> Self {
        Self {
            drag: Mutex::new(None),
            changed: Condvar::new(),
        }
    }

    fn set(&self, next: impl FnOnce(&mut Option<(String, Stage)>)) {
        next(&mut self.drag.lock().unwrap_or_else(|e| e.into_inner()));
        self.changed.notify_all();
    }

    /// The hook follows a drag of `tab_id` from here on.
    pub(super) fn begin(&self, tab_id: &str) {
        self.set(|drag| *drag = Some((tab_id.to_string(), Stage::Dragging)));
    }

    /// The hook's drag of `tab_id` is over: over another window, which is asked now, or not.
    pub(super) fn released(&self, tab_id: &str, over_another_window: bool) {
        self.set(|drag| {
            if let Some((id, stage @ Stage::Dragging)) = drag {
                if id == tab_id {
                    *stage = if over_another_window {
                        Stage::Asked
                    } else {
                        Stage::Settled { taken: false }
                    };
                }
            }
        });
    }

    /// What the window under the pointer does with `tab_id`. False when that no longer counts: the source has stopped
    /// waiting, or nothing was asked. A window whose "yes" doesn't count must leave the tab alone.
    pub(super) fn answer(&self, tab_id: &str, taken: bool) -> bool {
        let mut counts = false;
        self.set(|drag| {
            if let Some((id, stage @ Stage::Asked)) = drag {
                if id == tab_id {
                    *stage = Stage::Settled { taken };
                    counts = true;
                }
            }
        });
        counts
    }

    /// Whether another window takes `tab_id`. Waits for the release and the answer; false when one does not come. The
    /// answer counts once.
    pub(super) fn taken(&self, tab_id: &str) -> bool {
        self.taken_within(tab_id, RELEASE_WAIT, ANSWER_WAIT)
    }

    fn taken_within(&self, tab_id: &str, release: Duration, answer: Duration) -> bool {
        let mut drag = self.drag.lock().unwrap_or_else(|e| e.into_inner());
        let mut waiting = Stage::Dragging;
        let mut until = Instant::now() + release;
        loop {
            let stage = match drag.as_ref() {
                Some((id, stage)) if id == tab_id => *stage,
                _ => return false,
            };
            if let Stage::Settled { taken } = stage {
                *drag = None;
                return taken;
            }
            if stage != waiting {
                waiting = stage;
                until = Instant::now() + answer;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // Too late to take it: the source tears it off now.
                *drag = None;
                return false;
            }
            drag = self
                .changed
                .wait_timeout(drag, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(20);
    const SHORT: Duration = Duration::from_millis(20);

    /// Asks from another thread, as the source page does, while `then` goes on here.
    fn asked_while(h: &Handover, then: impl FnOnce()) -> bool {
        std::thread::scope(|s| {
            let asked = s.spawn(|| h.taken_within("t1", LONG, LONG));
            std::thread::sleep(SHORT);
            then();
            asked.join().unwrap()
        })
    }

    #[test]
    fn the_source_hears_that_another_window_takes_the_tab() {
        let h = Handover::new();
        h.begin("t1");
        assert!(asked_while(&h, || {
            h.released("t1", true);
            assert!(h.answer("t1", true));
        }));
    }

    #[test]
    fn a_window_that_declines_leaves_the_tab_to_the_source() {
        let h = Handover::new();
        h.begin("t1");
        assert!(!asked_while(&h, || {
            h.released("t1", true);
            h.answer("t1", false);
        }));
    }

    #[test]
    fn a_release_over_no_other_window_is_answered_at_once() {
        let h = Handover::new();
        h.begin("t1");
        h.released("t1", false);
        assert!(!h.taken_within("t1", LONG, LONG));
    }

    #[test]
    fn a_drag_the_hook_did_not_follow_is_answered_at_once() {
        let h = Handover::new();
        assert!(!h.taken("t1"));
        h.begin("t2");
        assert!(!h.taken_within("t1", LONG, LONG));
        // Nor does what was said about an earlier drag of the same tab count again.
        h.released("t2", true);
        h.answer("t2", true);
        assert!(h.taken_within("t2", LONG, LONG));
        assert!(!h.taken_within("t2", LONG, LONG));
    }

    #[test]
    fn no_release_and_no_answer_end_the_wait() {
        let h = Handover::new();
        h.begin("t1");
        assert!(!h.taken_within("t1", SHORT, LONG));
        h.begin("t1");
        h.released("t1", true);
        assert!(!h.taken_within("t1", LONG, SHORT));
    }

    #[test]
    fn an_answer_counts_only_for_the_tab_and_the_release_it_is_about() {
        let h = Handover::new();
        h.begin("t1");
        // Not released yet, so nobody was asked.
        h.answer("t1", true);
        h.released("t1", true);
        h.answer("t2", true);
        assert!(!h.taken_within("t1", SHORT, SHORT));
        // The answer to the last drag says nothing about the next one of the same tab.
        h.begin("t1");
        h.released("t1", true);
        h.answer("t1", true);
        h.begin("t1");
        h.released("t1", false);
        assert!(!h.taken_within("t1", LONG, LONG));
    }

    #[test]
    fn a_window_that_answers_too_late_is_told_so() {
        let h = Handover::new();
        h.begin("t1");
        h.released("t1", true);
        assert!(
            !h.taken_within("t1", LONG, SHORT),
            "the source has given up and tears the tab off"
        );
        assert!(!h.answer("t1", true));
        // Also when the release itself was noticed too late.
        h.begin("t1");
        assert!(!h.taken_within("t1", SHORT, LONG));
        h.released("t1", true);
        assert!(!h.answer("t1", true));
    }

    #[test]
    fn a_window_that_answers_in_time_is_told_so_once() {
        let h = Handover::new();
        h.begin("t1");
        assert!(!h.answer("t1", true), "nobody was asked yet");
        h.released("t1", true);
        assert!(!h.answer("t2", true));
        assert!(h.answer("t1", true));
        assert!(!h.answer("t1", true));
        // However late the source asks after that, the tab is the other window's.
        assert!(h.taken_within("t1", SHORT, SHORT));
    }
}
