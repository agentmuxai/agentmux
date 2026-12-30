// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What two machines say to each other while they pair (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 4.1): each message is
//! signed with the sender's install key, names its sender and its receiver and carries the session it belongs to and the time, so it
//! cannot be sent to another machine, put in another session or kept for later. The signed text travels as it was signed (`Signed::body`
//! is a string), so nothing depends on how a JSON object is written out.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::backend::storage::wan_identity::pairings::Relation;

const DOMAIN: &str = "agentmux-lan-pair-v1";

/// How far from now a message's time may be.
use agentmux_common::jekt_windows::{within_skew, LAN_ENVELOPE_MAX_SKEW_SECS as MAX_SKEW_SECS};

pub const HELLO: &str = "hello";
pub const ACCEPT: &str = "accept";
pub const REVEAL: &str = "reveal";
pub const ANSWER: &str = "answer";
pub const ABORT: &str = "abort";
pub const SEAL: &str = "seal";
pub const UNPAIR: &str = "unpair";
pub const SHARE: &str = "share";
pub const STATUS: &str = "status";

/// A signed message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    pub kind: String,
    /// The sender's install key, standard base64.
    pub key: String,
    /// The signed text: a JSON object holding [`Head`] and the message's own fields.
    pub body: String,
    /// The signature, standard base64.
    pub sig: String,
}

/// What every message says of itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    /// The pairing session (128 random bits, lower-case hex). Empty for a notice that is in no session.
    pub sid: String,
    pub from: String,
    pub to: String,
    pub ts: i64,
}

/// The first message: who is asking, and a commitment to the nonce that is revealed later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloData {
    pub person_id: String,
    pub name: String,
    pub host: String,
    pub commit: String,
    pub seal_pub: String,
    pub seal_sig: String,
    /// A signed-in machine's proof that it holds an account (`person::account_proof`); empty when it is not signed in.
    #[serde(default)]
    pub account_proof: String,
}

/// The answer to a hello, once the person on the other machine pressed Pair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptData {
    pub person_id: String,
    pub name: String,
    pub host: String,
    /// The responder's nonce, lower-case hex.
    pub nonce: String,
    pub seal_pub: String,
    pub seal_sig: String,
    /// As in the hello.
    #[serde(default)]
    pub account_proof: String,
}

/// The initiator's nonce, which opens its commitment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevealData {
    pub nonce: String,
}

/// One person's answer to "my own machine" or "another person's". The second answer carries the answerer's sealing record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerData {
    pub relation: Relation,
    pub seal: Option<Signed>,
    /// The asked side's proof that it took part in the exchange that made the code (`code::proof`); empty on the asking side's answer.
    #[serde(default)]
    pub proof: String,
}

/// The sealing record, once both answered, from the second signer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealData {
    pub seal: Signed,
}

/// A session that ended before it was made, and why (a sentence for the other person).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbortData {
    pub reason: String,
}

/// One of my agents that I share with the person behind the receiving install, and the key it signs with (standard base64).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedAgent {
    pub name: String,
    pub key: String,
}

/// Every agent I share with the receiver, whole: the list replaces the one the receiver holds. These are the pins of another person's
/// agents, made only over the pairing's own channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ShareData {
    pub agents: Vec<SharedAgent>,
}

/// A notice that ends a pairing. Nothing else in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct NoticeData {}

/// One install in a sealing record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Side {
    pub install_id: String,
    /// The install key, standard base64.
    pub key: String,
    pub person_id: String,
    pub name: String,
    /// The install's X25519 sealing key, standard base64, signed by its install key (`lan_seal`).
    pub seal_pub: String,
    pub seal_sig: String,
}

/// What each side signs once the pairing is made: both installs, their persons, the relation and the time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealRecord {
    pub version: u32,
    /// The signer.
    pub signer: Side,
    pub other: Side,
    pub relation: Relation,
    pub ts: i64,
}

/// Why a message did not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    Malformed,
    WrongKind,
    /// The key is not a key, or the signature does not verify under it.
    BadSignature,
    /// The message names another sender than the key it came with, or another receiver than this machine.
    WrongParty,
    Stale,
}

impl WireError {
    pub fn reason(self) -> &'static str {
        match self {
            WireError::Malformed => "the pairing message is malformed",
            WireError::WrongKind => "the pairing message is not the one expected",
            WireError::BadSignature => "the pairing message's signature does not verify",
            WireError::WrongParty => "the pairing message was not made by this peer for this machine",
            WireError::Stale => "the pairing message's time is more than five minutes from this machine's clock",
        }
    }
}

fn material(kind: &str, body: &str) -> String {
    format!("{DOMAIN}\n{kind}\n{body}")
}

/// `data`, with `head`, signed by the install whose key is `seed`.
pub fn sign<T: Serialize>(seed: &[u8; 32], kind: &str, head: &Head, data: &T) -> Signed {
    let mut object = match serde_json::to_value(head) {
        Ok(serde_json::Value::Object(o)) => o,
        _ => serde_json::Map::new(),
    };
    if let Ok(serde_json::Value::Object(rest)) = serde_json::to_value(data) {
        object.extend(rest);
    }
    let body = serde_json::Value::Object(object).to_string();
    let signing = SigningKey::from_bytes(seed);
    let sig = signing.sign(material(kind, &body).as_bytes());
    Signed { kind: kind.to_string(), key: BASE64.encode(signing.verifying_key().to_bytes()), body, sig: BASE64.encode(sig.to_bytes()) }
}

/// A message that held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened<T> {
    pub head: Head,
    /// The sender's install key.
    pub key: [u8; 32],
    pub data: T,
}

fn verified(msg: &Signed, kind: &str) -> Result<(Head, [u8; 32]), WireError> {
    if msg.kind != kind {
        return Err(WireError::WrongKind);
    }
    let key: [u8; 32] = BASE64.decode(&msg.key).ok().and_then(|k| k.try_into().ok()).ok_or(WireError::Malformed)?;
    let sig: [u8; 64] = BASE64.decode(&msg.sig).ok().and_then(|s| s.try_into().ok()).ok_or(WireError::Malformed)?;
    let verifying = VerifyingKey::from_bytes(&key).map_err(|_| WireError::BadSignature)?;
    verifying.verify(material(kind, &msg.body).as_bytes(), &Signature::from_bytes(&sig)).map_err(|_| WireError::BadSignature)?;
    let head: Head = serde_json::from_str(&msg.body).map_err(|_| WireError::Malformed)?;
    if head.from != agentmux_common::jekt_sign::wan_instance_id(&key) {
        return Err(WireError::WrongParty);
    }
    Ok((head, key))
}

/// Check a message that is meant for this machine (`me`): the kind, the signature, that its sender is the install its key makes, that it names
/// `me` as the receiver, and its time. The caller checks the session and the sender against what it expects.
pub fn open<T: DeserializeOwned>(msg: &Signed, kind: &str, me: &str, now: i64) -> Result<Opened<T>, WireError> {
    let (head, key) = verified(msg, kind)?;
    if head.to != me {
        return Err(WireError::WrongParty);
    }
    if !within_skew(head.ts, now, MAX_SKEW_SECS) {
        return Err(WireError::Stale);
    }
    let data = serde_json::from_str(&msg.body).map_err(|_| WireError::Malformed)?;
    Ok(Opened { head, key, data })
}

/// A sealing record's check, wherever it is read: the signature of the install it names as its signer, kind `seal`. The time is the record's own.
pub fn open_record(msg: &Signed) -> Result<(SealRecord, [u8; 32]), WireError> {
    let (_, key) = verified(msg, SEAL)?;
    let record: SealRecord = serde_json::from_str(&msg.body).map_err(|_| WireError::Malformed)?;
    let signer_key = BASE64.decode(&record.signer.key).ok().and_then(|k| <[u8; 32]>::try_from(k).ok());
    if signer_key != Some(key) || record.signer.install_id != agentmux_common::jekt_sign::wan_instance_id(&key) {
        return Err(WireError::WrongParty);
    }
    Ok((record, key))
}

/// The record `signer` signs of a pairing: each install's id, key, person and sealing key, the relation and the time.
pub fn sign_record(seed: &[u8; 32], signer: Side, other: Side, relation: Relation, now: i64) -> Signed {
    let record = SealRecord { version: 1, signer, other, relation, ts: now };
    let head = Head { sid: String::new(), from: record.signer.install_id.clone(), to: record.other.install_id.clone(), ts: now };
    sign(seed, SEAL, &head, &record)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED_A: [u8; 32] = [11; 32];
    const SEED_B: [u8; 32] = [22; 32];

    fn id(seed: &[u8; 32]) -> String {
        agentmux_common::jekt_sign::wan_instance_id(&SigningKey::from_bytes(seed).verifying_key().to_bytes())
    }

    fn head(now: i64) -> Head {
        Head { sid: "s1".into(), from: id(&SEED_A), to: id(&SEED_B), ts: now }
    }

    #[test]
    fn a_message_for_this_machine_opens_and_carries_its_fields() {
        let msg = sign(&SEED_A, REVEAL, &head(1000), &RevealData { nonce: "ab".into() });
        let opened: Opened<RevealData> = open(&msg, REVEAL, &id(&SEED_B), 1000).unwrap();
        assert_eq!(opened.data.nonce, "ab");
        assert_eq!(opened.head.sid, "s1");
        assert_eq!(agentmux_common::jekt_sign::wan_instance_id(&opened.key), id(&SEED_A));
    }

    #[test]
    fn a_message_for_another_machine_another_kind_or_another_time_is_refused() {
        let msg = sign(&SEED_A, REVEAL, &head(1000), &RevealData { nonce: "ab".into() });
        assert_eq!(open::<RevealData>(&msg, REVEAL, "someone-else", 1000).unwrap_err(), WireError::WrongParty);
        assert_eq!(open::<RevealData>(&msg, ACCEPT, &id(&SEED_B), 1000).unwrap_err(), WireError::WrongKind);
        assert_eq!(open::<RevealData>(&msg, REVEAL, &id(&SEED_B), 1000 + MAX_SKEW_SECS + 1).unwrap_err(), WireError::Stale);
    }

    #[test]
    fn a_changed_body_or_a_sender_that_is_not_its_key_is_refused() {
        let mut msg = sign(&SEED_A, REVEAL, &head(1000), &RevealData { nonce: "ab".into() });
        msg.body = msg.body.replace("\"ab\"", "\"cd\"");
        assert_eq!(open::<RevealData>(&msg, REVEAL, &id(&SEED_B), 1000).unwrap_err(), WireError::BadSignature);
        // B signs a message that says it is from A.
        let forged = sign(&SEED_B, REVEAL, &head(1000), &RevealData { nonce: "ab".into() });
        assert_eq!(open::<RevealData>(&forged, REVEAL, &id(&SEED_B), 1000).unwrap_err(), WireError::WrongParty);
    }

    #[test]
    fn a_sealing_record_holds_only_under_the_key_of_the_install_that_signs_it() {
        let side = |seed: &[u8; 32]| Side {
            install_id: id(seed),
            key: BASE64.encode(SigningKey::from_bytes(seed).verifying_key().to_bytes()),
            person_id: "loc:x".into(),
            name: "X".into(),
            seal_pub: String::new(),
            seal_sig: String::new(),
        };
        let record = sign_record(&SEED_A, side(&SEED_A), side(&SEED_B), Relation::Other, 1000);
        let (read, key) = open_record(&record).unwrap();
        assert_eq!(read.relation, Relation::Other);
        assert_eq!(agentmux_common::jekt_sign::wan_instance_id(&key), id(&SEED_A));
        // A record whose signer is not the key that signed it.
        let lying = sign_record(&SEED_B, side(&SEED_A), side(&SEED_B), Relation::Own, 1000);
        assert_eq!(open_record(&lying).unwrap_err(), WireError::WrongParty);
    }
}
