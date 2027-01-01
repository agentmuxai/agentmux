// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_800_000_000_000;

fn runner(id: &str, level: Privacy) -> Runner {
    Runner {
        id: id.to_string(),
        maker: "anthropic".to_string(),
        deepseek: false,
        level,
        never_failover: false,
        own_account: false,
        test_fresh: None,
        hard_tool_switch: true,
        lab_passed: None,
        quota: Quota::Metered,
        spend_down: false,
        capped: false,
    }
}

fn need(agent_level: Privacy) -> Need<'static> {
    Need { kind: PassKind::Personal, agent_level, agent_on_deepseek: false, proposer_maker: None, autonomous: true, max_window_percent: 70, now_ms: NOW }
}

#[test]
fn a_runner_takes_an_agent_only_when_its_level_is_at_least_the_agents_in_all_nine_pairings() {
    use Privacy::{Limited, Private, Trusted};
    for agent in [Limited, Trusted, Private] {
        for level in [Limited, Trusted, Private] {
            let refused = refusal(&runner("r", level), Role::Proposer, &need(agent));
            let allowed = level >= agent;
            assert_eq!(refused.is_none(), allowed, "agent {agent:?} on a {level:?} runner: {refused:?}");
            assert!(allowed || refused == Some(reason::PRIVACY_REFUSED));
        }
    }
}

#[test]
fn a_global_memory_or_history_pass_needs_a_private_runner_for_any_agent() {
    for kind in [PassKind::Global, PassKind::History] {
        let n = Need { kind, ..need(Privacy::Limited) };
        assert_eq!(refusal(&runner("t", Privacy::Trusted), Role::Proposer, &n), Some(reason::PRIVACY_REFUSED), "{kind:?}");
        assert_eq!(refusal(&runner("p", Privacy::Private), Role::Proposer, &n), None, "{kind:?}");
        assert_eq!(refusal(&runner("t", Privacy::Trusted), Role::Checker, &n), Some(reason::PRIVACY_REFUSED), "the checker too: {kind:?}");
    }
}

#[test]
fn a_deepseek_runner_dreams_only_deepseek_agents_and_only_their_own_notes() {
    let ds = Runner { deepseek: true, ..runner("ds", Privacy::Private) };
    assert_eq!(refusal(&ds, Role::Proposer, &need(Privacy::Limited)), Some(reason::PRIVACY_REFUSED), "an agent on another harness, whatever the levels");
    let on_ds = Need { agent_on_deepseek: true, ..need(Privacy::Limited) };
    assert_eq!(refusal(&ds, Role::Proposer, &on_ds), None);
    let global = Need { kind: PassKind::Global, ..on_ds.clone() };
    assert_eq!(refusal(&ds, Role::Proposer, &global), Some(reason::PRIVACY_REFUSED), "never a Global Memory or history pass");
}

#[test]
fn an_account_marked_never_failover_is_used_only_as_the_agents_own() {
    let never = Runner { never_failover: true, ..runner("acct", Privacy::Private) };
    assert_eq!(refusal(&never, Role::Proposer, &need(Privacy::Limited)), Some(reason::ACCOUNT_NEVER_FAILOVER));
    let own = Runner { own_account: true, ..never };
    assert_eq!(refusal(&own, Role::Proposer, &need(Privacy::Limited)), None, "no move when the agent already runs on it");
}

#[test]
fn a_checker_of_the_proposers_own_maker_or_of_an_unknown_one_is_never_used() {
    let n = Need { proposer_maker: Some("anthropic"), ..need(Privacy::Limited) };
    let checker = |maker: &str| Runner { maker: maker.to_string(), lab_passed: Some(true), ..runner("c", Privacy::Private) };
    assert_eq!(refusal(&checker("anthropic"), Role::Checker, &n), Some(reason::SAME_MAKER));
    assert_eq!(refusal(&checker(" Anthropic "), Role::Checker, &n), Some(reason::SAME_MAKER), "case and spaces do not make another maker");
    assert_eq!(refusal(&checker("openai"), Role::Checker, &n), None);
    assert_eq!(refusal(&checker(""), Role::Checker, &n), Some(reason::MAKER_UNKNOWN), "a checker of no known maker is held");
    for unknown in [None, Some(""), Some("  ")] {
        let n = Need { proposer_maker: unknown, ..n.clone() };
        assert_eq!(refusal(&checker("openai"), Role::Checker, &n), Some(reason::MAKER_UNKNOWN), "an unknown proposer maker: {unknown:?}");
    }
    assert_eq!(refusal(&runner("same", Privacy::Private), Role::Proposer, &n), None, "the rule is about the checker");
}

#[test]
fn a_harness_with_no_hard_tool_switch_needs_a_fresh_passing_test_before_any_pass_review_mode_included() {
    let review = Need { autonomous: false, ..need(Privacy::Limited) };
    let autonomous = need(Privacy::Limited);
    let muse = |test_fresh| Runner { hard_tool_switch: false, test_fresh, ..runner("muse", Privacy::Trusted) };
    for n in [&review, &autonomous] {
        for test in [None, Some(false)] {
            assert_eq!(refusal(&muse(test), Role::Proposer, n), Some(reason::NOT_TESTED), "autonomous {} test {test:?}", n.autonomous);
        }
        assert_eq!(refusal(&muse(Some(true)), Role::Proposer, n), None, "a fresh passing test lets it take the pass");
    }
    // A hard switch, or a route (no tools at all), keeps today's rule: a stale test holds only an autonomous pass.
    let claude = Runner { test_fresh: Some(false), ..runner("claude", Privacy::Trusted) };
    assert_eq!(refusal(&claude, Role::Proposer, &review), None);
    assert_eq!(refusal(&claude, Role::Proposer, &autonomous), Some(reason::NOT_TESTED));
    assert_eq!(refusal(&runner("route", Privacy::Trusted), Role::Proposer, &review), None);
    // The privacy rule still comes first: an untested Muse runner below the agent's level is a privacy refusal.
    let low = Runner { level: Privacy::Limited, ..muse(None) };
    assert_eq!(refusal(&low, Role::Proposer, &need(Privacy::Private)), Some(reason::PRIVACY_REFUSED));
}

#[test]
fn an_autonomous_pass_needs_a_fresh_harness_test_and_a_checker_that_passed_the_lab() {
    let stale = Runner { test_fresh: Some(false), ..runner("h", Privacy::Trusted) };
    assert_eq!(refusal(&stale, Role::Proposer, &need(Privacy::Limited)), Some(reason::NOT_TESTED));
    let review = Need { autonomous: false, ..need(Privacy::Limited) };
    assert_eq!(refusal(&stale, Role::Proposer, &review), None, "a pass in review mode needs neither");
    let n = Need { proposer_maker: Some("anthropic"), ..need(Privacy::Limited) };
    let review = Need { autonomous: false, ..n.clone() };
    let checker = |lab| Runner { maker: "openai".to_string(), lab_passed: lab, ..runner("c", Privacy::Private) };
    for lab in [Some(false), None] {
        assert_eq!(refusal(&checker(lab), Role::Checker, &n), Some(reason::TRUST_REVIEW_ONLY), "lab result {lab:?}: not shown to have passed");
        assert_eq!(refusal(&checker(lab), Role::Checker, &review), None, "a pass in review mode needs no lab");
    }
    assert_eq!(refusal(&checker(Some(true)), Role::Checker, &n), None);
}

#[test]
fn an_account_that_is_out_signed_out_over_the_reserve_or_capped_is_kept_out_with_its_reason() {
    let with = |quota| Runner { quota, ..runner("r", Privacy::Private) };
    let n = need(Privacy::Limited);
    assert_eq!(refusal(&with(Quota::SignedOut), Role::Proposer, &n), Some(reason::NOT_SIGNED_IN));
    assert_eq!(refusal(&with(Quota::Limited { until_ms: NOW + 1 }), Role::Proposer, &n), Some(reason::QUOTA));
    assert_eq!(refusal(&with(Quota::Limited { until_ms: NOW - 1 }), Role::Proposer, &n), None, "its reset has passed");
    assert_eq!(refusal(&with(Quota::Window { resets_at_ms: NOW, used_percent: 71 }), Role::Proposer, &n), Some(reason::QUOTA));
    assert_eq!(refusal(&with(Quota::Window { resets_at_ms: NOW, used_percent: 70 }), Role::Proposer, &n), None);
    let spend_down = Runner { spend_down: true, ..with(Quota::Window { resets_at_ms: NOW, used_percent: 95 }) };
    assert_eq!(refusal(&spend_down, Role::Proposer, &n), None, "credit the person wants used up may pass the reserve");
    assert_eq!(refusal(&Runner { capped: true, ..runner("c", Privacy::Private) }, Role::Proposer, &n), Some(reason::CAP_REACHED));
}

#[test]
fn quota_order_puts_the_soonest_expiry_first_then_the_soonest_reset_then_metered_then_unknown() {
    let with = |id: &str, quota| Runner { quota, ..runner(id, Privacy::Private) };
    let list = [
        with("unknown", Quota::Unknown),
        with("metered", Quota::Metered),
        with("window-late", Quota::Window { resets_at_ms: NOW + 9, used_percent: 10 }),
        with("credit-late", Quota::CreditExpires { at_ms: NOW + 50, has_room: true }),
        with("window-soon", Quota::Window { resets_at_ms: NOW + 1, used_percent: 10 }),
        with("credit-soon", Quota::CreditExpires { at_ms: NOW + 5, has_room: true }),
    ];
    let quota = plan(&list, Role::Proposer, &need(Privacy::Limited), Order::Quota);
    assert_eq!(quota.callable().collect::<Vec<_>>(), ["credit-soon", "credit-late", "window-soon"], "three at most");
    let fixed = plan(&list, Role::Proposer, &need(Privacy::Limited), Order::Fixed);
    assert_eq!(fixed.callable().collect::<Vec<_>>(), ["unknown", "metered", "window-late"], "the list as written");
}

#[test]
fn the_plan_records_a_runner_a_rule_kept_out_and_never_calls_more_than_three() {
    let list: Vec<Runner> = std::iter::once(runner("low", Privacy::Limited)).chain((1..=5).map(|i| runner(&format!("ok-{i}"), Privacy::Private))).collect();
    let p = plan(&list, Role::Proposer, &need(Privacy::Private), Order::Fixed);
    assert_eq!(p.steps[0], Step { runner_id: "low".to_string(), refused: Some(reason::PRIVACY_REFUSED) });
    assert_eq!(p.callable().collect::<Vec<_>>(), ["ok-1", "ok-2", "ok-3"]);
    assert_eq!(p.steps.len(), 4, "the fourth callable runner is not reached");
}

#[test]
fn a_list_with_nothing_callable_has_no_attempt_and_the_waits_run_one_hour_three_hours_then_the_next_night() {
    let list = [runner("low", Privacy::Limited)];
    let p = plan(&list, Role::Proposer, &need(Privacy::Private), Order::Fixed);
    assert_eq!(p.callable().count(), 0);
    assert_eq!((backoff_ms(0), backoff_ms(1), backoff_ms(2)), (Some(3_600_000), Some(10_800_000), None));
}

#[test]
fn a_refusal_after_the_last_callable_runner_is_still_recorded() {
    let mut runners: Vec<Runner> = (0..=MAX_ATTEMPTS).map(|i| runner(&format!("ok{i}"), Privacy::Private)).collect();
    runners.push(runner("low", Privacy::Limited));
    let got = plan(&runners, Role::Proposer, &need(Privacy::Private), Order::Fixed);
    let steps: Vec<(&str, Option<&str>)> = got.steps.iter().map(|s| (s.runner_id.as_str(), s.refused)).collect();
    assert_eq!(steps.len(), MAX_ATTEMPTS + 1, "the runner past the cap is left out: {steps:?}");
    assert_eq!(steps.last(), Some(&("low", Some(reason::PRIVACY_REFUSED))));
}
