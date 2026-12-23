// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What one pass of an agent cost, from the running total its harness reports.
//!
//! Claude's `total_cost_usd` counts the whole session, not the pass a `result` line ends, so a pass costs the rise since the
//! total before it. Used by the turn ledger (`blockcontroller::health`) and the Audit's turn rows (`audit_activity::turn_cost`).

/// The running total of one process, from its start.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SessionTotal {
    last: f64,
    history_first: bool,
}

impl SessionTotal {
    /// A process that started just now. `history_first`: it resumed a session whose spend comes back with it, so its first
    /// total holds that history, and nothing says how much of it.
    pub fn starting(history_first: bool) -> Self {
        Self { last: 0.0, history_first }
    }

    /// What the pass that ended with `total` cost. `None` when that is not known: the line has no total (an error or an
    /// interrupted pass, which says nothing about the session and changes nothing here), or the total is the first after a
    /// resume, which becomes the one the next pass is measured from. A total below the last is a new count, all of it this
    /// pass's.
    pub fn rise(&mut self, total: f64) -> Option<f64> {
        if total <= 0.0 {
            return None;
        }
        let last = std::mem::replace(&mut self.last, total);
        if std::mem::take(&mut self.history_first) {
            return None;
        }
        Some(if total >= last { total - last } else { total })
    }
}

/// The total a pane's passes are measured from, and the session it was last reported under. A process that lives one turn
/// brings the session's total back when it resumes it, so the kept total carries over to a process that resumes that same
/// session, and to no other. Used by the turn ledger and the Audit's turn rows, so the two follow one rule.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PaneTotal {
    total: SessionTotal,
    session: Option<String>,
    carried: bool,
    unpriced: bool,
}

impl PaneTotal {
    /// A long-lived process started just now; `history_first` as in [`SessionTotal::starting`].
    pub fn starting(history_first: bool) -> Self {
        Self { total: SessionTotal::starting(history_first), session: None, carried: false, unpriced: false }
    }

    /// A process for one turn started just now, resuming the session `resumed` (`None`: a new session, counted from zero).
    /// `unpriced`: the harness's dollars are not what its calls cost, so no pass of this process has a cost.
    pub fn turn_started(&mut self, resumed: Option<&str>, unpriced: bool) {
        self.carried = resumed.is_some() && resumed == self.session.as_deref() && self.total.last > 0.0;
        if !self.carried {
            *self = Self::starting(resumed.is_some());
        }
        self.unpriced = unpriced;
    }

    /// Whether the running process's dollars are not counted (see [`Self::turn_started`]).
    pub fn unpriced(&self) -> bool {
        self.unpriced
    }

    /// What the pass that ended with `total`, reported under the session `session`, cost; `None` when that is not known,
    /// as in [`SessionTotal::rise`].
    pub fn rise(&mut self, total: f64, session: Option<&str>) -> Option<f64> {
        if total <= 0.0 {
            return None;
        }
        // The first total of a process the kept one was carried into can't be measured from it when the harness names
        // another session (its resume fell back to a new one, or forked), or brings back less than was last reported.
        let unmeasurable = std::mem::take(&mut self.carried) && (session != self.session.as_deref() || total < self.total.last);
        self.session = session.map(str::to_string);
        let rise = self.total.rise(total);
        rise.filter(|_| !unmeasurable && !self.unpriced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_costs_the_rise_and_a_lower_total_is_a_new_count() {
        let mut t = SessionTotal::starting(false);
        let costs: Vec<f64> = [0.25, 0.75, 0.75, 0.5].map(|total| t.rise(total).unwrap()).to_vec();
        assert_eq!(costs, [0.25, 0.5, 0.0, 0.5]);
    }

    #[test]
    fn a_kept_total_carries_over_to_the_same_session_and_no_other() {
        let mut t = PaneTotal::default();
        let mut turn = |resumed: Option<&str>, total: f64, session: &str| {
            t.turn_started(resumed, false);
            t.rise(total, Some(session))
        };
        assert_eq!(turn(None, 0.25, "a"), Some(0.25), "a new session counts from zero");
        assert_eq!(turn(Some("a"), 0.75, "a"), Some(0.5));
        assert_eq!(turn(Some("a"), 1.5, "a"), Some(0.75));
        assert_eq!(turn(Some("a"), 0.0, "a"), None, "a turn with no total");
        assert_eq!(turn(Some("a"), 2.0, "a"), Some(0.5), "measured from the total before it");
        assert_eq!(turn(Some("b"), 9.0, "b"), None, "another session");
        assert_eq!(turn(Some("b"), 9.5, "b"), Some(0.5));
        assert_eq!(turn(Some("b"), 12.0, "c"), None, "the resume fell back to a new session, or forked");
        assert_eq!(turn(Some("c"), 12.5, "c"), Some(0.5));
        assert_eq!(turn(Some("c"), 4.0, "c"), None, "less than was last reported");
        assert_eq!(turn(Some("c"), 4.5, "c"), Some(0.5));
    }

    #[test]
    fn a_resume_nothing_is_kept_for_has_no_first_cost() {
        let mut t = PaneTotal::default();
        t.turn_started(Some("a"), false);
        assert_eq!(t.rise(73.5, Some("a")), None, "after a restart of AgentMux");
        t.turn_started(Some("a"), false);
        assert_eq!(t.rise(74.0, Some("a")), Some(0.5));
    }

    #[test]
    fn an_unpriced_process_has_no_cost_and_the_total_is_still_followed() {
        let mut t = PaneTotal::default();
        t.turn_started(None, true);
        assert_eq!(t.rise(5.0, Some("a")), None);
        t.turn_started(Some("a"), false);
        assert_eq!(t.rise(5.5, Some("a")), Some(0.5), "only what the priced turn added");
    }

    #[test]
    fn the_first_total_after_a_resume_is_not_a_cost_and_a_line_without_one_changes_nothing() {
        let mut t = SessionTotal::starting(true);
        assert_eq!(t.rise(0.0), None);
        assert_eq!(t.rise(73.5), None, "history");
        assert_eq!(t.rise(0.0), None);
        assert_eq!(t.rise(74.0), Some(0.5));
    }
}
