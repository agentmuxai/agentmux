// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The §2.3 table row by row (SPEC_WAN_JEKT_VERIFICATION_2026_09_24.md §5,
//! "Verifier"), against a stub directory.

use std::sync::{Arc, Mutex};

use base64::Engine as _;

use super::*;
use crate::backend::storage::wan_identity::WanIdentityStore;

const NOW: i64 = 1_790_000_000;

/// A stub directory: serves one record (or a status), and counts requests.
struct Stub {
    url: String,
    record_hits: Arc<Mutex<u32>>,
    instance_hits: Arc<Mutex<u32>>,
    _guard: tokio_util::sync::DropGuard,
}

#[derive(Clone)]
enum Serve {
    Record(WanKeyRecord),
    Status(axum::http::StatusCode),
}

async fn stub(serve: Serve, revoked: bool) -> Stub {
    // A bare `revoked: true` is what a forged answer looks like; a real one
    // carries the instance's signed revocation (`stub_with_status`).
    stub_with_status(serve, format!(r#"{{"instance_id":"x","revoked":{revoked}}}"#)).await
}

async fn stub_with_status(serve: Serve, instance_body: String) -> Stub {
    stub_full(serve, instance_body, None).await
}

/// `list`: what `GET /wan-instances` answers; without it the route is absent (404).
async fn stub_full(serve: Serve, instance_body: String, list: Option<(axum::http::StatusCode, String)>) -> Stub {
    let record_hits = Arc::new(Mutex::new(0u32));
    let instance_hits = Arc::new(Mutex::new(0u32));
    let (rh, ih) = (record_hits.clone(), instance_hits.clone());
    let app = axum::Router::new()
        .route(
            "/agents/:agent_id/wan-key",
            axum::routing::get(move || {
                let serve = serve.clone();
                let rh = rh.clone();
                async move {
                    *rh.lock().unwrap() += 1;
                    match serve {
                        Serve::Record(r) => (axum::http::StatusCode::OK, serde_json::to_string(&r).unwrap()),
                        Serve::Status(s) => (s, "{}".to_string()),
                    }
                }
            }),
        )
        .route(
            "/wan-instances/:instance_id",
            axum::routing::get(move || {
                let ih = ih.clone();
                let body = instance_body.clone();
                async move {
                    *ih.lock().unwrap() += 1;
                    (axum::http::StatusCode::OK, [(axum::http::header::CONTENT_TYPE, "application/json")], body)
                }
            }),
        );
    let app = match list {
        Some((status, body)) => app.route(
            "/wan-instances",
            axum::routing::get(move || {
                let body = body.clone();
                async move { (status, [(axum::http::header::CONTENT_TYPE, "application/json")], body) }
            }),
        ),
        None => app,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let token = tokio_util::sync::CancellationToken::new();
    let child = token.clone();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).with_graceful_shutdown(async move { child.cancelled().await }).await;
    });
    Stub { url: format!("http://{addr}"), record_hits, instance_hits, _guard: token.drop_guard() }
}

/// The sending install (camper on niche) and the receiving one (agent2).
struct World {
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    receiver: WanIdentityStore,
    receiver_instance: String,
    record: WanKeyRecord,
    private_key: Vec<u8>,
    /// The sending install's own signed revocation of itself.
    revocation: jekt_sign::WanRevocation,
}

impl World {
    /// The directory's answer for the sender's instance when it is revoked.
    fn revoked_body(&self) -> String {
        serde_json::json!({ "instance_id": self.record.instance_id, "revoked": true, "revocation": self.revocation }).to_string()
    }
}

fn world() -> World {
    let (sd, rd) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let sender = WanIdentityStore::open(&sd.path().join("wan.db")).unwrap();
    let receiver = WanIdentityStore::open(&rd.path().join("wan.db")).unwrap();
    let instance = sender.instance_ensure("niche").unwrap();
    let receiver_instance = receiver.instance_ensure("atrium").unwrap().instance_id;
    let key = sender.agent_key_ensure("camper", None).unwrap();
    let record = crate::muxbus::wan_publish::certify(&instance, "camper", "stable", &key).unwrap();
    let private_key = base64::engine::general_purpose::STANDARD.decode(&key.private_key).unwrap();
    let revocation = jekt_sign::WanRevocation::sign(&instance.private_key, "successoraaaaaaaaaaaaaaaaaa", NOW - 60).unwrap();
    World { _dirs: (sd, rd), receiver, receiver_instance, record, private_key, revocation }
}

impl World {
    fn row(&self, msg_id: &str, message: &str) -> CarriedRow {
        self.row_at(msg_id, message, NOW)
    }

    fn row_at(&self, msg_id: &str, message: &str, ts: i64) -> CarriedRow {
        let sig = jekt_sign::sign_wan_jekt(
            &self.private_key, msg_id, "camper", &self.record.instance_id, "stable", "agent2", ts, message,
        )
        .unwrap();
        CarriedRow {
            wan_sig: Some(sig),
            wan_msg_id: Some(msg_id.into()),
            wan_ts_secs: Some(ts),
            wan_source_agent: Some("camper".into()),
            wan_target_agent: Some("agent2".into()),
            wan_source_host: Some(self.record.instance_id.clone()),
            wan_source_channel: Some("stable".into()),
            wan_key_fp: Some(self.record.key_fp.clone()),
            sender_same_account: Some(true),
            ..Default::default()
        }
    }

    async fn verify(&self, stub: &Stub, row: &CarriedRow, polled: &str, message: &str, now: i64) -> WanVerdict {
        let budget = FetchBudget::new(100);
        let http = reqwest::Client::new();
        let dir = Directory { base_url: &stub.url, http: &http, token: "tok", budget: &budget };
        verify(&self.receiver, &self.receiver_instance, polled, "camper", row, message, now, &dir).await
    }
}

#[tokio::test]
async fn a_valid_same_account_signature_verifies_as_a_new_instance_and_is_cached() {
    let w = world();
    let s = stub(Serve::Record(w.record.clone()), false).await;
    let v = w.verify(&s, &w.row("msg-1", "hello"), "agent2", "hello", NOW).await;
    assert_eq!(v.verified, Some(true), "{v:?}");
    let instance = v.instance.unwrap();
    assert_eq!(instance.id, w.record.instance_id);
    assert_eq!(instance.status, WanInstanceStatus::New, "another install, nobody approved it");
    assert_eq!(instance.label, format!("niche~{}", &w.record.instance_id[..8]));
    assert_eq!(*s.record_hits.lock().unwrap(), 1);
    assert_eq!(*s.instance_hits.lock().unwrap(), 1, "revocation is checked on first sight");

    // A second message from the same key uses the cache, and the revocation
    // check isn't due again yet.
    let v2 = w.verify(&s, &w.row("msg-2", "again"), "agent2", "again", NOW).await;
    assert_eq!(v2.verified, Some(true));
    assert_eq!(*s.record_hits.lock().unwrap(), 1, "self-certifying records are cached");
    assert_eq!(*s.instance_hits.lock().unwrap(), 1);
}

#[tokio::test]
async fn this_installs_own_instance_is_approved() {
    let w = world();
    // The receiver verifying a message signed by its own install.
    let own = w.receiver.instance_ensure("atrium").unwrap();
    let key = w.receiver.agent_key_ensure("camper", None).unwrap();
    let record = crate::muxbus::wan_publish::certify(&own, "camper", "stable", &key).unwrap();
    let private = base64::engine::general_purpose::STANDARD.decode(&key.private_key).unwrap();
    let sig = jekt_sign::sign_wan_jekt(&private, "m", "camper", &own.instance_id, "stable", "agent2", NOW, "hi").unwrap();
    let row = CarriedRow {
        wan_sig: Some(sig),
        wan_msg_id: Some("m".into()),
        wan_ts_secs: Some(NOW),
        wan_source_agent: Some("camper".into()),
        wan_target_agent: Some("agent2".into()),
        wan_source_host: Some(own.instance_id.clone()),
        wan_source_channel: Some("stable".into()),
        wan_key_fp: Some(record.key_fp.clone()),
        sender_same_account: Some(true),
        ..Default::default()
    };
    let s = stub(Serve::Record(record), false).await;
    let v = w.verify(&s, &row, "agent2", "hi", NOW).await;
    assert_eq!(v.instance.map(|i| i.status), Some(WanInstanceStatus::Approved));
}

#[tokio::test]
async fn a_signature_that_covers_the_priority_verifies_only_for_the_priority_the_row_carries() {
    let w = world();
    let own = w.receiver.instance_ensure("atrium").unwrap();
    let key = w.receiver.agent_key_ensure("camper", None).unwrap();
    let record = crate::muxbus::wan_publish::certify(&own, "camper", "stable", &key).unwrap();
    let private = base64::engine::general_purpose::STANDARD.decode(&key.private_key).unwrap();
    let sig = jekt_sign::sign_wan_jekt_v2(&private, "m", "camper", &own.instance_id, "stable", "agent2", NOW, "normal", "", "hi").unwrap();
    let key_fp = record.key_fp.clone();
    let row = |priority: Option<&str>| CarriedRow {
        wan_sig: Some(sig.clone()),
        wan_msg_id: Some("m".into()),
        wan_ts_secs: Some(NOW),
        wan_source_agent: Some("camper".into()),
        wan_target_agent: Some("agent2".into()),
        wan_source_host: Some(own.instance_id.clone()),
        wan_source_channel: Some("stable".into()),
        wan_key_fp: Some(key_fp.clone()),
        sender_same_account: Some(true),
        priority: priority.map(str::to_string),
    };
    let s = stub(Serve::Record(record), false).await;
    // As sent: named, or left out (the relay's default is `normal`).
    assert_eq!(w.verify(&s, &row(Some("normal")), "agent2", "hi", NOW).await.verified, Some(true));
    assert_eq!(w.verify(&s, &row(None), "agent2", "hi", NOW).await.verified, Some(true));
    // Changed on the way.
    let raised = w.verify(&s, &row(Some("urgent")), "agent2", "hi", NOW).await;
    assert_eq!(raised.verified, Some(false), "{raised:?}");
}

#[tokio::test]
async fn unsigned_and_cross_account_messages_are_none() {
    let w = world();
    let s = stub(Serve::Record(w.record.clone()), false).await;
    let unsigned = CarriedRow { sender_same_account: Some(true), ..Default::default() };
    assert_eq!(w.verify(&s, &unsigned, "agent2", "hello", NOW).await, WanVerdict::default());

    for same in [Some(false), None] {
        let row = CarriedRow { sender_same_account: same, ..w.row("msg-1", "hello") };
        let v = w.verify(&s, &row, "agent2", "hello", NOW).await;
        assert_eq!(v.verified, None, "{same:?}");
    }
    assert_eq!(*s.record_hits.lock().unwrap(), 0, "no directory lookup for a message we won't verify");
}

#[tokio::test]
async fn a_message_moved_to_another_agents_queue_fails() {
    let w = world();
    let s = stub(Serve::Record(w.record.clone()), false).await;
    let v = w.verify(&s, &w.row("msg-1", "hello"), "lark", "hello", NOW).await;
    assert_eq!(v, WanVerdict::failed("wan_envelope_mismatch"));
}

#[tokio::test]
async fn a_stale_message_is_none_not_a_forgery() {
    let w = world();
    let s = stub(Serve::Record(w.record.clone()), false).await;
    let v = w.verify(&s, &w.row("msg-1", "hello"), "agent2", "hello", NOW + 2_101).await;
    assert_eq!(v, WanVerdict::none("wan_sig_stale"));
}

#[tokio::test]
async fn no_record_is_none() {
    let w = world();
    let s = stub(Serve::Status(axum::http::StatusCode::NOT_FOUND), false).await;
    assert_eq!(w.verify(&s, &w.row("msg-1", "hello"), "agent2", "hello", NOW).await, WanVerdict::none("wan_key_not_found"));
}

#[tokio::test]
async fn an_unavailable_directory_is_retried_once_then_none() {
    let w = world();
    let s = stub(Serve::Status(axum::http::StatusCode::SERVICE_UNAVAILABLE), false).await;
    let v = w.verify(&s, &w.row("msg-1", "hello"), "agent2", "hello", NOW).await;
    assert_eq!((v.verified, v.reason), (None, Some("wan_key_unavailable")));
    assert_eq!(v.detail.as_deref(), Some("directory answered 503 Service Unavailable"));
    assert_eq!(*s.record_hits.lock().unwrap(), 2, "one immediate retry");
}

#[tokio::test]
async fn a_directory_refusal_names_its_status() {
    let w = world();
    let s = stub(Serve::Status(axum::http::StatusCode::FORBIDDEN), false).await;
    let v = w.verify(&s, &w.row("msg-1", "hello"), "agent2", "hello", NOW).await;
    assert_eq!((v.verified, v.reason), (None, Some("wan_key_unavailable")));
    assert_eq!(v.detail.as_deref(), Some("directory answered 403 Forbidden"));
}

#[tokio::test]
async fn an_unparseable_directory_record_says_so() {
    let w = world();
    // 200 with `{}`: the route answered, but not with a record.
    let s = stub(Serve::Status(axum::http::StatusCode::OK), false).await;
    let v = w.verify(&s, &w.row("msg-1", "hello"), "agent2", "hello", NOW).await;
    assert_eq!((v.verified, v.reason), (None, Some("wan_key_unavailable")));
    let detail = v.detail.unwrap_or_default();
    assert!(detail.starts_with("directory record doesn't parse: "), "{detail}");
}

#[tokio::test]
async fn an_unreachable_directory_says_so() {
    let w = world();
    // Bind a port, then free it: nothing listens there.
    let url = {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}", l.local_addr().unwrap())
    };
    let budget = FetchBudget::new(100);
    let http = reqwest::Client::new();
    let dir = Directory { base_url: &url, http: &http, token: "tok", budget: &budget };
    let v = verify(&w.receiver, &w.receiver_instance, "agent2", "camper", &w.row("m", "hello"), "hello", NOW, &dir).await;
    assert_eq!((v.verified, v.reason), (None, Some("wan_key_unavailable")));
    let detail = v.detail.unwrap_or_default();
    assert!(detail.starts_with("directory unreachable: "), "{detail}");
}

#[test]
fn a_verdict_that_could_not_start_names_why() {
    let v = WanVerdict::unchecked("wan_no_local_store", "no wan.db attached");
    assert_eq!(v.verified, None, "couldn't check is never a forgery");
    assert_eq!(v.reason, Some("wan_no_local_store"));
    assert_eq!(v.detail.as_deref(), Some("no wan.db attached"));
}

#[tokio::test]
async fn an_exhausted_fetch_budget_is_unavailable() {
    let w = world();
    let s = stub(Serve::Record(w.record.clone()), false).await;
    let budget = FetchBudget::new(0);
    let http = reqwest::Client::new();
    let dir = Directory { base_url: &s.url, http: &http, token: "tok", budget: &budget };
    let v = verify(&w.receiver, &w.receiver_instance, "agent2", "camper", &w.row("m", "hello"), "hello", NOW, &dir).await;
    assert_eq!((v.verified, v.reason), (None, Some("wan_key_unavailable")));
    assert_eq!(v.detail.as_deref(), Some("directory fetch budget exhausted"));
    assert_eq!(*s.record_hits.lock().unwrap(), 0);
}

#[tokio::test]
async fn a_tampered_directory_record_is_an_active_failure_and_not_cached() {
    let w = world();
    let mut tampered = w.record.clone();
    tampered.host_hint = "evil".into();
    let s = stub(Serve::Record(tampered), false).await;
    let v = w.verify(&s, &w.row("msg-1", "hello"), "agent2", "hello", NOW).await;
    assert_eq!(v, WanVerdict::failed("wan_cert_invalid"));
    assert!(w.receiver.peer_record_get(&w.record.instance_id, "camper", "stable", &w.record.key_fp).unwrap().is_none());
}

#[tokio::test]
async fn a_cloud_substituting_its_own_key_fails() {
    // A record with a valid chain — but for a key the cloud controls, under
    // an instance it minted. The carried instance and fingerprint don't match.
    let w = world();
    let dir = tempfile::tempdir().unwrap();
    let rogue = WanIdentityStore::open(&dir.path().join("wan.db")).unwrap();
    let rogue_instance = rogue.instance_ensure("niche").unwrap();
    let rogue_key = rogue.agent_key_ensure("camper", None).unwrap();
    let rogue_record = crate::muxbus::wan_publish::certify(&rogue_instance, "camper", "stable", &rogue_key).unwrap();
    let s = stub(Serve::Record(rogue_record), false).await;
    let v = w.verify(&s, &w.row("msg-1", "hello"), "agent2", "hello", NOW).await;
    assert_eq!(v, WanVerdict::failed("wan_record_mismatch"));
}

#[tokio::test]
async fn a_tampered_message_fails_its_signature() {
    let w = world();
    let s = stub(Serve::Record(w.record.clone()), false).await;
    let v = w.verify(&s, &w.row("msg-1", "hello"), "agent2", "hello, but edited", NOW).await;
    assert_eq!(v, WanVerdict::failed("wan_sig_invalid"));
}

#[tokio::test]
async fn a_delivered_signature_replayed_is_an_active_failure() {
    let w = world();
    let s = stub(Serve::Record(w.record.clone()), false).await;
    let row = w.row("msg-1", "hello");
    let first = w.verify(&s, &row, "agent2", "hello", NOW).await;
    assert_eq!(first.verified, Some(true));
    // Not recorded until delivery succeeds: a release-and-redeliver of the
    // same row is not a replay.
    assert_eq!(w.verify(&s, &row, "agent2", "hello", NOW).await.verified, Some(true));
    record_delivered(&w.receiver, &first, &row, NOW);
    assert_eq!(w.verify(&s, &row, "agent2", "hello", NOW).await, WanVerdict::failed("wan_sig_replay"));

    // The replay row outlives the freshness window, not the other way round:
    // at the last second the message could still verify, it's still seen.
    let last = NOW + agentmux_common::jekt_windows::WAN_SIG_MAX_AGE_SECS;
    record_delivered(&w.receiver, &first, &w.row("other", "x"), last);
    assert_eq!(w.verify(&s, &row, "agent2", "hello", last).await, WanVerdict::failed("wan_sig_replay"));
}

/// The record of delivered signatures can't be read: a replay is not shown as proven, and a first delivery is not shown as a forgery.
/// The message waits.
#[tokio::test]
async fn a_message_waits_while_the_record_of_delivered_signatures_cannot_be_read() {
    let w = world();
    let s = stub(Serve::Record(w.record.clone()), false).await;
    let row = w.row("msg-1", "hello");
    let first = w.verify(&s, &row, "agent2", "hello", NOW).await;
    assert!(!first.must_wait());
    record_delivered(&w.receiver, &first, &row, NOW);

    let sql = |sql: &str| w.receiver.conn_for_test().execute_batch(sql).unwrap();
    sql("ALTER TABLE wan_seen_sigs RENAME TO out_of_reach");
    let v = w.verify(&s, &row, "agent2", "hello", NOW).await;
    assert!(v.must_wait(), "{v:?}");
    assert_eq!((v.verified, v.reason), (None, Some(SEEN_UNREADABLE)));

    sql("ALTER TABLE out_of_reach RENAME TO wan_seen_sigs");
    assert_eq!(w.verify(&s, &row, "agent2", "hello", NOW).await, WanVerdict::failed("wan_sig_replay"));
}

/// A record that can be read again a moment later costs the message nothing.
#[tokio::test]
async fn a_record_that_can_be_read_again_a_moment_later_is_read_again() {
    let w = world();
    let sql = |sql: &str| w.receiver.conn_for_test().execute_batch(sql).unwrap();
    sql("ALTER TABLE wan_seen_sigs RENAME TO out_of_reach");
    let read = seen_before(&w.receiver, "instance", "camper", "msg-1");
    let repaired = async {
        tokio::time::sleep(READ_AGAIN[0] / 2).await;
        sql("ALTER TABLE out_of_reach RENAME TO wan_seen_sigs");
    };
    assert_eq!(tokio::join!(read, repaired).0, Ok(false));
}

#[tokio::test]
async fn a_revoked_instance_verifies_but_reads_revoked_and_stays_revoked() {
    let w = world();
    let s = stub_with_status(Serve::Record(w.record.clone()), w.revoked_body()).await;
    let v = w.verify(&s, &w.row("msg-1", "hello"), "agent2", "hello", NOW).await;
    assert_eq!(v.verified, Some(true));
    assert_eq!(v.instance.unwrap().status, WanInstanceStatus::Revoked);

    // Sticky: a later check saying "not revoked" never clears it.
    let s2 = stub(Serve::Record(w.record.clone()), false).await;
    let t = NOW + 2 * REVOCATION_REFRESH_SECS;
    let later = w.verify(&s2, &w.row_at("msg-2", "hi", t), "agent2", "hi", t).await;
    assert_eq!(later.instance.unwrap().status, WanInstanceStatus::Revoked);
    assert_eq!(*s2.instance_hits.lock().unwrap(), 0, "a revoked instance is never re-asked");
}

/// `GET /wan-instances` for the given installs.
fn listing(ids: &[&str]) -> (axum::http::StatusCode, String) {
    let rows: Vec<_> = ids.iter().map(|id| serde_json::json!({ "instance_id": id })).collect();
    (axum::http::StatusCode::OK, serde_json::json!({ "instances": rows }).to_string())
}

/// `receiver` verifies a message that `sender`'s install signed as camper.
async fn verify_from(receiver: &World, sender: &World, stub: &Stub, msg_id: &str) -> WanVerdict {
    let budget = FetchBudget::new(100);
    let http = reqwest::Client::new();
    let dir = Directory { base_url: &stub.url, http: &http, token: "tok", budget: &budget };
    let row = sender.row(msg_id, "hello");
    verify(&receiver.receiver, &receiver.receiver_instance, "agent2", "camper", &row, "hello", NOW, &dir).await
}

fn pin_of(w: &World) -> Option<crate::backend::storage::wan_identity::pins::AgentInstancePin> {
    w.receiver.agent_instance_pin_get("camper", "stable").unwrap()
}

#[tokio::test]
async fn the_first_listed_install_is_pinned_to_the_agent_name() {
    let w = world();
    let s = stub_full(Serve::Record(w.record.clone()), "{\"revoked\":false}".into(), Some(listing(&[&w.record.instance_id]))).await;
    let v = w.verify(&s, &w.row("m1", "hello"), "agent2", "hello", NOW).await;
    assert_eq!(v.verified, Some(true), "{v:?}");
    let pin = pin_of(&w).expect("pinned");
    assert_eq!((pin.instance_id.as_str(), pin.host_hint.as_str(), pin.pinned_at), (w.record.instance_id.as_str(), "niche", NOW));
    // The same install keeps verifying.
    let again = w.verify(&s, &w.row("m2", "hello"), "agent2", "hello", NOW).await;
    assert_eq!(again.verified, Some(true));
}

#[tokio::test]
async fn an_install_the_presence_list_does_not_show_pins_nothing() {
    let w = world();
    // Not listed; listed only as gone; the list unreadable.
    let gone = (axum::http::StatusCode::OK, serde_json::json!({ "instances": [{ "instance_id": w.record.instance_id, "gone": true }] }).to_string());
    let cases = [None, Some(listing(&[])), Some(gone), Some((axum::http::StatusCode::SERVICE_UNAVAILABLE, "{}".to_string()))];
    for (n, list) in cases.into_iter().enumerate() {
        let s = stub_full(Serve::Record(w.record.clone()), "{\"revoked\":false}".into(), list).await;
        let v = w.verify(&s, &w.row(&format!("m{n}"), "hello"), "agent2", "hello", NOW).await;
        assert_eq!(v.verified, Some(true), "case {n}: still verifies as before");
        assert!(pin_of(&w).is_none(), "case {n}: nothing pinned");
    }
}

#[tokio::test]
async fn another_install_speaking_for_a_pinned_name_fails_and_is_remembered() {
    let (first, second) = (world(), world());
    let s = stub_full(
        Serve::Record(first.record.clone()),
        "{\"revoked\":false}".into(),
        Some(listing(&[&first.record.instance_id, &second.record.instance_id])),
    )
    .await;
    assert_eq!(verify_from(&first, &first, &s, "m1").await.verified, Some(true));

    // The second install's record, served by its own stub.
    let s2 = stub_full(
        Serve::Record(second.record.clone()),
        "{\"revoked\":false}".into(),
        Some(listing(&[&first.record.instance_id, &second.record.instance_id])),
    )
    .await;
    let v = verify_from(&first, &second, &s2, "m2").await;
    assert_eq!(v.verified, Some(false));
    assert_eq!(v.reason, Some("wan_instance_pin_mismatch"));
    let detail = v.detail.expect("says which installs");
    assert!(detail.contains(&format!("niche~{}", &first.record.instance_id[..8])), "{detail}");
    assert!(detail.contains(&format!("niche~{}", &second.record.instance_id[..8])), "{detail}");

    let pin = pin_of(&first).unwrap();
    assert_eq!(pin.instance_id, first.record.instance_id, "the pin did not move");
    let c = pin.conflict.expect("the refused install is remembered");
    assert_eq!((c.instance_id.as_str(), c.count), (second.record.instance_id.as_str(), 1));
}

#[tokio::test]
async fn moving_the_pin_lets_the_new_install_through() {
    let (first, second) = (world(), world());
    let both = [first.record.instance_id.as_str(), second.record.instance_id.as_str()];
    let s = stub_full(Serve::Record(first.record.clone()), "{\"revoked\":false}".into(), Some(listing(&both))).await;
    assert_eq!(verify_from(&first, &first, &s, "m1").await.verified, Some(true));
    let s2 = stub_full(Serve::Record(second.record.clone()), "{\"revoked\":false}".into(), Some(listing(&both))).await;
    assert_eq!(verify_from(&first, &second, &s2, "m2").await.verified, Some(false));

    first.receiver.agent_instance_pin_replace("camper", "stable", &second.record.instance_id, "niche", NOW).unwrap();
    assert_eq!(verify_from(&first, &second, &s2, "m3").await.verified, Some(true));
    assert_eq!(verify_from(&first, &first, &s, "m4").await.verified, Some(false), "and the old install is now the stranger");
}

#[tokio::test]
async fn this_installs_own_agents_are_never_pinned() {
    let w = world();
    let own = w.receiver.instance_ensure("atrium").unwrap();
    let key = w.receiver.agent_key_ensure("camper", None).unwrap();
    let record = crate::muxbus::wan_publish::certify(&own, "camper", "stable", &key).unwrap();
    let private = base64::engine::general_purpose::STANDARD.decode(&key.private_key).unwrap();
    let sig = jekt_sign::sign_wan_jekt(&private, "m", "camper", &own.instance_id, "stable", "agent2", NOW, "hi").unwrap();
    let row = CarriedRow {
        wan_sig: Some(sig),
        wan_msg_id: Some("m".into()),
        wan_ts_secs: Some(NOW),
        wan_source_agent: Some("camper".into()),
        wan_target_agent: Some("agent2".into()),
        wan_source_host: Some(own.instance_id.clone()),
        wan_source_channel: Some("stable".into()),
        wan_key_fp: Some(record.key_fp.clone()),
        sender_same_account: Some(true),
        ..Default::default()
    };
    let s = stub_full(Serve::Record(record), "{\"revoked\":false}".into(), Some(listing(&[&own.instance_id]))).await;
    let v = w.verify(&s, &row, "agent2", "hi", NOW).await;
    assert_eq!(v.verified, Some(true));
    assert!(pin_of(&w).is_none());
}

#[tokio::test]
async fn a_bare_revoked_answer_is_not_acted_on() {
    let w = world();
    let s = stub(Serve::Record(w.record.clone()), true).await;
    let v = w.verify(&s, &w.row("msg-1", "hello"), "agent2", "hello", NOW).await;
    assert_eq!(v.verified, Some(true));
    assert_eq!(v.instance.unwrap().status, WanInstanceStatus::New, "no signed revocation, no revocation");

    // Nothing was recorded either, so the next message asks again.
    let t = NOW + 1;
    w.verify(&s, &w.row_at("msg-2", "hi", t), "agent2", "hi", t).await;
    assert_eq!(*s.instance_hits.lock().unwrap(), 2);
}

#[tokio::test]
async fn a_revocation_the_instance_did_not_sign_is_not_acted_on() {
    let w = world();
    // Another key's revocation, a revocation of another id, and a signature that was altered.
    let (_other_public, other_private) = jekt_sign::generate_lan_keypair([9u8; 32]);
    let foreign = jekt_sign::WanRevocation::sign(&other_private, "successoraaaaaaaaaaaaaaaaaa", NOW - 60).unwrap();
    let mut altered = w.revocation.clone();
    altered.revoked_at += 1;
    for (n, revocation) in [foreign, altered].into_iter().enumerate() {
        let body = serde_json::json!({ "instance_id": w.record.instance_id, "revoked": true, "revocation": revocation }).to_string();
        let s = stub_with_status(Serve::Record(w.record.clone()), body).await;
        let id = format!("msg-{n}");
        let v = w.verify(&s, &w.row(&id, "hello"), "agent2", "hello", NOW).await;
        assert_eq!(v.instance.unwrap().status, WanInstanceStatus::New, "case {n}");
    }
}

#[tokio::test]
async fn revocation_is_re_checked_once_the_last_check_is_an_hour_old() {
    let w = world();
    let s = stub(Serve::Record(w.record.clone()), false).await;
    w.verify(&s, &w.row("m1", "a"), "agent2", "a", NOW).await;
    assert_eq!(*s.instance_hits.lock().unwrap(), 1);

    let later = NOW + REVOCATION_REFRESH_SECS - 1;
    w.verify(&s, &w.row_at("m2", "b", later), "agent2", "b", later).await;
    assert_eq!(*s.instance_hits.lock().unwrap(), 1, "not yet due");

    let due = NOW + REVOCATION_REFRESH_SECS;
    let v = w.verify(&s, &w.row_at("m3", "c", due), "agent2", "c", due).await;
    assert_eq!(v.verified, Some(true));
    assert_eq!(*s.instance_hits.lock().unwrap(), 2, "re-checked after an hour");
}

#[tokio::test]
async fn an_install_hands_over_to_the_successor_it_named_when_it_retired_and_to_no_one_else() {
    let w = world();
    let budget = FetchBudget::new(100);
    let http = reqwest::Client::new();

    let retired = stub_with_status(Serve::Status(axum::http::StatusCode::NOT_FOUND), w.revoked_body()).await;
    let dir = Directory { base_url: &retired.url, http: &http, token: "tok", budget: &budget };
    assert_eq!(instance_handed_over_to(&dir, &w.record.instance_id).await.as_deref(), Some("successoraaaaaaaaaaaaaaaaaa"));
    // The revocation is the one that install signed for itself: another id asked about gets nothing from it.
    assert_eq!(instance_handed_over_to(&dir, "someoneelseaaaaaaaaaaaaaaaaa").await, None);

    // An install that was never retired handed nothing over.
    let live = stub(Serve::Status(axum::http::StatusCode::NOT_FOUND), false).await;
    let dir = Directory { base_url: &live.url, http: &http, token: "tok", budget: &budget };
    assert_eq!(instance_handed_over_to(&dir, &w.record.instance_id).await, None);

    // A bare "revoked" with no signed revocation is not a handover either.
    let forged = stub(Serve::Status(axum::http::StatusCode::NOT_FOUND), true).await;
    let dir = Directory { base_url: &forged.url, http: &http, token: "tok", budget: &budget };
    assert_eq!(instance_handed_over_to(&dir, &w.record.instance_id).await, None);
}
