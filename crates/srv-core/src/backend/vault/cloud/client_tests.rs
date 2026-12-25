// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The calls to the cloud Vault service, against a local stand-in. Every value is invented.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::backend::vault::cloud::push;
use crate::backend::vault::cloud::record::Content;
use crate::backend::vault::sync_seal::Version;
use crate::muxbus::discovery::STAGING_HOSTS;

const SEED: [u8; 32] = [3u8; 32];

const ISSUER: &str = "https://issuer.example.test/pool";

/// A sign-in whose token names `issuer`.
fn sign_in_from(issuer: &str) -> SignIn {
    let token = format!("e30.{}.sig", canon::b64u(json!({ "iss": issuer }).to_string().as_bytes()));
    SignIn { access_token: Zeroizing::new(token), sub: "11111111-2222-3333-4444-555555555555".into() }
}

fn sign_in() -> SignIn {
    sign_in_from(ISSUER)
}

/// What the stand-in was sent: each request as text.
type Seen = Arc<Mutex<Vec<String>>>;

/// Whether `bytes` hold the headers and all of the body they announce.
fn whole(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let Some((head, body)) = text.split_once("\r\n\r\n") else { return false };
    let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse::<usize>().ok());
    body.len() >= length.unwrap_or(0)
}

/// A status, extra headers and a body.
type Answer = (&'static str, String, &'static str);

/// A stand-in that answers every request with `status`, `extra` headers and `body`.
async fn stand_in(status: &'static str, extra: String, body: &'static str) -> (String, Seen) {
    stand_in_in_turn(vec![(status, extra, body)]).await
}

/// A stand-in that gives `answers` in turn, and the last of them from then on.
async fn stand_in_in_turn(answers: Vec<Answer>) -> (String, Seen) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen: Seen = Seen::default();
    let record = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut got = Vec::new();
            let mut buf = [0u8; 2048];
            while !whole(&got) {
                match stream.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                }
            }
            let nth = {
                let mut record = record.lock().unwrap();
                record.push(String::from_utf8_lossy(&got).into_owned());
                record.len() - 1
            };
            let (status, extra, body) = &answers[nth.min(answers.len() - 1)];
            let answer = format!("HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });
    (format!("http://{addr}/vault-sync"), seen)
}

fn client_of(base: &str, https_only: bool) -> Client {
    Client { http: http_client(https_only).unwrap(), base: base.to_string(), seed: Zeroizing::new(SEED), issuer: ISSUER.to_string() }
}

/// A client for a stand-in, which speaks plain HTTP.
fn client(base: &str) -> Client {
    client_of(base, false)
}

fn header<'a>(sent: &'a str, name: &str) -> &'a str {
    sent.lines()
        .find_map(|line| line.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim()))
        .unwrap_or("")
}

#[test]
fn only_the_switch_on_a_staging_install_reaches_the_service() {
    let on = Value::Bool(true);
    assert!(allowed(Some(&on), &Gateway::Staging, false));
    for switch in [None, Some(Value::Bool(false)), Some(json!("true")), Some(json!("https://other.example.test"))] {
        assert!(!allowed(switch.as_ref(), &Gateway::Staging, false), "{switch:?}");
    }
    assert!(!allowed(Some(&on), &Gateway::Production, false));
    assert!(!allowed(Some(&on), &Gateway::Custom("gateway.example.org".into()), false));
    assert!(!allowed(Some(&on), &Gateway::Staging, true), "the environment variable's sign-in is not staging's");
}

#[test]
fn the_address_is_one_of_staging_s() {
    let url = url::Url::parse(STAGING_BASE).unwrap();
    assert_eq!((url.scheme(), url.path(), url.port()), ("https", "/vault-sync", None));
    assert!(STAGING_HOSTS.contains(&url.host_str().unwrap()));
}

#[tokio::test]
async fn a_call_is_signed_over_what_is_sent() {
    let (base, seen) = stand_in("201 Created", String::new(), "{}").await;
    client(&base).register(&sign_in()).await.unwrap();
    let sent = seen.lock().unwrap()[0].clone();
    assert!(sent.starts_with("POST /vault-sync/machines HTTP/1.1\r\n"), "{sent}");
    assert_eq!(header(&sent, "authorization"), format!("Bearer {}", sign_in().access_token.as_str()));
    let body = sent.split_once("\r\n\r\n").unwrap().1;
    let asked: Value = serde_json::from_str(body).unwrap();
    assert_eq!(asked, json!({ "public_key": canon::b64u(&canon::public_of(&SEED)), "kind": "desktop" }));
    let nonce = canon::from_b64u::<16>(header(&sent, "x-av-nonce")).expect("a nonce of 16 bytes");
    let ts: u64 = header(&sent, "x-av-ts").parse().unwrap();
    let ask = request::Ask { sub: &sign_in().sub, method: "POST", path: "/vault-sync/machines", query: "", body: body.as_bytes() };
    for (name, value) in request::headers(&SEED, &ask, ts, &nonce).unwrap() {
        assert_eq!(header(&sent, name), value, "{name}");
    }
}

#[tokio::test]
async fn the_account_s_vaults_are_listed() {
    let listed = r#"{"collections":[{"id":"ab","kind":"vault","tier":"cloud","state":"active","created_at":1,"generation":4,"bytes":9,"admitted":false}]}"#;
    let (base, seen) = stand_in("200 OK", String::new(), listed).await;
    let got = client(&base).collections(&sign_in()).await.unwrap();
    assert_eq!(got, vec![Collection { id: "ab".into(), state: "active".into(), generation: 4, admitted: false }]);
    assert!(seen.lock().unwrap()[0].starts_with("GET /vault-sync/collections HTTP/1.1\r\n"));
}

#[tokio::test]
async fn a_refusal_carries_the_service_s_code() {
    let (base, _) = stand_in("403 Forbidden", String::new(), r#"{"error":"removed","message":"text that is not kept"}"#).await;
    let refused = Failed::Refused { status: 403, code: "removed".into() };
    assert_eq!(client(&base).register(&sign_in()).await, Err(refused));
    assert_eq!(code_of(br#"{"error":"<b>no</b> such"}"#), "bnobsuch");
    assert_eq!(code_of(br#"{"message":"Unauthorized"}"#), "");
}

#[tokio::test]
async fn no_answer_and_an_answer_that_cannot_be_used_are_away() {
    // Nothing listens on port 1.
    assert_eq!(client("http://127.0.0.1:1/vault-sync").register(&sign_in()).await, Err(Failed::Away));
    let (broken, _) = stand_in("500 Internal Server Error", String::new(), "{}").await;
    assert_eq!(client(&broken).register(&sign_in()).await, Err(Failed::Away));
    let (busy, _) = stand_in("429 Too Many Requests", String::new(), r#"{"error":"rate-limited"}"#).await;
    assert_eq!(client(&busy).register(&sign_in()).await, Err(Failed::Away));
    let (page, _) = stand_in("200 OK", String::new(), "<!doctype html>").await;
    assert_eq!(client(&page).collections(&sign_in()).await, Err(Failed::Away));
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let (elsewhere, reached) = stand_in("200 OK", String::new(), "{}").await;
    let (base, _) = stand_in("307 Temporary Redirect", format!("Location: {elsewhere}/machines\r\n"), "").await;
    assert_eq!(client(&base).register(&sign_in()).await, Err(Failed::Away));
    assert!(reached.lock().unwrap().is_empty(), "nothing was sent to the other address");
}

#[tokio::test]
async fn a_sign_in_staging_did_not_issue_is_not_sent() {
    let (base, seen) = stand_in("200 OK", String::new(), "{}").await;
    let not_a_token = SignIn { access_token: Zeroizing::new("made-up".into()), sub: sign_in().sub };
    for other in [sign_in_from("https://issuer.example.test/another-pool"), sign_in_from(""), not_a_token] {
        assert_eq!(client(&base).register(&other).await, Err(Failed::OtherSignIn));
    }
    assert!(seen.lock().unwrap().is_empty(), "nothing was sent");
}

#[test]
fn the_issuer_is_the_published_pool_s() {
    let pool = |region: &str, id: &str| CognitoSettings {
        domain: "https://auth.example.test".into(),
        client_id: "client".into(),
        region: region.into(),
        user_pool_id: id.into(),
        identity_providers: Vec::new(),
    };
    assert_eq!(issuer_of(&pool("region", "pool")).as_deref(), Some("https://cognito-idp.region.amazonaws.com/pool"));
    assert_eq!(issuer_of(&pool("", "pool")), None);
    assert_eq!(issuer_of(&pool("region", "")), None);
}

#[tokio::test]
async fn the_compiled_address_s_client_sends_nothing_over_plain_http() {
    let (base, seen) = stand_in("200 OK", String::new(), "{}").await;
    assert_eq!(client_of(&base, true).register(&sign_in()).await, Err(Failed::Away));
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_push_goes_to_its_collection_and_an_id_that_is_not_one_is_not_sent() {
    let (base, seen) = stand_in("200 OK", String::new(), "{}").await;
    let collection = "ab".repeat(16);
    let built = push::founding(&push::Founder { collection: &collection, seed: &SEED }, &[]);
    let push = built.ok().expect("it is built").push;
    for other in ["", "ab", "../machines", &"AB".repeat(16), &format!("{}?q=1", "ab".repeat(14))] {
        assert_eq!(client(&base).push(&sign_in(), other, &push).await, Err(Failed::Away), "{other}");
    }
    assert!(seen.lock().unwrap().is_empty(), "nothing was sent");
    client(&base).push(&sign_in(), &collection, &push).await.unwrap();
    assert!(seen.lock().unwrap()[0].starts_with(&format!("POST /vault-sync/c/{collection}/push HTTP/1.1\r\n")));
}

#[tokio::test]
async fn parts_go_up_before_the_push_that_names_them_and_again_when_one_is_not_there() {
    let ok: Answer = ("200 OK", String::new(), "{}");
    let missing: Answer = ("409 Conflict", String::new(), r#"{"error":"part-missing","missing":[0]}"#);
    let (base, seen) = stand_in_in_turn(vec![ok.clone(), missing, ok]).await;
    let collection = "ab".repeat(16);
    let version = Version::new(1_800_000_000_000, 0, "machine-a");
    let item = push::Item { id: "e_0000000000000001", version: &version, base: None, seq: 1, content: Content::Body(b"made-up") };
    let built = push::founding(&push::Founder { collection: &collection, seed: &SEED }, &[item]);
    let push = built.ok().expect("it is built").push;
    client(&base).push(&sign_in(), &collection, &push).await.unwrap();

    let sent = seen.lock().unwrap().clone();
    let put = format!("PUT /vault-sync/c/{collection}/parts/0?v={}&base=0 HTTP/1.1", push.head.parts[0].version_id);
    let post = format!("POST /vault-sync/c/{collection}/push HTTP/1.1");
    let lines: Vec<&str> = sent.iter().filter_map(|request| request.lines().next()).collect();
    assert_eq!(lines, [put.as_str(), post.as_str(), put.as_str(), post.as_str()]);
    let body = |request: &str| serde_json::from_str::<Value>(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body(&sent[0]), json!({ "data": push.parts[0].data, "sha256": push.parts[0].sha256 }));
    assert!(body(&sent[1]).get("parts").is_none(), "the push carries no part");
}

#[tokio::test]
async fn a_push_that_is_refused_for_another_reason_is_not_sent_again() {
    let (base, seen) = stand_in("409 Conflict", String::new(), r#"{"error":"conflict"}"#).await;
    let collection = "ab".repeat(16);
    let built = push::founding(&push::Founder { collection: &collection, seed: &SEED }, &[]);
    let push = built.ok().expect("it is built").push;
    let refused = Failed::Refused { status: 409, code: "conflict".into() };
    assert_eq!(client(&base).push(&sign_in(), &collection, &push).await, Err(refused));
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_answer_longer_than_is_read_is_not_taken_for_no_answer() {
    let long: &'static str = Box::leak("x".repeat(MAX_ANSWER_BYTES + 1).into_boxed_str());
    let (base, _) = stand_in("200 OK", String::new(), long).await;
    assert_eq!(client(&base).collections(&sign_in()).await, Err(Failed::TooLong));
}
