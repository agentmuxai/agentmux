// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which runners may take a pass, and in what order (SPEC_DREAMS_ANY_RUNNER §5, §7, §8). Pure: the caller describes each
//! configured runner as a [`Runner`] (its level, maker, credential, quota and caps as they are now) and the pass as a
//! [`Need`], and [`plan`] answers with the runners to call, in order, and one recorded line for each runner a rule kept
//! out. A rule is checked here in code, never by a prompt, and a runner a rule excluded is recorded with its reason though
//! it was never called.

use crate::privacy::Privacy;

/// The reason codes of a runner that was not called or that failed (spec §8), as written in `db_dream_runs.reason`.
pub mod reason {
    pub const PRIVACY_REFUSED: &str = "privacy_refused";
    pub const ACCOUNT_NEVER_FAILOVER: &str = "account_never_failover";
    pub const TRUST_REVIEW_ONLY: &str = "trust_review_only";
    pub const NOT_TESTED: &str = "not_tested";
    pub const NOT_SIGNED_IN: &str = "not_signed_in";
    pub const QUOTA: &str = "quota";
    pub const CAP_REACHED: &str = "cap_reached";
    /// The pass's prompt is larger than the runner's own `max_input_tokens`.
    pub const INPUT_CAP: &str = "input_cap";
    pub const SAME_MAKER: &str = "same_maker";
    pub const MAKER_UNKNOWN: &str = "maker_unknown";
}

/// What a pass reads, which sets the least level a runner may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassKind {
    /// One agent's own notes.
    Personal,
    /// The workspace-wide entries, written for every agent.
    Global,
    /// Session text of a Move in.
    History,
}

/// Which side of a pass a runner is chosen for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Proposer,
    Checker,
}

/// What the account behind a runner can give now, as the quota view reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Quota {
    /// Nothing is known: ranks after every runner whose quota is known.
    Unknown,
    /// Credit that expires at `at_ms`, with room for the pass.
    CreditExpires { at_ms: i64, has_room: bool },
    /// A plan window that resets at `resets_at_ms` and is `used_percent` used.
    Window { resets_at_ms: i64, used_percent: u8 },
    /// Pay-per-use with no expiry (an API key).
    Metered,
    /// The account is out until `until_ms`.
    Limited { until_ms: i64 },
    SignedOut,
}

/// One configured runner as it is now.
#[derive(Debug, Clone)]
pub struct Runner {
    pub id: String,
    /// Who makes the model ("anthropic", "openai", "deepseek").
    pub maker: String,
    /// The harness is DeepSeek's own, or the model is a DeepSeek model on any route.
    pub deepseek: bool,
    /// The runner's level, read from the one privacy function when the runner is chosen.
    pub level: Privacy,
    /// The account is marked `never_failover`.
    pub never_failover: bool,
    /// The credential is the dreamed agent's own account: no move.
    pub own_account: bool,
    /// A harness runner's runner test passed in the last 14 days; `None` for a route runner, which needs none.
    pub test_fresh: Option<bool>,
    /// A flag of the runner's harness withholds its tools by itself (`Adapter.hard_tool_switch`); a route runner has no tools
    /// at all, so it counts as true. When false, only a fresh passing runner test makes the runner safe to call: `refusal`
    /// then asks for it before any pass, review mode included, and a missing test counts as not passed.
    pub hard_tool_switch: bool,
    /// The checker passed the five-proposal lab; `None` for a proposer.
    pub lab_passed: Option<bool>,
    pub quota: Quota,
    /// Credit the person wants used up: it may be used past the reserve.
    pub spend_down: bool,
    /// A cap (pass, agent a day, fleet a day or the runner's own), counted from the run rows, is reached.
    pub capped: bool,
}

/// The pass a runner is chosen for.
#[derive(Debug, Clone)]
pub struct Need<'a> {
    pub kind: PassKind,
    /// The dreamed agent's level: the lower of its provider's and its route's.
    pub agent_level: Privacy,
    pub agent_on_deepseek: bool,
    /// The proposer's maker, when choosing a checker.
    pub proposer_maker: Option<&'a str>,
    pub autonomous: bool,
    /// A plan runner is not used above this share of its window (the reserve is the rest).
    pub max_window_percent: u8,
    pub now_ms: i64,
}

/// How runners are ranked after the rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Fixed,
    Quota,
}

/// The first rule that keeps `r` out of a pass, or `None` when it may be called.
pub fn refusal(r: &Runner, role: Role, need: &Need<'_>) -> Option<&'static str> {
    if r.deepseek && (!need.agent_on_deepseek || need.kind != PassKind::Personal) {
        return Some(reason::PRIVACY_REFUSED);
    }
    let floor = if need.kind == PassKind::Personal { need.agent_level } else { Privacy::Private };
    if r.level < floor {
        return Some(reason::PRIVACY_REFUSED);
    }
    if r.never_failover && !r.own_account {
        return Some(reason::ACCOUNT_NEVER_FAILOVER);
    }
    if role == Role::Checker {
        // Makers that are equal, or that are not both known, are held: an unknown maker is never taken for a different one.
        let proposer = need.proposer_maker.map(str::trim).filter(|m| !m.is_empty());
        let checker = r.maker.trim();
        match proposer {
            Some(p) if !checker.is_empty() => {
                if p.eq_ignore_ascii_case(checker) {
                    return Some(reason::SAME_MAKER);
                }
            }
            _ => return Some(reason::MAKER_UNKNOWN),
        }
        if need.autonomous && r.lab_passed != Some(true) {
            return Some(reason::TRUST_REVIEW_ONLY);
        }
    }
    if (!r.hard_tool_switch && r.test_fresh != Some(true)) || (r.test_fresh == Some(false) && need.autonomous) {
        return Some(reason::NOT_TESTED);
    }
    if let Some(why) = quota_refusal(r, need) {
        return Some(why);
    }
    r.capped.then_some(reason::CAP_REACHED)
}

fn quota_refusal(r: &Runner, need: &Need<'_>) -> Option<&'static str> {
    match r.quota {
        Quota::SignedOut => Some(reason::NOT_SIGNED_IN),
        Quota::Limited { until_ms } if until_ms > need.now_ms => Some(reason::QUOTA),
        Quota::Window { used_percent, .. } if used_percent > need.max_window_percent && !r.spend_down => Some(reason::QUOTA),
        Quota::CreditExpires { has_room: false, .. } => Some(reason::QUOTA),
        _ => None,
    }
}

/// The rank of a runner for `Order::Quota`: credit that expires soonest, then the window that resets soonest, then pay-per-use,
/// then unknown. A smaller key comes first.
fn rank(q: Quota) -> (u8, i64) {
    match q {
        Quota::CreditExpires { at_ms, .. } => (0, at_ms),
        Quota::Window { resets_at_ms, .. } => (1, resets_at_ms),
        Quota::Metered => (2, 0),
        _ => (3, 0),
    }
}

/// One line of the plan: a runner, and why it will not be called (`None`: it will).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub runner_id: String,
    pub refused: Option<&'static str>,
}

/// The runners to try in order, with the ones a rule kept out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Step>,
}

impl Plan {
    /// The runners to call, in order.
    pub fn callable(&self) -> impl Iterator<Item = &str> {
        self.steps.iter().filter(|s| s.refused.is_none()).map(|s| s.runner_id.as_str())
    }
}

/// At most this many runners are called for one pass.
pub const MAX_ATTEMPTS: usize = 3;

/// Order `runners`, apply the rules, and keep the first [`MAX_ATTEMPTS`] callable ones. A runner the rules kept out is a line
/// of the plan with its reason, so the record shows why it was not used.
pub fn plan(runners: &[Runner], role: Role, need: &Need<'_>, order: Order) -> Plan {
    let mut at: Vec<usize> = (0..runners.len()).collect();
    if order == Order::Quota {
        at.sort_by_key(|&i| rank(runners[i].quota));
    }
    let mut steps = Vec::new();
    let mut callable = 0;
    for i in at {
        let refused = refusal(&runners[i], role, need);
        if refused.is_none() {
            // Past the attempts a pass makes: left out, and the scan goes on so a later refusal is still recorded.
            if callable == MAX_ATTEMPTS {
                continue;
            }
            callable += 1;
        }
        steps.push(Step { runner_id: runners[i].id.clone(), refused });
    }
    Plan { steps }
}

/// How long a dream with no runner left waits before it is queued again: 1 hour, then 3 hours, then `None`: the next night.
pub fn backoff_ms(exhausted_before: u32) -> Option<i64> {
    match exhausted_before {
        0 => Some(3_600_000),
        1 => Some(3 * 3_600_000),
        _ => None,
    }
}

#[cfg(test)]
#[path = "dream_select_tests.rs"]
mod tests;
