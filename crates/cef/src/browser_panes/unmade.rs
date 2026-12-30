// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a pane whose page isn't made yet belongs now. A named profile takes a while to open on its first use, and
//! the page sends each rect once: one that arrives meanwhile has no native view to move, so it is kept here and the
//! view is made with it. A pane that isn't shown has a 0×0 rect, so a tab switched away from in that time is covered
//! too.

use std::collections::HashMap;
use std::sync::LazyLock;

use cef::Rect;
use parking_lot::Mutex;

type Xywh = (i32, i32, i32, i32);

/// By pane label, from the pane's registration until its view is made: the last rect asked for since, if any.
#[derive(Default)]
struct Unmade(HashMap<String, Option<Xywh>>);

impl Unmade {
    fn waiting(&mut self, label: &str) {
        self.0.insert(label.to_string(), None);
    }

    fn note(&mut self, label: &str, rect: Xywh) {
        if let Some(last) = self.0.get_mut(label) {
            *last = Some(rect);
        }
    }

    fn take(&mut self, label: &str) -> Option<Xywh> {
        self.0.remove(label).flatten()
    }
}

static UNMADE: LazyLock<Mutex<Unmade>> = LazyLock::new(Default::default);

/// Pane `label` was registered and its view is still to be made.
pub(crate) fn waiting(label: &str) {
    UNMADE.lock().waiting(label);
}

/// The page asked for `rect` for pane `label`. Nothing to keep once its view is made.
pub(crate) fn note(label: &str, rect: &Rect) {
    UNMADE.lock().note(label, (rect.x, rect.y, rect.width, rect.height));
}

/// The pane is being made, or never will be: the last rect asked for since it was registered.
pub(crate) fn take(label: &str) -> Option<Rect> {
    let last = UNMADE.lock().take(label);
    last.map(|(x, y, width, height)| Rect { x, y, width, height })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rect_asked_for_before_the_view_is_made_is_the_one_it_is_made_with() {
        let mut unmade = Unmade::default();
        unmade.waiting("pane-1");
        unmade.note("pane-1", (10, 20, 300, 200));
        unmade.note("pane-1", (0, 0, 0, 0));
        assert_eq!(unmade.take("pane-1"), Some((0, 0, 0, 0)));
    }

    #[test]
    fn nothing_is_kept_for_a_pane_that_was_not_moved_or_is_already_made() {
        let mut unmade = Unmade::default();
        unmade.waiting("pane-1");
        assert_eq!(unmade.take("pane-1"), None);
        unmade.note("pane-1", (10, 20, 300, 200));
        assert_eq!(unmade.take("pane-1"), None);
        assert!(unmade.0.is_empty());
    }
}
