// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who has written to whom in the last day, for the factory rules' reminder about writing past a lead
//! (`docs/specs/SPEC_FACTORY_RULES_2026_12_24.md` section 5). The audit ring holds only its last
//! [`AUDIT_LOG_MAX`](super::AUDIT_LOG_MAX) entries, actions among them, so it can't answer for a day.
//! Kept in memory: a restart forgets it.

use std::collections::HashMap;

use super::handler::ReactiveHandler;
use super::now_unix_millis;

/// How long after a message writing back to its sender counts as answering it.
const HEARD_FOR_MS: u64 = 24 * 60 * 60 * 1000;

/// The pairs kept before those older than a day are dropped.
const PRUNE_AT: usize = 4096;

/// The time of the last delivered message of each `(from, to)`, by the names it was delivered under.
#[derive(Debug, Default)]
pub(super) struct Heard {
    last: HashMap<(String, String), u64>,
}

impl Heard {
    pub(super) fn note(&mut self, from: &str, to: &str, at: u64) {
        if self.last.len() >= PRUNE_AT {
            self.last.retain(|_, then| at.saturating_sub(*then) <= HEARD_FOR_MS);
        }
        self.last.insert((from.to_string(), to.to_string()), at);
    }

    /// Who wrote to whom within the day before `now`.
    fn pairs(&self, now: u64) -> Vec<(String, String)> {
        self.last.iter().filter(|(_, then)| now.saturating_sub(**then) <= HEARD_FOR_MS).map(|(pair, _)| pair.clone()).collect()
    }
}

impl ReactiveHandler {
    /// Who has written to whom in the last day, as `(from, to)`.
    pub fn wrote_lately(&self) -> Vec<(String, String)> {
        self.inner.lock().heard.pairs(now_unix_millis())
    }
}

#[cfg(test)]
mod tests {
    use super::super::handler::Handler;
    use super::super::AUDIT_LOG_MAX;
    use super::*;
    use crate::backend::factory_reminders::{message_line, Sent};
    use crate::backend::storage::agents::test_agent_def;
    use crate::backend::storage::AgentDefinition;
    use crate::registry::AgentSeat;

    fn agent(id: &str, name: &str, role: &str, lead: Option<&str>) -> AgentDefinition {
        let mut def = test_agent_def(id, name, "claude", "host", 0, "");
        def.seat = Some(AgentSeat { role: role.to_string(), lead: lead.map(str::to_string), ..Default::default() });
        def
    }

    fn delivered(handler: &mut Handler, from: &str, to: &str, success: bool) {
        handler.log_audit(Some(from), to, "block", "a message", success, None, "request", None, None);
    }

    #[test]
    fn an_answer_draws_no_reminder_however_many_deliveries_came_between() {
        let mut handler = Handler::new();
        delivered(&mut handler, "Fay", "Ren", true);
        for _ in 0..AUDIT_LOG_MAX + 50 {
            delivered(&mut handler, "Sol", "Ada", true);
        }
        let in_the_ring = handler.get_audit_log(AUDIT_LOG_MAX);
        assert!(!in_the_ring.iter().any(|e| e.target_agent == "Ren"), "the ring has dropped it");

        let pairs = handler.heard.pairs(now_unix_millis());
        let defs = [agent("f", "Fay", "foreman", None), agent("l", "Ada", "leader", Some("f")), agent("w", "Ren", "worker", Some("l"))];
        let heard = || pairs.clone();
        assert_eq!(message_line(&defs, &Sent { from: "w", to: "Fay", answers: false, heard: &heard }), None);
    }

    #[test]
    fn only_a_message_that_arrived_is_heard_and_for_a_day() {
        let mut handler = Handler::new();
        delivered(&mut handler, "Fay", "Ren", false);
        assert!(handler.heard.pairs(now_unix_millis()).is_empty(), "it did not arrive");

        let mut heard = Heard::default();
        heard.note("Fay", "Ren", 1_000);
        assert_eq!(heard.pairs(1_000 + HEARD_FOR_MS).len(), 1);
        assert!(heard.pairs(1_001 + HEARD_FOR_MS).is_empty());
    }
}
