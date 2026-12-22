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
    fn the_first_total_after_a_resume_is_not_a_cost_and_a_line_without_one_changes_nothing() {
        let mut t = SessionTotal::starting(true);
        assert_eq!(t.rise(0.0), None);
        assert_eq!(t.rise(73.5), None, "history");
        assert_eq!(t.rise(0.0), None);
        assert_eq!(t.rise(74.0), Some(0.5));
    }
}
