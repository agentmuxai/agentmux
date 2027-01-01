// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The tasks of the agents on another computer, for the Atlas map: who may read them, what is sent, and when an answer
// stops counting (SPEC_ATLAS_AGENT_MAP_2026_11_13.md §6.3).

use serde_json::json;

use super::super::tests::{certificate, keys, request, run, state_with_peer, trust_install, NOW, PEER};
use super::*;
use crate::backend::storage::work_board::WorkCard;
use crate::server::tests::test_state;
use crate::server::work_remote::tasks_enqueue;

fn agent(name: &str) -> AgentRegistration {
    serde_json::from_value(json!({ "agent_id": name, "block_id": format!("b-{name}"), "uid": format!("u-{name}"), "registered_at": 0, "last_seen": 0 })).unwrap()
}

/// A task numbered `num` in `state`, last changed at `num`, held by the agent at `holder`.
fn row(num: i64, state: &str, holder: Option<usize>) -> Row {
    let item = serde_json::from_value(json!({
        "id": format!("t{num}"), "title": format!("Task {num}"), "payload": "the whole secret brief", "result": "what came of it",
        "state": state, "created_at": num, "updated_at": num,
    }))
    .unwrap();
    let card = WorkCard { num, note: "a private note".into(), question: "a question".into(), ..Default::default() };
    Row { task: BoardTask { item, card }, holder, state: holder.map(|_| "working") }
}

fn waiting_for(num: i64, name: &str) -> Row {
    let mut r = row(num, "open", None);
    r.task.item.target_agent = name.to_string();
    r
}

/// A computer called "lab" at `address`, where nothing answers. Its key is its own: two with one key are one computer.
fn lab(address: &str, install_id: &str) -> LanInstance {
    serde_json::from_value(json!({
        "instance_id": format!("v0-{address}"), "hostname": "lab", "channel": "stable", "version": "0.60.97", "address": address, "port": 1, "auth_key": format!("key-of-{address}"),
        "agents": ["Ann"], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": install_id
    }))
    .unwrap()
}

/// An agent of this computer, to sign with.
fn signing_agent(state: &AppState) -> &'static str {
    let mut ann = crate::backend::storage::agents::test_agent_def("uid-map-ann", "Map Ann", "claude", "host", 1, "");
    ann.slug = "map-ann".into();
    state.mstore.agent_def_insert(&mut ann).unwrap();
    "map-ann"
}

fn numbers(a: &AgentTasks) -> Vec<(i64, bool)> {
    a.tasks.iter().map(|t| (t.num, t.held)).collect()
}

fn some_tasks(num: i64) -> Vec<AgentTasks> {
    by_agent_of(&[agent("ann")], &[row(num, "claimed", Some(0))])
}

#[test]
fn an_agent_lists_what_it_holds_newest_first_then_what_waits_for_it_in_the_order_it_is_handed_out() {
    let agents = [agent("ann"), agent("bob"), agent("cy")];
    let mut urgent = waiting_for(4, "ANN");
    urgent.task.item.priority = 5;
    let mut by_uid = row(3, "held", None);
    by_uid.task.item.target_agent_uid = "u-ann".into();
    let mut ranked_first = waiting_for(9, "ann");
    ranked_first.task.card.rank = Some(0.5);
    let rows = [row(1, "claimed", Some(0)), row(2, "review", Some(0)), row(7, "done", Some(0)), by_uid, urgent, ranked_first, row(5, "blocked", Some(1)), waiting_for(6, "nobody"), row(8, "open", None)];
    let got = by_agent_of(&agents, &rows);
    assert_eq!(got.iter().map(|a| a.agent.as_str()).collect::<Vec<_>>(), ["ann", "bob"], "one with no task is not listed");
    assert_eq!(numbers(&got[0]), [(2, true), (1, true), (4, false), (9, false), (3, false)], "the finished one is no one's");
    assert_eq!((got[0].tasks[0].column.as_str(), got[0].tasks[1].column.as_str(), got[1].tasks[0].column.as_str()), ("review", "progress", "needs"));
}

#[test]
fn an_answer_is_small_and_carries_no_text_but_the_title() {
    let mut rows: Vec<Row> = (1..=300).map(|n| waiting_for(n, "ann")).collect();
    rows[0].task.item.title = format!("two\nlines {}", "é".repeat(500));
    rows[0].task.card.pr_url = "https://github.com/o/r/pull/7".into();
    let got = by_agent_of(&[agent("ann")], &rows);
    assert_eq!((got[0].total, got[0].tasks.len()), (300, MAX_TASKS), "the rest is a number");
    assert!(got[0].tasks[0].title.starts_with("two lines é") && got[0].tasks[0].title.chars().count() == MAX_TITLE);
    assert_eq!(got[0].tasks[0].pr_url.as_deref(), Some("https://github.com/o/r/pull/7"));
    let sent = serde_json::to_string(&Answer { agents: got }).unwrap();
    for word in ["secret brief", "what came of it", "private note", "a question", "payload"] {
        assert!(!sent.contains(word), "{word}: {sent}");
    }
    assert!(sent.len() < 2_000, "{} bytes", sent.len());
}

#[tokio::test]
async fn only_an_approved_install_reads_them_and_the_read_is_no_audit_row() {
    let (public, private) = keys(77);
    let (state, audience) = state_with_peer("rop-map", &public);
    tasks_enqueue(&state, "someone@here", json!({ "title": "Check the build", "payload": "the whole secret brief" })).await.unwrap();
    let id = state.work_store.work_board_list_in(None, 0, 10, NOW).unwrap()[0].item.id.clone();
    // The handler and its audit log are the whole process's, so an agent no other test names, and gone again at the end.
    state.reactive_handler.register_agent("map-holder", "b-map-holder", None).unwrap();
    state.work_store.work_start_for(&id, "map-holder", "", agentmux_common::time::now_ms(), 120_000).unwrap().expect("held");

    let ask = |nonce: &str| request("rop-map", nonce, OP, &audience, NOW, &private);
    let pinned_only = run(&state, PEER, ask("n-map1")).await;
    assert_eq!(pinned_only.refused_reason.as_deref(), Some("needs_certificate"), "{pinned_only:?}");
    let (_dir, cert) = certificate("rop-map", &public, NOW);
    let install = cert.instance_id.clone();
    state.lan_discovery.seed_lan_cert_for_test("rop-map", cert);
    // Another person's computer, or any that is not approved here.
    let not_mine = run(&state, PEER, ask("n-map2")).await;
    assert_eq!(not_mine.refused_reason.as_deref(), Some("install_not_trusted"), "{not_mine:?}");
    trust_install(&state, &install);
    let mine = run(&state, PEER, ask("n-map3")).await;
    assert_eq!(mine.status, OpStatus::Done, "{mine:?}");
    assert_eq!(mine.result["agents"][0]["agent"], "map-holder", "{mine:?}");
    assert_eq!(mine.result["agents"][0]["tasks"][0]["title"], "Check the build");
    assert!(!mine.result.to_string().contains("secret brief"), "{mine:?}");
    let log = serde_json::to_string(&state.reactive_handler.get_audit_log(usize::MAX)).unwrap();
    assert!(!log.contains(&format!("remote.{OP} (")), "the map asks every few seconds: {log}");
    state.reactive_handler.unregister_agent("map-holder");
}

#[tokio::test]
async fn a_board_the_asking_agent_may_not_see_is_not_read_for_it() {
    let state = test_state();
    let board = state.work_store.work_board_resolve(None, NOW).unwrap();
    let caller = |slug: &str| RemoteCaller {
        agent_uid: String::new(),
        slug: slug.into(),
        machine: "elsewhere".into(),
        instance_id: "i".into(),
        install_trusted: true,
        verification: super::super::Verification::Lan,
        reason: String::new(),
    };
    assert!(by_agent(&state, &caller("ann"), json!({})).await.is_ok(), "a board with no list is everyone's");
    state.work_store.conn().lock().unwrap().execute("UPDATE db_boards SET agents = '[\"bob@elsewhere\"]' WHERE id = ?1", [&board.id]).unwrap();
    assert_eq!(by_agent(&state, &caller("ann"), json!({})).await.unwrap_err().code, "board_not_open");
}

#[test]
fn a_computer_is_asked_once_at_a_time_and_its_answer_counts_for_less_than_a_minute() {
    let start = Instant::now();
    let mut one = Known::default();
    assert!(one.due(start) && one.current(start).is_none());
    one.asking_since = Some(start);
    assert!(!one.due(start + ASK_FOR) && one.asking(start + ASK_FOR));
    assert!(one.due(start + ASK_LOST), "an ask that never ended does not block the next for good");

    one.heard(Said::Tasks(some_tasks(1)), start, start);
    assert!(!one.asking(start) && !one.due(start) && one.due(start + ASK_EVERY));
    assert!(one.current(start + FRESH_FOR).is_some());
    assert!(one.current(start + FRESH_FOR + Duration::from_secs(1)).is_none(), "an old list is never passed off as current");
}

#[test]
fn a_silent_computer_keeps_its_last_answer_only_while_that_is_current_and_one_that_refuses_shows_nothing_at_once() {
    let start = Instant::now();
    let mut one = Known::default();
    one.heard(Said::Tasks(some_tasks(1)), start, start);
    let later = start + ASK_EVERY;
    one.heard(Said::Silent, later, later);
    assert!(one.current(later).is_some());
    assert!(!one.due(later) && one.due(later + AFTER_SILENCE));
    assert!(one.current(start + FRESH_FOR + Duration::from_secs(1)).is_none(), "silence does not make the last answer newer");
    one.heard(Said::Tasks(some_tasks(2)), later, later);
    one.heard(Said::No, later, later);
    assert!(one.current(later).is_none());
    assert!(!one.due(later + ASK_EVERY) && one.due(later + AFTER_REFUSAL));
    one.heard(Said::Clock, later, later);
    assert!(!one.due(later + AFTER_SILENCE) && one.due(later + AFTER_REFUSAL), "a wrong clock is not put right in seconds");

    one.heard(Said::Tasks(some_tasks(3)), later, later);
    one.heard(Said::Unproven, later, later);
    assert!(one.current(later).is_none(), "one no longer known as the person's own shows nothing");
    assert!(one.due(later + AFTER_SILENCE), "but the check may only have failed this once");
}

#[test]
fn a_computer_that_was_asked_and_has_no_current_tasks_says_why() {
    let start = Instant::now();
    let mut one = Known::default();
    assert_eq!(one.unread(start), None, "not asked yet");
    for (said, why) in [(Said::Silent, "no_answer"), (Said::TooOld, "outdated"), (Said::No, "refused"), (Said::Clock, "clock"), (Said::NotAsked, "not_asked")] {
        one.heard(said, start, start);
        assert_eq!((one.current(start).is_none(), one.unread(start)), (true, Some(why)));
    }
    one.heard(Said::Tasks(some_tasks(1)), start, start);
    assert_eq!(one.unread(start), None);
    // One lost answer is nothing to say while the one before it is current.
    let later = start + ASK_EVERY;
    one.heard(Said::Silent, later, later);
    assert_eq!(one.unread(later), None);
    assert_eq!(one.unread(start + FRESH_FOR + Duration::from_secs(1)), Some("no_answer"));
    // One that is not known as the person's own is not asked, and nothing is said of it.
    one.heard(Said::Unproven, later, later);
    assert_eq!(one.unread(later), None);
}

#[test]
fn an_answer_is_read_with_every_bound_put_on_it_again_and_anything_else_is_nothing() {
    let line = |n: i64| json!({ "num": n, "title": "x\u{7}".repeat(300), "column": "a-new-one", "held": true, "pr_url": "javascript:alert(1)" });
    let said = said_by(RemoteOpResult::done(json!({ "agents": [{ "agent": "ann", "total": 1, "tasks": (0..50).map(line).collect::<Vec<_>>() }] })));
    let Said::Tasks(agents) = said else { panic!("{said:?}") };
    assert_eq!((agents[0].tasks.len(), agents[0].total), (MAX_TASKS, MAX_TASKS));
    let first = &agents[0].tasks[0];
    assert_eq!((first.column.as_str(), first.pr_url.as_deref(), first.title.chars().count()), ("backlog", None, MAX_TITLE));
    assert!(!first.title.contains('\u{7}'));

    assert_eq!(said_by(RemoteOpResult::done(json!("not a list"))), Said::No);
    for reason in ["unknown_op", "peer_cannot_do_remote_ops"] {
        assert_eq!(said_by(RemoteOpResult::refused(reason)), Said::TooOld, "a computer too old to know the question");
    }
    assert_eq!(said_by(RemoteOpResult::refused("install_not_trusted")), Said::No);
    assert_eq!(said_by(RemoteOpResult::failed("could not reach that machine")), Said::Silent);
    assert_eq!(said_by(RemoteOpResult::refused("signed_before_restart")), Said::Silent, "it has just started, and answers the next one");
    assert_eq!(said_by(RemoteOpResult::refused("stale_request")), Said::Clock, "it answered: the two clocks differ");
}

#[test]
fn a_computer_that_could_not_check_who_asks_is_asked_again_soon_and_its_last_answer_stays_while_current() {
    for reason in ["unknown_sender", "unverified_sender"] {
        let start = Instant::now();
        let mut one = Known::default();
        one.heard(Said::Tasks(some_tasks(1)), start, start);
        let later = start + ASK_EVERY;
        one.heard(said_by(RemoteOpResult::refused(reason)), later, later);
        assert_eq!((one.current(later).is_some(), one.unread(later)), (true, None), "{reason}");
        assert!(one.due(later + AFTER_SILENCE), "{reason}: it can pass in seconds");
        assert_eq!(one.unread(start + FRESH_FOR + Duration::from_secs(1)), Some("refused"), "{reason}: one that goes on so did answer");
    }
}

#[test]
fn a_computer_that_never_can_check_who_asks_is_left_alone_like_one_that_refused_until_it_says_something_else() {
    let mut now = Instant::now();
    let mut one = Known::default();
    for _ in 0..SOON_AGAIN {
        one.heard(Said::Unchecked, now, now);
        now += AFTER_SILENCE;
        assert!(one.due(now));
    }
    one.heard(Said::Unchecked, now, now);
    assert!(!one.due(now + AFTER_REFUSAL - Duration::from_secs(1)));
    now += AFTER_REFUSAL;
    assert!(one.due(now));
    one.heard(Said::Silent, now, now);
    one.heard(Said::Unchecked, now, now);
    assert!(one.due(now + AFTER_SILENCE), "it may have just started again");
}

#[tokio::test]
async fn a_computer_this_one_does_not_trust_is_never_asked() {
    let state = test_state();
    assert_eq!(ask(&state, Some("ann"), &lab("127.0.0.1", "")).await, Said::Unproven, "one that names no install");
    assert_eq!(ask(&state, Some("ann"), &lab("127.0.0.1", "an-install-nobody-approved")).await, Said::Unproven);
    assert_eq!(ask(&state, None, &lab("127.0.0.1", "an-install-nobody-approved")).await, Said::Unproven, "and nothing is said of it");
}

#[tokio::test]
async fn a_question_this_computer_could_not_send_is_not_called_the_other_ones_silence() {
    let (public, _) = keys(78);
    let (state, _) = state_with_peer("rop-unsent", &public);
    let (_dir, cert) = certificate("rop-unsent", &public, NOW);
    let install = cert.instance_id.clone();
    state.lan_discovery.seed_lan_cert_for_test("rop-unsent", cert);
    trust_install(&state, &install);
    assert_eq!(ask(&state, None, &lab("127.0.0.1", &install)).await, Said::NotAsked, "no agent runs here to sign with");
    assert_eq!(ask(&state, Some("a-name-no-agent-has-here"), &lab("127.0.0.1", &install)).await, Said::NotAsked);
}

#[tokio::test]
async fn two_computers_that_only_the_address_tells_apart_are_each_asked() {
    use crate::server::remote_ops::send::{call_peer_if_sent, host_for, resolve_peer};
    let both = [lab("192.0.2.1", "install-1"), lab("192.0.2.2", "install-2")];
    let name = host_for(&both[0], &both);
    assert!(resolve_peer(&both, &name).is_err(), "no name fits only one of them: {name}");
    let asked: Vec<String> = targets(&both).into_iter().map(|(_, peer)| peer.address).collect();
    assert_eq!(asked, ["192.0.2.1", "192.0.2.2"]);

    let state = test_state();
    let slug = signing_agent(&state);
    let sent = call_peer_if_sent(&state, slug, &lab("127.0.0.1", "install-1"), OP, json!({}), REASON).await;
    assert!(sent.is_ok(), "it goes to the computer given, whatever its name finds here: {sent:?}");
}

#[tokio::test]
async fn an_agent_that_asks_for_them_itself_leaves_an_audit_row_and_the_map_leaves_none() {
    use crate::server::remote_ops::send::{call_peer_if_sent, handle_agent_remote_op, RemoteOpRequest};
    let state = test_state();
    let slug = signing_agent(&state);
    // How the ask ends does not matter here.
    let lab = lab("127.0.0.1", "");
    state.lan_discovery.seed_peers_for_test(vec![lab.clone()]);
    let rows = || serde_json::to_string(&state.reactive_handler.get_audit_log(usize::MAX)).unwrap().matches(&format!("remote.request {OP}")).count();

    let _ = call_peer_if_sent(&state, slug, &lab, OP, json!({}), REASON).await;
    assert_eq!(rows(), 0, "the map asks every few seconds");
    let req: RemoteOpRequest = serde_json::from_value(json!({ "agent_id": slug, "host": "lab", "op": OP })).unwrap();
    let _ = handle_agent_remote_op(State(state.clone()), Some(Extension(Caller::Agent { uid: "uid-map-ann".into() })), Json(req)).await;
    assert_eq!(rows(), 1, "an agent's own read is on the record");
}

#[tokio::test]
async fn the_route_is_for_the_apps_windows_and_not_for_an_agent() {
    let state = test_state();
    let agent = handle(State(state.clone()), Some(Extension(Caller::Agent { uid: "u-ann".into() }))).await;
    assert_eq!(agent.status(), StatusCode::FORBIDDEN);
    for window in [None, Some(Extension(Caller::Unattributed))] {
        assert_eq!(handle(State(state.clone()), window).await.status(), StatusCode::OK);
    }
}
