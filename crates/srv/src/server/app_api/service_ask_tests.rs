// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's proposal to add a service: nothing is added without the person's click on the card, and the click adds exactly what
//! the card showed (`service_ask.rs`).

use super::*;
use crate::backend::jekt_services::{read_signed, FILE};

const SEED: [u8; 32] = [3; 32];

fn asker() -> Asker {
    Asker { uid: "uid-fenn".into(), slug: "fenn".into(), name: "Fenn".into(), block_id: "pane-1".into() }
}

fn now() -> u64 {
    agentmux_common::time::now_ms_u64()
}

fn key(seed: u8) -> String {
    crate::backend::jekt_services::public_key_of(&[seed; 32])
}

fn proposal(name: &str) -> AskRequest {
    serde_json::from_value(json!({ "name": name, "key": key(7), "kinds": ["status", "info"], "max_tier": "info", "to": ["*"], "reason": "it posts our build results" })).unwrap()
}

fn waiting(name: &str) -> Vec<ServiceAsk> {
    asks().list(now()).into_iter().filter(|a| a.name == name).collect()
}

async fn rpc(state: &AppState, ctx: Option<RpcContext>, command: &'static str, data: Value) -> (String, Option<Value>) {
    let (engine, mut rx) = WshRpcEngine::new();
    super::register(&engine, state);
    if let Some(ctx) = ctx {
        engine.set_rpc_context(ctx);
    }
    engine.handle_message(RpcMessage { command: command.into(), reqid: "r".into(), data: Some(data), ..Default::default() });
    let resp = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
    (resp.error, resp.data)
}

/// What is in the registry of `dir`, as srv reads it.
fn registry(dir: &std::path::Path) -> Vec<crate::backend::jekt_services::Entry> {
    read_signed(&std::fs::read_to_string(dir.join(FILE)).unwrap_or_default(), &SEED)
}

fn add_to(dir: &std::path::Path) -> impl Fn(&ServiceAsk) -> Result<(), String> + '_ {
    move |ask| apply_in(dir, &SEED, ask)
}

#[tokio::test]
async fn a_request_with_no_agent_token_is_refused() {
    let state = crate::server::tests::test_state();
    let refused = asker_named(&state, None, "no agent token").err().expect("refused");
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_proposal_that_is_wrong_in_any_part_is_refused_and_asks_nobody() {
    let state = crate::server::tests::test_state();
    let wrong = [
        ("name", json!("Bad Name")),
        ("key", json!("not-a-key")),
        ("kinds", json!(["work"])),
        ("kinds", json!([])),
        ("max_tier", json!("sensitive")),
        ("to", json!([])),
        ("to", json!(["Not An Agent"])),
        ("reason", json!("  ")),
    ];
    for (field, value) in wrong {
        let mut body = serde_json::to_value(json!({ "name": "svc-wrong", "key": key(7), "kinds": ["info"], "max_tier": "info", "to": ["*"], "reason": "r" })).unwrap();
        body[field] = value.clone();
        let req: AskRequest = serde_json::from_value(body).unwrap();
        let refused = ask(&state, &asker(), &req, now()).err().unwrap_or_else(|| panic!("{field} {value}"));
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{field} {value}");
    }
    assert!(waiting("svc-wrong").is_empty());
    let mut no_pane = asker();
    no_pane.block_id.clear();
    assert_eq!(ask(&state, &no_pane, &proposal("svc-nopane"), now()).err().unwrap().status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn only_the_window_answers_a_proposal_and_asking_adds_nothing() {
    let state = crate::server::tests::test_state();
    let Value::Object(out) = ask(&state, &asker(), &proposal("svc-a"), now()).unwrap() else { panic!("object") };
    assert_eq!(out["status"], "asked");
    let id = waiting("svc-a")[0].id.clone();
    let body = json!({ "id": id, "allow": true });
    let agent = || Some(RpcContext { agent_id: "AgentX".into(), ..Default::default() });
    for ctx in [None, agent()] {
        for command in [COMMAND_SERVICES_ASK_ANSWER, COMMAND_SERVICES_ASKS] {
            let (err, _) = rpc(&state, ctx.clone(), command, body.clone()).await;
            assert!(err.starts_with("FORBIDDEN"), "{command}: {err}");
        }
    }
    assert_eq!(waiting("svc-a").len(), 1, "no card was answered, so the proposal still waits for the person");
}

#[tokio::test]
async fn the_persons_yes_adds_what_the_card_showed_and_records_who_proposed_it() {
    let state = crate::server::tests::test_state();
    let dir = tempfile::tempdir().unwrap();
    ask(&state, &asker(), &proposal("svc-b"), now()).unwrap();
    let card = waiting("svc-b").remove(0);
    assert_eq!((card.kinds.clone(), card.max_tier.as_str(), card.agent.as_str()), (vec!["info".to_string(), "status".to_string()], "info", "Fenn"));
    assert!(registry(dir.path()).is_empty(), "asking added nothing");
    let done = answer_with(&state, CommandServicesAskAnswerData { id: card.id.clone(), allow: true }, &add_to(dir.path())).unwrap();
    assert_eq!(done.outcome, "added");
    let entries = registry(dir.path());
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].name.as_str(), entries[0].max_tier), ("svc-b", crate::backend::jekt_services::Tier::Info));
    let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
    assert!(text.contains(r#""proposed_by": "fenn""#), "the registry says who proposed it: {text}");
    assert_eq!(answer_with(&state, CommandServicesAskAnswerData { id: card.id, allow: true }, &add_to(dir.path())).unwrap().outcome, "gone", "a proposal is answered once");
    assert_eq!(registry(dir.path()).len(), 1);
}

#[tokio::test]
async fn a_no_adds_nothing_and_the_same_proposal_is_not_asked_again_at_once() {
    let state = crate::server::tests::test_state();
    let dir = tempfile::tempdir().unwrap();
    ask(&state, &asker(), &proposal("svc-c"), now()).unwrap();
    let id = waiting("svc-c")[0].id.clone();
    assert_eq!(answer_with(&state, CommandServicesAskAnswerData { id, allow: false }, &add_to(dir.path())).unwrap().outcome, "declined");
    assert!(registry(dir.path()).is_empty());
    let Value::Object(again) = ask(&state, &asker(), &proposal("svc-c"), now()).unwrap() else { panic!("object") };
    assert_eq!(again["status"], "declined");
    assert!(waiting("svc-c").is_empty());
}

#[tokio::test]
async fn a_yes_that_cannot_be_written_is_an_error_and_the_proposal_stays_to_show_it() {
    let state = crate::server::tests::test_state();
    let dir = tempfile::tempdir().unwrap();
    // A file srv did not make is not extended, so the person's yes changes nothing and says so.
    std::fs::write(dir.path().join(FILE), r#"{"services":[],"mac":"AAAA"}"#).unwrap();
    ask(&state, &asker(), &proposal("svc-d"), now()).unwrap();
    let id = waiting("svc-d")[0].id.clone();
    let err = answer_with(&state, CommandServicesAskAnswerData { id: id.clone(), allow: true }, &add_to(dir.path())).unwrap_err();
    assert!(err.contains("not made by this install"), "{err}");
    assert!(registry(dir.path()).is_empty());
    assert_eq!(waiting("svc-d").len(), 1, "the card stays, so the person sees why");
    assert_eq!(waiting("svc-d")[0].id, id);
    // Don't allow still ends it.
    assert_eq!(answer_with(&state, CommandServicesAskAnswerData { id, allow: false }, &add_to(dir.path())).unwrap().outcome, "declined");
    assert!(waiting("svc-d").is_empty());
}

#[tokio::test]
async fn an_agent_asking_again_after_the_person_allowed_is_told_so_though_the_name_is_now_registered() {
    let state = crate::server::tests::test_state();
    let dir = tempfile::tempdir().unwrap();
    let registered = |_: &str| true;
    ask_with(&state, &asker(), &proposal("svc-e"), now(), &|_| false).unwrap();
    let id = waiting("svc-e")[0].id.clone();
    assert_eq!(answer_with(&state, CommandServicesAskAnswerData { id, allow: true }, &add_to(dir.path())).unwrap().outcome, "added");
    let Value::Object(again) = ask_with(&state, &asker(), &proposal("svc-e"), now(), &registered).unwrap() else { panic!("object") };
    assert_eq!(again["status"], "allowed");
    // Any other proposal for that name is still refused: the registry's entry is the person's.
    let other: AskRequest = serde_json::from_value(json!({ "name": "svc-e", "key": key(8), "kinds": ["info"], "max_tier": "info", "to": ["*"], "reason": "a different key" })).unwrap();
    assert_eq!(ask_with(&state, &asker(), &other, now(), &registered).err().unwrap().status, StatusCode::CONFLICT);
    assert_eq!(ask_with(&state, &asker(), &proposal("svc-never-asked"), now(), &registered).err().unwrap().status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn the_windows_are_told_when_a_proposal_ends_and_not_before() {
    let asked = 1_000_000;
    assert_eq!(until_deadline(asked, asked), std::time::Duration::from_millis(OPEN_MS + 1000));
    assert_eq!(until_deadline(asked, asked + 60_000), std::time::Duration::from_millis(OPEN_MS - 60_000 + 1000));
    // Already ended (a proposal found late): told almost at once.
    assert_eq!(until_deadline(asked, asked + OPEN_MS + 5), std::time::Duration::from_millis(1000));
}
