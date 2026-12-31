// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! macOS and Windows: who takes a window tab that was let go.
//!
//! Three parties see the release: the mouse hook, which knows the window under the pointer; that window's page, which
//! knows whether the point is on its tab strip; and the source window's page, which tears the tab off unless another
//! window takes it. A tab can leave its workspace only once, so without this the join and the tear-off would race.
//! The hook reports the release, the window under the pointer answers for it, and the source waits for the answer.

use std::sync::atomic::{AtomicU64, Ordering};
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

struct Drag {
    tab_id: String,
    /// Tells this drag from an earlier one of the same tab, whose answer can still be on its way.
    number: u64,
    stage: Stage,
}

/// The last window-tab drag that the hook followed.
pub(super) struct Handover {
    drag: Mutex<Option<Drag>>,
    changed: Condvar,
    begun: AtomicU64,
}

/// Who takes the tab of the drag the mouse hook follows, or followed last.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) static HANDOVER: Handover = Handover::new();

impl Handover {
    pub(super) const fn new() -> Self {
        Self {
            drag: Mutex::new(None),
            changed: Condvar::new(),
            begun: AtomicU64::new(0),
        }
    }

    fn set<T>(&self, next: impl FnOnce(&mut Option<Drag>) -> T) -> T {
        let said = next(&mut self.drag.lock().unwrap_or_else(|e| e.into_inner()));
        self.changed.notify_all();
        said
    }

    /// The hook follows a drag of `tab_id` from here on.
    pub(super) fn begin(&self, tab_id: &str) {
        let number = self.begun.fetch_add(1, Ordering::Relaxed) + 1;
        self.set(|drag| {
            *drag = Some(Drag {
                tab_id: tab_id.to_string(),
                number,
                stage: Stage::Dragging,
            })
        });
    }

    /// The hook's drag of `tab_id` is over: over another window, which is asked now, or not. The number of the drag,
    /// for that window to answer with; none when it is not the drag followed now.
    pub(super) fn released(&self, tab_id: &str, over_another_window: bool) -> Option<u64> {
        self.set(|drag| {
            let drag = drag
                .as_mut()
                .filter(|d| d.tab_id == tab_id && d.stage == Stage::Dragging)?;
            drag.stage = if over_another_window {
                Stage::Asked
            } else {
                Stage::Settled { taken: false }
            };
            Some(drag.number)
        })
    }

    /// What the window under the pointer does with the tab of drag `number`. False when that no longer counts: the
    /// source has stopped waiting, or the tab was dragged again. A window whose "yes" doesn't count must leave the tab
    /// alone.
    pub(super) fn answer(&self, number: u64, taken: bool) -> bool {
        self.set(
            |drag| match drag.as_mut().filter(|d| d.number == number && d.stage == Stage::Asked) {
                Some(drag) => {
                    drag.stage = Stage::Settled { taken };
                    true
                }
                None => false,
            },
        )
    }

    /// Whether another window takes `tab_id`, so that its source must leave it alone. Waits for the release and the
    /// answer; false when one does not come. The answer counts once. True also when the tab is dragged again meanwhile:
    /// that drag decides, and its own release is asked about.
    pub(super) fn taken(&self, tab_id: &str) -> bool {
        self.taken_within(tab_id, RELEASE_WAIT, ANSWER_WAIT)
    }

    fn taken_within(&self, tab_id: &str, release: Duration, answer: Duration) -> bool {
        let mut drag = self.drag.lock().unwrap_or_else(|e| e.into_inner());
        let mut waiting = Stage::Dragging;
        let mut until = Instant::now() + release;
        let mut asked_about = None;
        loop {
            let stage = match drag.as_ref() {
                Some(d) if d.tab_id == tab_id => {
                    if *asked_about.get_or_insert(d.number) != d.number {
                        return true;
                    }
                    d.stage
                }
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
            let n = h.released("t1", true).unwrap();
            assert!(h.answer(n, true));
        }));
    }

    #[test]
    fn a_window_that_declines_leaves_the_tab_to_the_source() {
        let h = Handover::new();
        h.begin("t1");
        assert!(!asked_while(&h, || {
            let n = h.released("t1", true).unwrap();
            h.answer(n, false);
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
        assert_eq!(h.released("t1", true), None);
        assert!(!h.taken_within("t1", LONG, LONG));
        // Nor does what was said about an earlier drag of the same tab count again.
        let n = h.released("t2", true).unwrap();
        h.answer(n, true);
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
    fn an_answer_counts_only_for_the_drag_it_is_about() {
        let h = Handover::new();
        h.begin("t1");
        let first = h.released("t1", true).unwrap();
        // The same tab is dragged and dropped again before the first window answers.
        h.begin("t1");
        let second = h.released("t1", true).unwrap();
        assert!(!h.answer(first, true));
        assert!(h.answer(second, false));
        assert!(!h.taken_within("t1", LONG, LONG));
        // An answer that did count says nothing about the next drag of the tab either.
        h.begin("t1");
        let third = h.released("t1", true).unwrap();
        assert!(h.answer(third, true));
        h.begin("t1");
        h.released("t1", false);
        assert!(!h.taken_within("t1", LONG, LONG));
    }

    #[test]
    fn a_window_that_answers_too_late_is_told_so() {
        let h = Handover::new();
        h.begin("t1");
        let n = h.released("t1", true).unwrap();
        assert!(
            !h.taken_within("t1", LONG, SHORT),
            "the source has given up and tears the tab off"
        );
        assert!(!h.answer(n, true));
        // A release noticed too late asks nobody.
        h.begin("t1");
        assert!(!h.taken_within("t1", SHORT, LONG));
        assert_eq!(h.released("t1", true), None);
    }

    #[test]
    fn a_window_that_answers_in_time_is_told_so_once() {
        let h = Handover::new();
        h.begin("t1");
        let n = h.released("t1", true).unwrap();
        assert!(h.answer(n, true));
        assert!(!h.answer(n, true));
        // However late the source asks after that, the tab is the other window's.
        assert!(h.taken_within("t1", SHORT, SHORT));
    }

    #[test]
    fn a_tab_dragged_again_is_left_to_the_new_drag() {
        let h = Handover::new();
        h.begin("t1");
        let first = h.released("t1", true).unwrap();
        let mut second = None;
        // The first release is still waited for when the tab is dragged and dropped again.
        assert!(asked_while(&h, || {
            h.begin("t1");
            second = h.released("t1", true);
        }));
        assert!(!h.answer(first, true));
        // That wait took nothing from the second one.
        assert!(h.answer(second.unwrap(), false));
        assert!(!h.taken_within("t1", LONG, LONG));
    }
}
