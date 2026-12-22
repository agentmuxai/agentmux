// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A command given Vault secrets: asked once per entry, signed, local, and the
//! values scrubbed from its output.

use std::collections::HashMap;

use super::*;
use crate::backend::vault::seal;
use crate::backend::vault::uses::{self, Decision};
use crate::backend::vault::{self, create, NewEntry};
use agentmux_common::api_types::UiAutomationAuth;

const VALUE: &str = "sk_live_abcdefgh1234";

struct Setup {
    state: AppState,
    block: String,
    auth: UiAutomationAuth,
    entry: String,
    /// The agent's permanent uid, which its standing grant is kept under.
    uid: String,
}

async fn setup() -> Setup {
    seal::use_test_key();
    let state = crate::server::tests::test_state();
    let agent = format!("runner-{}", uuid::Uuid::new_v4());
    // The agent's pane is in a window, where its card is asked (vault_ask::shown_pane).
    crate::backend::wcore::ensure_initial_data(&state.mstore).unwrap();
    let block = state.mstore.get_all::<crate::backend::obj::Block>().unwrap().into_iter().next().expect("seeded pane").oid;
    let uid = format!("uid-{}", uuid::Uuid::new_v4().simple());
    state.reactive_handler.register_agent_full(&agent, &block, None, 1, None, Some(&uid), "test.runtime").unwrap();
    let key = state.mstore.agent_jekt_key_ensure(&agent).unwrap();
    let ts = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &agent, "__srv__", ts, "");
    let auth = UiAutomationAuth { agent_id: agent, ts_secs: ts, sig };
    let entry = create(
        &state.identity_store,
        NewEntry {
            kind: "api-key".into(),
            label: format!("Stripe {}", uuid::Uuid::new_v4().simple()),
            fields: Default::default(),
            tags: vec![],
            parts: seal::Parts([("value".to_string(), VALUE.to_string())].into()),
        },
    )
    .unwrap();
    Setup { state, block, auth, entry, uid }
}

fn wanted(s: &Setup) -> HashMap<String, String> {
    HashMap::from([("STRIPE_API_KEY".to_string(), s.entry.clone())])
}

/// Values for the environment only, as `secrets` alone names them.
fn env(m: &HashMap<String, String>) -> Wanted<'_> {
    Wanted { env: Some(m), ..Default::default() }
}

async fn run(s: &Setup, wanted: &HashMap<String, String>, remote: bool) -> Result<Option<Injected>, Refusal> {
    inject(&s.state, &s.block, Some(&s.auth), env(wanted), remote, "stripe balance retrieve", "C:/work", None).await
}

/// Answers `agent`'s waiting use as the person would, and says what it showed.
async fn answer_when_asked(agent: String, decision: Decision) -> UseRequest {
    for _ in 0..200 {
        if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
            uses::uses().answer(&u.id, uses::UseAnswer::of(decision));
            return u;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the use was never asked about");
}

/// Decides `agent`'s waiting use as srv does when nobody answers by its deadline.
async fn silence_when_asked(agent: String, decision: Decision) -> UseRequest {
    for _ in 0..200 {
        if let Some(u) = uses::uses().list().into_iter().find(|u| u.agent == agent) {
            uses::uses().answer(&u.id, uses::UseAnswer { by: uses::By::Silence, ..uses::UseAnswer::of(decision) });
            return u;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the use was never asked about");
}

fn activity(s: &Setup) -> String {
    s.state.identity_store.vault_activity_list(50).unwrap().iter().map(|a| format!("{} {} {} {}", a.actor, a.action, a.target, a.outcome)).collect::<Vec<_>>().join("\n")
}

#[tokio::test]
async fn a_first_use_asks_with_the_command_and_then_gives_the_value_to_that_process_only() {
    let s = setup().await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let injected = run(&s, &wanted(&s), false).await.ok().flatten().expect("allowed");
    let shown = ask.await.unwrap();
    assert_eq!((shown.command.as_str(), shown.cwd.as_str(), shown.field.as_str()), ("stripe balance retrieve", "C:/work", "STRIPE_API_KEY (value)"));
    assert!(shown.origin.is_empty() && shown.offer_always && !shown.needs_value);
    assert_eq!(injected.env, vec![("STRIPE_API_KEY".to_string(), VALUE.to_string())]);
    // The output is cleaned of it, and the log says a command used it.
    assert_eq!(injected.scrubber.scrub(&format!("using {VALUE}")).as_ref(), format!("using [vault:{}]", s.entry));
    let log = activity(&s);
    assert!(log.contains("ran a command stripe balance retrieve done") && !log.contains(VALUE), "{log}");
    // Once is once: the next command asks again.
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert!(run(&s, &wanted(&s), false).await.is_ok());
    ask.await.unwrap();
}

#[tokio::test]
async fn always_is_a_grant_for_this_agent_and_the_entry_and_asks_nothing_again() {
    let s = setup().await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    assert!(run(&s, &wanted(&s), false).await.is_ok());
    ask.await.unwrap();
    let held = |uid: &str| vault::agent_grants::held(&s.state.identity_store, &s.entry, (&s.auth.agent_id, uid), vault::agent_grants::COMMAND, "value");
    assert!(held(&s.uid), "kept under the agent's uid");
    assert!(!held("uid-someone-else"), "a grant is one agent's");
    assert!(!s.state.identity_store.vault_grant_check(&s.entry, &grant_key(&s.auth.agent_id, "value")).unwrap(), "not under its name");
    // No one answers now, and it still runs.
    let again = tokio::time::timeout(Duration::from_secs(5), run(&s, &wanted(&s), false)).await.expect("didn't wait for an answer");
    assert!(again.ok().flatten().is_some());
}

#[tokio::test]
async fn the_card_offers_always_as_this_agents_own_and_a_command_that_echoes_the_secret_is_still_cleaned_under_it() {
    let s = setup().await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    assert!(run(&s, &wanted(&s), false).await.is_ok());
    let shown = ask.await.unwrap();
    assert!(shown.offer_always && shown.agent_grant, "Always is the agent's own: the card says Accept always for <agent>");
    // The standing grant asks nothing and gives the value, which the output is cleaned of as for any use: a command that echoes it
    // shows the placeholder.
    let injected = tokio::time::timeout(Duration::from_secs(5), run(&s, &wanted(&s), false)).await.expect("didn't wait for an answer").ok().flatten().expect("ran");
    assert_eq!(injected.env, vec![("STRIPE_API_KEY".to_string(), VALUE.to_string())]);
    let output = format!("key is {VALUE}, again {VALUE}");
    let echoed = injected.scrubber.scrub(&output);
    assert_eq!(echoed.as_ref(), format!("key is [vault:{id}], again [vault:{id}]", id = s.entry));
    assert!(!echoed.contains(VALUE));
    let log = activity(&s);
    assert!(log.contains("ran a command stripe balance retrieve done, under its standing grant"), "{log}");
    assert!(log.contains("let an agent run commands with it without asking"), "the grant is in the history: {log}");
    assert!(!log.contains(VALUE), "{log}");
}

/// Gives the agent an "Always" for the setup's entry, the way the card does.
async fn give_always(s: &Setup) {
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    assert!(run(s, &wanted(s), false).await.is_ok());
    ask.await.unwrap();
}

#[tokio::test]
async fn turning_the_agent_off_beats_its_always_and_the_always_does_not_come_back() {
    let s = setup().await;
    give_always(&s).await;
    let (store, agent) = (&s.state.identity_store, s.auth.agent_id.as_str());
    vault::agent_off::turn_off(store, agent, "", agentmux_common::time::now_ms()).unwrap();
    let refused = tokio::time::timeout(Duration::from_secs(5), run(&s, &wanted(&s), false)).await.expect("refused, not asked").err().expect("refused");
    assert!(refused.1.contains(vault::agent_off::REFUSAL), "{refused:?}");

    vault::agent_off::turn_on(store, agent, "").unwrap();
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert!(run(&s, &wanted(&s), false).await.is_ok());
    assert!(ask.await.unwrap().offer_always, "asked again");
}

#[tokio::test]
async fn an_entry_kept_for_the_person_after_an_always_asks_and_silence_is_a_no() {
    let s = setup().await;
    give_always(&s).await;
    let row = s.state.identity_store.vault_get(&s.entry).unwrap().unwrap();
    let change = vault::EntryChange { id: row.id, label: row.label, fields: Default::default(), tags: vec!["person-only".into()], parts: Default::default(), clear: Vec::new() };
    vault::update(&s.state.identity_store, change).unwrap();
    let ask = tokio::spawn(silence_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let err = run(&s, &wanted(&s), false).await.err().expect("nobody said yes");
    let shown = ask.await.unwrap();
    assert!(!shown.offer_always && shown.silence_is_no && !uses::goes_ahead(&shown), "{shown:?}");
    assert!(err.1.contains("only on a yes"), "the agent is told: {err:?}");
}

#[tokio::test]
async fn another_agent_is_asked_even_when_one_has_a_standing_grant() {
    let s = setup().await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    assert!(run(&s, &wanted(&s), false).await.is_ok());
    ask.await.unwrap();
    // A second agent, with its own uid, uses the same entry.
    let other = format!("other-{}", uuid::Uuid::new_v4());
    let other_uid = format!("uid-{}", uuid::Uuid::new_v4().simple());
    s.state.reactive_handler.register_agent_full(&other, &s.block, None, 2, None, Some(&other_uid), "test.runtime").unwrap();
    let key = s.state.mstore.agent_jekt_key_ensure(&other).unwrap();
    let ts = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &other, "__srv__", ts, "");
    let auth = UiAutomationAuth { agent_id: other.clone(), ts_secs: ts, sig };
    let ask = tokio::spawn(answer_when_asked(other, Decision::Deny));
    let wanted = wanted(&s);
    let refused = inject(&s.state, &s.block, Some(&auth), env(&wanted), false, "stripe balance retrieve", "C:/work", None).await;
    assert!(refused.is_err(), "the other agent was asked, and the person said no");
    assert!(ask.await.unwrap().agent_grant);
}

#[tokio::test]
async fn taking_the_grant_back_asks_at_once_again_and_an_agent_that_is_gone_takes_its_grants() {
    let s = setup().await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    assert!(run(&s, &wanted(&s), false).await.is_ok());
    ask.await.unwrap();
    let key = vault::agent_grants::key(&s.uid, vault::agent_grants::COMMAND, "value");
    // The entry card's revoke.
    assert!(s.state.identity_store.vault_grant_revoke(&s.entry, &key).unwrap());
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert!(run(&s, &wanted(&s), false).await.is_ok());
    assert!(ask.await.unwrap().offer_always, "asked again, the very next use");
    // Granted again, then the agent is deleted.
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    assert!(run(&s, &wanted(&s), false).await.is_ok());
    ask.await.unwrap();
    // A browser profile's reset forgets the shares only: the agent is still there, and so is its grant.
    vault::shares::forget_agent(&s.state.identity_store, &s.uid).unwrap();
    assert!(s.state.identity_store.vault_grant_check(&s.entry, &key).unwrap());
    vault::agent_grants::forget_agent(&s.state.identity_store, &s.uid).unwrap();
    assert!(!s.state.identity_store.vault_grant_check(&s.entry, &key).unwrap());
}

#[tokio::test]
async fn no_from_the_person_means_the_command_does_not_run() {
    let s = setup().await;
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let err = run(&s, &wanted(&s), false).await.err().expect("refused");
    ask.await.unwrap();
    assert_eq!(err.0, StatusCode::FORBIDDEN);
    assert!(err.1.contains("did not run") && !err.1.contains(VALUE));
    assert!(activity(&s).contains("denied"));
}

#[tokio::test]
async fn a_command_is_refused_secrets_it_cannot_safely_have() {
    let s = setup().await;
    // Another machine.
    let err = run(&s, &wanted(&s), true).await.err().unwrap();
    assert!(err.1.contains("WSL or an SSH host"), "{err:?}");
    // No signed identity, or another agent's.
    let unsigned = inject(&s.state, &s.block, None, env(&wanted(&s)), false, "x", "", None).await.err().unwrap();
    assert_eq!(unsigned.0, StatusCode::FORBIDDEN);
    let other = setup().await;
    let borrowed = inject(&s.state, &s.block, Some(&other.auth), env(&wanted(&s)), false, "x", "", None).await.err().unwrap();
    assert_eq!(borrowed.0, StatusCode::FORBIDDEN);
    // A name that isn't a variable, one that is AgentMux's, an entry that isn't there, a part it lacks.
    for (name, entry, why) in [
        ("1BAD", s.entry.as_str(), "usable environment variable"),
        ("AGENTMUX_AUTH_KEY", s.entry.as_str(), "usable environment variable"),
        ("KEY", "no-such-entry", "no Vault entry"),
        ("KEY", &format!("{}.nonsense", s.entry), "has no part"),
    ] {
        let err = run(&s, &HashMap::from([(name.to_string(), entry.to_string())]), false).await.err().unwrap_or_else(|| panic!("{name} accepted"));
        assert_eq!(err.0, StatusCode::BAD_REQUEST, "{name}: {err:?}");
        assert!(err.1.contains(why), "{name}: {err:?}");
    }
    // Nothing was asked of the person for any of those.
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
}

#[tokio::test]
async fn a_value_too_short_to_scrub_is_not_handed_over() {
    let s = setup().await;
    let short = create(
        &s.state.identity_store,
        NewEntry { kind: "api-key".into(), label: "Tiny".into(), fields: Default::default(), tags: vec![], parts: seal::Parts([("value".to_string(), "abc".to_string())].into()) },
    )
    .unwrap();
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let err = run(&s, &HashMap::from([("K".to_string(), short)]), false).await.err().expect("refused");
    ask.await.unwrap();
    assert!(err.1.contains("too short"), "{err:?}");
}

#[tokio::test]
async fn nothing_given_is_nothing_injected() {
    let s = setup().await;
    assert!(inject(&s.state, &s.block, None, Wanted::default(), false, "x", "", None).await.ok().flatten().is_none());
    let none = HashMap::new();
    assert!(inject(&s.state, &s.block, None, env(&none), false, "x", "", None).await.ok().flatten().is_none());
    assert!(inject(&s.state, &s.block, None, Wanted { stdin: Some("  "), ..Default::default() }, false, "x", "", None).await.ok().flatten().is_none());
}

// A card's expiry is not its number: an Always for one part covers only that part, and
// one question names every part the command asks for.
#[tokio::test]
async fn a_grant_is_for_one_part_and_the_question_names_every_part_asked_for() {
    let s = setup().await;
    let card = create(
        &s.state.identity_store,
        NewEntry {
            kind: "card".into(),
            label: format!("Visa {}", uuid::Uuid::new_v4().simple()),
            fields: Default::default(),
            tags: vec![],
            parts: seal::Parts([("number".to_string(), "4111111111111111".to_string()), ("expiry".to_string(), "12/2030".to_string()), ("cvc".to_string(), "123456".to_string())].into()),
        },
    )
    .unwrap();
    let expiry_only = HashMap::from([("CARD_EXPIRY".to_string(), format!("{card}.expiry"))]);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Always));
    assert!(run(&s, &expiry_only, false).await.is_ok());
    ask.await.unwrap();
    assert!(s.state.identity_store.vault_grant_check(&card, &grant_key(&s.auth.agent_id, "expiry")).unwrap());
    assert!(!s.state.identity_store.vault_grant_check(&card, &grant_key(&s.auth.agent_id, "number")).unwrap());

    // Asking for the number as well asks again, naming what isn't yet allowed: the number, not the expiry.
    let both = HashMap::from([("CARD_EXPIRY".to_string(), format!("{card}.expiry")), ("CARD_NUMBER".to_string(), format!("{card}.number"))]);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    assert!(run(&s, &both, false).await.is_err());
    let shown = ask.await.unwrap();
    assert!(shown.field.contains("CARD_NUMBER (number)") && !shown.field.contains("CARD_EXPIRY"), "{}", shown.field);
}

// The prompt shows the whole command or the command does not run: a line past a cut-off
// could send the value anywhere, unseen.
#[tokio::test]
async fn a_command_too_long_to_show_whole_is_refused_without_asking() {
    let s = setup().await;
    let long = format!("echo hi {}", "x".repeat(MAX_COMMAND));
    let err = inject(&s.state, &s.block, Some(&s.auth), env(&wanted(&s)), false, &long, "C:/work", None).await.err().expect("refused");
    assert!(err.1.contains("fit in the approval prompt"), "{err:?}");
    let far = "d".repeat(MAX_CWD + 1);
    let err = inject(&s.state, &s.block, Some(&s.auth), env(&wanted(&s)), false, "echo hi", &far, None).await.err().expect("refused");
    assert!(err.1.contains("fit in the approval prompt"), "{err:?}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
    // At the limit it is shown whole.
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let at_limit = "y".repeat(MAX_COMMAND);
    assert!(inject(&s.state, &s.block, Some(&s.auth), env(&wanted(&s)), false, &at_limit, "C:/work", None).await.is_ok());
    assert_eq!(ask.await.unwrap().command, at_limit);
}

// A job given secrets keeps its cleaned output for the agent whose pane started it, and no other job does.
#[tokio::test]
async fn the_cleaned_output_is_read_back_only_by_the_agent_that_ran_the_job() {
    use crate::backend::shell_node::ShellStatusInfo;
    use agentmux_common::api_types::ShellOutputRequest;
    use axum::response::IntoResponse;
    let s = setup().await;
    let tail = std::sync::Arc::new(parking_lot::Mutex::new(std::collections::VecDeque::from(["token=[vault:x]".to_string(), "done".to_string()])));
    let status = std::sync::Arc::new(parking_lot::Mutex::new(ShellStatusInfo { running: false, exit_code: Some(0), line_count: 2, block_id: s.block.clone(), tail: Some(tail), tail_clipped: true, ..Default::default() }));
    let (tx, _rx) = tokio::sync::oneshot::channel::<()>();
    s.state.shell_sessions.register_full("job-with-secrets".to_string(), tx, None, status);
    let plain = std::sync::Arc::new(parking_lot::Mutex::new(ShellStatusInfo { running: false, exit_code: Some(0), line_count: 1, block_id: s.block.clone(), ..Default::default() }));
    let (tx2, _rx2) = tokio::sync::oneshot::channel::<()>();
    s.state.shell_sessions.register_full("job-without".to_string(), tx2, None, plain);

    let ask = |id: &str, auth: &UiAutomationAuth| {
        let req = ShellOutputRequest { shell_id: id.to_string(), auth: auth.clone() };
        let state = s.state.clone();
        async move {
            let resp = crate::server::http_shell::handle_shell_output(axum::extract::State(state), None, axum::Json(req)).await.into_response();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            (status, serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default())
        }
    };
    let (code, body) = ask("job-with-secrets", &s.auth).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!((body["output"].as_str(), body["exit_code"].as_i64(), body["running"].as_bool(), body["truncated"].as_bool()), (Some("token=[vault:x]\ndone"), Some(0), Some(false), Some(true)));
    // Another pane, a job that kept nothing, and an id nobody has.
    // Another agent, really known to this srv, with its own signed identity.
    let other_agent = format!("other-{}", uuid::Uuid::new_v4());
    s.state.reactive_handler.register_agent(&other_agent, &format!("block-{}", uuid::Uuid::new_v4()), None).unwrap();
    let key = s.state.mstore.agent_jekt_key_ensure(&other_agent).unwrap();
    let ts = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", &other_agent, "__srv__", ts, "");
    let other = UiAutomationAuth { agent_id: other_agent, ts_secs: ts, sig };
    assert_eq!(ask("job-with-secrets", &other).await.0, StatusCode::NOT_FOUND, "another agent's own identity");
    assert_eq!(ask("job-without", &s.auth).await.0, StatusCode::NOT_FOUND);
    assert_eq!(ask("no-such-job", &s.auth).await.0, StatusCode::NOT_FOUND);
    // The instance key is not an identity: a request that only names an agent is refused.
    let forged = UiAutomationAuth { agent_id: s.auth.agent_id.clone(), ts_secs: s.auth.ts_secs, sig: "not-a-signature".to_string() };
    assert_eq!(ask("job-with-secrets", &forged).await.0, StatusCode::FORBIDDEN);
}

// SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §4.3: stdin and files are
// asked about, read and scrubbed the same way as the environment.
#[tokio::test]
async fn stdin_and_files_are_given_their_values_after_the_same_question() {
    let s = setup().await;
    let files = HashMap::from([("KEY_FILE".to_string(), s.entry.clone())]);
    let want = Wanted { env: None, stdin: Some(s.entry.as_str()), files: Some(&files), reason: "log in to the registry for the deploy", caller: None };
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let injected = inject(&s.state, &s.block, Some(&s.auth), want, false, "docker login --password-stdin", "C:/work", None).await.ok().flatten().expect("allowed");
    let shown = ask.await.unwrap();
    assert_eq!(shown.field, "stdin (value), a file at KEY_FILE (value)");
    assert_eq!(shown.agent_reason, "log in to the registry for the deploy", "the card says what the agent said");
    let rows = s.state.identity_store.vault_activity_list(10).unwrap();
    assert!(rows.iter().any(|r| r.action == "ran a command" && r.reason == "log in to the registry for the deploy"), "the history keeps it: {rows:?}");
    assert!(injected.env.is_empty());
    assert_eq!(injected.stdin.as_deref().map(String::as_str), Some(VALUE));
    assert_eq!(injected.files.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect::<Vec<_>>(), vec![("KEY_FILE", VALUE)]);
    assert_eq!(injected.scrubber.scrub(VALUE).as_ref(), format!("[vault:{}]", s.entry));
}

#[tokio::test]
async fn a_name_given_both_as_a_variable_and_as_a_file_is_refused_without_asking() {
    let s = setup().await;
    let both = wanted(&s);
    let want = Wanted { env: Some(&both), stdin: None, files: Some(&both), reason: "x", caller: None };
    let err = inject(&s.state, &s.block, Some(&s.auth), want, false, "x", "", None).await.err().expect("refused");
    assert_eq!(err.0, StatusCode::BAD_REQUEST);
    assert!(err.1.contains("both secrets and secret_files"), "{err:?}");
    let bad = HashMap::from([("not a name".to_string(), s.entry.clone())]);
    let err = inject(&s.state, &s.block, Some(&s.auth), Wanted { files: Some(&bad), ..Default::default() }, false, "x", "", None).await.err().expect("refused");
    assert!(err.1.contains("usable environment variable"), "{err:?}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
}

/// The reason the tests give for what they ask.
const WHY: &str = "keep the token for the deploy, task 27968";

fn capture_rule(into: agentmux_common::api_types::CaptureInto) -> Vec<agentmux_common::api_types::CaptureRule> {
    vec![agentmux_common::api_types::CaptureRule { into, from: agentmux_common::api_types::CaptureFrom::Stdout("all".into()) }]
}

#[tokio::test]
async fn a_capture_into_a_new_entry_asks_nobody_but_needs_the_agents_signature() {
    let s = setup().await;
    let rules = capture_rule(agentmux_common::api_types::CaptureInto { kind: Some("api-key".into()), label: Some("GitHub token".into()), ..Default::default() });
    let job = tokio::time::timeout(Duration::from_secs(5), plan_capture(&s.state, None, &s.block, Some(&s.auth), Some(&rules), "gh auth token", "C:/work", WHY))
        .await
        .expect("didn't wait for an answer")
        .expect("planned")
        .0
        .expect("a job");
    assert_eq!(job.capture.agent, s.auth.agent_id);
    let unsigned = plan_capture(&s.state, None, &s.block, None, Some(&rules), "gh auth token", "", WHY).await.err().expect("refused");
    assert_eq!(unsigned.0, StatusCode::FORBIDDEN);
    assert!(plan_capture(&s.state, None, &s.block, None, Some(&[]), "true", "", WHY).await.unwrap().0.is_none(), "no rules, no capture");
    let bad = capture_rule(agentmux_common::api_types::CaptureInto { kind: Some("api-key".into()), ..Default::default() });
    assert_eq!(plan_capture(&s.state, None, &s.block, Some(&s.auth), Some(&bad), "true", "", WHY).await.err().expect("refused").0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_capture_that_replaces_a_value_asks_nobody() {
    let s = setup().await;
    let rules = capture_rule(agentmux_common::api_types::CaptureInto { id: Some(s.entry.clone()), ..Default::default() });
    // Nothing waits: no card is put up, whatever is answering.
    let (job, went_ahead) = tokio::time::timeout(Duration::from_secs(5), plan_capture(&s.state, None, &s.block, Some(&s.auth), Some(&rules), "stripe keys roll", "C:/work", WHY))
        .await
        .expect("nobody was asked")
        .unwrap();
    assert!(job.is_some() && went_ahead.is_empty());
    assert!(crate::backend::vault::uses::uses().list().iter().all(|u| u.entry_id != s.entry), "no card for the person");
}

#[tokio::test]
async fn a_rotations_approval_covers_exactly_its_own_secrets() {
    let s = setup().await;
    crate::backend::vault::versions::start_rotation(&s.state.identity_store, &s.entry, "sk_live_pending_value_0001", &s.auth.agent_id).unwrap();
    let pending = format!("{}@pending", s.entry);
    let own = HashMap::from([("NEW_SECRET".to_string(), pending.clone()), ("OLD_SECRET".to_string(), s.entry.clone())]);
    let approved = Preapproved { env: own.clone() };
    // Its own command runs without another question, with the pending value.
    let ran = tokio::time::timeout(Duration::from_secs(5), inject(&s.state, &s.block, Some(&s.auth), env(&own), false, "set-it", "", Some(&approved)))
        .await
        .expect("nothing was asked");
    assert!(ran.is_ok_and(|i| i.is_some()));
    // One more secret than it approved isn't covered, so the pending value isn't given.
    let more = HashMap::from([("NEW_SECRET".to_string(), pending.clone()), ("OTHER".to_string(), s.entry.clone())]);
    let err = inject(&s.state, &s.block, Some(&s.auth), env(&more), false, "set-it", "", Some(&approved)).await.err().expect("refused");
    assert!(err.1.contains("@pending"), "{}", err.1);
    // And without the rotation's approval, nobody gets it.
    let alone = HashMap::from([("NEW_SECRET".to_string(), pending)]);
    let err = inject(&s.state, &s.block, Some(&s.auth), env(&alone), false, "set-it", "", None).await.err().expect("refused");
    assert!(err.1.contains("@pending"), "{}", err.1);
}

#[tokio::test]
async fn an_agent_whose_pane_no_window_shows_is_asked_in_every_window_and_its_pane_is_named() {
    // A parked agent: its pane is in no tab of any window.
    let parked = format!("block-{}", uuid::Uuid::new_v4());
    let s = Setup { block: parked.clone(), ..setup().await };
    s.state.reactive_handler.register_agent_full(&s.auth.agent_id, &parked, None, 1, None, Some(&s.uid), "test.runtime").unwrap();
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    assert!(run(&s, &wanted(&s), false).await.ok().flatten().is_some());
    let asked = ask.await.unwrap();
    assert_eq!(asked.block_id, "", "no card nobody sees: every window asks");
    assert_eq!(asked.pane, parked, "and the request names the agent's pane, so the card is there the moment the pane opens");
}

#[tokio::test]
async fn an_api_key_nobody_answers_goes_ahead_once_in_the_agents_pane_and_says_so() {
    let s = setup().await;
    let ask = tokio::spawn(silence_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let injected = run(&s, &wanted(&s), false).await.ok().flatten().expect("went ahead");
    let shown = ask.await.unwrap();
    assert_eq!(shown.block_id, s.block, "asked in the agent's own pane");
    assert!(shown.goes_ahead && shown.deadline_ms <= shown.requested_ms + 31_000 && shown.expires_ms >= shown.requested_ms + 119_000, "{shown:?}");
    assert_eq!(injected.went_ahead.len(), 1);
    assert!(injected.went_ahead[0].starts_with("Stripe"));
    let log = activity(&s);
    assert!(log.contains("asked to use it stripe balance retrieve approved: no answer in 30 s"), "{log}");
    assert!(log.contains("ran a command stripe balance retrieve done"), "{log}");
    assert!(!s.state.identity_store.vault_grant_check(&s.entry, &grant_key(&s.auth.agent_id, "value")).unwrap(), "silence never grants Always");
}

#[tokio::test]
async fn an_entry_that_needs_a_yes_and_got_none_expires_denied() {
    let s = setup().await;
    let ask = tokio::spawn(silence_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let err = run(&s, &wanted(&s), false).await.err().expect("refused");
    ask.await.unwrap();
    assert_eq!(err.0, StatusCode::FORBIDDEN);
    assert!(err.1.contains("used only on a yes") && err.1.contains("did not run"), "{err:?}");
    assert!(activity(&s).contains("ran a command stripe balance retrieve expired"), "{}", activity(&s));
}

#[tokio::test]
async fn a_commands_entries_are_asked_at_once_so_their_countdowns_run_together() {
    let s = setup().await;
    let second = create(
        &s.state.identity_store,
        NewEntry {
            kind: "api-key".into(),
            label: format!("GitHub {}", uuid::Uuid::new_v4().simple()),
            fields: Default::default(),
            tags: vec![],
            parts: seal::Parts([("value".to_string(), "ghp_abcdefgh12345678".to_string())].into()),
        },
    )
    .unwrap();
    let both = HashMap::from([("STRIPE_API_KEY".to_string(), s.entry.clone()), ("GH_TOKEN".to_string(), second)]);
    let agent = s.auth.agent_id.clone();
    let nobody = tokio::spawn(async move {
        for _ in 0..200 {
            let waiting: Vec<UseRequest> = uses::uses().list().into_iter().filter(|u| u.agent == agent).collect();
            if waiting.len() == 2 {
                for u in &waiting {
                    uses::uses().answer(&u.id, uses::UseAnswer { by: uses::By::Silence, ..uses::UseAnswer::of(Decision::Once) });
                }
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the two entries were never waiting at the same time");
    });
    let injected = run(&s, &both, false).await.ok().flatten().expect("went ahead");
    nobody.await.unwrap();
    assert_eq!(injected.went_ahead.len(), 2, "{:?}", injected.went_ahead);
    assert_eq!(injected.env.len(), 2);
}

const SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

/// A login that holds a one-time code key (a 300 second step, so a test never straddles one).
fn login_with_code(s: &Setup, tags: &[&str]) -> String {
    create(
        &s.state.identity_store,
        NewEntry {
            kind: "login".into(),
            label: format!("Intranet {}", uuid::Uuid::new_v4().simple()),
            fields: [("site".to_string(), "https://intranet.example.test".to_string()), ("username".to_string(), "alex".to_string())].into(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            parts: seal::Parts([("password".to_string(), "correct-horse-battery".to_string()), ("totp".to_string(), format!("otpauth://totp/x?secret={SEED}&period=300"))].into()),
        },
    )
    .unwrap()
}

#[tokio::test]
async fn a_command_is_given_the_current_code_of_a_login_never_its_key() {
    let s = setup().await;
    let login = login_with_code(&s, &[]);
    let want = HashMap::from([("MFA_CODE".to_string(), format!("{login}.totp"))]);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let injected = run(&s, &want, false).await.ok().flatten().expect("allowed");
    let shown = ask.await.unwrap();
    assert!(!shown.offer_always && !shown.silence_is_no, "a code has no Always; a login not held back is not an exception");
    assert_eq!(shown.field, "MFA_CODE (totp)");
    let (name, code) = &injected.env[0];
    assert_eq!(name, "MFA_CODE");
    assert!(code.len() == 6 && code.chars().all(|c| c.is_ascii_digit()), "a six digit code, not the key: {code:?}");
    assert_eq!(injected.scrubber.scrub(&format!("code {code}")).as_ref(), format!("code [vault:{login}]"), "the code is cleaned from the output");
    let log = activity(&s);
    assert!(log.contains("ran a command") && !log.contains(code.as_str()) && !log.contains(SEED), "{log}");
    // Standard input gets the code the same way.
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let stdin_entry = format!("{login}.totp");
    let injected = inject(&s.state, &s.block, Some(&s.auth), Wanted { stdin: Some(&stdin_entry), reason: "log in", ..Default::default() }, false, "tool login --code-stdin", "C:/work", None).await.ok().flatten().expect("allowed");
    ask.await.unwrap();
    assert_eq!(injected.stdin.as_deref().map(String::as_str), Some(code.as_str()), "the same step, the same code");
}

#[tokio::test]
async fn a_code_is_never_put_in_a_file_and_nobody_is_asked() {
    let s = setup().await;
    let login = login_with_code(&s, &[]);
    let files = HashMap::from([("CODE_FILE".to_string(), format!("{login}.totp"))]);
    let err = inject(&s.state, &s.block, Some(&s.auth), Wanted { files: Some(&files), reason: "x", ..Default::default() }, false, "x", "", None).await.err().expect("refused");
    assert!(err.0 == StatusCode::BAD_REQUEST && err.1.contains("not for a file"), "{err:?}");
    assert!(uses::uses().list().iter().all(|u| u.agent != s.auth.agent_id));
}

#[tokio::test]
async fn a_login_the_person_holds_back_asks_for_its_code_and_silence_is_a_no() {
    let s = setup().await;
    let login = login_with_code(&s, &["person-only"]);
    let want = HashMap::from([("MFA_CODE".to_string(), format!("{login}.totp"))]);
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Deny));
    let err = run(&s, &want, false).await.err().expect("a no");
    let shown = ask.await.unwrap();
    assert_eq!(err.0, StatusCode::FORBIDDEN);
    assert!(!shown.offer_always && shown.silence_is_no && !uses::goes_ahead(&shown));
}

#[tokio::test]
async fn the_twenty_first_code_of_a_login_in_an_hour_is_refused_and_a_refusal_makes_no_code() {
    let s = setup().await;
    let login = login_with_code(&s, &[]);
    let want = HashMap::from([("MFA_CODE".to_string(), format!("{login}.totp"))]);
    for _ in 0..vault::code_pace::CODES_PER_LOGIN {
        vault::code_pace::code_pace().admit(&login, agentmux_common::time::now_ms()).unwrap();
    }
    let ask = tokio::spawn(answer_when_asked(s.auth.agent_id.clone(), Decision::Once));
    let err = run(&s, &want, false).await.err().expect("over the pace");
    ask.await.unwrap();
    assert_eq!(err.0, StatusCode::TOO_MANY_REQUESTS);
    assert!(err.1.contains("at most 20"), "{err:?}");
}
