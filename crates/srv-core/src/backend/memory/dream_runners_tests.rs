// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::{json, Value};

use super::super::dream_groups::parse_groups;
use super::*;

fn runner(v: Value) -> Result<RunnerConfig, String> {
    let r: RunnerConfig = serde_json::from_value(v).map_err(|e| e.to_string())?;
    r.validate().map(|()| r)
}

fn model_of(route: &str) -> &'static str {
    catalog::route(route).unwrap().default_model
}

#[test]
fn a_harness_runner_on_the_own_login_and_a_route_runner_on_a_vault_key_are_read() {
    let own = runner(json!({ "id": "claude-own", "kind": "harness", "harness": "claude", "model": "claude-sonnet-5-5" })).unwrap();
    assert_eq!((own.credential.clone(), own.spend_down), (Credential::Own, false), "own is the default credential");
    let account = runner(json!({ "id": "claude-b", "kind": "harness", "harness": "claude", "model": "m", "credential": { "kind": "account", "id": "acct-7" } })).unwrap();
    assert_eq!(account.credential, Credential::Account { id: "acct-7".to_string() });
    let model = model_of("openrouter");
    let keyed = runner(json!({ "id": "or-spare", "kind": "route", "route": "openrouter", "model": model, "credential": { "kind": "vault", "label": "Spare key" },
        "caps": { "pass_usd": 0.25, "max_input_tokens": 100000 }, "spend_down": true }))
    .unwrap();
    assert_eq!((keyed.credential.clone(), keyed.caps.pass_usd, keyed.caps.max_input_tokens, keyed.spend_down), (Credential::Vault { label: Some("Spare key".to_string()) }, Some(0.25), Some(100_000), true));
    let route_own = runner(json!({ "id": "or-own", "kind": "route", "route": "openrouter", "model": model, "credential": { "kind": "vault" } })).unwrap();
    assert_eq!(route_own.credential, Credential::Vault { label: None }, "no label: the route's own key");
}

#[test]
fn a_runner_that_could_not_be_called_is_refused_with_the_reason() {
    let model = model_of("openrouter");
    let why = |v: Value| runner(v).unwrap_err();
    assert!(why(json!({ "id": "Bad Id", "kind": "route", "route": "openrouter", "model": model, "credential": { "kind": "vault" } })).contains("lower-case"));
    assert!(why(json!({ "id": "x", "kind": "harness", "harness": "codex", "model": "m" })).contains("cannot be run without tools"), "a harness with no verified adapter is not offered");
    assert!(why(json!({ "id": "x", "kind": "harness", "harness": "nothing", "model": "m" })).contains("no Dreams adapter"));
    assert!(why(json!({ "id": "x", "kind": "harness", "harness": "claude", "model": "m", "route": "bedrock" })).contains("names no route"));
    assert!(why(json!({ "id": "x", "kind": "harness", "harness": "claude", "model": "m", "credential": { "kind": "vault" } })).contains("not a Vault key"));
    assert!(why(json!({ "id": "x", "kind": "harness", "harness": "claude", "model": "m", "credential": { "kind": "account", "id": " " } })).contains("names no account"));
    assert!(why(json!({ "id": "x", "kind": "route", "route": "nowhere", "model": "m", "credential": { "kind": "vault" } })).contains("no model route"));
    assert!(why(json!({ "id": "x", "kind": "route", "route": "openrouter", "model": "not-a-model", "credential": { "kind": "vault" } })).contains("does not serve"));
    assert!(why(json!({ "id": "x", "kind": "route", "route": "openrouter", "model": model, "credential": { "kind": "own" } })).contains("uses a Vault key"));
    assert!(why(json!({ "id": "x", "kind": "route", "route": "openrouter", "model": model, "credential": { "kind": "vault", "label": " " } })).contains("label is empty"));
    assert!(why(json!({ "id": "x", "kind": "route", "route": "openrouter", "harness": "claude", "model": model, "credential": { "kind": "vault" } })).contains("names no harness"));
    assert!(why(json!({ "id": "x", "kind": "route", "route": "openrouter", "model": model, "credential": { "kind": "vault" }, "caps": { "pass_usd": -1.0 } })).contains("pass_usd"));
    assert!(why(json!({ "id": "x", "kind": "route", "route": "openrouter", "model": model, "credential": { "kind": "vault" }, "caps": { "max_input_tokens": 0 } })).contains("max_input_tokens"));
    assert!(why(json!({ "id": "x", "kind": "route", "route": "openrouter", "model": model, "credential": { "kind": "vault" }, "colour": "red" })).contains("colour"), "an unknown field is not ignored");
    let vault = |credential: Value| why(json!({ "id": "x", "kind": "route", "route": "openrouter", "model": model, "credential": credential }));
    assert!(vault(json!({ "kind": "vault", "lable": "Spare key" })).contains("lable"), "a misspelled label must not select the route's own key");
    assert!(vault(json!({ "kind": "vault", "id": "acct" })).contains("no id"));
    assert!(vault(json!({ "kind": "bank" })).contains("own, account or vault"));
    let harness = |credential: Value| why(json!({ "id": "x", "kind": "harness", "harness": "claude", "model": "m", "credential": credential }));
    assert!(harness(json!({ "kind": "own", "label": "x" })).contains("no label"));
    assert!(harness(json!({ "kind": "account", "ids": "acct" })).contains("ids"));
    assert!(harness(json!({ "kind": "account" })).contains("names no account"));
}

fn group(extra: Value) -> Value {
    let mut g = json!({ "id": "g", "selector": { "include": [{ "all": true }] } });
    g.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    json!([g])
}

#[test]
fn a_group_keeps_its_runners_its_mode_and_its_order_and_refuses_a_bad_list_whole() {
    let model = model_of("bedrock");
    let route = |id: &str| json!({ "id": id, "kind": "route", "route": "bedrock", "model": model, "credential": { "kind": "vault" } });
    let groups = parse_groups(Some(&group(json!({
        "proposers": [{ "id": "claude-own", "kind": "harness", "harness": "claude", "model": "claude-sonnet-5-5" }, route("cloud")],
        "checkers": [route("check")], "mode": "review", "order": "quota" }))))
    .unwrap();
    assert_eq!((groups[0].proposers.len(), groups[0].checkers.len(), groups[0].mode.as_deref(), groups[0].order.as_str()), (2, 1, Some("review"), "quota"));
    let plain = parse_groups(Some(&group(json!({})))).unwrap();
    assert_eq!((plain[0].proposers.len(), plain[0].mode.clone(), plain[0].order.as_str()), (0, None, "fixed"), "a group with no runners keeps today's pass");

    let refused = |extra: Value| parse_groups(Some(&group(extra))).unwrap_err();
    assert!(refused(json!({ "proposers": [route("a"), route("a")] })).contains("two runners have the id"));
    assert!(refused(json!({ "proposers": [route("a")], "checkers": [route("a")] })).contains("two runners have the id"), "ids are unique across both lists");
    assert!(refused(json!({ "checkers": [{ "id": "h", "kind": "harness", "harness": "claude", "model": "m" }] })).contains("a checker is asked for a verdict on a route"));
    assert!(refused(json!({ "proposers": [{ "id": "bad", "kind": "route", "route": "nowhere", "model": "m", "credential": { "kind": "vault" } }] })).starts_with("dreams:groups: group \"g\""));
    assert!(refused(json!({ "mode": "yolo" })).contains("mode \"yolo\""));
    assert!(refused(json!({ "order": "random" })).contains("order \"random\""));
}

#[test]
fn an_assistant_runner_names_its_connection_and_nothing_else_and_is_never_a_checker() {
    let ok = runner(json!({ "id": "claude-asst", "kind": "assistant", "connection": "conn_abc123", "model": "assistant" })).unwrap();
    assert_eq!((ok.kind, ok.connection.as_str(), ok.credential.clone()), (Kind::Assistant, "conn_abc123", Credential::Own));
    let why = |v: Value| runner(v).unwrap_err();
    assert!(why(json!({ "id": "x", "kind": "assistant", "model": "assistant" })).contains("names its connection"));
    assert!(why(json!({ "id": "x", "kind": "assistant", "connection": "c", "model": "assistant", "route": "bedrock" })).contains("no harness or route"));
    assert!(why(json!({ "id": "x", "kind": "assistant", "connection": "c", "model": "assistant", "credential": { "kind": "vault" } })).contains("leave the credential out"));
    let err = validate_lists("g", &[], std::slice::from_ref(&ok)).unwrap_err();
    assert!(err.contains("not a route"), "{err}");
}
