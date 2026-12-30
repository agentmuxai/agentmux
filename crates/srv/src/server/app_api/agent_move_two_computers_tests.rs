// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A whole move between two computers that talk over HTTP, each with its own store, install key and staging area: the operations are
// checked by the other side as they are in the app, the look-up of the signer's key included. What passes with time is made to pass
// ([`Computer::a_minute_later`]): a computer remembers a key it looked up for a minute.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::*;
use crate::backend::agent_move::staging::{Quotas, Staging};
use crate::backend::sensitive_requests::{registry, Request};
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::app_api::agent_handover::{handle_agent_bring_back, HandoverRequest};
use crate::server::lan_gate::classify::{seed_directory_for_test, Dir};
use crate::server::ReactiveAuthVia;

struct Computer {
    state: AppState,
    install: String,
    port: u16,
    /// Not on the network: it answers nothing.
    off: Arc<AtomicBool>,
    /// The questions a test has seen, so that the next one is waited for.
    seen: std::sync::Mutex<Vec<String>>,
    _keep: tempfile::TempDir,
}

async fn computer(host: &str) -> Computer {
    // As the app does when it builds its routes, which this router is not: the time this server began is otherwise
    // first read when the first request arrives, and one signed in the second before is refused as older than it.
    crate::server::remote_ops::receive::mark_started();
    let (mut state, keep) = seated_state();
    state.hostname = host.to_string();
    state.lan_key = format!("lan-key-of-{host}");
    let wan = Arc::new(WanIdentityStore::open(&keep.path().join("wan.db")).unwrap());
    let install = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap().instance_id;
    state.mstore.set_wan_identity(wan);
    state.move_staging = Some(Arc::new(Staging::open(keep.path().join("staging"), Quotas::default()).unwrap()));
    seed_directory_for_test(&install, Dir::Live);

    let off = Arc::new(AtomicBool::new(false));
    let gone = off.clone();
    let answers = axum::middleware::from_fn(move |req: axum::extract::Request, next: axum::middleware::Next| {
        let gone = gone.clone();
        async move {
            if gone.load(Ordering::SeqCst) {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            next.run(req).await
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = axum::Router::new()
        .route("/agentmux/remote/op", axum::routing::post(crate::server::remote_ops::receive::handle_remote_op))
        .route("/agentmux/reactive/agent", axum::routing::get(crate::server::reactive::handle_reactive_agent))
        .layer(Extension(ReactiveAuthVia::LanKey))
        .layer(answers)
        .with_state(state.clone())
        .into_make_service_with_connect_info::<std::net::SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await });
    Computer { state, install, port, off, seen: Default::default(), _keep: keep }
}

impl Computer {
    fn sees(&self, other: &Computer, agents: &[&str]) {
        let peer = json!({
            "instance_id": "v0", "hostname": other.state.hostname, "version": "0.61.0", "address": "127.0.0.1", "port": other.port, "auth_key": other.state.lan_key,
            "agents": agents, "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500, "install_id": other.install
        });
        self.state.lan_discovery.seed_peers_for_test(vec![serde_json::from_value(peer).unwrap()]);
    }

    /// The keys it looked up are forgotten, as a minute after the look-up.
    fn a_minute_later(&self) {
        self.state.lan_discovery.forget_lan_pubkeys_for_test();
    }

    /// The question the person here is asked about the agent `name`, once it is asked by the move that runs.
    async fn asked(&self, name: &str, moving: &mut tokio::task::JoinHandle<Result<Value, Refusal>>) -> Request {
        for _ in 0..100 {
            let found = registry().open_matching("agent_move_in", "agent", name).into_iter().find(|r| !self.seen.lock().unwrap().contains(&r.id));
            if let Some(request) = found {
                self.seen.lock().unwrap().push(request.id.clone());
                return request;
            }
            if moving.is_finished() {
                match moving.await.unwrap() {
                    Ok(answer) => panic!("the move ended before the person at {} was asked: {answer}", self.state.hostname),
                    Err(e) => panic!("the move stopped before the person at {} was asked: {}", self.state.hostname, e.message),
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the person at {} was not asked about {name}", self.state.hostname);
    }

    /// The person here lets the agent in.
    async fn allows(&self, request: Request) {
        crate::server::remote_ops::move_consent::run_after_countdown(self.state.clone(), request).await.unwrap();
    }

    async fn has(&self, uid: &str) -> bool {
        self.state.mstore.agent_def_get(uid).unwrap().is_some()
    }
}

/// Two of the person's own computers, and an agent without a leader on the first.
struct Two {
    desk: Computer,
    annex: Computer,
    mover: AgentDefinition,
}

/// The first computer is called after the agent: every open question of one computer counts as the same asker's, and tests that share a
/// process share the list of them.
async fn two(name: &str) -> Two {
    let (desk, annex) = (computer(&format!("desk-{}", name.to_lowercase())).await, computer("annex").await);
    let mover = agent(&desk.state, name);
    let there = agent(&annex.state, &format!("{name}-host"));
    annex.state.mstore.agent_lan_key_ensure(&there.slug).unwrap();
    desk.state.mstore.agent_lan_key_ensure(&mover.slug).unwrap();
    desk.sees(&annex, &[&there.slug]);
    annex.sees(&desk, &[&mover.slug]);
    Two { desk, annex, mover }
}

impl Two {
    /// The person at the desk moves the agent, or resumes its move.
    fn moves(&self, resume: bool) -> tokio::task::JoinHandle<Result<Value, Refusal>> {
        let (state, req) = (self.desk.state.clone(), MoveRequest { resume, ..request(Some(&self.mover.slug), "annex") });
        tokio::spawn(async move { run(&state, None, req).await })
    }

    async fn brings_back(&self, force: bool) -> (StatusCode, Value) {
        let req: HandoverRequest = serde_json::from_value(json!({ "agent": self.mover.slug, "force": force })).unwrap();
        let answer = handle_agent_bring_back(State(self.desk.state.clone()), None, Json(req)).await;
        let status = answer.status();
        let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    /// The move is offered, and the other computer goes before the person there has decided: the move stops.
    async fn stops_before_the_answer(&self) {
        let mut moving = self.moves(false);
        self.annex.asked(&self.mover.name, &mut moving).await;
        self.annex.off.store(true, Ordering::SeqCst);
        let stopped = moving.await.unwrap().unwrap_err();
        assert!(stopped.message.contains("stays stopped here"), "{}", stopped.message);
        self.annex.off.store(false, Ordering::SeqCst);
    }

    async fn arrived(&self, moving: tokio::task::JoinHandle<Result<Value, Refusal>>) {
        let answer = moving.await.unwrap().unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(answer["status"], "moved", "{answer}");
        assert!(self.annex.has(&self.mover.id).await, "it is there");
        let mark = self.desk.state.mstore.agent_handover_get(&self.mover.id).unwrap().unwrap();
        assert_eq!(mark.state, Handover::MOVED);
    }
}

// ---- time passes ----

#[tokio::test]
async fn a_move_that_is_allowed_after_a_minute_arrives_for_an_agent_without_a_leader() {
    let two = two("Late-yes").await;
    let mut moving = two.moves(false);
    let request = two.annex.asked("Late-yes", &mut moving).await;
    two.annex.a_minute_later();
    // The question where the move stands comes every two seconds, and three without an answer stop the move.
    tokio::time::sleep(Duration::from_secs(5)).await;
    two.annex.a_minute_later();
    two.annex.allows(request).await;
    two.arrived(moving).await;
}

#[tokio::test]
async fn a_move_that_stopped_is_resumed_after_a_minute() {
    let two = two("Late-resume").await;
    two.stops_before_the_answer().await;
    two.annex.a_minute_later();
    let mut moving = two.moves(true);
    let request = two.annex.asked("Late-resume", &mut moving).await;
    two.annex.a_minute_later();
    two.annex.allows(request).await;
    two.arrived(moving).await;
}

/// The person gives the move up while the other computer cannot be told: it is told before the next move there.
#[tokio::test]
async fn a_move_that_was_given_up_does_not_keep_the_next_one_out() {
    let two = two("Given-up").await;
    two.stops_before_the_answer().await;
    two.annex.off.store(true, Ordering::SeqCst);
    let (status, answer) = two.brings_back(true).await;
    assert_eq!((status, answer["brought_back"].as_bool()), (StatusCode::OK, Some(true)), "{answer}");
    two.annex.off.store(false, Ordering::SeqCst);
    two.annex.a_minute_later();

    let mut moving = two.moves(false);
    let request = two.annex.asked("Given-up", &mut moving).await;
    two.annex.allows(request).await;
    two.arrived(moving).await;
}

/// One leader offered the move and another leads the agent when it is given up: the other computer is still told, by the one that offered
/// it. At once when it answers, else before the next move there.
#[tokio::test]
async fn a_move_that_is_given_up_after_the_leader_changed_does_not_keep_the_next_one_out() {
    for (name, answers) in [("Relead-told", true), ("Relead-noted", false)] {
        let two = two(name).await;
        let led_by = |lead: &AgentDefinition| {
            two.desk.state.mstore.agent_lan_key_ensure(&lead.slug).unwrap();
            two.desk.state.mstore.agent_seat_set(&two.mover.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
        };
        let (first, second) = (agent(&two.desk.state, &format!("{name}-first")), agent(&two.desk.state, &format!("{name}-second")));
        led_by(&first);
        two.stops_before_the_answer().await;
        assert_eq!(read_journal(&two.mover.id).unwrap().signed, Some(Signed::Agent(first.slug.clone())));
        led_by(&second);
        two.annex.off.store(!answers, Ordering::SeqCst);
        let (status, answer) = two.brings_back(true).await;
        assert_eq!((status, answer["brought_back"].as_bool()), (StatusCode::OK, Some(true)), "{answer}");
        assert_eq!(two.annex.state.move_staging.as_ref().unwrap().any_live(), !answers, "{name}");
        two.annex.off.store(false, Ordering::SeqCst);

        let mut moving = two.moves(false);
        let request = two.annex.asked(name, &mut moving).await;
        two.annex.allows(request).await;
        two.arrived(moving).await;
    }
}

#[tokio::test]
async fn a_plain_bring_back_after_a_minute_ends_the_move_there_and_gives_the_agent_back() {
    let two = two("Plain-back").await;
    two.stops_before_the_answer().await;
    two.annex.a_minute_later();
    let (status, answer) = two.brings_back(false).await;
    assert_eq!((status, answer["brought_back"].as_bool()), (StatusCode::OK, Some(true)), "{answer}");
    assert!(!two.annex.state.move_staging.as_ref().unwrap().any_live(), "nothing of it is left there");
}

// ---- who asked, and who signs ----

/// The question names the agent that comes and the person who asked as the person they are, and the computer only as where it comes
/// from.
#[tokio::test]
async fn the_question_there_names_the_agent_and_who_asked() {
    let two = two("Named-there").await;
    let mut moving = two.moves(false);
    let request = two.annex.asked("Named-there", &mut moving).await;
    assert_eq!(request.facts["agent"], "Named-there");
    assert_eq!(request.facts["from"], "desk-named-there");
    assert_eq!(request.facts["asked_by"], "a person at the source computer (person)");
    assert_eq!(request.requester_slug, "desk-named-there", "the question is that computer's, not an agent's or a person's");
    two.annex.allows(request).await;
    two.arrived(moving).await;

    let named = |rows: &[crate::backend::reactive::types::AuditLogEntry], what: &str| rows.iter().find(|r| r.outcome.as_deref() == Some(what)).cloned().unwrap_or_else(|| panic!("no row {what}"));
    let about = |computer: &Computer, text: &str| -> Vec<_> {
        computer.state.reactive_handler.get_audit_log(usize::MAX).into_iter().filter(|r| r.target_agent.contains(text) || r.reason.as_deref().unwrap_or("").contains(text)).collect()
    };
    let here = about(&two.desk, "Named-there");
    let offered = named(&here, "remote.request agent.move.offer");
    assert_eq!(offered.source_agent.as_deref(), Some("you"), "{offered:?}");
    let there = about(&two.annex, "Named-there");
    for what in ["agent.move.received", "agent.move.registered"] {
        assert_eq!(named(&there, what).source_agent.as_deref(), Some("a person at desk-named-there"), "{what}");
    }
    let step = named(&there, "remote.agent.move.offer (lan-verified)");
    assert!(step.reason.as_deref().unwrap_or("").contains("Named-there, asked by the person at the computer it comes from"), "{step:?}");
}

/// The agent that leads it now goes on with a move that this computer signs for: the question names that agent, as an agent.
#[tokio::test]
async fn a_move_that_an_agent_goes_on_with_is_asked_as_the_agents() {
    let two = two("Led-later").await;
    two.stops_before_the_answer().await;
    two.annex.a_minute_later();
    let lead = agent(&two.desk.state, "Led-later-lead");
    two.desk.state.mstore.agent_seat_set(&two.mover.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    let (state, slug) = (two.desk.state.clone(), two.mover.slug.clone());
    let (by, req) = (lead.clone(), MoveRequest { resume: true, ..request(Some(&slug), "annex") });
    let mut moving = tokio::spawn(async move { ask(&state, &by, req).await });
    let question = two.annex.asked("Led-later", &mut moving).await;
    assert_eq!(question.facts["asked_by"], format!("{} (agent)", lead.slug));
    two.annex.allows(question).await;
    two.arrived(moving).await;
}

/// No agent is called what this computer signs with: it would be given this computer's key as its own.
#[tokio::test]
async fn no_agent_can_have_the_name_this_computer_signs_with() {
    let (state, _keep) = seated_state();
    let sender = crate::backend::lan::swarm_broadcast::this_sender_id(&state.hostname);
    for name in [sender.clone(), sender.to_uppercase()] {
        assert!(crate::backend::reserved_names::check(&name).is_some(), "{name}");
    }
    assert_eq!(crate::backend::reserved_names::check("Swarmy"), None);
    let asked = send::call(&state, &sender, "annex", "app.version", json!({}), "a request in its name").await;
    assert!(asked.result.to_string().contains("no agent"), "{asked:?}");

    // One that is stored under it already, from whenever, signs nothing with the computer's key.
    let mut odd = test_agent_def(&uuid::Uuid::new_v4().to_string(), "Odd", "claude", "host", 1, "");
    odd.slug = sender.clone();
    if state.mstore.agent_def_insert(&mut odd).is_ok() {
        let asked = send::call(&state, &sender, "annex", "app.version", json!({}), "a request in its name").await;
        assert!(asked.result.to_string().contains("no agent"), "{asked:?}");
    }
}

/// The computer's key signs the steps of a move and nothing else.
#[test]
fn what_this_computer_signs_is_a_step_of_a_move() {
    use MoveStep::*;
    for step in [Preflight, Offer, Status, Chunk, Commit, Abort] {
        assert!(step.op().starts_with("agent.move."), "{step:?}");
    }
    assert_eq!(Moved.op(), "agent.moved");
}

// ---- a note ends its one move ----

fn of_this_computer(agent: &str) -> MoveSigner {
    MoveSigner::of_given_up(&Signed::Computer, agent)
}

/// What a leader offered is not this computer's to end, and an agent that arrived stays.
#[tokio::test]
async fn a_note_ends_no_move_of_another_signer_and_none_that_arrived() {
    let two = two("Noted-once").await;
    let lead = agent(&two.desk.state, "Noted-once-lead");
    two.desk.state.mstore.agent_lan_key_ensure(&lead.slug).unwrap();
    two.desk.state.mstore.agent_seat_set(&two.mover.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    let mut moving = two.moves(false);
    let question = two.annex.asked("Noted-once", &mut moving).await;
    let journal = read_journal(&two.mover.id).unwrap();
    assert_eq!(journal.signed, Some(Signed::Agent(lead.slug.clone())));

    let end = json!({ "move_id": journal.move_id });
    let other = of_this_computer("Noted-once").call(&two.desk.state, "annex", MoveStep::Abort, end.clone(), "a try").await;
    assert_eq!(other.refused_reason.as_deref(), Some("unknown_move"), "{other:?}");
    two.annex.allows(question).await;
    two.arrived(moving).await;

    let late = MoveSigner::Agent(lead.slug.clone()).call(&two.desk.state, "annex", MoveStep::Abort, end, "a try").await;
    assert_eq!(late.refused_reason.as_deref(), Some("wrong_state"), "{late:?}");
    assert!(two.annex.has(&two.mover.id).await);
}

// ---- who signs ----

/// A move from before this was kept was offered with the key of the agent that moves, which is not shown any more: it is not gone on with.
#[tokio::test]
async fn a_move_from_before_the_update_is_brought_back_and_not_resumed() {
    let two = two("Older-move").await;
    two.stops_before_the_answer().await;
    let mut journal = read_journal(&two.mover.id).unwrap();
    journal.signed = None;
    write_journal(&two.mover.id, &journal).unwrap();

    let resumed = two.moves(true).await.unwrap().unwrap_err();
    assert!(resumed.message.contains("bring Older-move back, then move it again"), "{}", resumed.message);
    let (status, answer) = two.brings_back(false).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(answer["error"].as_str().unwrap().contains("Look there first"), "{answer}");
    let (status, answer) = two.brings_back(true).await;
    assert_eq!((status, answer["brought_back"].as_bool()), (StatusCode::OK, Some(true)), "{answer}");
}

#[tokio::test]
async fn a_leader_signs_for_the_agent_it_leads_until_it_has_left_itself() {
    let (state, _keep) = seated_state();
    let (lead, worker) = (agent(&state, "Signs-lead"), agent(&state, "Signs-worker"));
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    let person = acting(&state, None, "move", Some(&worker.slug)).unwrap();
    assert_eq!(signer::signer(&state, &person, &worker), MoveSigner::Agent(lead.slug.clone()));
    crate::server::app_api::agent_handover::mark_moved(&state, &lead, "annex", "h").unwrap();
    assert_eq!(signer::signer(&state, &person, &worker).signed(), Signed::Computer);
}
