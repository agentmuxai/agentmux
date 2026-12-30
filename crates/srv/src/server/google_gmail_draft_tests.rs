// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The draft tools as an agent calls them: the tool's JSON body in and the server's answer out, against a stand-in Gmail
// that keeps its draft, so that the person can change it between two calls. Nothing here reaches Google.

use std::sync::Mutex;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::*;
use crate::backend::google::{GoogleHttp, GoogleRequest};
use crate::backend::storage::google_grants::GrantLevel;
use crate::identity::oauth_tokens::{HttpReply, OAuthHttp, TokenSecrets};

/// Gmail as far as one draft and one thread go.
struct StandIn(Mutex<Held>);

struct Held {
    id: &'static str,
    /// What the draft holds, as Gmail would show it.
    payload: Value,
    /// A new message for every save.
    version: u32,
    /// How often the draft was written over.
    writes: u32,
    /// The mail of the last draft made.
    created: String,
}

impl Held {
    fn saved(&self) -> Value {
        json!({ "id": self.id, "message": { "id": format!("m{}", self.version), "threadId": "t1" } })
    }
    fn draft(&self) -> Value {
        json!({ "id": self.id, "message": { "id": format!("m{}", self.version), "threadId": "t1", "payload": self.payload } })
    }
}

impl StandIn {
    fn new(id: &'static str) -> Self {
        StandIn(Mutex::new(Held { id, payload: Value::Null, version: 0, writes: 0, created: String::new() }))
    }
    /// The person changes the draft in Gmail and it is saved.
    fn person_saves(&self, payload: Value) {
        let mut held = self.0.lock().unwrap();
        held.version += 1;
        held.payload = payload;
    }
    fn writes(&self) -> u32 {
        self.0.lock().unwrap().writes
    }
    fn payload(&self) -> Value {
        self.0.lock().unwrap().payload.clone()
    }
    fn created(&self) -> String {
        self.0.lock().unwrap().created.clone()
    }
}

/// A mail that has come in, and after it a draft nobody has sent.
fn thread() -> Value {
    let message = |id: &str, label: &str| json!({ "id": id, "labelIds": [label], "payload": { "headers": [
        { "name": "Message-ID", "value": format!("<{id}@mail.example>") },
        { "name": "Subject", "value": "Lunch?" },
    ] } });
    json!({ "id": "t1", "messages": [message("got", "INBOX"), message("unsent", "DRAFT")] })
}

fn mail_of(req: &GoogleRequest) -> String {
    let raw = req.body.as_ref().and_then(|b| b.pointer("/message/raw")).and_then(Value::as_str).expect("a mail");
    String::from_utf8(URL_SAFE_NO_PAD.decode(raw).unwrap()).unwrap()
}

impl GoogleHttp for StandIn {
    async fn send(&self, req: &GoogleRequest, _token: &str) -> Result<HttpReply, String> {
        let mut held = self.0.lock().unwrap();
        let path = req.url.trim_start_matches("https://gmail.googleapis.com/gmail/v1/users/me").to_string();
        let own = format!("/drafts/{}", held.id);
        let body = match (req.method.as_str(), path.as_str()) {
            ("GET", "/threads/t1") => thread(),
            ("POST", "/drafts") => {
                held.created = mail_of(req);
                held.version += 1;
                held.payload = plain("as the agent wrote it");
                held.saved()
            }
            ("GET", p) if p == own => held.draft(),
            ("PUT", p) if p == own => {
                held.writes += 1;
                held.version += 1;
                held.payload = plain("written over");
                held.saved()
            }
            (method, p) => return Err(format!("the stand-in has no {method} {p}")),
        };
        Ok(HttpReply { status: 200, body })
    }
}

struct Token;

impl TokenSecrets for Token {
    async fn get(&self, _account_id: &str) -> Result<Option<Zeroizing<String>>, String> {
        let far = chrono::Utc::now().timestamp() + 3600;
        Ok(Some(Zeroizing::new(json!({ "access_token": "a-live", "refresh_token": "r", "expires_at": far }).to_string())))
    }
    async fn put(&self, _account_id: &str, _value: &str) -> Result<(), String> {
        Ok(())
    }
}

struct NoRefresh;

impl OAuthHttp for NoRefresh {
    async fn post_form(&self, url: &str, _params: &[(&str, String)]) -> Result<HttpReply, String> {
        Err(format!("the token is good for an hour: {url}"))
    }
    async fn get_bearer(&self, url: &str, _token: &str) -> Result<HttpReply, String> {
        Err(format!("the token is good for an hour: {url}"))
    }
}

struct NobodyAsked;

impl Approver for NobodyAsked {
    async fn ask(&self, _def: &AgentDefinition, title: String, _message: String, _yes: &str, _no: &str) -> Result<Answer, String> {
        Err(format!("a draft asks nobody: {title}"))
    }
}

/// An agent that may write the mail of one account.
fn ready() -> (AppState, AgentDefinition) {
    let state = crate::server::tests::test_state();
    let mut def = crate::backend::storage::agents::test_agent_def("def-1", "Naki", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let mut acct = crate::identity::oauth_tokens::tests::oauth_account("acc-1", "google", "cid");
    acct.context["email"] = json!("me@example.com");
    acct.context["granted_scopes"] = json!(["gmail.readonly", "gmail.compose", "gmail.modify"].map(|s| format!("https://www.googleapis.com/auth/{s}")));
    state.identity_store.identity_upsert(&acct).unwrap();
    state.identity_store.agent_identity_link("def-1", "acc-1", "google").unwrap();
    state.identity_store.google_grant_set("def-1", "acc-1", "gmail", Some(GrantLevel::Write), 1).unwrap();
    (state, def)
}

/// The tool call `body`, as `POST /api/v1/google/gmail` takes it, and the `result` it answers.
async fn call((state, def): &(AppState, AgentDefinition), gmail: &StandIn, body: Value) -> Value {
    let deps = CallDeps { google: gmail, oauth: &NoRefresh, secrets: &Token, mstore: &state.mstore, id_store: &state.id_store, identity_store: &state.identity_store };
    let body: GmailBody = serde_json::from_value(body).unwrap();
    let answer = gmail_answer(&deps, &NobodyAsked, def, &body).await;
    let status = answer.status();
    let bytes = axum::body::to_bytes(answer.into_body(), 1 << 20).await.unwrap();
    let out: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, StatusCode::OK, "{out}");
    out["result"].clone()
}

fn create() -> Value {
    json!({ "action": "create_draft", "to": ["bob@example.com"], "subject": "Hello", "body": "Hi" })
}

fn update(id: &str, version: Option<&str>) -> Value {
    let mut body = json!({ "action": "update_draft", "draft_id": id, "to": ["bob@example.com"], "subject": "Hello", "body": "Hey" });
    if let Some(version) = version {
        body["draft_version"] = json!(version);
    }
    body
}

fn text(body: &str) -> Value {
    json!({ "mimeType": "text/plain", "body": { "data": URL_SAFE_NO_PAD.encode(body) } })
}

fn plain(body: &str) -> Value {
    let mut part = text(body);
    part["headers"] = json!([{ "name": "To", "value": "bob@example.com" }, { "name": "Subject", "value": "Hello" }]);
    part
}

fn with_part(kind: &str, filename: &str) -> Value {
    json!({ "mimeType": "multipart/mixed", "headers": [{ "name": "To", "value": "bob@example.com" }], "parts": [
        text("Hi"),
        { "mimeType": kind, "filename": filename, "body": { "attachmentId": "A1", "size": 10 } },
    ] })
}

#[tokio::test]
async fn a_draft_edited_between_two_calls_is_not_written_over() {
    let who = ready();
    let gmail = StandIn::new("r-srv-edited");
    call(&who, &gmail, create()).await;
    gmail.person_saves(plain("Hi, and my own line"));
    for _ in 0..2 {
        let out = call(&who, &gmail, update("r-srv-edited", None)).await;
        assert_eq!(out["updated"], false, "{out}");
        assert_eq!(out["now"]["body"], "Hi, and my own line");
        assert_eq!(out["draft_version"], "m2");
    }
    assert_eq!(gmail.writes(), 0);
    assert_eq!(gmail.payload(), plain("Hi, and my own line"));
    // With the version it was shown, the agent writes its merged text.
    let out = call(&who, &gmail, update("r-srv-edited", Some("m2"))).await;
    assert_eq!(out["draft_id"], "r-srv-edited", "{out}");
    assert_eq!(gmail.writes(), 1);
}

#[tokio::test]
async fn a_draft_with_an_attachment_is_never_written_over() {
    let who = ready();
    let gmail = StandIn::new("r-srv-file");
    call(&who, &gmail, create()).await;
    gmail.person_saves(with_part("application/pdf", "q3.pdf"));
    for version in [None, Some("m2")] {
        let out = call(&who, &gmail, update("r-srv-file", version)).await;
        assert_eq!(out["updated"], false, "{out}");
        assert!(out["now"]["attachments"][0].as_str().unwrap().contains("q3.pdf"), "{out}");
    }
    assert_eq!(gmail.writes(), 0);
    assert_eq!(gmail.payload(), with_part("application/pdf", "q3.pdf"));
}

#[tokio::test]
async fn a_draft_with_a_pasted_picture_is_never_written_over() {
    let who = ready();
    let gmail = StandIn::new("r-srv-picture");
    call(&who, &gmail, create()).await;
    gmail.person_saves(with_part("image/png", ""));
    for version in [None, Some("m2")] {
        let out = call(&who, &gmail, update("r-srv-picture", version)).await;
        assert_eq!(out["updated"], false, "{out}");
        assert!(out["now"]["attachments"][0].as_str().unwrap().starts_with("image/png"), "{out}");
    }
    assert_eq!(gmail.writes(), 0);
    assert_eq!(gmail.payload(), with_part("image/png", ""));
}

#[tokio::test]
async fn a_new_reply_draft_answers_the_mail_not_the_unsent_draft() {
    let who = ready();
    let gmail = StandIn::new("r-srv-reply");
    let mut body = create();
    body["thread_id"] = json!("t1");
    call(&who, &gmail, body).await;
    let mail = gmail.created();
    assert!(mail.contains("In-Reply-To: <got@mail.example>"), "{mail}");
    assert!(!mail.contains("unsent@mail.example"), "{mail}");
}
