// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A discovery probe of another protocol version: answered plainly, not dropped.
//!
//! This build speaks discovery protocol 1. A probe of another version (`v` is not 1) comes from a newer AgentMux (or a mobile
//! client built for one) that expects a format this build does not have, so the probe is not answered as a v1 one: the answer
//! it would get (this instance's id, port and `auth_key`) is not something to hand to a requester whose request cannot be
//! read. It is answered with a short refusal that says which AgentMux this is and which protocol it reads, so the other side
//! can show "this computer needs a newer AgentMux" instead of finding nothing, and a line is logged (once per source for a
//! while) naming the version and the source. A source outside the private networks is not answered at all, as for a v1 probe.

use super::{is_lan_source, is_probe_version_match, UDP_PROBE_TYPE, UDP_PROTOCOL_VERSION, UDP_RESPONSE_TYPE};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

/// How often a line is logged for one source: a newer client probes every few seconds.
const LOG_EVERY: Duration = Duration::from_secs(600);
/// The most sources remembered for that; past it the memory starts over.
const MAX_SOURCES: usize = 256;

/// What a datagram is to the responder.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Probe {
    /// Not a discovery probe at all: unrelated traffic.
    Noise,
    /// A probe of the protocol this build reads.
    Mine,
    /// A probe of another protocol version, as the sender wrote it (bounded text).
    Other(String),
}

pub(super) fn classify(bytes: &[u8]) -> Probe {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else { return Probe::Noise };
    if value.get("type").and_then(Value::as_str) != Some(UDP_PROBE_TYPE) {
        return Probe::Noise;
    }
    if is_probe_version_match(&value) {
        return Probe::Mine;
    }
    let said: String = match value.get("v") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect(),
        _ => "none".to_string(),
    };
    Probe::Other(said.chars().take(16).collect())
}

/// The refusal: which AgentMux this is and which protocol it reads; nothing that identifies or lets anyone in.
pub(super) fn refusal_json(version: &str) -> Value {
    json!({
        "type": UDP_RESPONSE_TYPE,
        "v": UDP_PROTOCOL_VERSION,
        "error": "unsupported_version",
        "supported": [UDP_PROTOCOL_VERSION],
        "version": version,
    })
}

/// Whether a line about `source` is due now, and notes that one is given.
fn log_is_due(source: IpAddr, now: Instant, told: &Mutex<HashMap<IpAddr, Instant>>) -> bool {
    let mut told = told.lock().unwrap_or_else(|e| e.into_inner());
    if told.len() >= MAX_SOURCES && !told.contains_key(&source) {
        told.clear();
    }
    match told.get(&source) {
        Some(last) if now.saturating_duration_since(*last) < LOG_EVERY => false,
        _ => {
            told.insert(source, now);
            true
        }
    }
}

/// For the responder loop: true when `bytes` is not a probe this build answers (noise, or another version, which is refused
/// here), false for a probe of this version, which the caller answers.
pub(super) async fn declined(socket: &UdpSocket, bytes: &[u8], source: SocketAddr, own_version: &str) -> bool {
    let said = match classify(bytes) {
        Probe::Noise => return true,
        Probe::Mine => return false,
        Probe::Other(said) => said,
    };
    if !is_lan_source(&source) {
        return true;
    }
    static TOLD: OnceLock<Mutex<HashMap<IpAddr, Instant>>> = OnceLock::new();
    if log_is_due(source.ip(), Instant::now(), TOLD.get_or_init(Default::default)) {
        tracing::warn!(source = %source.ip(), probe_version = %said, supported = UDP_PROTOCOL_VERSION, "LAN discovery probe of a protocol this AgentMux does not read (made by a newer one): refused, told which version this is");
    }
    if let Ok(payload) = serde_json::to_vec(&refusal_json(own_version)) {
        if let Err(e) = socket.send_to(&payload, source).await {
            tracing::debug!("UDP discovery refusal send failed: {e}");
        }
    }
    true
}

/// Whether `bytes` is a reply (not a probe) of a protocol version this build does not read, from a computer that answered a
/// probe of this build's: logged once per source for a while, naming the version and the source, and not read as a v1 reply.
/// Its sender is a peer that cannot be listed from this datagram, but mDNS finds it with the rest of its record.
pub(super) fn newer_reply(bytes: &[u8], source: &SocketAddr) -> bool {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else { return false };
    if value.get("type").and_then(Value::as_str) != Some(UDP_RESPONSE_TYPE) || is_probe_version_match(&value) {
        return false;
    }
    let said = match value.get("v") {
        Some(Value::Number(n)) => n.to_string().chars().take(16).collect::<String>(),
        _ => "none".to_string(),
    };
    static TOLD: OnceLock<Mutex<HashMap<IpAddr, Instant>>> = OnceLock::new();
    if log_is_due(source.ip(), Instant::now(), TOLD.get_or_init(Default::default)) {
        tracing::warn!(source = %source.ip(), reply_version = %said, supported = UDP_PROTOCOL_VERSION, "LAN discovery reply of a protocol this AgentMux does not read (made by a newer one): not used, the peer is found over mDNS");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(v: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({ "type": UDP_PROBE_TYPE, "v": v })).unwrap()
    }

    #[test]
    fn a_probe_is_told_from_noise_and_from_another_version() {
        assert_eq!(classify(&probe(json!(1))), Probe::Mine);
        assert_eq!(classify(&probe(json!(1.0))), Probe::Mine);
        assert_eq!(classify(&probe(json!(2))), Probe::Other("2".into()));
        assert_eq!(classify(&probe(json!(99))), Probe::Other("99".into()));
        assert_eq!(classify(&probe(json!("3.1"))), Probe::Other("3.1".into()));
        assert_eq!(classify(&probe(json!(null))), Probe::Other("none".into()));
        assert_eq!(classify(&probe(json!("x\n; rm -rf /"))), Probe::Other("xrmrf".into()), "only what a version looks like is kept");
        assert_eq!(classify(b"not json"), Probe::Noise);
        assert_eq!(classify(br#"{"type":"something_else","v":2}"#), Probe::Noise);
        assert_eq!(classify(br#"{"v":2}"#), Probe::Noise);
    }

    #[test]
    fn a_reply_of_another_version_is_noted_and_not_used_and_a_v1_reply_is_left_to_the_reader() {
        let from: SocketAddr = "192.0.2.9:47891".parse().unwrap();
        let reply = |v: Value| serde_json::to_vec(&json!({ "type": UDP_RESPONSE_TYPE, "v": v, "instance_id": "x" })).unwrap();
        assert!(newer_reply(&reply(json!(2)), &from));
        assert!(newer_reply(&reply(json!("3")), &from), "a version that is not a number is not v1 either");
        assert!(!newer_reply(&reply(json!(1)), &from));
        assert!(!newer_reply(&probe(json!(2)), &from), "a probe is not a reply");
        assert!(!newer_reply(b"junk", &from));
    }

    #[test]
    fn the_refusal_names_this_version_and_gives_nothing_to_connect_with() {
        let r = refusal_json("0.60.53");
        assert_eq!((r["error"].as_str(), r["version"].as_str(), r["v"].as_u64()), (Some("unsupported_version"), Some("0.60.53"), Some(1)));
        for key in ["instance_id", "auth_key", "port", "hostname"] {
            assert!(r.get(key).is_none(), "{key}");
        }
    }

    #[test]
    fn a_line_is_logged_once_per_source_for_a_while() {
        let told = Mutex::new(HashMap::new());
        let (a, b): (IpAddr, IpAddr) = ("192.0.2.5".parse().unwrap(), "192.0.2.6".parse().unwrap());
        let t0 = Instant::now();
        assert!(log_is_due(a, t0, &told));
        assert!(!log_is_due(a, t0 + Duration::from_secs(5), &told));
        assert!(log_is_due(b, t0 + Duration::from_secs(5), &told), "another source has its own");
        assert!(log_is_due(a, t0 + LOG_EVERY, &told), "and again after a while");
    }

    #[tokio::test]
    async fn another_version_is_answered_with_the_refusal_and_a_v1_probe_is_left_to_the_caller() {
        let responder = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let from = client.local_addr().unwrap();
        assert!(declined(&responder, &probe(json!(2)), from, "0.60.53").await);
        let mut buf = [0u8; 1024];
        let (len, _) = tokio::time::timeout(Duration::from_secs(2), client.recv_from(&mut buf)).await.expect("an answer").unwrap();
        let answer: Value = serde_json::from_slice(&buf[..len]).unwrap();
        assert_eq!(answer["error"], "unsupported_version");
        assert_eq!(answer["version"], "0.60.53");
        // A probe of this version is not declined, and noise is declined with no answer.
        assert!(!declined(&responder, &probe(json!(1)), from, "0.60.53").await);
        assert!(declined(&responder, b"junk", from, "0.60.53").await);
        let silent = tokio::time::timeout(Duration::from_millis(200), client.recv_from(&mut buf)).await;
        assert!(silent.is_err(), "no answer to noise or to a probe of this version");
    }
}
