// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use agentmux_common::AUTH_KEY_HEADER;
use axum::http::{HeaderMap, Request};
use tower::ServiceExt;

use super::*;
use crate::server::local_session::Proof;
use crate::server::local_proof::{self, Client, HelloReply};
use crate::server::route_table::declared;
use crate::server::routes::build_router;
use crate::server::tests::test_state;

const HOST: &str = "127.0.0.1:7777";
const KEY: &str = "test-secret-key";
const COOKIE: &str = "amx-s-7777";

/// The store is the running server's, shared by every test of this file; a logout ends every session in it.
/// A test that signs a browser in and then relies on it holds this for its whole length.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The shape every test shares (a process-wide one-time setting, like the running server's).
fn ensure_shape() -> &'static Shape {
    let _ = SHAPE.set(Shape::new(7777, Some("http://127.0.0.1:8080")));
    SHAPE.get().unwrap()
}

fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.insert(axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap());
    }
    h
}

fn request(method: Method, uri: &str, hs: &[(&str, &str)], body: &str) -> Request<Body> {
    let mut b = Request::builder().method(method).uri(uri).header("content-type", "application/json");
    for (k, v) in hs {
        b = b.header(*k, *v);
    }
    b.body(Body::from(body.to_string())).unwrap()
}

async fn call(router: &Router, req: Request<Body>) -> (u16, HeaderMap, String) {
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status().as_u16();
    let hs = resp.headers().clone();
    let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    (status, hs, String::from_utf8_lossy(&body).into_owned())
}

fn field(body: &str, name: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(body).unwrap()[name].clone() {
        serde_json::Value::String(s) => s,
        other => other.to_string(),
    }
}

/// `open`'s end of a channel, begun through the router the way `open` begins it.
struct Open {
    client: Client,
}

impl Open {
    async fn connect(router: &Router) -> Open {
        let nonce = local_proof::new_nonce();
        let hello = request(Method::POST, "/auth/hello", &[("host", HOST)], &format!(r#"{{"nonce":"{nonce}"}}"#));
        let (status, _, body) = call(router, hello).await;
        assert_eq!(status, 200, "{body}");
        let reply = HelloReply { channel: field(&body, "channel"), nonce: field(&body, "nonce"), declared: field(&body, "declared"), proof: field(&body, "proof") };
        Open { client: Client::accept(KEY.as_bytes(), &nonce, HOST, reply).expect("srv proves it holds the key at its own address") }
    }

    /// A command signed on this channel.
    fn command(&mut self, path: &str, body: &str) -> (Request<Body>, u64) {
        let signed = self.client.sign("POST", path, body.as_bytes());
        let req = request(
            Method::POST,
            path,
            &[("host", HOST), (local_proof::CHANNEL_HEADER, &signed.channel), (local_proof::SEQ_HEADER, &signed.seq.to_string()), (local_proof::PROOF_HEADER, &signed.proof)],
            body,
        );
        (req, signed.seq)
    }

    /// Send a command and read the answer, which must carry the channel's proof; returns the body.
    async fn ask(&mut self, router: &Router, path: &str, body: &str) -> String {
        // The person's accept is taken only from a process found outside every agent's tree: the lookup finds that here.
        if path == "/auth/confirm" && body.contains(r#""accept":true"#) {
            return self.ask_from(router, path, body, ConfirmHow::Outside(Proof::Terminal)).await;
        }
        self.ask_raw(router, path, body).await
    }

    /// [`Self::ask`] with no peer address and no process lookup: the request as a bare connection carries it.
    async fn ask_raw(&mut self, router: &Router, path: &str, body: &str) -> String {
        let (req, seq) = self.command(path, body);
        let (status, hs, answer) = call(router, req).await;
        assert_eq!(status, 200, "{path}: {answer}");
        let proof = hs.get(local_proof::PROOF_HEADER).expect("the answer carries a proof").to_str().unwrap();
        assert!(self.client.answer_ok(seq, status, answer.as_bytes(), proof), "{path}: the answer's proof");
        assert!(!self.client.answer_ok(seq, status, format!("{answer} ").as_bytes(), proof), "{path}: a changed answer");
        answer
    }

    /// [`Self::ask`] for a request that arrives from `peer`, with `how` as what the process lookup finds.
    async fn ask_from(&mut self, router: &Router, path: &str, body: &str, how: ConfirmHow) -> String {
        crate::server::confirm_peer::hook::set(how);
        let (mut req, seq) = self.command(path, body);
        let (peer, local) = ("127.0.0.1:50123".parse().unwrap(), HOST.parse().unwrap());
        req.extensions_mut().insert(ConnectInfo(crate::server::confirm_peer::Conn { id: 0, peer, local: Some(local) }));
        let (status, hs, answer) = call(router, req).await;
        assert_eq!(status, 200, "{path}: {answer}");
        let proof = hs.get(local_proof::PROOF_HEADER).expect("the answer carries a proof").to_str().unwrap();
        assert!(self.client.answer_ok(seq, status, answer.as_bytes(), proof), "{path}: the answer's proof");
        answer
    }
}

fn from_page(path: &str, body: &str) -> Request<Body> {
    request(Method::POST, path, &[("host", HOST), ("sec-fetch-site", "same-origin")], body)
}

// ---- Who may ask ----

#[test]
fn only_the_one_host_name_and_the_declared_origin_are_accepted() {
    let shape = ensure_shape();
    let ok = |hs: &[(&str, &str)], kind| check_shape(shape, &headers(hs), kind);
    assert_eq!(ok(&[("host", HOST)], Kind::Client), Ok(()));
    assert_eq!(ok(&[("host", "127.0.0.1:8080")], Kind::Client), Ok(()), "the declared origin's host");
    for bad in ["localhost:7777", "127.0.0.1:7778", "127.0.0.1", "127.0.0.1:7777.evil.test", "[::1]:7777", "evil.test"] {
        assert_eq!(ok(&[("host", bad)], Kind::Any), Err(Reason::Host), "{bad}");
    }
    assert_eq!(check_shape(shape, &HeaderMap::new(), Kind::Any), Err(Reason::Host), "no Host at all");
    // Origin, where sent, is exactly an allowed one.
    assert_eq!(ok(&[("host", HOST), ("origin", "http://127.0.0.1:7777")], Kind::Any), Ok(()));
    for bad in ["http://localhost:7777", "http://127.0.0.1:7778", "null", "https://127.0.0.1:7777", "http://127.0.0.1:7777/"] {
        assert_eq!(ok(&[("host", HOST), ("origin", bad)], Kind::Any), Err(Reason::Origin), "{bad}");
    }
}

#[test]
fn a_command_sends_no_browser_headers_and_the_page_sends_same_origin() {
    let shape = ensure_shape();
    let with = |site: Option<&str>, kind| {
        let mut hs = vec![("host", HOST)];
        hs.extend(site.map(|s| ("sec-fetch-site", s)));
        check_shape(shape, &headers(&hs), kind)
    };
    assert_eq!(with(None, Kind::Client), Ok(()));
    for site in ["same-origin", "none", "cross-site", "same-site"] {
        assert_eq!(with(Some(site), Kind::Client), Err(Reason::FetchSite), "a command carrying {site}");
    }
    assert_eq!(with(Some("same-origin"), Kind::Browser), Ok(()));
    for site in [None, Some("none"), Some("cross-site"), Some("same-site")] {
        assert_eq!(with(site, Kind::Browser), Err(Reason::FetchSite), "a post from {site:?}");
    }
    assert_eq!(with(Some("none"), Kind::Any), Ok(()), "the page itself opens from outside as `none`");
}

/// Every kind of failure of a sign-in route gives the same answer.
#[tokio::test]
async fn every_failure_gives_the_same_answer() {
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    let signed = |open: &mut Open, path: &str, extra: &[(&str, &str)]| {
        let s = open.client.sign("POST", path, b"{}");
        let mut hs = vec![(local_proof::CHANNEL_HEADER.to_string(), s.channel), (local_proof::SEQ_HEADER.to_string(), s.seq.to_string()), (local_proof::PROOF_HEADER.to_string(), s.proof)];
        hs.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let hs: Vec<(&str, &str)> = hs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        request(Method::POST, path, &hs, "{}")
    };
    let evil_origin = [("host", HOST), ("origin", "http://evil.test"), ("sec-fetch-site", "same-origin")];
    let cases: Vec<(&str, Request<Body>)> = vec![
        ("code, the key itself", request(Method::POST, "/auth/code", &[("host", HOST), (AUTH_KEY_HEADER, KEY)], "{}")),
        ("code, no proof", request(Method::POST, "/auth/code", &[("host", HOST)], "{}")),
        ("code, unknown channel", request(Method::POST, "/auth/code", &[("host", HOST), (local_proof::CHANNEL_HEADER, &"a".repeat(64)), (local_proof::SEQ_HEADER, "1"), (local_proof::PROOF_HEADER, &"0".repeat(64))], "{}")),
        ("code, wrong proof", request(Method::POST, "/auth/code", &[("host", HOST), (local_proof::CHANNEL_HEADER, &open.client.sign("POST", "/auth/code", b"{}").channel), (local_proof::SEQ_HEADER, "9"), (local_proof::PROOF_HEADER, &"0".repeat(64))], "{}")),
        ("code, other host", signed(&mut open, "/auth/code", &[("host", "localhost:7777")])),
        ("code, origin", signed(&mut open, "/auth/code", &[("host", HOST), ("origin", "http://evil.test")])),
        ("code, browser header", signed(&mut open, "/auth/code", &[("host", HOST), ("sec-fetch-site", "same-origin")])),
        ("hello, other host", request(Method::POST, "/auth/hello", &[("host", "localhost:7777")], &format!(r#"{{"nonce":"{}"}}"#, local_proof::new_nonce()))),
        ("hello, not a nonce", request(Method::POST, "/auth/hello", &[("host", HOST)], r#"{"nonce":"abc"}"#)),
        ("hello, not json", request(Method::POST, "/auth/hello", &[("host", HOST)], "nope")),
        ("enter, wrong code", from_page("/auth/enter", r#"{"code":"nope"}"#)),
        ("enter, not json", from_page("/auth/enter", "nope")),
        ("enter, other host", request(Method::POST, "/auth/enter", &[("host", "evil.test"), ("sec-fetch-site", "same-origin")], r#"{"code":"x"}"#)),
        ("enter, origin", request(Method::POST, "/auth/enter", &evil_origin, r#"{"code":"x"}"#)),
        ("enter, cross-site", request(Method::POST, "/auth/enter", &[("host", HOST), ("sec-fetch-site", "cross-site")], r#"{"code":"x"}"#)),
        ("enter, no fetch metadata", request(Method::POST, "/auth/enter", &[("host", HOST)], r#"{"code":"x"}"#)),
        ("wait, unknown handle", from_page("/auth/wait", r#"{"handle":"nope"}"#)),
    ];
    let mut answers = Vec::new();
    for (name, req) in cases {
        let (status, hs, body) = call(&router, req).await;
        // The CORS layer varies by the request's Origin; everything srv's sign-in sets must match.
        let mut ours: Vec<String> = hs
            .iter()
            .filter(|(k, _)| !k.as_str().starts_with("access-control-") && k.as_str() != "vary")
            .map(|(k, v)| format!("{k}: {}", v.to_str().unwrap()))
            .collect();
        ours.sort();
        answers.push((name, status, ours, body));
    }
    let (first_name, first_status, first_headers, first_body) = answers[0].clone();
    assert_eq!((first_status, first_body.as_str()), (403, "not accepted"), "{first_name}");
    for (name, status, hs, body) in &answers[1..] {
        assert_eq!((status, hs, body), (&first_status, &first_headers, &first_body), "{name} differs from {first_name}");
    }
    assert!(first_headers.iter().any(|h| h == "cache-control: no-store"), "{first_headers:?}");
}

#[tokio::test(start_paused = true)]
async fn a_refusal_waits_a_fixed_quarter_second_whatever_was_wrong() {
    ensure_shape();
    for reason in [Reason::Code, Reason::Host, Reason::Origin, Reason::FetchSite, Reason::Proof] {
        let before = tokio::time::Instant::now();
        let r = refuse("/auth/test", reason).await;
        assert_eq!(r.status().as_u16(), 403);
        assert_eq!(tokio::time::Instant::now() - before, FAILURE_DELAY, "{reason:?}");
    }
}

// ---- The whole sign-in, through the router ----

#[tokio::test]
async fn a_browser_signs_in_with_a_code_the_person_confirms_and_only_then_reaches_the_api() {
    let _only = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let probe = |hs: Vec<(&str, String)>| {
        let hs: Vec<(&str, &str)> = hs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        request(Method::GET, "/agentmux/work/boards", &hs, "")
    };

    // `open` mints a code on a channel srv proved itself on.
    let mut open = Open::connect(&router).await;
    let body = open.ask(&router, "/auth/code", "{}").await;
    let code = field(&body, "code");
    assert_eq!(code.len(), 64);
    let pending_body = format!(r#"{{"code":"{code}"}}"#);
    assert_eq!(field(&open.ask(&router, "/auth/pending", &pending_body).await, "state"), "unused");

    // The browser enters it and holds a pending session with a phrase.
    let (status, _, body) = call(&router, from_page("/auth/enter", &format!(r#"{{"code":"{code}"}}"#))).await;
    assert_eq!(status, 200);
    let (handle, phrase) = (field(&body, "handle"), field(&body, "phrase"));
    let body = open.ask(&router, "/auth/pending", &pending_body).await;
    assert_eq!((field(&body, "state"), field(&body, "phrase")), ("entered".to_string(), phrase.clone()));

    // A second entry of the same code is refused.
    assert_eq!(call(&router, from_page("/auth/enter", &format!(r#"{{"code":"{code}"}}"#))).await.0, 403);

    // The pending session reaches nothing: its handle is no cookie and no token.
    let nothing = probe(vec![("host", HOST.into()), ("cookie", format!("{COOKIE}={handle}")), (TOKEN_HEADER, handle.clone())]);
    assert_eq!(call(&router, nothing).await.0, 401);

    // The page waits; the person confirms in the terminal.
    let waiting = tokio::spawn({
        let router = router.clone();
        let body = format!(r#"{{"handle":"{handle}"}}"#);
        async move { call(&router, from_page("/auth/wait", &body)).await }
    });
    tokio::task::yield_now().await;
    let confirmed = open.ask(&router, "/auth/confirm", &format!(r#"{{"code":"{code}","accept":true}}"#)).await;
    assert_eq!(field(&confirmed, "found"), "true");
    let (status, hs, body) = waiting.await.unwrap();
    assert_eq!(status, 200);
    let token = field(&body, "token");
    let set_cookie = hs.get(header::SET_COOKIE).unwrap().to_str().unwrap().to_string();
    assert!(set_cookie.starts_with(&format!("{COOKIE}=")), "{set_cookie}");
    assert!(set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Strict") && set_cookie.contains("Path=/"));
    let cookie = set_cookie.split(';').next().unwrap().to_string();

    // A second wait with the spent handle is refused.
    assert_eq!(call(&router, from_page("/auth/wait", &format!(r#"{{"handle":"{handle}"}}"#))).await.0, 403);

    // The pair reaches the API; a cookie alone, a token alone, another host or origin do not.
    let both = |extra: Vec<(&'static str, String)>| {
        let mut hs = vec![("host", HOST.to_string()), ("cookie", cookie.clone()), (TOKEN_HEADER, token.clone())];
        hs.extend(extra);
        probe(hs)
    };
    assert_ne!(call(&router, both(vec![])).await.0, 401);
    assert_ne!(call(&router, both(vec![("origin", "http://127.0.0.1:7777".into())])).await.0, 401);
    assert_eq!(call(&router, probe(vec![("host", HOST.into()), ("cookie", cookie.clone())])).await.0, 401, "a cookie alone");
    assert_eq!(call(&router, probe(vec![("host", HOST.into()), (TOKEN_HEADER, token.clone())])).await.0, 401, "a token alone");
    assert_eq!(call(&router, probe(vec![("host", "localhost:7777".into()), ("cookie", cookie.clone()), (TOKEN_HEADER, token.clone())])).await.0, 401);
    assert_eq!(call(&router, both(vec![("origin", "http://evil.test".into())])).await.0, 401);

    // Logging out ends it.
    let body = open.ask(&router, "/auth/logout", "{}").await;
    assert!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["revoked"].as_u64().unwrap() >= 1);
    assert_eq!(call(&router, both(vec![])).await.0, 401);
}

#[tokio::test]
async fn a_discarded_sign_in_gives_the_browser_nothing_and_the_person_a_line() {
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    let code = field(&open.ask(&router, "/auth/code", "{}").await, "code");
    let entered = call(&router, from_page("/auth/enter", &format!(r#"{{"code":"{code}"}}"#))).await.2;
    let handle = field(&entered, "handle");
    let no = open.ask(&router, "/auth/confirm", &format!(r#"{{"code":"{code}","accept":false}}"#)).await;
    assert_eq!(field(&no, "found"), "true");
    let (status, hs, _) = call(&router, from_page("/auth/wait", &format!(r#"{{"handle":"{handle}"}}"#))).await;
    assert_eq!(status, 403);
    assert!(hs.get(header::SET_COOKIE).is_none());
    // Nobody else's code is answerable.
    let other = open.ask(&router, "/auth/confirm", r#"{"code":"someone else's","accept":true}"#).await;
    assert_eq!(field(&other, "found"), "false");
}

/// A code entered by a browser, ready for the person's answer: (the code, the browser's handle, the check phrase).
async fn entered_code(router: &Router, open: &mut Open) -> (String, String, String) {
    let code = field(&open.ask(router, "/auth/code", "{}").await, "code");
    let entered = call(router, from_page("/auth/enter", &format!(r#"{{"code":"{code}"}}"#))).await.2;
    (code, field(&entered, "handle"), field(&entered, "phrase"))
}

/// The confirms the server lists, as `<phrase>: <how>`.
async fn listed_confirms(router: &Router, open: &mut Open) -> Vec<String> {
    let body = open.ask(router, "/auth/sessions", "{}").await;
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["confirms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| format!("{}: {}", c["session"].as_str().unwrap(), c["how"].as_str().unwrap()))
        .collect()
}

#[tokio::test]
async fn a_confirm_from_an_agents_process_tree_is_refused_with_what_to_do_and_recorded() {
    let _one = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    let (code, _handle, phrase) = entered_code(&router, &mut open).await;

    let refused = open.ask_from(&router, "/auth/confirm", &format!(r#"{{"code":"{code}","accept":true}}"#), ConfirmHow::Refused("agent:opaz".into())).await;
    assert_eq!(field(&refused, "found"), "false");
    assert!(field(&refused, "refused").contains("ask the person"), "{refused}");
    assert!(listed_confirms(&router, &mut open).await.contains(&format!("{phrase}: refused: agent:opaz")));
    // The refusal changed nothing: the session still waits for the person, and the person's own answer is taken.
    assert_eq!(field(&open.ask(&router, "/auth/pending", &format!(r#"{{"code":"{code}"}}"#)).await, "state"), "entered");
    let taken = open.ask_from(&router, "/auth/confirm", &format!(r#"{{"code":"{code}","accept":true}}"#), ConfirmHow::Outside(Proof::Terminal)).await;
    assert_eq!(field(&taken, "found"), "true");
    assert!(listed_confirms(&router, &mut open).await.contains(&format!("{phrase}: the person's: terminal")));
}

#[tokio::test]
async fn a_confirm_whose_process_cannot_be_found_is_refused_with_what_works_and_recorded_as_unknown() {
    let _one = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    let (code, _handle, phrase) = entered_code(&router, &mut open).await;
    let refused = open.ask_from(&router, "/auth/confirm", &format!(r#"{{"code":"{code}","accept":true}}"#), ConfirmHow::Unknown).await;
    assert_eq!(field(&refused, "found"), "false");
    assert!(field(&refused, "refused").contains("agentmux-srv open"), "{refused}");
    assert!(listed_confirms(&router, &mut open).await.contains(&format!("{phrase}: peer unknown")));
    // Nothing changed: the session still waits for the person.
    assert_eq!(field(&open.ask(&router, "/auth/pending", &format!(r#"{{"code":"{code}"}}"#)).await, "state"), "entered");

    // A connection that carries no peer address is the same: nothing to look up, so it is not taken.
    let refused = open.ask_raw(&router, "/auth/confirm", &format!(r#"{{"code":"{code}","accept":true}}"#)).await;
    assert_eq!(field(&refused, "found"), "false");
    assert_eq!(field(&open.ask(&router, "/auth/pending", &format!(r#"{{"code":"{code}"}}"#)).await, "state"), "entered");
    // The person's own terminal, found outside every agent's tree, is taken.
    let taken = open.ask(&router, "/auth/confirm", &format!(r#"{{"code":"{code}","accept":true}}"#)).await;
    assert_eq!(field(&taken, "found"), "true");
}

#[tokio::test]
async fn a_confirm_that_came_through_a_proxy_is_refused_whatever_the_lookup_finds() {
    let _one = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    for header in ["x-forwarded-for", "forwarded", "x-forwarded-host", "x-forwarded-proto", "x-real-ip", "via"] {
        let (code, _handle, phrase) = entered_code(&router, &mut open).await;
        let body = format!(r#"{{"code":"{code}","accept":true}}"#);
        let (mut req, _seq) = open.command("/auth/confirm", &body);
        req.headers_mut().insert(header, "203.0.113.9".parse().unwrap());
        // The peer is the proxy, an ordinary process outside every agent's tree: that alone must not carry the confirm.
        let (peer, local) = ("127.0.0.1:50124".parse().unwrap(), HOST.parse().unwrap());
        req.extensions_mut().insert(ConnectInfo(crate::server::confirm_peer::Conn { id: 0, peer, local: Some(local) }));
        let (status, _, answer) = call(&router, req).await;
        assert_eq!(status, 200, "{header}: {answer}");
        assert_eq!(field(&answer, "found"), "false", "{header}");
        assert!(listed_confirms(&router, &mut open).await.contains(&format!("{phrase}: peer forwarded")), "{header}");
        // Discard it so the next round starts clean.
        open.ask(&router, "/auth/confirm", &format!(r#"{{"code":"{code}","accept":false}}"#)).await;
    }
}

#[tokio::test]
async fn a_decline_from_anywhere_is_taken_and_not_recorded_as_a_confirm() {
    let _one = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    let (code, _handle, phrase) = entered_code(&router, &mut open).await;
    let no = open.ask_from(&router, "/auth/confirm", &format!(r#"{{"code":"{code}","accept":false}}"#), ConfirmHow::Refused("agent:opaz".into())).await;
    assert_eq!(field(&no, "found"), "true", "an agent may decline a sign-in: that can only close it");
    assert!(!listed_confirms(&router, &mut open).await.iter().any(|c| c.starts_with(&phrase)));
}

// ---- Signing out one browser ----

/// A browser signed in the whole way, through the router: (its cookie pair, its token).
async fn signed_in_browser(router: &Router) -> (String, String) {
    let mut open = Open::connect(router).await;
    let code = field(&open.ask(router, "/auth/code", "{}").await, "code");
    let handle = field(&call(router, from_page("/auth/enter", &format!(r#"{{"code":"{code}"}}"#))).await.2, "handle");
    open.ask(router, "/auth/confirm", &format!(r#"{{"code":"{code}","accept":true}}"#)).await;
    let (status, hs, body) = call(router, from_page("/auth/wait", &format!(r#"{{"handle":"{handle}"}}"#))).await;
    assert_eq!(status, 200, "{body}");
    let cookie = hs.get(header::SET_COOKIE).unwrap().to_str().unwrap().split(';').next().unwrap().to_string();
    (cookie, field(&body, "token"))
}

fn from_browser(method: Method, path: &str, cookie: &str, token: &str, extra: &[(&str, &str)]) -> Request<Body> {
    let mut hs = vec![("host", HOST), ("cookie", cookie), (TOKEN_HEADER, token)];
    hs.extend(extra.iter().copied());
    request(method, path, &hs, "")
}

#[tokio::test]
async fn a_browser_signs_itself_out_and_no_other_browser_with_it() {
    let _only = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let (cookie_a, token_a) = signed_in_browser(&router).await;
    let (cookie_b, token_b) = signed_in_browser(&router).await;
    let probe = |cookie: &str, token: &str| from_browser(Method::GET, "/agentmux/work/boards", cookie, token, &[]);
    assert_ne!(call(&router, probe(&cookie_a, &token_a)).await.0, 401);

    // Not by the cookie alone, not by the token alone, not from another site, not by GET.
    let signout = |extra: &[(&str, &str)], cookie: &str, token: &str| from_browser(Method::POST, "/auth/signout", cookie, token, extra);
    for (name, req) in [
        ("no fetch metadata", signout(&[], &cookie_a, &token_a)),
        ("cross-site", signout(&[("sec-fetch-site", "cross-site")], &cookie_a, &token_a)),
        ("another browser's token", signout(&[("sec-fetch-site", "same-origin")], &cookie_a, &token_b)),
        ("a bad cookie", signout(&[("sec-fetch-site", "same-origin")], "amx-s-7777=nope", &token_a)),
    ] {
        assert_eq!(call(&router, req).await.0, 403, "{name}");
    }
    let cookie_only = request(Method::POST, "/auth/signout", &[("host", HOST), ("cookie", &cookie_a), ("sec-fetch-site", "same-origin")], "");
    assert_eq!(call(&router, cookie_only).await.0, 403, "cookie alone");
    assert_ne!(call(&router, probe(&cookie_a, &token_a)).await.0, 401, "nothing of that ended it");

    // From the page: only this browser's session ends, and the cookie is told to go.
    let (status, hs, body) = call(&router, signout(&[("sec-fetch-site", "same-origin")], &cookie_a, &token_a)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(field(&body, "signedOut"), "true");
    let set = hs.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(set.starts_with("amx-s-7777=;") && set.contains("Max-Age=0"), "{set}");
    assert_eq!(call(&router, probe(&cookie_a, &token_a)).await.0, 401, "this browser is out");
    assert_ne!(call(&router, probe(&cookie_b, &token_b)).await.0, 401, "the other browser stays");
    // A second sign-out of the same session is refused like any request without one.
    assert_eq!(call(&router, signout(&[("sec-fetch-site", "same-origin")], &cookie_a, &token_a)).await.0, 403);
}

/// Every server on a computer used to call its cookie `amx-s-default`. A browser signed in under that name is still found,
/// once: it is handed the same value under this server's name. A cookie there that is not this server's session (another
/// server's) is neither accepted nor dropped.
#[tokio::test]
async fn a_browser_signed_in_under_the_former_cookie_name_stays_signed_in() {
    let _only = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let (cookie, token) = signed_in_browser(&router).await;
    let value = cookie.split_once('=').expect("a name and a value").1;
    let probe = |cookie: &str| from_browser(Method::GET, "/agentmux/work/boards", cookie, &token, &[]);
    let (status, hs, _) = call(&router, probe(&format!("amx-s-default={value}"))).await;
    assert_ne!(status, 401);
    let set: Vec<&str> = hs.get_all(header::SET_COOKIE).iter().filter_map(|v| v.to_str().ok()).collect();
    assert_eq!(set.len(), 2, "{set:?}");
    assert!(set[0].starts_with(&format!("{cookie};")), "{set:?}");
    assert!(set[1].starts_with("amx-s-default=;") && set[1].contains("Max-Age=0"), "{set:?}");
    let (status, hs, _) = call(&router, probe(&format!("amx-s-default=another-servers; {cookie}"))).await;
    assert_ne!(status, 401);
    assert!(hs.get(header::SET_COOKIE).is_none(), "another server's cookie is left alone");
    assert_eq!(call(&router, probe(&format!("other={value}"))).await.0, 401, "under no other name");
    assert_eq!(call(&router, probe("amx-s-default=another-servers")).await.0, 401, "not by its name");
}

/// `sessions` answers a number, counts only browsers that are fully signed in, and goes down as they sign out.
#[tokio::test]
async fn the_sessions_route_counts_the_browsers_signed_in() {
    let _only = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    open.ask(&router, "/auth/logout", "{}").await;
    let count = |body: String| serde_json::from_str::<serde_json::Value>(&body).unwrap()["sessions"].as_u64().unwrap();
    assert_eq!(count(open.ask(&router, "/auth/sessions", "{}").await), 0);

    // A browser that has entered its code but is not confirmed is not signed in.
    let code = field(&open.ask(&router, "/auth/code", "{}").await, "code");
    call(&router, from_page("/auth/enter", &format!(r#"{{"code":"{code}"}}"#))).await;
    assert_eq!(count(open.ask(&router, "/auth/sessions", "{}").await), 0, "pending is not signed in");

    let (cookie, token) = signed_in_browser(&router).await;
    signed_in_browser(&router).await;
    assert_eq!(count(open.ask(&router, "/auth/sessions", "{}").await), 2);
    let signout = from_browser(Method::POST, "/auth/signout", &cookie, &token, &[("sec-fetch-site", "same-origin")]);
    assert_eq!(call(&router, signout).await.0, 200);
    assert_eq!(count(open.ask(&router, "/auth/sessions", "{}").await), 1);
}

/// A keepalive frame on a WebSocket renews the session that connection was upgraded with and no other: two browsers are
/// signed in, each holds a socket, and a ping (a control frame, then a text one) on A's socket leaves B's session as idle as it
/// was; a socket that came with the key has no session to renew, so its ping renews neither.
#[tokio::test]
async fn a_keepalive_frame_on_one_socket_renews_only_that_sockets_session() {
    use futures_util::{SinkExt, StreamExt};
    use std::time::{Duration, Instant};
    use tokio_tungstenite::tungstenite::{ClientRequestBuilder, Message};

    let _only = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let state = test_state();
    let auth_key = state.auth_key.clone();
    let router = build_router(state);
    let (cookie_a, token_a) = signed_in_browser(&router).await;
    let (cookie_b, token_b) = signed_in_browser(&router).await;
    let id_of = |cookie: &str| SessionId::of_cookie(cookie.split_once('=').unwrap().1);
    let (a, b) = (id_of(&cookie_a), id_of(&cookie_b));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router.clone();
    tokio::spawn(async move {
        axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await.unwrap();
    });
    // The request names the shape's own address (srv checks `Host`); the stream goes to the listener.
    let open = |headers: Vec<(&'static str, String)>| async move {
        let uri: tokio_tungstenite::tungstenite::http::Uri = format!("ws://{HOST}/ws").parse().unwrap();
        let mut req = ClientRequestBuilder::new(uri);
        for (k, v) in headers {
            req = if k == "sec-websocket-protocol" { req.with_sub_protocol("amx-session").with_sub_protocol(v) } else { req.with_header(k, v) };
        }
        let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        tokio_tungstenite::client_async(req, stream).await.expect("the upgrade is admitted").0
    };
    let browser = |cookie: &str, token: &str| vec![("cookie", cookie.to_string()), ("sec-fetch-site", "same-origin".to_string()), ("sec-websocket-protocol", token.to_string())];
    let mut ws_a = open(browser(&cookie_a, &token_a)).await;
    let _ws_b = open(browser(&cookie_b, &token_b)).await;
    let mut ws_key = open(vec![(AUTH_KEY_HEADER, auth_key)]).await;

    // Both sessions are as idle as the time that passes; the connect itself was their last use.
    tokio::time::sleep(Duration::from_millis(600)).await;
    let idle = |id: SessionId| store().idle_of(id, Instant::now()).expect("the session is live");
    let (idle_a, idle_b) = (idle(a), idle(b));
    assert!(idle_a >= Duration::from_millis(500) && idle_b >= Duration::from_millis(500), "idle {idle_a:?} and {idle_b:?}");

    // A control ping on the key's socket renews neither session.
    ws_key.send(Message::Ping(vec![1].into())).await.unwrap();
    loop {
        if let Message::Pong(_) = tokio::time::timeout(Duration::from_secs(5), ws_key.next()).await.expect("a pong").unwrap().unwrap() {
            break;
        }
    }
    assert!(idle(a) >= Duration::from_millis(500) && idle(b) >= Duration::from_millis(500), "the key's ping renewed a session");

    // A control ping on A's socket renews A and not B.
    ws_a.send(Message::Ping(vec![2].into())).await.unwrap();
    loop {
        if let Message::Pong(_) = tokio::time::timeout(Duration::from_secs(5), ws_a.next()).await.expect("a pong").unwrap().unwrap() {
            break;
        }
    }
    assert!(idle(a) < Duration::from_millis(400), "A was not renewed: idle {:?}", idle(a));
    assert!(idle(b) >= Duration::from_millis(600), "B was renewed by A's ping: idle {:?}", idle(b));

    // The same for the page's own ping, a text frame (it names no session either).
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(idle(a) >= Duration::from_millis(500), "A idle {:?}", idle(a));
    ws_a.send(Message::Text(r#"{"type":"ping","stime":1}"#.into())).await.unwrap();
    let mut renewed = false;
    for _ in 0..100 {
        if idle(a) < Duration::from_millis(400) {
            renewed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(renewed, "A's text ping did not renew A: idle {:?}", idle(a));
    assert!(idle(b) >= Duration::from_millis(1200), "B was renewed by A's text ping: idle {:?}", idle(b));
}

/// `sessions` lists one entry per live session under a label that reaches nothing, and `sessions/end` ends the one a label
/// names and no other.
#[tokio::test]
async fn ending_one_session_by_its_label_leaves_the_others_signed_in() {
    let _only = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    open.ask(&router, "/auth/logout", "{}").await;
    let (cookie_a, token_a) = signed_in_browser(&router).await;
    let (cookie_b, token_b) = signed_in_browser(&router).await;
    let live = |body: String| serde_json::from_str::<serde_json::Value>(&body).unwrap()["live"].as_array().unwrap().clone();
    let labels: Vec<String> = live(open.ask(&router, "/auth/sessions", "{}").await).iter().map(|s| s["id"].as_str().unwrap_or_default().to_string()).collect();
    assert_eq!(labels.len(), 2);
    assert!(labels.iter().all(|l| l.len() == 8 && l.bytes().all(|c| c.is_ascii_hexdigit())), "{labels:?}");
    assert_ne!(labels[0], labels[1]);
    // Neither the cookie nor the token is in the answer.
    let answer = open.ask(&router, "/auth/sessions", "{}").await;
    for secret in [&cookie_a, &token_a, &cookie_b, &token_b] {
        assert!(!answer.contains(secret.as_str()), "the answer holds no value of a session");
    }

    // A label no session has ends nothing.
    let none = open.ask(&router, "/auth/sessions/end", r#"{"session":"00000000"}"#).await;
    assert_eq!(field(&none, "ended"), "false");
    assert_eq!(live(open.ask(&router, "/auth/sessions", "{}").await).len(), 2);

    // One label ends one browser.
    let ended = open.ask(&router, "/auth/sessions/end", &format!(r#"{{"session":"{}"}}"#, labels[0])).await;
    assert_eq!(field(&ended, "ended"), "true");
    assert_eq!(live(open.ask(&router, "/auth/sessions", "{}").await).len(), 1);
    let probe = |cookie: &str, token: &str| from_browser(Method::GET, "/agentmux/work/boards", cookie, token, &[]);
    let a_in = call(&router, probe(&cookie_a, &token_a)).await.0 != 401;
    let b_in = call(&router, probe(&cookie_b, &token_b)).await.0 != 401;
    assert!(a_in ^ b_in, "exactly one browser was signed out, and the other still works");
    // Its label is spent.
    let again = open.ask(&router, "/auth/sessions/end", &format!(r#"{{"session":"{}"}}"#, labels[0])).await;
    assert_eq!(field(&again, "ended"), "false");
}

/// `shutdown` ends the server by the token the signal handlers use, after its answer; it is a signed command like the others.
#[tokio::test]
async fn the_shutdown_route_cancels_the_token_that_ends_the_server() {
    let _only = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let token = tokio_util::sync::CancellationToken::new();
    set_shutdown(token.clone());
    let mut open = Open::connect(&router).await;
    assert!(!token.is_cancelled());
    let body = open.ask(&router, "/auth/shutdown", "{}").await;
    assert_eq!(field(&body, "stopping"), "true");
    tokio::time::timeout(Duration::from_secs(5), token.cancelled()).await.expect("the token is cancelled after the answer");
    set_shutdown(tokio_util::sync::CancellationToken::new());
}

/// `health` is a signed command too: the tray helper reads the App health answer over the channel,
/// never with the key as a header.
#[tokio::test]
async fn the_health_route_answers_the_app_health_report_on_a_signed_channel() {
    let _only = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    let body = open.ask(&router, "/auth/health", "{}").await;
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(v["status"].as_str().is_some(), "{body}");
    assert!(v["agents"].is_object(), "{body}");
    assert!(v["update"].is_object(), "{body}");
}

/// `update-status` is a signed command too: the tray helper reads the App update-status answer over
/// the channel, never with the key as a header.
#[tokio::test]
async fn the_update_status_route_answers_the_app_update_status_on_a_signed_channel() {
    let _only = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    let body = open.ask(&router, "/auth/update-status", "{}").await;
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(v["state"].is_string(), "{body}");
    assert!(v["current"].is_string(), "{body}");
    assert!(v.get("can_download").is_some(), "{body}");
}

// ---- The proof of the key ----

/// The key is never sent: where it used to be accepted, it is now refused, on every key route.
#[tokio::test]
async fn the_key_itself_is_not_accepted_on_any_command_route() {
    ensure_shape();
    let router = build_router(test_state());
    for path in ["/auth/code", "/auth/pending", "/auth/confirm", "/auth/logout", "/auth/sessions", "/auth/sessions/end", "/auth/shutdown", "/auth/restart", "/auth/health", "/auth/update-status"] {
        let req = request(Method::POST, path, &[("host", HOST), (AUTH_KEY_HEADER, KEY)], r#"{"code":"x","accept":true}"#);
        let (status, _, body) = call(&router, req).await;
        assert_eq!((status, body.as_str()), (403, "not accepted"), "{path}");
    }
}

#[tokio::test]
async fn a_signed_command_works_once_only_as_signed_and_only_on_its_channel() {
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    let mut other = Open::connect(&router).await;

    // The same request again (a copy of it taken from the wire).
    let (req, _) = open.command("/auth/code", "{}");
    let replay = clone_request(&req);
    assert_eq!(call(&router, req).await.0, 200);
    assert_eq!(call(&router, replay).await.0, 403, "a replay");

    // Signed for one route, sent to another; a body changed after it was signed.
    let (pending, _) = open.command("/auth/pending", r#"{"code":"x"}"#);
    let (mut as_code, _) = open.command("/auth/pending", "{}");
    *as_code.uri_mut() = "/auth/code".parse().unwrap();
    assert_eq!(call(&router, as_code).await.0, 403, "another route");
    let (signed_for, _) = other.command("/auth/confirm", r#"{"code":"x","accept":false}"#);
    let (parts, _) = signed_for.into_parts();
    let changed = Request::from_parts(parts, Body::from(r#"{"code":"x","accept":true}"#));
    assert_eq!(call(&router, changed).await.0, 403, "another body");
    assert_eq!(call(&router, pending).await.0, 200, "the untouched one still works");

    // Another channel's proof does not do.
    let (mut from_other, _) = other.command("/auth/code", "{}");
    let first = open.command("/auth/code", "{}").0;
    from_other.headers_mut().insert(local_proof::CHANNEL_HEADER, first.headers()[local_proof::CHANNEL_HEADER].clone());
    assert_eq!(call(&router, from_other).await.0, 403, "a channel's number and proof under another channel");
}

/// srv's proof is for the address it is bound to: a forwarder on another port gets the same answer
/// and `open`, talking to its own port, does not accept it.
#[tokio::test]
async fn srv_proves_the_address_it_is_bound_to() {
    ensure_shape();
    let router = build_router(test_state());
    let nonce = local_proof::new_nonce();
    let hello = request(Method::POST, "/auth/hello", &[("host", HOST)], &format!(r#"{{"nonce":"{nonce}"}}"#));
    let body = call(&router, hello).await.2;
    let reply = |declared: String| HelloReply { channel: field(&body, "channel"), nonce: field(&body, "nonce"), declared, proof: field(&body, "proof") };
    assert!(Client::accept(KEY.as_bytes(), &nonce, HOST, reply(field(&body, "declared"))).is_ok());
    assert_eq!(field(&body, "declared"), "http://127.0.0.1:8080");
    assert!(Client::accept(KEY.as_bytes(), &nonce, "127.0.0.1:7778", reply(field(&body, "declared"))).is_err(), "a forwarder's port");
    assert!(Client::accept(b"another-key", &nonce, HOST, reply(field(&body, "declared"))).is_err(), "a listener without the key");
}

fn clone_request(req: &Request<Body>) -> Request<Body> {
    let mut b = Request::builder().method(req.method().clone()).uri(req.uri().clone());
    for (k, v) in req.headers() {
        b = b.header(k, v);
    }
    b.body(Body::from("{}")).unwrap()
}

// ---- Routes and how a request carries its session ----

#[test]
fn the_token_is_a_header_or_on_the_websocket_the_protocol_beside_the_fixed_name() {
    let hs = headers(&[(TOKEN_HEADER, "abc")]);
    assert_eq!(session_token(&hs, "/agentmux/service"), Some("abc"));
    let ws = headers(&[("sec-websocket-protocol", "amx-session, tok123")]);
    assert_eq!(session_token(&ws, "/ws"), Some("tok123"));
    assert_eq!(session_token(&headers(&[("sec-websocket-protocol", "tok123, amx-session")]), "/ws"), Some("tok123"));
    assert_eq!(session_token(&ws, "/agentmux/service"), None, "a protocol header is a token on /ws only");
    assert_eq!(session_token(&headers(&[("sec-websocket-protocol", "amx-session")]), "/ws"), None);
    assert_eq!(session_token(&HeaderMap::new(), "/ws"), None);
}

/// A signed-in browser opens the streamed pane's socket with the token as a protocol (it cannot set a header), and the
/// route it opens is the one `routes.rs` registers; the token is read on that route and on no other besides `/ws`.
#[test]
fn the_streamed_browser_socket_carries_its_token_as_a_protocol_too() {
    use crate::server::streamed_browser::ROUTE;
    assert!(declared().any(|r| r.path == ROUTE), "{ROUTE} is not the registered route");
    let ws = headers(&[("sec-websocket-protocol", "amx-session, tok123")]);
    assert_eq!(session_token(&ws, ROUTE), Some("tok123"));
    assert_eq!(session_token(&headers(&[("sec-websocket-protocol", "amx-session")]), ROUTE), None);
    assert_eq!(session_token(&ws, "/agentmux/streamed-browser/other"), None);
}

#[test]
fn the_cookie_is_found_by_its_name_among_others() {
    let hs = headers(&[("cookie", "a=1; amx-s-7777=zzz; amx-s-other=yyy")]);
    assert_eq!(cookie_value(&hs, "amx-s-7777"), Some("zzz"));
    assert_eq!(cookie_value(&hs, "amx-s-other"), Some("yyy"));
    assert_eq!(cookie_value(&hs, "amx-s-missing"), None);
    assert_eq!(cookie_value(&HeaderMap::new(), "x"), None);
}

#[test]
fn the_cookie_is_named_for_the_port() {
    assert_eq!(Shape::new(7777, None).cookie_name, "amx-s-7777");
    assert_eq!(Shape::new(7778, Some("http://127.0.0.1:8080")).cookie_name, "amx-s-7778");
}

/// Each route takes the session pair, except the GETs the list names, which must be GET-only routes.
#[test]
fn every_route_takes_both_the_cookie_and_the_token_unless_it_is_named_cookie_only() {
    let sample = |p: &str| p.split('/').map(|s| if s.starts_with(':') || s.starts_with('*') { "x" } else { s }).collect::<Vec<_>>().join("/");
    assert!(declared().count() > 100, "the route table was found");
    for route in declared().filter(|route| route.method != "ANY") {
        let method = Method::from_bytes(route.method.as_bytes()).expect("a method");
        let class = route_class(&method, &sample(route.path));
        let cookie_only = method == Method::GET && COOKIE_ONLY_GET.contains(&route.path);
        let person_only = method == Method::POST && PERSON_SESSION_POST.contains(&route.path);
        let want = if cookie_only {
            RouteClass::CookieOnly
        } else if person_only {
            RouteClass::PersonSession
        } else {
            RouteClass::Both
        };
        assert_eq!(class, want, "{method} {}", route.path);
    }
    for listed in COOKIE_ONLY_GET {
        let methods: Vec<&str> = declared().filter(|r| r.path == *listed).map(|r| r.method).collect();
        assert_eq!(methods, ["GET"], "{listed} is a route that takes GET and nothing else");
    }
    for listed in PERSON_SESSION_POST {
        let methods: Vec<&str> = declared().filter(|r| r.path == *listed).map(|r| r.method).collect();
        assert_eq!(methods, ["POST"], "{listed} is a route that takes POST and nothing else");
    }
}

/// The person-only routes, the way a page sends each: a body the handler accepts, and one it answers a refusal to.
const PERSON_ONLY_BODIES: &[(&str, &str)] = &[
    ("/api/v1/person/app_update", r#"{"action":"cancel"}"#),
    ("/api/v1/person/upgrade_request", r#"{"id":"none","version":"0.0.0","accept":false}"#),
    ("/api/v1/person/lan_pairing", r#"{"action":"list"}"#),
    ("/api/v1/person/vault_key", r#"{"key":"only-in-a-test-0123456789"}"#),
];

#[test]
fn every_person_only_route_has_a_case_in_the_test_below() {
    let mut named: Vec<&str> = PERSON_ONLY_BODIES.iter().map(|(path, _)| *path).collect();
    let mut listed: Vec<&str> = PERSON_SESSION_POST.to_vec();
    named.sort_unstable();
    listed.sort_unstable();
    assert_eq!(named, listed);
}

/// A route of the class `PersonSession` is the person's alone: it takes the session pair and the page's same-origin word, and the
/// instance key, which every agent on the machine holds, never opens it, alone or beside a good session.
#[tokio::test]
async fn a_person_only_route_answers_the_confirmed_browser_and_nothing_else() {
    let _only = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let (cookie, token) = signed_in_browser(&router).await;
    let ask = |path: &str, body: &str, hs: &[(&str, &str)]| request(Method::POST, path, hs, body);
    for (path, body) in PERSON_ONLY_BODIES {
        let page = [("host", HOST), ("cookie", cookie.as_str()), (TOKEN_HEADER, token.as_str()), ("sec-fetch-site", "same-origin")];
        let without = |drop: &str| -> Vec<(&str, &str)> { page.iter().copied().filter(|(k, _)| *k != drop).collect() };
        let status = |hs: Vec<(&str, &str)>| {
            let req = ask(path, body, &hs);
            let router = router.clone();
            async move { call(&router, req).await }
        };

        // Each way that is not the person's own page is refused before the handler: the key alone is refused by the handler.
        let (key_only, _, key_body) = status(vec![("host", HOST), (AUTH_KEY_HEADER, KEY), ("sec-fetch-site", "same-origin")]).await;
        assert_eq!(key_only, 403, "{path}: the instance key alone");
        assert!(key_body.contains("only the person"), "{path}: {key_body}");
        let mut key_and_session = page.to_vec();
        key_and_session.push((AUTH_KEY_HEADER, KEY));
        assert_eq!(status(key_and_session).await.0, 403, "{path}: the key beside a good session is still the key");
        assert_eq!(status(vec![("host", HOST), ("cookie", cookie.as_str()), ("sec-fetch-site", "same-origin")]).await.0, 401, "{path}: a cookie alone");
        assert_eq!(status(vec![("host", HOST), (TOKEN_HEADER, token.as_str()), ("sec-fetch-site", "same-origin")]).await.0, 401, "{path}: a token alone");
        assert_eq!(status(without("sec-fetch-site")).await.0, 401, "{path}: no word from the browser that it is the page");
        let mut cross = without("sec-fetch-site");
        cross.push(("sec-fetch-site", "cross-site"));
        assert_eq!(status(cross).await.0, 401, "{path}: a request from another site");
        let mut other_origin = page.to_vec();
        other_origin.push(("origin", "http://evil.test"));
        assert_eq!(status(other_origin).await.0, 401, "{path}: another origin");
        let mut other_host = without("host");
        other_host.push(("host", "localhost:7777"));
        assert_eq!(status(other_host).await.0, 401, "{path}: another host name");
        assert_eq!(status(vec![("host", HOST), ("sec-fetch-site", "same-origin")]).await.0, 401, "{path}: nothing");

        // The confirmed browser's own page reaches the handler: whatever it answers, it is not a refusal of who is asking.
        let (answered, _, said) = status(page.to_vec()).await;
        assert!(!matches!(answered, 401 | 403), "{path}: {answered} {said}");
    }

    // Signing the browser out ends it for these routes too.
    let (status, _, _) = call(&router, from_browser(Method::POST, "/auth/signout", &cookie, &token, &[("sec-fetch-site", "same-origin")])).await;
    assert_eq!(status, 200);
    for (path, body) in PERSON_ONLY_BODIES {
        let req = request(Method::POST, path, &[("host", HOST), ("cookie", cookie.as_str()), (TOKEN_HEADER, token.as_str()), ("sec-fetch-site", "same-origin")], body);
        assert_eq!(call(&router, req).await.0, 401, "{path}: after sign-out");
    }
}

#[test]
fn a_cookie_only_get_needs_same_origin_fetch_metadata() {
    ensure_shape();
    let req = |site: Option<&str>| {
        let mut hs = vec![("host", HOST), ("cookie", "amx-s-7777=none")];
        hs.extend(site.map(|s| ("sec-fetch-site", s)));
        request(Method::GET, "/agentmux/work/boards", &hs, "")
    };
    // Not a listed route, so it needs the token as well: nothing here is admitted.
    for site in [None, Some("same-origin"), Some("none")] {
        assert!(admit_session(&req(site)).is_none());
    }
}

// ---- The served UI ----

#[test]
fn the_policy_is_closed_by_default_and_names_only_the_websocket_origins() {
    let shape = ensure_shape();
    let csp = content_security_policy(shape);
    for directive in [
        "default-src 'none'",
        "script-src 'self' 'wasm-unsafe-eval';",
        "object-src 'none'",
        "base-uri 'self';",
        "form-action 'self'",
        "frame-ancestors 'none'",
        // The audio and video viewer plays a blob: URL; without this media falls back to `default-src 'none'`.
        "media-src 'self' blob:;",
        // A sandboxed widget's pane is an iframe of a file this server serves; without this frames fall back to `default-src 'none'`.
        // A browser also holds that frame's own navigations to it, so it can't go to another origin.
        "frame-src 'self';",
        // Copying a picture or video frame reads its bytes back from the blob: or data: URL the page shows.
        "connect-src 'self' blob: data: ws://127.0.0.1:7777 ws://127.0.0.1:8080;",
    ] {
        assert!(csp.contains(directive), "{directive} in {csp}");
    }
    // WebAssembly may compile (the code highlighter's engine) and nothing else of the kind is allowed.
    assert!(!csp.contains("script-src 'self' 'unsafe-inline'") && !csp.contains("'unsafe-eval'") && !csp.contains("'unsafe-hashes'"), "{csp}");
    assert_eq!(csp.matches("wasm-unsafe-eval").count(), 1, "{csp}");
    assert_eq!(csp.matches("'unsafe-inline'").count(), 1, "styles only");
}

#[tokio::test]
async fn the_sign_in_page_and_its_files_carry_the_policy_and_cannot_be_framed() {
    ensure_shape();
    let router = build_router(test_state());
    let page = request(Method::GET, "/auth/enter", &[("host", HOST), ("sec-fetch-site", "none")], "");
    let (status, hs, body) = call(&router, page).await;
    assert_eq!(status, 200);
    assert!(body.contains(r#"<script src="/auth/enter.js">"#) && !body.contains("<script>"), "no inline script");
    for (name, want) in [("content-security-policy", "frame-ancestors 'none'"), ("x-frame-options", "DENY"), ("cache-control", "no-store"), ("referrer-policy", "no-referrer")] {
        assert!(hs.get(name).unwrap().to_str().unwrap().contains(want), "{name}");
    }
    // The page does not come up for another host name.
    let other = request(Method::GET, "/auth/enter", &[("host", "localhost:7777")], "");
    assert_eq!(call(&router, other).await.0, 403);
    let (status, hs, js) = call(&router, request(Method::GET, "/auth/enter.js", &[("host", HOST)], "")).await;
    assert_eq!(status, 200);
    assert!(hs.get(header::CONTENT_TYPE).unwrap().to_str().unwrap().starts_with("text/javascript"));
    // The code never leaves the fragment: the entry is replaced before anything is posted.
    assert!(js.find("history.replaceState").unwrap() < js.find("post(\"/auth/enter\"").unwrap());
    assert!(js.contains("sessionStorage.setItem(\"amx-session\"") && !js.contains("localStorage"));
    // A visit with no code (a visitor with no session, a browser that signed itself out) is told how
    // to sign in, and is not shown the refusal a failed attempt gets.
    let no_code = js.find("if (!code) {").expect("a visit with no code is handled apart");
    let no_code_end = js[no_code..].find("return;").unwrap() + no_code;
    let block = &js[no_code..no_code_end];
    assert!(block.contains("not open to AgentMux") && block.contains("agentmux open") && !block.contains("fail()") && !block.contains("not accepted"), "{block}");
    assert_eq!(js.matches("not accepted").count(), 1, "one refusal text, for every failed attempt");
    // A new code in the fragment of the same tab (a hash-only navigation) starts a new attempt and ends the last: the refusal of an old
    // attempt is never shown over the new one.
    assert!(js.contains("addEventListener(\"hashchange\", begin)"), "a hash-only navigation starts again");
    let fail = js.find("const fail = () => {").expect("the refusal");
    let after_fail: String = js[fail..].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(after_fail.starts_with("const fail = () => { if (!current()) return;"), "a superseded attempt shows nothing");
    // A link that breaks across lines in a narrow terminal is not needed: the page takes the code pasted, and puts it where the link would.
    assert!(body.contains(r#"id="paste""#) && body.contains(r#"id="code""#), "the paste form is on the page");
    assert!(js.contains("location.hash = typed") && js.contains("paste.hidden = false"));
}

#[test]
fn the_served_ui_files_get_the_same_headers() {
    let shape = ensure_shape();
    let r = with_ui_headers(shape, "x".into_response());
    assert!(r.headers().get(header::CONTENT_SECURITY_POLICY).is_some());
    assert_eq!(r.headers().get(header::X_FRAME_OPTIONS).unwrap(), "DENY");
    assert_eq!(r.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(), "nosniff");
}

#[test]
fn the_ui_files_are_for_the_servers_own_addresses_only() {
    let shape = ensure_shape();
    assert!(ui_host_ok(shape, &headers(&[("host", HOST)])));
    assert!(ui_host_ok(shape, &headers(&[("host", "127.0.0.1:8080")])), "the one declared address");
    for bad in ["localhost:7777", "evil.example:7777", "127.0.0.1:7778", "127.0.0.1", ""] {
        assert!(!ui_host_ok(shape, &headers(&[("host", bad)])), "{bad:?}");
    }
    assert!(!ui_host_ok(shape, &HeaderMap::new()), "no Host is not the server's address");
}

#[tokio::test]
async fn a_ui_file_asked_for_by_another_name_is_refused_and_by_the_servers_own_is_served() {
    ensure_shape();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), "<!doctype html>agentmux-ui").unwrap();
    let router = crate::server::routes::with_frontend(Router::new(), dir.path()).with_state(test_state());
    let (status, _, body) = call(&router, request(Method::GET, "/", &[("host", "evil.example:7777")], "")).await;
    assert_eq!(status, 403, "{body}");
    assert!(!body.contains("agentmux-ui"));
    let (status, _, _) = call(&router, request(Method::GET, "/assets/app.js", &[("host", "localhost:7777")], "")).await;
    assert_eq!(status, 403);
    let (status, hs, body) = call(&router, request(Method::GET, "/", &[("host", HOST)], "")).await;
    assert_eq!(status, 200);
    assert!(body.contains("agentmux-ui") && hs.get(header::CONTENT_SECURITY_POLICY).is_some());
}

fn release_status(current: &str, latest: &str) -> crate::backend::update::check::AppUpdateStatus {
    crate::backend::update::check::AppUpdateStatus {
        state: if current == latest { "up-to-date" } else { "available" }.into(),
        current: current.into(),
        latest: Some(latest.into()),
        url: None,
        notes: None,
        published_at: None,
        checked_ms: 0,
        install: "headless-user".into(),
        asset: None,
        can_download: true,
        download_blocked: None,
        download: None,
        install_first: None,
        behind: Vec::new(),
        upgrade_notice: None,
        rev: 0,
    }
}

#[tokio::test]
async fn the_update_route_answers_the_plan_to_a_proved_caller_and_to_nobody_else() {
    let _one = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    let answer = open.ask(&router, "/auth/update", r#"{"action":"status"}"#).await;
    let plan = serde_json::from_str::<serde_json::Value>(&answer).unwrap()["plan"].clone();
    assert!(plan["current"].is_string() && plan["install"].is_string(), "{answer}");
    // No proof, a request from a page, a word it does not know, and a body it cannot read are all the same refusal.
    let unsigned = request(Method::POST, "/auth/update", &[("host", HOST)], r#"{"action":"status"}"#);
    assert_eq!(call(&router, unsigned).await.0, 403);
    assert_eq!(call(&router, from_page("/auth/update", r#"{"action":"status"}"#)).await.0, 403);
    let (req, _) = open.command("/auth/update", r#"{"action":"format-the-disk"}"#);
    assert_eq!(call(&router, req).await.0, 403);
    let (req, _) = open.command("/auth/update", "not json");
    assert_eq!(call(&router, req).await.0, 403);
}

// The account: anyone with the key may look at how it stands (without its email), and only the person's own run may start a
// sign-in, end one or sign out.
#[tokio::test]
async fn the_account_route_shows_how_it_stands_to_a_proved_caller_and_changes_it_only_for_the_person() {
    let _one = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    let seen = open.ask_raw(&router, "/auth/account", r#"{"action":"status"}"#).await;
    let answer = serde_json::from_str::<serde_json::Value>(&seen).unwrap()["answer"].clone();
    assert_eq!(answer["result"], "status", "{seen}");
    assert!(answer["email"].is_null() && answer["offered"].is_boolean() && answer["login_state"].is_string(), "{seen}");
    for action in ["begin", "code", "cancel", "disconnect"] {
        for how in [ConfirmHow::Refused("agent:opaz".into()), ConfirmHow::Unknown, ConfirmHow::Forwarded] {
            let body = format!(r#"{{"action":"{action}"}}"#);
            let answer = open.ask_from(&router, "/auth/account", &body, how.clone()).await;
            assert!(answer.contains("not_person"), "{action} {how:?}: {answer}");
        }
        let answer = open.ask_raw(&router, "/auth/account", &format!(r#"{{"action":"{action}"}}"#)).await;
        assert!(answer.contains("not_person"), "{action}: {answer}");
    }
    // No proof, a request from a page, a word it does not know and a body it cannot read are all the same refusal.
    let unsigned = request(Method::POST, "/auth/account", &[("host", HOST)], r#"{"action":"status"}"#);
    assert_eq!(call(&router, unsigned).await.0, 403);
    assert_eq!(call(&router, from_page("/auth/account", r#"{"action":"status"}"#)).await.0, 403);
    for body in [r#"{"action":"delete-everything"}"#, "not json"] {
        let (req, _) = open.command("/auth/account", body);
        assert_eq!(call(&router, req).await.0, 403);
    }
}

#[tokio::test]
async fn a_cancel_from_anything_but_the_persons_own_run_is_not_taken() {
    let _one = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    for how in [ConfirmHow::Refused("agent:opaz".into()), ConfirmHow::Unknown, ConfirmHow::Forwarded] {
        let answer = open.ask_from(&router, "/auth/update", r#"{"action":"cancel"}"#, how.clone()).await;
        assert!(answer.contains("not_person"), "{how:?}: {answer}");
    }
    // A bare connection with no process to find is not the person's either.
    let answer = open.ask_raw(&router, "/auth/update", r#"{"action":"cancel"}"#).await;
    assert!(answer.contains("not_person"), "{answer}");
}

#[tokio::test]
async fn an_upgrade_is_never_started_for_a_run_that_is_not_the_persons_own() {
    use crate::server::local_session_update::{decide, UpdateAnswer};
    let state = test_state();
    let available = release_status("0.60.54", "0.60.55");
    // An agent's run files a request in its name; an agent this server does not know has none to file, so nothing happens.
    for how in [ConfirmHow::Refused("agent:ghost".into()), ConfirmHow::Refused("not-an-agent".into()), ConfirmHow::Unknown, ConfirmHow::Forwarded] {
        let answer = decide(&state, &how, &available, None, false).await;
        let UpdateAnswer::NotPerson { message } = &answer else { panic!("{how:?}: {answer:?}") };
        let terminal = if cfg!(target_os = "linux") { "in a terminal they logged in to (a plain ssh login or tmux, " } else { "in their own terminal, " };
        assert!(message.contains(terminal), "{message}");
        assert_eq!(message.contains("update:autoapply"), cfg!(any(target_os = "linux", target_os = "macos")) && how == ConfirmHow::Unknown, "a scheduled job is told what works instead: {message}");
    }
    // Whoever asks, the same rule says what may be installed.
    let current = release_status("0.60.55", "0.60.55");
    assert_eq!(decide(&state, &ConfirmHow::Outside(Proof::Terminal), &current, None, false).await, UpdateAnswer::UpToDate { current: "0.60.55".into() });
    assert!(matches!(decide(&state, &ConfirmHow::Outside(Proof::Terminal), &available, Some("0.60.99"), false).await, UpdateAnswer::Unavailable { .. }));
    let mut blocked = available.clone();
    blocked.can_download = false;
    assert!(matches!(decide(&state, &ConfirmHow::Outside(Proof::Terminal), &blocked, None, false).await, UpdateAnswer::Unavailable { .. }));
}

#[tokio::test]
async fn a_rollback_starts_nothing_here_whoever_asks_and_says_why() {
    let _one = ONE_AT_A_TIME.lock().await;
    ensure_shape();
    let router = build_router(test_state());
    let mut open = Open::connect(&router).await;
    // This server is not a Headless install that upgrades itself, so there is nothing to go back to, for the person's own run
    // and for an agent's alike; nothing is started and no request is filed.
    for how in [ConfirmHow::Outside(Proof::Terminal), ConfirmHow::Refused("agent:opaz".into()), ConfirmHow::Unknown] {
        let answer = open.ask_from(&router, "/auth/update", r#"{"action":"rollback"}"#, how.clone()).await;
        assert!(answer.contains("unavailable") && !answer.contains("rollback_started") && !answer.contains("rollback_requested"), "{how:?}: {answer}");
    }
}

/// A host agent's grant is no sign-in: these routes admit a browser only on the person's confirmed code, so the grant
/// obtains no session to open the app's socket with.
#[tokio::test]
async fn a_host_agents_grant_is_not_accepted_on_any_sign_in_route() {
    ensure_shape();
    let router = build_router(test_state());
    let grant = crate::backend::host_grant::key_for_block("hg-sign-in-routes", "a-token");
    for path in ["/auth/code", "/auth/pending", "/auth/confirm", "/auth/logout", "/auth/sessions", "/auth/sessions/end", "/auth/shutdown", "/auth/restart", "/auth/health", "/auth/update-status", "/auth/enter", "/auth/wait", "/auth/signout", "/auth/signout-all"] {
        let req = request(Method::POST, path, &[("host", HOST), (AUTH_KEY_HEADER, &grant)], r#"{"code":"x","accept":true}"#);
        let (status, headers, body) = call(&router, req).await;
        assert_eq!((status, body.as_str()), (403, "not accepted"), "{path}");
        assert!(headers.get("set-cookie").is_none(), "{path} set a cookie");
    }
}
