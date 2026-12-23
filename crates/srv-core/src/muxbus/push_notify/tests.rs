// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::Mutex;

use p256::elliptic_curve::sec1::ToSec1Point;
use p256::SecretKey;

use super::*;
use crate::muxbus::push_seal::open;

const NOW: u64 = 1_800_000_000_000;

/// A phone with a known key: the private half opens what was sealed to it.
struct Phone {
    secret: SecretKey,
    device: Device,
}

fn phone(id: &str, enabled: bool, scalar: u8) -> Phone {
    let mut bytes = [0u8; 32];
    bytes[31] = scalar;
    let secret = SecretKey::from_slice(&bytes).unwrap();
    let public = STANDARD.encode(secret.public_key().to_sec1_point(false).as_bytes());
    Phone { secret, device: Device { device_id: id.into(), name: "Phone".into(), push_pub: public, enabled } }
}

struct FakeRelay {
    devices: Result<Vec<Device>, RelayError>,
    reply: Result<SendReply, RelayError>,
    sent: Mutex<Vec<Value>>,
    forgot: Mutex<u32>,
}

impl FakeRelay {
    fn new(devices: Vec<Device>, reply: Result<SendReply, RelayError>) -> Self {
        Self { devices: Ok(devices), reply, sent: Mutex::new(Vec::new()), forgot: Mutex::new(0) }
    }
}

impl Relay for FakeRelay {
    async fn devices(&self) -> Result<Vec<Device>, RelayError> {
        self.devices.clone()
    }
    async fn send(&self, body: Value) -> Result<SendReply, RelayError> {
        self.sent.lock().unwrap().push(body);
        self.reply.clone()
    }
    fn forget_devices(&self) {
        *self.forgot.lock().unwrap() += 1;
    }
}

fn reply(status: u16, body: Value) -> Result<SendReply, RelayError> {
    Ok(SendReply { status, body })
}

fn request() -> NotifyRequest {
    NotifyRequest::from_args("PR #9 is ready", "Merge when you are.", "normal", Some("pr-9")).unwrap()
}

fn delivered(n: u64) -> Result<SendReply, RelayError> {
    reply(202, json!({ "delivered_to": n, "results": [] }))
}

#[tokio::test]
async fn it_seals_one_blob_per_enabled_phone_and_labels_the_note_from_the_agent_and_this_computer() {
    let (a, b, off) = (phone("dev-a", true, 5), phone("dev-b", true, 6), phone("dev-off", false, 7));
    let relay = FakeRelay::new(vec![a.device.clone(), b.device.clone(), off.device.clone()], delivered(2));
    let answer = notify(&relay, "Loap", "NARKO", &request(), NOW).await;
    assert_eq!(answer, NotifyAnswer { ok: true, delivered_to: 2, held: None, message: "sent to 2 phones".into(), retry_after_seconds: None });

    let sent = relay.sent.lock().unwrap();
    let body = &sent[0];
    assert_eq!(body["agent_id"], "loap");
    assert_eq!(body["from"], "loap@narko");
    assert_eq!(body["kind"], "info");
    assert_eq!(body["priority"], "normal");
    assert_eq!(body["thread"], "pr-9");
    assert_eq!(body["expires_at"], NOW + NOTE_LIFETIME_MS);
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.iter().map(|i| i["device_id"].as_str().unwrap()).collect::<Vec<_>>(), ["dev-a", "dev-b"]);

    // Each phone opens only its own blob, and what it opens says who sent it.
    for (item, who) in items.iter().zip([&a, &b]) {
        let blob: Sealed = serde_json::from_value(item["blob"].clone()).unwrap();
        let plain = open(&who.secret.to_bytes(), &blob, who.device.device_id.as_str(), "info").unwrap();
        let note: Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!(note["from"], "loap@narko");
        assert_eq!(note["title"], "PR #9 is ready");
        assert_eq!(note["body"], "Merge when you are.");
        assert_eq!(note["sent_at"], NOW);
        assert_eq!(note["v"], 1);
    }
    let other: Sealed = serde_json::from_value(items[0]["blob"].clone()).unwrap();
    assert!(open(&b.secret.to_bytes(), &other, "dev-a", "info").is_err());
}

#[tokio::test]
async fn nothing_the_agent_wrote_is_in_the_clear_in_what_goes_to_the_cloud() {
    let a = phone("dev-a", true, 5);
    let relay = FakeRelay::new(vec![a.device.clone()], delivered(1));
    let req = NotifyRequest::from_args("Unique title text", "Unique body text", "normal", None).unwrap();
    notify(&relay, "loap", "narko", &req, NOW).await;
    let wire = relay.sent.lock().unwrap()[0].to_string();
    assert!(!wire.contains("Unique title text"));
    assert!(!wire.contains("Unique body text"));
}

#[tokio::test]
async fn it_answers_signed_out_unreachable_and_no_phone_without_sending() {
    let signed_out = FakeRelay { devices: Err(RelayError::SignedOut), ..FakeRelay::new(vec![], delivered(0)) };
    let a = notify(&signed_out, "loap", "narko", &request(), NOW).await;
    assert_eq!((a.ok, a.delivered_to, a.held.as_deref()), (false, 0, Some("signed_out")));
    assert!(a.message.contains("not signed in to AgentMux Cloud"));

    let down = FakeRelay { devices: Err(RelayError::Unreachable), ..FakeRelay::new(vec![], delivered(0)) };
    assert_eq!(notify(&down, "loap", "narko", &request(), NOW).await.held.as_deref(), Some("relay_unreachable"));

    let none = FakeRelay::new(vec![], delivered(0));
    assert_eq!(notify(&none, "loap", "narko", &request(), NOW).await.held.as_deref(), Some("no_devices"));
    let all_off = FakeRelay::new(vec![phone("d", false, 5).device], delivered(0));
    let a = notify(&all_off, "loap", "narko", &request(), NOW).await;
    assert_eq!(a.held.as_deref(), Some("no_devices"));
    assert!(a.message.contains("turned off"));
    assert!(none.sent.lock().unwrap().is_empty() && all_off.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn it_skips_a_phone_with_an_unusable_key_and_says_so_when_none_is_left() {
    let mut bad = phone("bad", true, 5).device;
    bad.push_pub = STANDARD.encode([4u8; 65]);
    let relay = FakeRelay::new(vec![bad.clone()], delivered(0));
    assert_eq!(notify(&relay, "loap", "narko", &request(), NOW).await.held.as_deref(), Some("no_devices"));
    let good = phone("good", true, 6);
    let relay = FakeRelay::new(vec![bad, good.device], delivered(1));
    assert!(notify(&relay, "loap", "narko", &request(), NOW).await.ok);
    assert_eq!(relay.sent.lock().unwrap()[0]["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn it_maps_what_the_cloud_says() {
    let ask = |r: Result<SendReply, RelayError>| async move { notify(&FakeRelay::new(vec![phone("d", true, 5).device], r), "loap", "narko", &request(), NOW).await };

    let a = ask(reply(202, json!({ "delivered_to": 1 }))).await;
    assert_eq!((a.ok, a.message.as_str()), (true, "sent to 1 phone"));

    let a = ask(reply(202, json!({ "delivered_to": 0, "held": "quiet_hours", "results": [] }))).await;
    assert_eq!((a.ok, a.held.as_deref()), (false, Some("quiet_hours")));
    assert!(a.message.contains("quiet hours"));

    let a = ask(reply(202, json!({ "delivered_to": 0, "held": "muted" }))).await;
    assert!(a.message.contains("muted"));

    // Held on the phone's own switch: the reason is in the per-phone result.
    let a = ask(reply(202, json!({ "delivered_to": 0, "results": [{ "device_id": "d", "state": "held", "reason": "device_off" }] }))).await;
    assert_eq!(a.held.as_deref(), Some("device_off"));

    // Apple or Google did not take it.
    let a = ask(reply(202, json!({ "delivered_to": 0, "results": [{ "device_id": "d", "state": "failed", "reason": "apns_not_configured" }] }))).await;
    assert_eq!(a.held.as_deref(), Some("apns_not_configured"));

    let a = ask(reply(429, json!({ "error": "rate_limited", "retry_after_seconds": 17 }))).await;
    assert_eq!((a.held.as_deref(), a.retry_after_seconds), (Some("rate_limited"), Some(17)));
    assert!(a.message.contains("17 s"));

    assert_eq!(ask(reply(401, json!({}))).await.held.as_deref(), Some("signed_out"));
    assert_eq!(ask(reply(403, json!({ "message": "That agent holds no lease in this account" }))).await.message, "That agent holds no lease in this account");
    assert_eq!(ask(reply(404, Value::Null)).await.held.as_deref(), Some("not_available"));
    assert_eq!(ask(reply(400, json!({ "message": "from does not match" }))).await.held.as_deref(), Some("rejected"));
    assert_eq!(ask(reply(500, Value::Null)).await.held.as_deref(), Some("relay_unavailable"));
    assert_eq!(ask(Err(RelayError::Unreachable)).await.held.as_deref(), Some("relay_unreachable"));
    assert_eq!(ask(Err(RelayError::SignedOut)).await.held.as_deref(), Some("signed_out"));
}

#[tokio::test]
async fn a_phone_the_cloud_dropped_makes_the_next_call_read_the_list_again() {
    let relay = FakeRelay::new(vec![phone("d", true, 5).device], reply(202, json!({ "delivered_to": 0, "results": [{ "device_id": "d", "state": "gone", "reason": "unregistered" }] })));
    notify(&relay, "loap", "narko", &request(), NOW).await;
    assert_eq!(*relay.forgot.lock().unwrap(), 1);
}

#[test]
fn it_checks_what_an_agent_may_send() {
    let ok = |t: &str, b: &str, p: &str| NotifyRequest::from_args(t, b, p, None);
    assert!(ok("Done", "", "").is_ok());
    assert_eq!(ok("Done", "", "").unwrap().priority, Priority::Normal);
    assert_eq!(ok("Done", "", "URGENT").unwrap().priority, Priority::Urgent);
    assert_eq!(ok("Done", "", "info").unwrap().priority, Priority::Info);
    assert!(ok("", "x", "normal").unwrap_err().contains("title is required"));
    assert!(ok(&"t".repeat(61), "", "normal").unwrap_err().contains("at most 60"));
    assert!(ok(&"t".repeat(60), "", "normal").is_ok());
    assert!(ok("a\nb", "", "normal").unwrap_err().contains("one line"));
    assert!(ok("Done", &"b".repeat(501), "normal").unwrap_err().contains("at most 500"));
    assert!(ok("Done", &"b".repeat(500), "normal").is_ok());
    assert!(ok("Done", "line one\nline two", "normal").is_ok());
    assert!(ok("Done", "", "loud").unwrap_err().contains("info, normal or urgent"));
    assert!(NotifyRequest::from_args("Done", "", "normal", Some(&"x".repeat(65))).unwrap_err().contains("thread"));
    assert_eq!(NotifyRequest::from_args("Done", "", "normal", Some("  ")).unwrap().thread, None);
}

#[test]
fn it_refuses_text_that_looks_like_a_secret() {
    let token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    for (title, body) in [(token, ""), ("Done", token), ("Done", concat!("-----", "BEGIN PRIVATE KEY", "-----\nabc")), ("Done", "key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789")] {
        let err = NotifyRequest::from_args(title, body, "normal", None).unwrap_err();
        assert!(err.contains("looks like a secret"), "{title} / {body}: {err}");
    }
    assert!(NotifyRequest::from_args("PR #9 merged", "commit 1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b is in main", "normal", None).is_ok());
}

#[tokio::test]
async fn before_install_the_answer_is_signed_out() {
    let a = send_note("loap", &request()).await;
    assert_eq!((a.ok, a.held.as_deref()), (false, Some("signed_out")));
}

/// A cloud that answers each call after `each`.
struct SlowRelay {
    each: Duration,
    device: Device,
}

impl Relay for SlowRelay {
    async fn devices(&self) -> Result<Vec<Device>, RelayError> {
        tokio::time::sleep(self.each).await;
        Ok(vec![self.device.clone()])
    }
    async fn send(&self, _body: Value) -> Result<SendReply, RelayError> {
        tokio::time::sleep(self.each).await;
        delivered(1)
    }
    fn forget_devices(&self) {}
}

#[tokio::test(start_paused = true)]
async fn two_slow_cloud_calls_still_end_in_the_agents_answer_within_the_budget() {
    // Each call is inside CALL_TIMEOUT (8 s), but together they are longer than the Notify tool used to wait (10 s).
    let relay = SlowRelay { each: Duration::from_secs(6), device: phone("d", true, 5).device };
    let started = tokio::time::Instant::now();
    let answer = notify_within(&relay, "loap", "narko", &request(), NOW, TOTAL_BUDGET).await;
    assert!(answer.ok, "twelve seconds of cloud time is inside the budget: {answer:?}");
    assert!(started.elapsed() < TOTAL_BUDGET);

    let stuck = SlowRelay { each: Duration::from_secs(60), device: phone("d", true, 5).device };
    let started = tokio::time::Instant::now();
    let answer = notify_within(&stuck, "loap", "narko", &request(), NOW, TOTAL_BUDGET).await;
    assert_eq!((answer.ok, answer.held.as_deref()), (false, Some("timed_out")));
    assert_eq!(started.elapsed(), TOTAL_BUDGET, "the answer comes at the budget, not at the cloud's pace");
}

#[test]
fn the_budget_covers_both_cloud_calls() {
    assert!(TOTAL_BUDGET >= CALL_TIMEOUT * 2, "the phone list and the send each get their time");
}

#[test]
fn the_device_cache_is_fresh_for_a_while_and_not_after_an_invalidation() {
    let mut cache = DeviceCache::default();
    assert!(cache.fresh(1_000).is_none());
    assert!(cache.store(cache.generation, 1_000, vec![phone("a", true, 5).device]));
    assert_eq!(cache.fresh(1_000 + DEVICES_FRESH_MS - 1).map(|l| l.len()), Some(1));
    assert!(cache.fresh(1_000 + DEVICES_FRESH_MS).is_none(), "read again after its time");
    assert!(cache.store(cache.generation, 2_000, vec![phone("a", true, 5).device]));
    cache.invalidate();
    assert!(cache.fresh(2_001).is_none(), "an account change drops the old account's phones");
}

#[test]
fn a_read_that_began_before_an_account_change_is_not_let_into_the_cache() {
    let mut cache = DeviceCache::default();
    let began = cache.generation;
    cache.invalidate();
    assert!(!cache.store(began, 5_000, vec![phone("old-account", true, 5).device]));
    assert!(cache.fresh(5_001).is_none(), "nothing from the old account is served to the new one");
    assert!(cache.store(cache.generation, 5_002, vec![phone("new-account", true, 6).device]));
    assert_eq!(cache.fresh(5_003).unwrap()[0].device_id, "new-account");
}

#[test]
fn a_cloud_workspace_does_not_ask_for_a_sign_in_it_does_not_offer() {
    let web = NotifyAnswer::signed_out(ServerKind::Web);
    assert_eq!(web.held.as_deref(), Some("signed_out"));
    assert!(web.message.contains("cloud workspace") && !web.message.contains("signed in"), "{}", web.message);
    for kind in [ServerKind::Desktop, ServerKind::Headless] {
        assert_eq!(NotifyAnswer::signed_out(kind).message, "not signed in to AgentMux Cloud, so there is no phone to notify");
    }
}
