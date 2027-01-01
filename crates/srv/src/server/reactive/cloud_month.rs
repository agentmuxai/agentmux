// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The month's cloud messages: what this AgentMux has relayed, by sending agent, and the one notice to the person when AgentMux
//! Cloud says the free messages are used up. The sending agent is told in its own answer; without this the person is not.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use super::*;
use crate::muxbus::cloud_limits::{month_of, MessagesSpent};

#[derive(Default)]
struct Month {
    /// `2026-12`: the month `sent` counts.
    month: String,
    /// Messages relayed from here in that month since this AgentMux started, by the sending agent.
    sent: HashMap<String, u32>,
    /// The period the person was last told of.
    told: String,
}

static MONTH: LazyLock<Mutex<Month>> = LazyLock::new(Mutex::default);

fn month() -> MutexGuard<'static, Month> {
    MONTH.lock().unwrap_or_else(|e| e.into_inner())
}

impl Month {
    fn relayed(&mut self, month: &str, agent: &str) {
        if self.month != month {
            self.month = month.to_string();
            self.sent.clear();
        }
        *self.sent.entry(agent.to_string()).or_default() += 1;
    }

    /// The notice's body the first time a period is refused, `None` after that. It names the agent that sent the most from
    /// here, when any was counted in that month.
    fn notice(&mut self, spent: &MessagesSpent) -> Option<String> {
        if self.told == spent.period {
            return None;
        }
        self.told = spent.period.clone();
        let mut body = "Agents can't reach your other computers through AgentMux Cloud".to_string();
        if let Some(day) = &spent.back_on {
            body.push_str(&format!(" until {day}"));
        }
        body.push('.');
        let counted = self.sent.iter().filter(|_| self.month == spent.period);
        if let Some((agent, n)) = counted.max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0))) {
            let name = crate::backend::notify::router::sanitize_name(agent);
            body.push_str(&format!(" {name} sent the most from this computer since AgentMux started ({n})."));
        }
        Some(body)
    }
}

/// The relay took a message of `agent`'s.
pub(super) fn relayed(agent: &str) {
    month().relayed(&month_of(agentmux_common::time::now_secs()), agent);
}

/// The relay refused a message because the month's are spent: tell the person, once for that month.
pub(super) fn tell_person(state: &AppState, spent: &MessagesSpent) {
    let Some(router) = crate::backend::notify::router::get(&state.broker) else { return };
    // Said once a month, so not while it would be dropped: a later refused send says it.
    if router.holds_back_attention() || !router.notifications_on() {
        return;
    }
    let body = month().notice(spent);
    if let Some(body) = body {
        router.cloud_messages_spent(&spent.period, body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn december() -> MessagesSpent {
        MessagesSpent { period: "2026-12".to_string(), back_on: Some("2027-01-01".to_string()) }
    }

    #[test]
    fn two_refused_sends_make_one_notice_naming_who_sent_most() {
        let mut m = Month::default();
        for agent in ["Ada", "Bo", "Bo"] {
            m.relayed("2026-12", agent);
        }
        let body = m.notice(&december()).unwrap();
        assert!(body.contains("until 2027-01-01.") && body.contains("Bo sent the most from this computer since AgentMux started (2)."), "{body}");
        assert_eq!(m.notice(&december()), None);
        let january = MessagesSpent { period: "2027-01".to_string(), back_on: None };
        let body = m.notice(&january).unwrap();
        assert!(!body.contains("until") && !body.contains("sent the most"), "December's count says nothing of January: {body}");
    }

    #[test]
    fn a_new_month_starts_the_count_again() {
        let mut m = Month::default();
        m.relayed("2026-11", "Ada");
        m.relayed("2026-11", "Ada");
        m.relayed("2026-12", "Bo");
        let body = m.notice(&december()).unwrap();
        assert!(body.contains("Bo sent the most") && !body.contains("Ada"), "{body}");
    }
}
