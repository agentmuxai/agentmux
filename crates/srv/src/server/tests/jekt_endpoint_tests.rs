// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `agentmux jekt` local endpoint: its two calls, the unproven label and the per-host rate limit
//! (the tmux support spec §7.2 and §11).

use super::*;
use crate::backend::storage::agents::test_agent_def;

fn ctx() -> EndpointCtx {
    EndpointCtx {
        state: crate::server::tests::test_state(),
        unproven: tokio::sync::Mutex::new(UnprovenLimiter::default()),
    }
}

async fn call(ctx: &EndpointCtx, request: Value) -> Value {
    handle_line(ctx, request.to_string().as_bytes()).await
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
    let answer = handle_line(&c, b"not json").await;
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
        let answer = call(&c, json!({ "op": "send", "to": format!("limit{i}"), "message": "hi" })).await;
        assert_eq!(answer["ok"], true, "{answer}");
    }
    let answer = call(&c, json!({ "op": "send", "to": "limit10", "message": "hi" })).await;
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
    for _ in 0..UNPROVEN_PER_TARGET_MINUTE {
        let answer = call(&c, json!({ "op": "send", "to": "same", "message": "hi" })).await;
        assert_eq!(answer["ok"], true, "{answer}");
    }
    let answer = call(&c, json!({ "op": "send", "to": "same", "message": "hi" })).await;
    assert_eq!(answer["ok"], false, "{answer}");
    let why = answer["error"].as_str().unwrap();
    assert!(why.contains("3 a minute"), "{why}");
    assert!(why.contains("same"), "it names the agent: {why}");
    for _ in 0..UNPROVEN_PER_TARGET_MINUTE {
        let answer = call(&c, json!({ "op": "send", "to": "other", "message": "hi" })).await;
        assert_eq!(answer["ok"], true, "another agent has its own three: {answer}");
    }
}

/// §7.2: a proven send (with a token) is not counted against the unproven limit.
#[tokio::test]
async fn a_proven_send_is_not_counted_against_the_unproven_limit() {
    let c = ctx();
    let token = with_agent(&c, "uid-proven", "proven");
    for i in 0..UNPROVEN_PER_MINUTE + 1 {
        let answer = call(&c, json!({ "op": "send", "to": format!("a@proven{i}"), "message": "hi", "token": token })).await;
        assert_eq!(answer["ok"], true, "a proven send is never rate limited: {answer}");
    }
    // The unproven budget is untouched: ten still go, and the eleventh meets the limit.
    for i in 0..=UNPROVEN_PER_MINUTE {
        define_agent(&c, &format!("uid-budget{i}"), &format!("budget{i}"));
    }
    for i in 0..UNPROVEN_PER_MINUTE {
        let answer = call(&c, json!({ "op": "send", "to": format!("budget{i}"), "message": "hi" })).await;
        assert_eq!(answer["ok"], true, "{answer}");
    }
    let answer = call(&c, json!({ "op": "send", "to": "budget10", "message": "hi" })).await;
    assert_eq!(answer["ok"], false, "{answer}");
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
    let dir = std::env::temp_dir().join(format!("amx-jekt-endpoint-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    spawn_at(c.state.clone(), dir.clone());
    // The endpoint is bound synchronously by `spawn_at`; give the accept loop a moment.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let endpoint = agentmux_common::jekt_local::endpoint(&dir);
    let request = json!({ "op": "inbox", "token": token }).to_string();
    // The client below blocks; it runs off the runtime so the accept loop can answer it.
    let answer = tokio::task::spawn_blocking(move || round_trip(&endpoint, &request)).await.unwrap();
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["count"], 0, "nothing waiting");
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
