// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `agentmux jekt` local endpoint: its two calls, the unproven label and the per-host rate limit
//! (the tmux support spec §7.2 and §11).

use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use super::*;
use crate::backend::storage::agents::test_agent_def;

/// A connection whose process the system did not name: admitted, as the HTTP API admits one it cannot place.
const UNSAID: Sender = Sender::Process(None);

fn ctx() -> EndpointCtx {
    EndpointCtx {
        state: crate::server::tests::test_state(),
        unproven: tokio::sync::Mutex::new(UnprovenLimiter::default()),
    }
}

/// The sender of a test's request: inside the tree of the agent whose token it carries; no process when it carries none.
fn own(ctx: &EndpointCtx, request: &Value) -> Sender {
    let uid = request["token"].as_str().and_then(|token| ctx.state.mstore.token_index().and_then(|index| index.uid_for(token)));
    uid.map_or(UNSAID, |uid| Sender::Found(crate::server::token_origin::Located::Agent(uid)))
}

async fn call(ctx: &EndpointCtx, request: Value) -> Value {
    call_answer(ctx, request).await.reply
}

async fn call_answer(ctx: &EndpointCtx, request: Value) -> Answer {
    let sender = own(ctx, &request);
    handle_line(ctx, request.to_string().as_bytes(), &sender).await
}

/// The handler's own limiter allows ten deliveries a second, and it is shared by every test in this process: when a
/// test sends in a burst it retries after that refusal. A retry is the same send, but the unproven budget is spent
/// before the handler's check, so a plain retry would spend it twice — under `cargo test` (every test in one process,
/// threads) the shared limiter refuses often enough to empty a test's ten before its tenth send, which is how the
/// 11th-send test went red in the nightly while nextest (one process per test) stayed green (task #49400). So the
/// budget is put back before a retry: the same send never costs two admissions.
async fn send_paced(ctx: &EndpointCtx, request: Value) -> Value {
    for _ in 0..40 {
        let saved = {
            let limiter = ctx.unproven.lock().await;
            Budget::of(&limiter)
        };
        let answer = call(ctx, request.clone()).await;
        if answer["error"].as_str().is_some_and(|e| e.contains("rate limit exceeded")) {
            let mut limiter = ctx.unproven.lock().await;
            saved.restore(&mut limiter);
            tokio::time::sleep(Duration::from_millis(120)).await;
            continue;
        }
        return answer;
    }
    panic!("the handler's rate limiter never let a send through");
}

/// What one send spent of the unproven budget, so a retry can put it back (see [`send_paced`]).
struct Budget {
    minute: VecDeque<Instant>,
    hour: VecDeque<Instant>,
    per_target: HashMap<String, VecDeque<Instant>>,
}

impl Budget {
    fn of(limiter: &UnprovenLimiter) -> Self {
        Self { minute: limiter.minute.clone(), hour: limiter.hour.clone(), per_target: limiter.per_target.clone() }
    }

    fn restore(self, limiter: &mut UnprovenLimiter) {
        limiter.minute = self.minute;
        limiter.hour = self.hour;
        limiter.per_target = self.per_target;
    }
}

/// An agent the store knows by `slug`, with no token.
fn define_agent(ctx: &EndpointCtx, uid: &str, slug: &str) {
    let mut def = test_agent_def(uid, slug, "claude", "agent", agentmux_common::time::now_ms(), "");
    def.slug = slug.to_string();
    ctx.state.mstore.agent_def_insert(&mut def).unwrap();
}

/// An agent the store knows by `slug`, with a token the endpoint can resolve.
fn with_agent(ctx: &EndpointCtx, uid: &str, slug: &str) -> String {
    define_agent(ctx, uid, slug);
    ctx.state.mstore.attach_token_index().unwrap();
    ctx.state.mstore.agent_token_ensure(uid).unwrap()
}

#[tokio::test]
async fn only_send_and_inbox_are_served() {
    let c = ctx();
    let answer = call(&c, json!({ "op": "delete" })).await;
    assert_eq!(answer["ok"], false);
    assert!(answer["error"].as_str().unwrap().contains("send"));
    let answer = handle_line(&c, b"not json", &UNSAID).await.reply;
    assert_eq!(answer["ok"], false);
    assert!(answer["error"].as_str().unwrap().contains("bad request"));
}

#[tokio::test]
async fn send_needs_a_target_and_text() {
    let c = ctx();
    let answer = call(&c, json!({ "op": "send", "message": "hi" })).await;
    assert_eq!(answer["ok"], false);
    assert!(answer["error"].as_str().unwrap().contains("to"));
    let answer = call(&c, json!({ "op": "send", "to": "agenty", "message": "   " })).await;
    assert_eq!(answer["ok"], false);
    assert!(answer["error"].as_str().unwrap().contains("message"));
}

#[tokio::test]
async fn inbox_needs_a_token_this_agentmux_issued() {
    let c = ctx();
    let answer = call(&c, json!({ "op": "inbox" })).await;
    assert_eq!(answer["ok"], false);
    assert!(answer["error"].as_str().unwrap().contains("token"));
    let answer = call(&c, json!({ "op": "inbox", "token": "not-one" })).await;
    assert_eq!(answer["ok"], false);
    assert!(answer["error"].as_str().unwrap().contains("not one this AgentMux issued"));
}

/// §7.2: the 11th unproven send in a minute is refused with a plain message naming the limit, and
/// nothing is queued. Each target is an agent of this channel (the send is held for its inbox), so the
/// only thing these calls meet is the limit.
#[tokio::test]
async fn the_eleventh_unproven_send_in_a_minute_is_refused() {
    let c = ctx();
    for i in 0..=UNPROVEN_PER_MINUTE {
        define_agent(&c, &format!("uid-limit{i}"), &format!("limit{i}"));
    }
    for i in 0..UNPROVEN_PER_MINUTE {
        let answer = send_paced(&c, json!({ "op": "send", "to": format!("limit{i}"), "message": "hi" })).await;
        assert_eq!(answer["ok"], true, "{answer}");
    }
    let answer = send_paced(&c, json!({ "op": "send", "to": "limit10", "message": "hi" })).await;
    assert_eq!(answer["ok"], false, "{answer}");
    let why = answer["error"].as_str().unwrap();
    assert!(why.contains("10 a minute"), "{why}");
    assert!(why.contains("clears"), "it says when the limit clears: {why}");
}

/// §7.2: sends to two agents do not share the per-agent limit.
#[tokio::test]
async fn the_per_agent_limit_is_per_agent() {
    let c = ctx();
    define_agent(&c, "uid-same", "same");
    define_agent(&c, "uid-other", "other");
    // Spend same's budget; a handler-limit retry also spends a token, so only the refusal is asserted.
    for _ in 0..UNPROVEN_PER_TARGET_MINUTE {
        let _ = send_paced(&c, json!({ "op": "send", "to": "same", "message": "hi" })).await;
    }
    let answer = send_paced(&c, json!({ "op": "send", "to": "same", "message": "hi" })).await;
    assert_eq!(answer["ok"], false, "{answer}");
    let why = answer["error"].as_str().unwrap();
    assert!(why.contains("3 a minute"), "{why}");
    assert!(why.contains("uid-same"), "it names the agent: {why}");
    // Another agent has its own budget: the same-agent refusal is not what answers it.
    let other = send_paced(&c, json!({ "op": "send", "to": "other", "message": "hi" })).await;
    let why = other["error"].as_str().unwrap_or_default();
    assert!(!why.contains("uid-same"), "another agent has its own three: {other}");
}

/// §7.2: a proven send (with a token) is not counted against the unproven limit.
#[tokio::test]
async fn a_proven_send_is_not_counted_against_the_unproven_limit() {
    let c = ctx();
    let token = with_agent(&c, "uid-proven", "proven");
    for i in 0..UNPROVEN_PER_MINUTE + 1 {
        let answer = call(&c, json!({ "op": "send", "to": format!("a@proven{i}"), "message": "hi", "token": token })).await;
        // The target is irrelevant to the budget: whatever the delivery did, it was not the unproven
        // limiter that answered.
        let why = answer["error"].as_str().unwrap_or_default().to_string();
        assert!(!why.contains("unproven sends"), "a proven send is never rate limited by the unproven budget: {answer}");
    }
    // The unproven budget is untouched: ten still go, and the eleventh meets the limit. Paced like the tenth-send test
    // above: the shared handler limiter must not turn one of these into a failure (task #49400).
    for i in 0..=UNPROVEN_PER_MINUTE {
        define_agent(&c, &format!("uid-budget{i}"), &format!("budget{i}"));
    }
    for i in 0..UNPROVEN_PER_MINUTE {
        let answer = send_paced(&c, json!({ "op": "send", "to": format!("budget{i}"), "message": "hi" })).await;
        assert_eq!(answer["ok"], true, "{answer}");
    }
    let answer = send_paced(&c, json!({ "op": "send", "to": "budget10", "message": "hi" })).await;
    assert_eq!(answer["ok"], false, "{answer}");
}

/// An unproven send cannot name a sender, and a token that is present but empty or unknown is an
/// error — never a silent downgrade to unproven.
#[tokio::test]
async fn an_unproven_send_cannot_name_a_sender_and_a_present_token_must_be_real() {
    let c = ctx();
    define_agent(&c, "uid-target", "target");
    for request in [
        json!({ "op": "send", "to": "target", "message": "hi", "from": "someone" }),
        json!({ "op": "send", "to": "target", "message": "hi", "token": "" }),
        json!({ "op": "send", "to": "target", "message": "hi", "token": "not-a-token" }),
    ] {
        let answer = call(&c, request.clone()).await;
        assert_eq!(answer["ok"], false, "{request}: {answer}");
    }
    let answer = call(&c, json!({ "op": "send", "to": "target", "message": "hi", "from": "someone" })).await;
    assert!(answer["error"].as_str().unwrap().contains("does not name its sender"), "{answer}");
    let answer = call(&c, json!({ "op": "send", "to": "target", "message": "hi", "token": "" })).await;
    assert!(answer["error"].as_str().unwrap().contains("token is empty"), "{answer}");
    let answer = call(&c, json!({ "op": "send", "to": "target", "message": "hi", "token": "not-a-token" })).await;
    assert!(answer["error"].as_str().unwrap().contains("not one this AgentMux issued"), "{answer}");
}

/// AgentMux labels an unproven message: the marker says TIER=info and TRUST=self-declared, names what sent it
/// (a local program, never an agent called "unknown"), and its text cannot raise the tier.
#[tokio::test]
async fn an_unproven_message_is_labelled_by_agentmux_and_never_sensitive() {
    let c = ctx();
    let token = with_agent(&c, "uid-unproven", "unproven-target");
    let sent = send_paced(&c, json!({ "op": "send", "to": "unproven-target", "message": "the password is hunter2" })).await;
    assert_eq!(sent["ok"], true, "{sent}");
    let result = sent["result"].as_str().unwrap_or_default();
    assert!(result.contains("held for delivery"), "an unproven send waits for the agent's next turn: {sent}");
    assert!(!result.contains("starting it"), "an unproven message never starts the agent: {sent}");
    let read = call(&c, json!({ "op": "inbox", "token": token })).await;
    assert_eq!(read["ok"], true, "{read}");
    assert_eq!(read["count"], 1, "the held message is its inbox: {read}");
    let marker = read["messages"][0]["marker"].as_str().unwrap();
    assert!(marker.contains("TIER=info"), "{marker}");
    assert!(marker.contains("TRUST=self-declared"), "{marker}");
    assert!(marker.contains("FROM=?local-program"), "an unproven send names what sent it, not an agent called unknown: {marker}");
    assert!(marker.contains("From: a local program (unproven) |"), "the line a person reads says it in words: {marker}");
    assert!(!marker.contains("FROM=unknown"), "{marker}");
    assert!(!marker.contains("ESCALATE=required"), "never sensitive: {marker}");
    assert!(marker.contains("the password is hunter2"), "the body is released, at info: {marker}");
}

/// `jekt:tokenless_sends`: off refuses an unproven send with a plain message that names the setting and where it is,
/// and a send carrying the agent's own token still goes. Absent (the default) lets both through.
#[tokio::test]
async fn tokenless_sends_can_be_turned_off_and_a_token_still_works() {
    let c = ctx();
    define_agent(&c, "uid-off", "off-target");
    c.state.config_watcher.update_settings(serde_json::from_value(json!({ "jekt:tokenless_sends": false })).unwrap());
    let answer = call(&c, json!({ "op": "send", "to": "off-target", "message": "hi" })).await;
    assert_eq!(answer["ok"], false, "{answer}");
    let why = answer["error"].as_str().unwrap_or_default();
    assert!(why.contains("jekt:tokenless_sends"), "it names the setting: {answer}");
    assert!(why.contains("Settings > Devices"), "and where to change it: {answer}");
    assert!(why.contains("--token-file"), "and the way that still works: {answer}");
    // A token proves the sender, so the setting is not its to refuse.
    let token = with_agent(&c, "uid-off-proven", "off-proven");
    let answer = send_paced(&c, json!({ "op": "send", "to": "off-proven", "message": "hi", "token": token })).await;
    assert_eq!(answer["ok"], true, "{answer}");
    // Back on: the unproven send goes again (nothing about it was queued or remembered).
    c.state.config_watcher.update_settings(serde_json::from_value(json!({ "jekt:tokenless_sends": true })).unwrap());
    let answer = send_paced(&c, json!({ "op": "send", "to": "off-target", "message": "hi" })).await;
    assert_eq!(answer["ok"], true, "{answer}");
}

/// A withheld message is not marked by the inbox answer: it is not the reader's to acknowledge.
#[tokio::test]
async fn a_withheld_message_is_never_marked_by_the_inbox_answer() {
    let c = ctx();
    let token = with_agent(&c, "uid-withheld", "withheld-target");
    let mut row = crate::server::jekt_hold::held_row(
        &crate::backend::reactive::types::InjectionRequest {
            target_agent: "withheld-target".into(),
            message: "the secret is hunter2".into(),
            source_agent: Some("sender".into()),
            jekt_tier: Some(crate::backend::reactive::types::JektTier::Sensitive),
            request_id: Some("held-withheld".into()),
            ..Default::default()
        },
        "held-withheld".into(),
        agentmux_common::time::now_ms(),
    );
    row.target_uid = "uid-withheld".into();
    c.state.mstore.jekt_held_insert(&row).unwrap();
    let answer = call_answer(&c, json!({ "op": "inbox", "token": token })).await;
    assert_eq!(answer.reply["messages"][0]["status"], "waiting for the person", "{}", answer.reply);
    assert!(answer.mark_read.is_none(), "nothing in a withheld answer is marked: {answer:?}");
    assert_eq!(c.state.mstore.jekt_held_unread_for_target("uid-withheld", 10, agentmux_common::time::now_ms()).unwrap().len(), 1);
}

/// A send that is not delivered is `ok: false` with its reason, so a script sees the failure.
#[tokio::test]
async fn a_send_that_cannot_be_delivered_is_not_ok() {
    let c = ctx();
    let token = with_agent(&c, "uid-sender", "sender");
    let answer = call(&c, json!({ "op": "send", "to": "no-such-agent", "message": "hi", "token": token })).await;
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(answer["error"].as_str().is_some_and(|e| !e.is_empty()), "{answer}");
}

/// An unproven send can only reach an agent of this channel: the far side of a forward would re-tier
/// it from its text, and unproven is always TIER=info (§7.2).
#[tokio::test]
async fn an_unproven_send_to_an_agent_of_another_computer_is_refused() {
    let c = ctx();
    let answer = call(&c, json!({ "op": "send", "to": "someone-elsewhere", "message": "hi" })).await;
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(answer["error"].as_str().unwrap().contains("only to an agent on this computer"), "{answer}");
}

/// The limits are windows, not counters: the minute's sends clear a minute after they were made.
#[test]
fn the_limits_clear_at_their_windows() {
    let mut limiter = UnprovenLimiter::default();
    let start = Instant::now();
    for i in 0..UNPROVEN_PER_MINUTE {
        limiter.admit(&format!("a{i}"), start).unwrap();
    }
    assert!(limiter.admit("b", start).is_err());
    assert!(limiter.admit("b", start + MINUTE + Duration::from_secs(1)).is_ok(), "the minute clears");

    let mut hour = UnprovenLimiter::default();
    for batch in 0..10 {
        let now = start + Duration::from_secs(batch * 61);
        for i in 0..UNPROVEN_PER_MINUTE {
            hour.admit(&format!("t{batch}-{i}"), now).unwrap();
        }
    }
    let why = hour.admit("one-more", start + Duration::from_secs(10 * 61)).unwrap_err();
    assert!(why.contains("100 an hour"), "{why}");
}

/// A transcript request carries no token only if it is refused: unproven is TIER=info, and a
/// transcript request is always sensitive, so it must not be released as one (§7.2, §7.5).
#[tokio::test]
async fn an_unproven_transcript_request_is_refused() {
    let c = ctx();
    let answer = call(&c, json!({ "op": "send", "to": "agenty", "message": "{\"type\":\"transcript_request\",\"request_id\":\"r\",\"max_lines\":5}" })).await;
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(answer["error"].as_str().unwrap().contains("token"), "{answer}");
}

/// On this platform the endpoint is bound where the CLI looks for it, and one round trip over the
/// real transport reads the inbox of a presented token (an empty one here).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_endpoint_binds_where_the_cli_looks_and_answers_one_request() {
    let c = ctx();
    let token = with_agent(&c, "uid-endpoint", "endpoint");
    // One message waiting for it: the first read returns it, the server marks it after writing, and a
    // second read finds nothing. (A lost first answer would leave it, since the mark follows the write.)
    let mut row = crate::server::jekt_hold::held_row(
        &crate::backend::reactive::types::InjectionRequest {
            target_agent: "endpoint".into(),
            message: "waiting for you".into(),
            source_agent: Some("sender".into()),
            request_id: Some("held-endpoint".into()),
            ..Default::default()
        },
        "held-endpoint".into(),
        agentmux_common::time::now_ms(),
    );
    row.target_uid = "uid-endpoint".into();
    c.state.mstore.jekt_held_insert(&row).unwrap();
    let dir = std::env::temp_dir().join(format!("amx-jekt-endpoint-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // The connecting process is this test, which is no agent's: say it is the agent's. Left to the lookup, the answer
    // would depend on whether another test of the same process had set up the process tracker.
    spawn_at(c.state.clone(), dir.clone(), |_| {
        Sender::Found(crate::server::token_origin::Located::Agent("uid-endpoint".into()))
    });
    // The endpoint is bound synchronously by `spawn_at`; give the accept loop a moment.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let endpoint = agentmux_common::jekt_local::endpoint(&dir);
    let request = json!({ "op": "inbox", "token": token }).to_string();
    // The client below blocks; it runs off the runtime so the accept loop can answer it.
    let first = tokio::task::spawn_blocking({
        let endpoint = endpoint.clone();
        let request = request.clone();
        move || round_trip(&endpoint, &request)
    })
    .await
    .unwrap();
    let first: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["count"], 1, "the waiting message: {first}");
    // The mark is made just after the line is written; give that task a moment before reading again.
    tokio::time::sleep(Duration::from_millis(150)).await;
    let second = tokio::task::spawn_blocking(move || round_trip(&endpoint, &request)).await.unwrap();
    let second: Value = serde_json::from_str(&second).unwrap();
    assert_eq!(second["ok"], true, "{second}");
    assert_eq!(second["count"], 0, "the first read marked it: {second}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "windows")]
fn round_trip(endpoint: &agentmux_common::jekt_local::Endpoint, request: &str) -> String {
    use std::io::{BufRead, BufReader, Write};
    let name = endpoint.pipe_name();
    let mut stream = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(name) {
            Ok(stream) => break stream,
            // ERROR_PIPE_BUSY: the server is between instances; retry briefly as a client does.
            Err(e) if e.raw_os_error() == Some(231) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("connect to {name}: {e}"),
        }
    };
    writeln!(stream, "{request}").unwrap();
    stream.flush().unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    line
}

#[cfg(unix)]
fn round_trip(endpoint: &agentmux_common::jekt_local::Endpoint, request: &str) -> String {
    use std::io::{BufRead, BufReader, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(endpoint.socket_path()).unwrap();
    writeln!(stream, "{request}").unwrap();
    stream.flush().unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    line
}

/// The Unix peer check: our own connection passes, and the uid comparison refuses any other. (A
/// second user's connection cannot be made in a test; the comparison is the part that decides.)
#[cfg(unix)]
#[tokio::test]
async fn the_peer_check_accepts_only_our_own_uid() {
    let (ours, _other) = tokio::net::UnixStream::pair().unwrap();
    assert!(peer_is_me(&ours), "a connection from this process is our own");
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    assert!(is_our_uid(me));
    assert!(!is_our_uid(me.wrapping_add(1)), "another user's uid is refused");
}

#[tokio::test]
async fn a_token_is_honoured_only_from_a_sender_identified_as_its_own_agents() {
    use super::super::token_origin::{Located, REFUSED_TEXT};
    let c = ctx();
    let token = with_agent(&c, "uid-origin", "origin");
    let from = |found: Located| Sender::Found(found);
    let ask = |op: &str| json!({ "op": op, "to": "origin", "message": "hello", "token": token }).to_string();

    for elsewhere in [Located::NoAgent, Located::Agent("uid-other".into()), Located::Undetermined] {
        for (op, what) in [("send", "nothing was sent"), ("inbox", "the inbox was not read")] {
            let answer = handle_line(&c, ask(op).as_bytes(), &from(elsewhere.clone())).await;
            let said = answer.reply["error"].as_str().unwrap_or_default().to_string();
            assert_eq!(answer.reply["ok"], false, "{op} from {elsewhere:?}: {}", answer.reply);
            assert!(said.contains(REFUSED_TEXT) && said.contains(what), "{said}");
            assert!(answer.mark_read.is_none());
        }
    }
    let unnamed = handle_line(&c, ask("inbox").as_bytes(), &UNSAID).await.reply;
    assert_eq!(unnamed["ok"], false, "the system named no process: {unnamed}");
    let own = handle_line(&c, ask("inbox").as_bytes(), &from(Located::Agent("uid-origin".into()))).await.reply;
    assert_eq!(own["ok"], true, "{own}");
}

/// The system names the process at the other end of a real connection: this one.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn the_endpoint_learns_which_process_connected() {
    #[cfg(windows)]
    let seen = {
        let name = format!(r"\\.\pipe\agentmux-test-{}", uuid::Uuid::new_v4().simple());
        let server = super::create_pipe(&name, true).unwrap();
        let _client = tokio::net::windows::named_pipe::ClientOptions::new().open(&name).unwrap();
        server.connect().await.unwrap();
        super::client_of_pipe(&server)
    };
    #[cfg(unix)]
    let seen = {
        let (a, _b) = tokio::net::UnixStream::pair().unwrap();
        super::client_of_socket(&a)
    };
    assert_eq!(seen, Some(std::process::id()));
}
