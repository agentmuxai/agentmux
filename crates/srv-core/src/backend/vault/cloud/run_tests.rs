// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Whole runs for a Vault, against a stand-in of the service that keeps what it is pushed and gives it back. Every value
//! is invented.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use agentmux_common::jekt_sign::{generate_lan_keypair, wan_instance_id};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

use super::*;
use crate::backend::storage::vault::{VaultInfoRow, VaultRow};
use crate::backend::user_sync::members::{Change, Subject};
use crate::backend::user_sync::ops;
use crate::backend::vault::cloud::canon;
use crate::backend::vault::cloud::store::{Kept, Unread};
use crate::backend::vault::seal::{self, Parts};
use crate::backend::vault::sync_record::Known;
use crate::backend::vault::vaults;

const NOW: i64 = 1_800_000_000_000;
const VAULT: &str = "vault-made-up";
const ISSUER: &str = "https://issuer.example.test/pool";

/// What the stand-in does with the next push it is sent.
enum OnPush {
    /// Keeps it and gives no answer to use.
    KeptUnheard,
    /// Neither keeps it nor gives an answer to use.
    Lost,
    /// Says no.
    Refused,
}

#[derive(Default)]
struct Service {
    parts: BTreeMap<String, String>,
    heads: Vec<Value>,
    lists: Vec<Value>,
    rows: Vec<Value>,
    next: VecDeque<OnPush>,
    /// The collection each push named.
    pushed: Vec<String>,
}

fn generation(head: &Value) -> u64 {
    head["generation"].as_u64().unwrap()
}

impl Service {
    fn keep(&mut self, push: &Value) {
        let head = push["head"].clone();
        for header in push["records"].as_array().unwrap() {
            let mut row = header.clone();
            row["gen"] = head["generation"].clone();
            self.rows.push(row);
        }
        if !push["member_list"].is_null() {
            self.lists.push(push["member_list"].clone());
        }
        self.heads.push(head);
    }

    fn push(&mut self, push: Value) -> (&'static str, Value) {
        self.pushed.push(push["head"]["collection"].as_str().unwrap().to_string());
        let at = self.heads.last().map_or(0, generation);
        match self.next.pop_front() {
            Some(OnPush::KeptUnheard) => {
                self.keep(&push);
                ("500 Internal Server Error", json!({}))
            }
            Some(OnPush::Lost) => ("500 Internal Server Error", json!({})),
            Some(OnPush::Refused) => ("403 Forbidden", json!({ "error": "not-allowed" })),
            None if push["base_generation"].as_u64() != Some(at) => ("409 Conflict", json!({ "error": "conflict" })),
            None => {
                self.keep(&push);
                ("200 OK", json!({}))
            }
        }
    }

    fn answer(&mut self, method: &str, target: &str, body: &str) -> (&'static str, Value) {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let param = |name: &str| query.split('&').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('=')).unwrap_or("");
        let sent = || serde_json::from_str::<Value>(body).unwrap();
        let missing = ("404 Not Found", json!({ "error": "not-found" }));
        let segments: Vec<&str> = path.trim_start_matches("/vault-sync/").split('/').collect();
        match (method, segments.as_slice()) {
            ("POST", ["machines"]) => ("201 Created", json!({})),
            ("PUT", ["c", _, "parts", _]) => {
                self.parts.insert(param("v").to_string(), sent()["data"].as_str().unwrap().to_string());
                ("200 OK", json!({}))
            }
            ("POST", ["c", _, "push"]) => self.push(sent()),
            ("GET", ["c", ..]) if self.heads.is_empty() => missing,
            ("GET", ["c", _, "head"]) => ("200 OK", json!({ "head": self.heads.last() })),
            ("GET", ["c", _, "headlog"]) => {
                let since: u64 = param("since").parse().unwrap();
                let heads: Vec<&Value> = self.heads.iter().filter(|head| generation(head) > since).collect();
                ("200 OK", json!({ "heads": heads, "more": false }))
            }
            ("GET", ["c", _, "members"]) => ("200 OK", json!({ "members": self.lists })),
            ("GET", ["c", _, "records"]) => ("200 OK", json!({ "records": self.rows })),
            ("GET", ["c", _, "parts", _]) => ("200 OK", json!({ "data": self.parts.get(param("v")) })),
            _ => missing,
        }
    }
}

/// The text of one request, read until the body it announces is all there.
async fn request_of(stream: &mut tokio::net::TcpStream) -> String {
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let text = String::from_utf8_lossy(&got).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse::<usize>().ok());
            if body.len() >= length.unwrap_or(0) {
                return text;
            }
        }
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => return text,
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    }
}

async fn serve() -> (String, Arc<Mutex<Service>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let service = Arc::new(Mutex::new(Service::default()));
    let kept = service.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let text = request_of(&mut stream).await;
            let (head, body) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
            let mut line = head.split_whitespace();
            let (method, target) = (line.next().unwrap_or(""), line.next().unwrap_or(""));
            let (status, answer) = kept.lock().unwrap().answer(method, target, body);
            let answer = answer.to_string();
            let reply = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
            let _ = stream.write_all(reply.as_bytes()).await;
        }
    });
    (format!("http://{addr}/vault-sync"), service)
}

#[derive(Default)]
struct Mem(RefCell<BTreeMap<String, Kept>>);

impl KeptStore for Mem {
    fn read(&self, vault_id: &str) -> Result<Option<Kept>, Unread> {
        Ok(self.0.borrow().get(vault_id).cloned())
    }

    fn write(&self, vault_id: &str, kept: &Kept) -> bool {
        self.0.borrow_mut().insert(vault_id.to_string(), kept.clone());
        true
    }

    fn remove(&self, vault_id: &str) -> bool {
        self.0.borrow_mut().remove(vault_id);
        true
    }
}

struct Computer {
    store: Store,
    public: [u8; 32],
    private: [u8; 32],
    marks: Mem,
    base: String,
    service: Arc<Mutex<Service>>,
    /// What the sync loop says may be written.
    writable: RefCell<BTreeSet<String>>,
}

fn entry(id: &str, label: &str) -> VaultRow {
    let parts = Parts(BTreeMap::from([("secret".to_string(), "invented-value-0001".to_string())]));
    VaultRow {
        id: id.into(),
        kind: "api-key".into(),
        label: label.into(),
        fields: "{}".into(),
        tags: "[]".into(),
        sealed: seal::seal(&seal::test_key(), id, &parts).unwrap(),
        created_at: 1,
        updated_at: 1,
        last_used_at: 0,
        vault_id: VAULT.into(),
    }
}

async fn computer() -> Computer {
    let store = Store::open_in_memory().unwrap();
    store.apply_identity_schema_for_tests().unwrap();
    store.vault_add(&VaultInfoRow { id: VAULT.into(), name: "Work".into(), agents: "all".into(), agent_ids: "[]".into(), position: 1, created_at: 1 }).unwrap();
    store.vault_insert(&entry("entry-1", "Invoice provider key")).unwrap();
    let (public, private) = generate_lan_keypair([4; 32]);
    let (base, service) = serve().await;
    Computer { store, public, private, marks: Mem::default(), base, service, writable: RefCell::default() }
}

impl Computer {
    async fn run_as(&self, account: &str) -> Outcome {
        self.run_by(&wan_instance_id(&self.public), account).await
    }

    async fn run_by(&self, instance_id: &str, account: &str) -> Outcome {
        let me = Identity { instance_id, public_key: self.public, private_key: self.private };
        let key = seal::test_key();
        let profiles = Known(&[]);
        let writable = self.writable.borrow().clone();
        let run = Run { store: &self.store, me: &me, host_label: "Desk", key: &key, marks: &self.marks, profiles: &profiles, vault_id: VAULT, now_ms: NOW, writable: &writable };
        let client = Client::stand_in(&self.base, &self.private, ISSUER);
        let token = format!("e30.{}.sig", canon::b64u(json!({ "iss": ISSUER }).to_string().as_bytes()));
        let sign_in = SignIn { access_token: Zeroizing::new(token), sub: account.into() };
        once(&run, &client, &sign_in).await.unwrap()
    }

    async fn run(&self) -> Outcome {
        self.run_as("account-a").await
    }

    fn seen(&self) -> Option<u64> {
        self.marks.0.borrow().get(VAULT).and_then(|kept| kept.seen.as_ref().map(|seen| seen.generation))
    }

    fn pending(&self) -> bool {
        self.marks.0.borrow().get(VAULT).is_some_and(|kept| kept.pending.is_some())
    }

    fn then(&self, next: OnPush) {
        self.service.lock().unwrap().next.push_back(next);
    }

    fn heads(&self) -> usize {
        self.service.lock().unwrap().heads.len()
    }
}

const SENT: Outcome = Outcome::Saved { sent: true, left_out: 0 };
const NOTHING_NEW: Outcome = Outcome::Saved { sent: false, left_out: 0 };

#[tokio::test]
async fn a_copy_is_founded_and_then_follows_what_changes() {
    let a = computer().await;
    assert_eq!(a.run().await, SENT);
    assert_eq!((a.seen(), a.pending(), a.heads()), (Some(1), false, 1));
    assert_eq!(a.service.lock().unwrap().rows.len(), 1, "the entry is in the copy");
    assert_eq!(a.run().await, NOTHING_NEW);
    assert_eq!(a.heads(), 1);

    let mut edited = a.store.vault_get("entry-1").unwrap().unwrap();
    edited.label = "Invoice provider key (live)".into();
    a.store.vault_update(&edited).unwrap();
    assert_eq!(a.run().await, SENT);
    assert_eq!((a.seen(), a.heads()), (Some(2), 2));

    a.store.vault_delete("entry-1").unwrap();
    assert_eq!(a.run().await, SENT);
    assert_eq!(a.seen(), Some(3));
    let last = a.service.lock().unwrap().rows.last().cloned().unwrap();
    assert_eq!((last["gen"].as_u64(), last["tombstone"].as_bool()), (Some(3), Some(true)));
    assert_eq!(a.run().await, NOTHING_NEW);
}

#[tokio::test]
async fn a_computer_the_vault_s_members_do_not_name_sends_nothing() {
    let a = computer().await;
    // A member goes by the id its key gives it, and this is not that.
    assert_eq!(a.run_by("computer-a", "account-a").await, Outcome::NotAMember);
    assert_eq!((a.heads(), a.pending()), (0, false));
}

#[tokio::test]
async fn a_vault_other_computers_hold_waits_until_this_one_may_write() {
    let a = computer().await;
    let other = Subject::machine(&[9; 32], &crate::backend::jekt_seal::box_public(&[9; 32]).unwrap(), "Laptop").unwrap();
    let id = wan_instance_id(&a.public);
    let me = Identity { instance_id: &id, public_key: a.public, private_key: a.private };
    let collection = within_keyed(&a.store, &me, false, NOW, Some(seal::test_key()), |ctx| {
        let collection = sharing::turn_on_cloud(ctx, VAULT, "Desk").unwrap();
        ops::change(ctx, &collection, Change::Add { member: other }).unwrap();
        collection
    })
    .unwrap();
    assert_eq!(a.run().await, Outcome::Held);
    assert_eq!((a.heads(), a.pending()), (0, false));
    a.writable.borrow_mut().insert(collection);
    assert_eq!(a.run().await, SENT);
}

#[tokio::test]
async fn a_push_the_service_has_but_never_answered_is_found_and_not_made_twice() {
    let a = computer().await;
    a.then(OnPush::KeptUnheard);
    assert_eq!(a.run().await, Outcome::Waiting);
    assert_eq!((a.seen(), a.pending()), (None, true));
    assert_eq!(a.run().await, SENT);
    assert_eq!((a.seen(), a.pending(), a.heads()), (Some(1), false, 1));
}

#[tokio::test]
async fn a_push_that_did_not_arrive_is_sent_again_as_it_was() {
    let a = computer().await;
    a.then(OnPush::Lost);
    assert_eq!(a.run().await, Outcome::Waiting);
    assert_eq!(a.run().await, SENT);
    assert_eq!((a.seen(), a.heads()), (Some(1), 1));
    let pushed = a.service.lock().unwrap().pushed.clone();
    assert_eq!((pushed.len(), &pushed[0]), (2, &pushed[1]));
}

#[tokio::test]
async fn a_refused_founding_is_tried_again_under_the_same_id() {
    let a = computer().await;
    a.then(OnPush::Refused);
    assert_eq!(a.run().await, Outcome::Refused("not-allowed".into()));
    assert_eq!((a.seen(), a.pending(), a.heads()), (None, false, 0));
    assert_eq!(a.run().await, SENT);
    let pushed = a.service.lock().unwrap().pushed.clone();
    assert_eq!((pushed.len(), &pushed[0]), (2, &pushed[1]));
}

#[tokio::test]
async fn a_copy_written_since_it_was_last_seen_is_left_alone() {
    let a = computer().await;
    assert_eq!(a.run().await, SENT);
    let before = a.marks.0.borrow().get(VAULT).cloned().unwrap();
    let mut edited = a.store.vault_get("entry-1").unwrap().unwrap();
    edited.label = "Renamed".into();
    a.store.vault_update(&edited).unwrap();
    assert_eq!(a.run().await, SENT);
    // This computer as it was before its second push.
    a.marks.write(VAULT, &before);
    assert_eq!(a.run().await, Outcome::Newer);
    assert_eq!(a.heads(), 2);
}

#[tokio::test]
async fn a_vault_with_a_copy_in_the_cloud_is_deleted_like_any_empty_one() {
    let a = computer().await;
    assert_eq!(a.run().await, SENT);
    assert!(vaults::remove_by_person(&a.store, VAULT).unwrap_err().contains("still holds entries"));
    assert_eq!(sharing::list_if_any(&a.store).unwrap().len(), 1, "a refused delete drops nothing");
    a.store.vault_delete("entry-1").unwrap();
    vaults::remove_by_person(&a.store, VAULT).unwrap();
    assert!(sharing::list_if_any(&a.store).unwrap().is_empty());
}

#[tokio::test]
async fn another_account_s_sign_in_sends_nothing_for_the_copy() {
    let a = computer().await;
    assert_eq!(a.run().await, SENT);
    let mut edited = a.store.vault_get("entry-1").unwrap().unwrap();
    edited.label = "Renamed".into();
    a.store.vault_update(&edited).unwrap();
    assert_eq!(a.run_as("account-b").await, Outcome::OtherAccount);
    assert_eq!(a.heads(), 1);
}
