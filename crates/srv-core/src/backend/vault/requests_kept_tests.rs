// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The requests that stay until the person answers them: through a restart, and until the agent that asked knows.

use super::*;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

fn req(id: &str, label: &str) -> VaultRequest {
    VaultRequest {
        id: id.into(),
        agent: "Agent1".into(),
        agent_uid: String::new(),
        kind: "login".into(),
        label: label.into(),
        why: "sign in to the staging site".into(),
        requested_ms: now(),
        block_id: "pane-1".into(),
        pane: "pane-1".into(),
        vault: "vault-work".into(),
        fields: Some(BTreeMap::from([("site".to_string(), "https://example.com".to_string())])),
    }
}

fn store() -> Arc<Store> {
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    Arc::new(s)
}

/// What a start of AgentMux makes of what `store` holds.
fn started(store: &Arc<Store>) -> Requests {
    let r = Requests::default();
    r.keep_in(store.clone(), "stable".into(), |uid| uid != "uid-gone", |_| {});
    r
}

/// The request's id, and the call that waits for its answer.
fn asked(r: &Requests, req: VaultRequest) -> (String, ForCall<'_>) {
    match r.ask_kept(req, "uid-1").unwrap() {
        Asked::Waiting { request_id, stays, call, .. } => {
            assert!(stays);
            (request_id, call)
        }
        other => panic!("expected a wait, got {other:?}"),
    }
}

fn ended(r: &Requests) -> Vec<(String, Ended)> {
    r.untold("uid-1").into_iter().map(|u| (u.req.id, u.ended)).collect()
}

#[test]
fn a_request_is_there_after_a_restart_with_what_the_person_saw() {
    let store = store();
    drop(asked(&started(&store), req("q1", "Staging admin")));
    let r = started(&store);
    let list = r.list();
    // Its agent has no pane yet, so it names none.
    assert_eq!(list, [VaultRequest { agent_uid: "uid-1".into(), block_id: String::new(), pane: String::new(), requested_ms: list[0].requested_ms, ..req("q1", "Staging admin") }]);
    assert!(r.moved("uid-1", "pane-2"));
    assert_eq!((r.list()[0].pane.as_str(), r.list()[0].block_id.as_str()), ("pane-2", ""));
    assert!(!r.moved("uid-1", "pane-2"), "nothing changed");
    assert!(!r.moved("uid-2", "pane-3"), "another agent's pane takes none of it");
    // The agent asks again after the restart, and joins it.
    let (id, _call) = asked(&r, req("q2", "staging admin"));
    assert_eq!((id.as_str(), r.list().len()), ("q1", 1));
}

#[tokio::test]
async fn a_call_whose_reply_went_out_leaves_nothing_owed() {
    let store = store();
    let r = started(&store);
    let (id, mut call) = asked(&r, req("q1", "Staging admin"));
    assert!(r.answer(&id, Answer::Created("login-staging-admin".into())));
    assert_eq!(call.answer().await, Some(Answer::Created("login-staging-admin".into())));
    call.told();
    assert!(ended(&r).is_empty());
    assert!(!r.any_kept());
    assert!(started(&store).list().is_empty(), "nor does it come back");
    assert!(store.vault_requests("stable").unwrap().is_empty());
}

#[test]
fn an_answer_no_call_waited_for_is_owed_until_the_agent_was_told_also_after_a_restart() {
    let store = store();
    let r = started(&store);
    drop(asked(&r, req("q1", "Staging admin")));
    drop(asked(&r, req("q2", "Mail")));
    assert!(r.answer("q1", Answer::Created("login-staging-admin".into())));
    assert!(r.answer("q2", Answer::Declined));
    assert!(!r.answer("q1", Answer::Declined), "answered once");
    let owed = [("q1".to_string(), Ended::Answered(Answer::Created("login-staging-admin".into()))), ("q2".to_string(), Ended::Answered(Answer::Declined))];
    assert_eq!(ended(&r), owed);
    let r = started(&store);
    assert!(r.list().is_empty(), "the person isn't asked again");
    assert_eq!((ended(&r), r.owed()), (owed.to_vec(), vec!["uid-1".to_string()]));
    r.told("q1");
    r.told("q2");
    assert!(ended(&r).is_empty());
    assert!(ended(&started(&store)).is_empty(), "told once");
}

#[test]
fn an_agent_that_asks_again_hears_the_answer_there_and_is_not_told_twice() {
    let store = store();
    drop(asked(&started(&store), req("q1", "Staging admin")));
    let r = started(&store);
    r.answer("q1", Answer::Declined);
    match r.ask_kept(req("q2", "Staging admin"), "uid-1").unwrap() {
        Asked::Answered { request_id, answer, call } => {
            assert_eq!((request_id.as_str(), answer), ("q1", Answer::Declined));
            call.told();
        }
        other => panic!("expected the person's answer, got {other:?}"),
    }
    assert!(ended(&r).is_empty() && ended(&started(&store)).is_empty());
    assert_eq!(asked(&r, req("q3", "Staging admin")).0, "q3", "it may ask the person once more");
}

#[test]
fn nobodys_answer_for_a_week_ends_it_and_the_agent_is_told() {
    let store = store();
    let r = started(&store);
    drop(asked(&r, VaultRequest { requested_ms: now() - 6 * DAY_MS, ..req("q1", "Six days") }));
    drop(asked(&r, VaultRequest { requested_ms: now() - 7 * DAY_MS, ..req("q2", "Seven days") }));
    let labels = |r: &Requests| r.list().into_iter().map(|q| q.label).collect::<Vec<_>>();
    assert_eq!(labels(&r), ["Six days"], "six days are not too long");
    r.close_old();
    assert_eq!(ended(&r), [("q2".to_string(), Ended::Expired)]);
    let r = started(&store);
    assert_eq!((labels(&r), ended(&r)), (vec!["Six days".to_string()], vec![("q2".to_string(), Ended::Expired)]));
    // It asks again instead of hearing the note: a new form, and the note is not owed any more.
    drop(asked(&r, req("q3", "Seven days")));
    assert_eq!((labels(&r), ended(&r)), (vec!["Six days".to_string(), "Seven days".to_string()], vec![]));
}

#[test]
fn one_too_many_is_refused_and_none_is_dropped_for_it() {
    let r = started(&store());
    for i in 0..MAX_KEPT_PER_AGENT {
        drop(asked(&r, req(&format!("q{i}"), &format!("Entry {i}"))));
    }
    assert!(r.ask_kept(req("more", "One more"), "uid-1").unwrap_err().contains("already wait"));
    assert_eq!(asked(&r, req("again", "Entry 0")).0, "q0", "asking again for one that is open is no new one");
    // Requests in memory have their own room, and take none of these.
    for i in 0..=MAX_PENDING {
        drop(r.ask(req(&format!("m{i}"), &format!("Memory {i}")), false));
    }
    let list = r.list();
    assert_eq!(list.iter().filter(|q| q.id.starts_with('q')).count(), MAX_KEPT_PER_AGENT);
    assert_eq!(list.iter().filter(|q| q.id.starts_with('m')).count(), MAX_PENDING);
}

#[test]
fn a_request_of_an_agent_that_is_gone_goes_and_one_of_another_channel_stays_there() {
    let store = store();
    let r = started(&store);
    drop(r.ask_kept(req("gone", "Of a deleted agent"), "uid-gone").unwrap());
    store.vault_request_add(&row_of(&req("dev", "Another channel's"), "uid-1", "dev")).unwrap();
    assert!(started(&store).list().is_empty());
    let left: Vec<String> = ["stable", "dev"].into_iter().flat_map(|c| store.vault_requests(c).unwrap()).map(|r| r.id).collect();
    assert_eq!(left, ["dev"]);
}

#[test]
fn a_deleted_agents_requests_go_at_once_open_and_untold_and_no_other_agents_do() {
    let store = store();
    let r = started(&store);
    drop(asked(&r, req("open", "Staging admin")));
    drop(asked(&r, req("untold", "Mail")));
    r.answer("untold", Answer::Declined);
    drop(r.ask_kept(VaultRequest { agent: "Agent2".into(), ..req("other", "Staging admin") }, "uid-2").unwrap());
    assert!(r.agent_gone("uid-1"), "its card has to go");
    let ids = |r: &Requests| r.list().into_iter().map(|q| q.id).collect::<Vec<_>>();
    assert_eq!((ids(&r), ended(&r)), (vec!["other".to_string()], vec![]));
    assert_eq!(ids(&started(&store)), ["other"], "nor does it come back");
    assert!(!r.answer("open", Answer::Declined), "nobody waits for it");
    assert!(!r.agent_gone("uid-1"), "nothing changed");
}

#[test]
fn a_new_agent_of_the_same_name_neither_joins_a_request_nor_hears_its_answer() {
    let r = started(&store());
    let of_the_new_one = |id: &str, label: &str| match r.ask_kept(req(id, label), "uid-2").unwrap() {
        Asked::Waiting { request_id, new, stays, .. } => (request_id, new, stays),
        other => panic!("it was given another agent's answer: {other:?}"),
    };
    let its_own = |id: &str| (id.to_string(), true, true);
    drop(asked(&r, req("q1", "Open")));
    assert_eq!(of_the_new_one("n1", "Open"), its_own("n1"));
    // One whose agent heard the answer, and one whose agent still has to.
    let (_, call) = asked(&r, req("q2", "Heard"));
    r.answer("q2", Answer::Created("login-heard".into()));
    call.told();
    assert_eq!(of_the_new_one("n2", "Heard"), its_own("n2"));
    drop(asked(&r, req("q3", "Untold")));
    r.answer("q3", Answer::Created("login-untold".into()));
    assert_eq!(of_the_new_one("n3", "Untold"), its_own("n3"));
    assert_eq!(ended(&r), [("q3".to_string(), Ended::Answered(Answer::Created("login-untold".into())))], "still its own agent's to hear");
    assert_eq!(asked(&r, req("again", "Open")).0, "q1", "its own agent joins it");
}

#[test]
fn a_deleted_entry_is_not_named_in_a_note() {
    let store = store();
    let r = started(&store);
    drop(asked(&r, req("q1", "Staging admin")));
    r.answer("q1", Answer::Created("login-staging-admin".into()));
    r.forget_entry("login-staging-admin");
    assert!(ended(&r).is_empty());
    assert!(store.vault_requests("stable").unwrap().is_empty());
}

#[test]
fn before_the_store_is_there_a_request_lives_in_memory() {
    let r = Requests::default();
    match r.ask_kept(req("q1", "Early"), "uid-1").unwrap() {
        Asked::Waiting { stays, new, .. } => assert!(new && !stays),
        other => panic!("expected a wait, got {other:?}"),
    };
}

fn declined(ids: &[&str]) -> Vec<(String, Ended)> {
    ids.iter().map(|id| (id.to_string(), Ended::Answered(Answer::Declined))).collect()
}

#[test]
fn a_call_that_ends_before_its_reply_went_out_leaves_the_answer_owed() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static OWED: AtomicUsize = AtomicUsize::new(0);
    let store = store();
    let r = Requests::default();
    r.keep_in(store.clone(), "stable".into(), |_| true, |_| {
        OWED.fetch_add(1, Ordering::SeqCst);
    });
    // One was waiting when the person answered, one asks after it.
    let (_, call) = asked(&r, req("q1", "Waiting"));
    assert!(r.answer("q1", Answer::Declined));
    assert_eq!(OWED.load(Ordering::SeqCst), 0, "its call has it");
    drop(call);
    assert_eq!(OWED.load(Ordering::SeqCst), 1, "now a note tells it");
    drop(asked(&r, req("q2", "Asks after")));
    assert!(r.answer("q2", Answer::Declined));
    drop(r.ask_kept(req("again", "Asks after"), "uid-1").unwrap());
    assert_eq!(OWED.load(Ordering::SeqCst), 3);
    assert_eq!((ended(&r), ended(&started(&store))), (declined(&["q1", "q2"]), declined(&["q1", "q2"])));
    assert_eq!(r.for_note("uid-1").unwrap().untold.len(), 2);
}

#[test]
fn an_answer_a_call_has_is_owed_after_a_restart() {
    let store = store();
    let r = started(&store);
    let (_, _waiting) = asked(&r, req("q1", "Waiting"));
    assert!(r.answer("q1", Answer::Declined));
    drop(asked(&r, req("q2", "Asks after")));
    assert!(r.answer("q2", Answer::Declined));
    let _asks = r.ask_kept(req("again", "Asks after"), "uid-1").unwrap();
    let after_the_stop = started(&store);
    assert!(after_the_stop.list().is_empty(), "the person isn't asked again");
    assert_eq!(ended(&after_the_stop), declined(&["q1", "q2"]));
}

#[test]
fn while_a_call_has_the_answer_no_note_does_and_one_reply_of_several_is_enough() {
    let store = store();
    let r = started(&store);
    let (_, one) = asked(&r, req("q1", "Mail"));
    let (_, two) = asked(&r, req("q2", "Mail"));
    assert!(r.answer("q1", Answer::Declined));
    let Asked::Answered { request_id, call: three, .. } = r.ask_kept(req("q3", "Mail"), "uid-1").unwrap() else { panic!("it gets the answer too") };
    assert_eq!(request_id, "q1");
    let note_has = || r.for_note("uid-1").map(|n| n.untold.len());
    drop(one);
    assert_eq!(note_has(), Some(0), "two calls still have it");
    two.told();
    assert_eq!(note_has(), None, "told");
    drop(three);
    assert!(ended(&r).is_empty() && ended(&started(&store)).is_empty(), "a later end of another call brings nothing back");
}

#[test]
fn a_call_that_stopped_waiting_never_has_the_answer() {
    let r = started(&store());
    let (_, gave_up) = asked(&r, req("q1", "Mail"));
    drop(gave_up);
    assert!(r.answer("q1", Answer::Declined));
    assert_eq!(r.for_note("uid-1").unwrap().untold.len(), 1, "a note has it at once");
}

#[test]
fn a_refused_ask_keeps_what_the_agent_was_not_told() {
    let store = store();
    let r = started(&store);
    drop(asked(&r, VaultRequest { requested_ms: now() - 7 * DAY_MS, ..req("old", "Old one") }));
    r.close_old();
    for i in 0..MAX_KEPT_PER_AGENT {
        drop(asked(&r, req(&format!("q{i}"), &format!("Entry {i}"))));
    }
    assert!(r.ask_kept(req("more", "Old one"), "uid-1").is_err());
    let owed = vec![("old".to_string(), Ended::Expired)];
    assert_eq!((ended(&r), ended(&started(&store))), (owed.clone(), owed));
}

#[test]
fn an_old_request_is_not_closed_while_one_is_answered() {
    let r = started(&store());
    drop(asked(&r, VaultRequest { requested_ms: now() - 7 * DAY_MS, ..req("old", "Old one") }));
    std::thread::scope(|s| {
        let answering = r.filing.lock().unwrap();
        let closing = s.spawn(|| r.close_old());
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!closing.is_finished() && ended(&r).is_empty(), "it waits");
        drop(answering);
    });
    assert_eq!(ended(&r), [("old".to_string(), Ended::Expired)]);
}
