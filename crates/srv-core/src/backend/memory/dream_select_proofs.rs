// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Machine-checked proofs (Kani) for the privacy floor of `dream_select`: which runners may take a pass. Compiled only under
//! `cargo kani` (`cfg(kani)`); the normal build and the unit tests never see this file.
//!
//! Each harness is checked over every value of its symbolic inputs inside the bounds below, not over sampled cases.
//! - A runner's level, quota, flags, the pass kind, the role, the agent's level and the order are unconstrained.
//! - The maker rules (same maker, unknown maker) are not covered: every maker is the empty name and the proposer's maker is
//!   absent. They come after the privacy rules, and string comparison costs the solver more than it gains here.
//! - The role is the proposer's in all but the "not refused meets the floor" harness: the checker rules come after the privacy rules
//!   and add string handling the privacy properties do not need.
//! - The unwinding bounds (20 and 24) are the longest reason code, 22 characters, plus one: they only let the solver compare
//!   the reason strings.
//! - The plan harness takes two runners in the given order. The quota ordering (`Order::Quota`) is not covered: its sort made
//!   the solver run out of memory, and the ordering never changes which runners a rule lets through (the unit tests hold it).

use super::dream_select::{plan, reason, refusal, Need, Order, PassKind, Quota, Role, Runner, MAX_ATTEMPTS};
use crate::privacy::Privacy;

fn any_privacy() -> Privacy {
    match kani::any::<u8>() % 3 {
        0 => Privacy::Limited,
        1 => Privacy::Trusted,
        _ => Privacy::Private,
    }
}

fn any_opt_bool() -> Option<bool> {
    match kani::any::<u8>() % 3 {
        0 => None,
        1 => Some(true),
        _ => Some(false),
    }
}

fn any_quota() -> Quota {
    match kani::any::<u8>() % 6 {
        0 => Quota::Unknown,
        1 => Quota::CreditExpires { at_ms: kani::any(), has_room: kani::any() },
        2 => Quota::Window { resets_at_ms: kani::any(), used_percent: kani::any() },
        3 => Quota::Metered,
        4 => Quota::Limited { until_ms: kani::any() },
        _ => Quota::SignedOut,
    }
}

fn any_runner(id: &str) -> Runner {
    Runner {
        id: id.to_string(),
        maker: String::new(),
        deepseek: kani::any(),
        level: any_privacy(),
        never_failover: kani::any(),
        own_account: kani::any(),
        test_fresh: any_opt_bool(),
        hard_tool_switch: kani::any(),
        lab_passed: any_opt_bool(),
        quota: any_quota(),
        spend_down: kani::any(),
        capped: kani::any(),
    }
}

fn any_need() -> Need<'static> {
    Need {
        kind: match kani::any::<u8>() % 3 {
            0 => PassKind::Personal,
            1 => PassKind::Global,
            _ => PassKind::History,
        },
        agent_level: any_privacy(),
        agent_on_deepseek: kani::any(),
        proposer_maker: None,
        autonomous: kani::any(),
        max_window_percent: kani::any(),
        now_ms: kani::any(),
    }
}

fn any_role() -> Role {
    if kani::any() { Role::Proposer } else { Role::Checker }
}

/// The floor a pass sets: the agent's own level for its own notes, and `Private` for everything written for every agent or read
/// from a session. Written out here from the rule in the spec, not copied from the code.
fn floor_of(need: &Need<'_>) -> Privacy {
    match need.kind {
        PassKind::Personal => need.agent_level,
        PassKind::Global | PassKind::History => Privacy::Private,
    }
}

/// A runner below the pass's floor is never called, whatever its quota, caps or tests say: `refusal` answers with the privacy
/// reason, and that reason is the first one given, so nothing else can stand in for it.
#[kani::proof]
#[kani::unwind(20)]
fn a_runner_below_the_floor_is_refused_for_privacy() {
    let r = any_runner("r");
    let need = any_need();
    let role = Role::Proposer;
    kani::assume(r.level < floor_of(&need));
    kani::cover!(need.kind == PassKind::Global && r.level == Privacy::Trusted);
    kani::cover!(need.kind == PassKind::Personal && r.level == Privacy::Limited && need.agent_level == Privacy::Trusted);
    assert_eq!(refusal(&r, role, &need), Some(reason::PRIVACY_REFUSED));
}

/// A DeepSeek runner is called only for an agent that itself runs on DeepSeek, and only for that agent's own notes.
#[kani::proof]
#[kani::unwind(20)]
fn a_deepseek_runner_takes_only_a_deepseek_agents_own_notes() {
    let r = any_runner("r");
    let need = any_need();
    let role = Role::Proposer;
    kani::assume(r.deepseek);
    kani::assume(!need.agent_on_deepseek || need.kind != PassKind::Personal);
    kani::cover!(need.kind == PassKind::Personal && !need.agent_on_deepseek);
    kani::cover!(need.kind == PassKind::Global && need.agent_on_deepseek);
    assert_eq!(refusal(&r, role, &need), Some(reason::PRIVACY_REFUSED));
}

/// What `refusal` lets through at the floor: a runner it does not refuse is at or above the floor, and is DeepSeek only when
/// the pass is a DeepSeek agent's own notes.
#[kani::proof]
#[kani::unwind(8)]
fn a_runner_that_is_not_refused_meets_the_floor() {
    let r = any_runner("r");
    let need = any_need();
    let role = any_role();
    let refused = refusal(&r, role, &need);
    kani::cover!(refused.is_none());
    kani::cover!(refused.is_none() && need.kind == PassKind::Global && r.level == Privacy::Private);
    if refused.is_none() {
        assert!(r.level >= floor_of(&need));
        assert!(!r.deepseek || (need.agent_on_deepseek && need.kind == PassKind::Personal));
    }
}

/// `plan` calls exactly the runners `refusal` lets through: each step's refusal is what `refusal` says for its runner, no more
/// than [`MAX_ATTEMPTS`] steps are callable, and a callable runner meets the floor.
#[kani::proof]
#[kani::unwind(24)]
fn a_plans_callable_steps_are_exactly_the_runners_not_refused() {
    let runners = [any_runner("a"), any_runner("b")];
    let need = any_need();
    let role = Role::Proposer;
    let plan = plan(&runners, role, &need, Order::Fixed);
    let mut callable = 0;
    for step in &plan.steps {
        let r = if step.runner_id.as_bytes()[0] == b'a' { &runners[0] } else { &runners[1] };
        assert_eq!(step.refused, refusal(r, role, &need));
        if step.refused.is_none() {
            callable += 1;
            assert!(r.level >= floor_of(&need));
        }
    }
    assert!(callable <= MAX_ATTEMPTS);
    kani::cover!(callable == 2);
    kani::cover!(plan.steps.iter().any(|s| s.refused == Some(reason::PRIVACY_REFUSED)) && callable > 0);
}
