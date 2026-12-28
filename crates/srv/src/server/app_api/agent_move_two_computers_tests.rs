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

async fn two(name: &str) -> Two {
    let (desk, annex) = (computer("desk").await, computer("annex").await);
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
    assert_eq!(request.facts["from"], "desk");
    assert_eq!(request.facts["asked_by"], "a person at the source computer (person)");
    two.annex.allows(request).await;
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
}
