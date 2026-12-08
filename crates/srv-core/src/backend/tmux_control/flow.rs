//! Output flow control for a mirrored session: when to ask tmux to hold a pane's output and when to
//! let it go on.
//!
//! The consumer of a pane (the pane's writer to its term file and the frontend) takes output at its
//! own speed. [`Flow`] counts, per pane, the bytes handed to the consumer and not yet reported as
//! taken. Above the high mark the pane is paused (`refresh-client -A %N:pause`); once the consumer
//! has taken enough to be at or below the low mark it is continued. The channel itself is never
//! stopped by this: replies and the other panes' output keep flowing.
//!
//! tmux can pause a pane by itself too (`refresh-client -f pause-after=N`: a pane whose output a
//! client has not taken for N seconds). That is answered the same way: continued at once when the
//! consumer has little waiting, else when it has caught up.
//!
//! No I/O here: the methods return what to send.

use std::collections::HashMap;

use super::ids::PaneId;

/// Bytes waiting for a pane's consumer above which the pane is paused.
pub const HIGH_MARK: usize = 1024 * 1024;

/// Bytes waiting at or below which a paused pane is continued.
pub const LOW_MARK: usize = 256 * 1024;

/// What to tell tmux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowAction {
    Pause(PaneId),
    Continue(PaneId),
}

#[derive(Debug, Default, Clone, Copy)]
struct PaneFlow {
    /// Handed to the consumer and not yet reported taken.
    waiting: usize,
    /// tmux was told to hold the pane's output, or held it itself.
    paused: bool,
}

/// The flow state of every pane of one session.
#[derive(Debug)]
pub struct Flow {
    high: usize,
    low: usize,
    panes: HashMap<PaneId, PaneFlow>,
}

impl Default for Flow {
    fn default() -> Self {
        Self::new(HIGH_MARK, LOW_MARK)
    }
}

impl Flow {
    /// Marks are in bytes; `low` is clamped to `high`.
    pub fn new(high: usize, low: usize) -> Self {
        Self {
            high,
            low: low.min(high),
            panes: HashMap::new(),
        }
    }

    /// `len` bytes of output of `pane` went to the consumer.
    pub fn delivered(&mut self, pane: PaneId, len: usize) -> Option<FlowAction> {
        let state = self.panes.entry(pane).or_default();
        state.waiting = state.waiting.saturating_add(len);
        if !state.paused && state.waiting > self.high {
            state.paused = true;
            return Some(FlowAction::Pause(pane));
        }
        None
    }

    /// The consumer took `len` bytes of `pane`'s output.
    pub fn taken(&mut self, pane: PaneId, len: usize) -> Option<FlowAction> {
        let state = self.panes.get_mut(&pane)?;
        state.waiting = state.waiting.saturating_sub(len);
        if state.paused && state.waiting <= self.low {
            state.paused = false;
            return Some(FlowAction::Continue(pane));
        }
        None
    }

    /// tmux held `pane` (its `%pause`, or the answer to our pause).
    pub fn held_by_tmux(&mut self, pane: PaneId) -> Option<FlowAction> {
        let state = self.panes.entry(pane).or_default();
        if state.waiting <= self.low {
            state.paused = false;
            return Some(FlowAction::Continue(pane));
        }
        state.paused = true;
        None
    }

    /// tmux says `pane` flows again (its `%continue`).
    pub fn released_by_tmux(&mut self, pane: PaneId) {
        if let Some(state) = self.panes.get_mut(&pane) {
            state.paused = false;
        }
    }

    /// The pane is gone, or tmux refused a command about it.
    pub fn forget(&mut self, pane: PaneId) {
        self.panes.remove(&pane);
    }

    /// A new connection: nothing is held and nothing waits.
    pub fn reset(&mut self) {
        self.panes.clear();
    }

    /// Bytes handed out and not yet taken, for `pane`.
    pub fn waiting(&self, pane: PaneId) -> usize {
        self.panes.get(&pane).map_or(0, |s| s.waiting)
    }

    pub fn is_paused(&self, pane: PaneId) -> bool {
        self.panes.get(&pane).is_some_and(|s| s.paused)
    }
}
