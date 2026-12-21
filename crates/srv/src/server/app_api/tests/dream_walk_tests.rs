use super::*;
use crate::backend::memory::dream_runners::Caps;
use crate::backend::memory::dream_select::reason;
use serde_json::json;

fn extra(pairs: &[(&str, Value)]) -> HashMap<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

fn route_cfg(route: &str, model: &str) -> RunnerConfig {
    RunnerConfig {
        id: "r1".into(),
        kind: Kind::Route,
        harness: String::new(),
        route: route.into(),
        model: model.into(),
        credential: Credential::Vault { label: None },
        caps: Caps::default(),
        spend_down: false,
    }
}

fn harness_cfg(harness: &str) -> RunnerConfig {
    RunnerConfig {
        id: "h1".into(),
        kind: Kind::Harness,
        harness: harness.into(),
        route: String::new(),
        model: "m".into(),
        credential: Credential::Own,
        caps: Caps::default(),
        spend_down: false,
    }
}

fn need(level: Privacy) -> Need<'static> {
    Need { kind: PassKind::Personal, agent_level: level, agent_on_deepseek: false, proposer_maker: None, autonomous: false, max_window_percent: 90, now_ms: 0 }
}

#[test]
fn a_route_runner_has_no_tools_so_its_hard_tool_switch_is_true_and_it_is_metered_at_its_routes_level() {
    let model = crate::backend::model_gateway::catalog::route("bedrock").unwrap().default_model;
    let r = runner_of(&extra(&[]), &route_cfg("bedrock", model), false);
    assert!(r.hard_tool_switch);
    assert_eq!((r.level, r.quota, r.test_fresh, r.own_account), (Privacy::Private, Quota::Metered, None, false));
    assert!(!r.maker.is_empty(), "the maker is read from the catalog");
}

#[test]
fn the_hard_tool_switch_of_a_harness_runner_is_the_adapters_so_claude_has_one_and_muse_has_none() {
    let claude = runner_of(&extra(&[]), &harness_cfg("claude"), false);
    let muse = runner_of(&extra(&[]), &harness_cfg("muse"), false);
    assert!(claude.hard_tool_switch);
    assert!(!muse.hard_tool_switch, "only a preset keeps Muse's tools off, so it is not a hard switch");
    assert_eq!((claude.maker.as_str(), muse.maker.as_str()), ("anthropic", "meta"));
}

#[test]
fn a_harness_with_no_adapter_counts_as_having_no_hard_switch() {
    assert!(!runner_of(&extra(&[]), &harness_cfg("nonesuch"), false).hard_tool_switch);
}

#[test]
fn a_muse_runner_is_kept_out_of_a_pass_until_a_fresh_test_passes_and_a_claude_runner_is_not() {
    let runners = [runner_of(&extra(&[]), &harness_cfg("muse"), false), {
        let mut c = runner_of(&extra(&[]), &harness_cfg("claude"), false);
        c.id = "c1".into();
        c
    }];
    let steps = plan(&runners, Role::Proposer, &need(Privacy::Limited), Order::Fixed).steps;
    assert_eq!(steps[0].refused, Some(reason::NOT_TESTED));
    assert_eq!(steps[1].refused, None);
}

#[test]
fn a_harness_runner_on_the_agents_own_account_is_marked_so_and_uses_its_providers_level() {
    let r = runner_of(&extra(&[("provider:privacy:claude", json!("limited"))]), &harness_cfg("claude"), true);
    assert!(r.own_account && r.capped);
    assert_eq!(r.level, Privacy::Limited, "the person's setting is what counts");
}

#[test]
fn a_deepseek_runner_is_marked_on_a_harness_and_on_a_route() {
    assert!(runner_of(&extra(&[]), &harness_cfg("dsh"), false).deepseek);
    assert!(!runner_of(&extra(&[]), &harness_cfg("claude"), false).deepseek);
}

#[test]
fn the_vault_label_names_the_key_and_any_other_credential_names_none() {
    let mut cfg = route_cfg("openrouter", "m");
    cfg.credential = Credential::Vault { label: Some("spare".into()) };
    assert_eq!(key_label(&cfg), Some("spare"));
    cfg.credential = Credential::Vault { label: None };
    assert_eq!(key_label(&cfg), None);
    cfg.credential = Credential::Own;
    assert_eq!(key_label(&cfg), None);
}
