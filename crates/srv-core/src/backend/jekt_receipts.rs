// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The sending side of Jekt v2 receipts (draft part 1, section 7.4, and part 3): this machine remembers each v2 message it
//! sent, takes a receipt that comes back as text, checks it, and keeps the latest state of the message.
//!
//! A receipt is carried as `amx-jekt-v2-receipt:` and the signed receipt on one line. It is never delivered to an agent:
//! whatever its result, [`take`] says it was taken. What is kept is in memory and bounded (seven days, and a fixed number of
//! messages); a restart forgets it, and a receipt that arrives after is dropped without effect.

use ed25519_dalek::VerifyingKey;
pub use jekt_core::receipt::State;
use jekt_core::receipt;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// What starts a message that is a receipt.
pub const PREFIX: &str = "amx-jekt-v2-receipt:";

/// Messages remembered at most.
const MAX_SENT: usize = 10_000;
/// How long a sent message is remembered: as long as an envelope may live.
const KEEP_SECS: i64 = jekt_core::MAX_EXPIRY_SECS;

/// What this machine remembers of a message it sent.
#[derive(Debug, Clone)]
struct Sent {
    /// The hash of the signed bytes (`jekt_core::envelope::envelope_hash`).
    hash: String,
    /// The agent that sent it, lower case: the only one it is told the message's state.
    from: String,
    /// The agent it was sent to, lower case.
    agent: String,
    /// The install it was sent to, when the route names one (a LAN peer).
    install: Option<String>,
    at: i64,
}

/// The latest state of a message, from the receipts that checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub state: State,
    /// The refusal code, with `State::Refused`.
    pub reason: Option<String>,
    /// When the receiving machine says it made the receipt.
    pub at: i64,
}

/// What [`take`] did with a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taken {
    /// Not a receipt: the text goes on as any message does.
    NotAReceipt,
    /// A receipt that was dropped without effect, and why (for the log). Not delivered.
    Dropped(&'static str),
    /// A receipt that checked and changed what is kept. Not delivered.
    Kept(Kept),
}

#[derive(Default)]
struct Ledger {
    sent: HashMap<String, Sent>,
    kept: HashMap<String, Kept>,
}

static LEDGER: LazyLock<Mutex<Ledger>> = LazyLock::new(Default::default);

fn ledger() -> std::sync::MutexGuard<'static, Ledger> {
    LEDGER.lock().unwrap_or_else(|e| e.into_inner())
}

/// Remember a v2 message that was sent to `agent` (and to `install`, when the route names one), whose signed bytes hash to `hash`.
pub fn record(msg: &str, hash: &str, from: &str, agent: &str, install: Option<&str>, now: i64) {
    let mut l = ledger();
    if l.sent.len() >= MAX_SENT {
        let cutoff = now - KEEP_SECS;
        l.sent.retain(|_, s| s.at > cutoff);
        if l.sent.len() >= MAX_SENT {
            if let Some(oldest) = l.sent.iter().min_by_key(|(_, s)| s.at).map(|(k, _)| k.clone()) {
                l.sent.remove(&oldest);
                l.kept.remove(&oldest);
            }
        }
    }
    l.sent.insert(msg.to_string(), Sent { hash: hash.to_string(), from: from.to_lowercase(), agent: agent.to_lowercase(), install: install.map(str::to_string), at: now });
}

/// A receipt for a message that arrived here, signed with this install's key (`seed`), as the text that carries it
/// (`PREFIX` and the signed receipt on one line); `None` when it can't be made.
pub fn make(seed: &[u8; 32], msg: &str, env: &str, state: State, refusal: Option<jekt_core::Refusal>, at: i64) -> Option<String> {
    let key = ed25519_dalek::SigningKey::from_bytes(seed);
    let by = jekt_core::keys::instance_id(&key.verifying_key().to_bytes());
    let signed = receipt::sign(&receipt::Receipt::new(msg, env, state, refusal, at, &by), &key).ok()?;
    Some(format!("{PREFIX}{}", serde_json::to_string(&signed.to_value()).ok()?))
}

/// The message that carries a receipt `line` from the agent the message was for (`from`) to the agent that sent it (`to`). It
/// asks for no answer (a receipt for a receipt is never wanted) and is never held or counted.
pub fn request(from: &str, to: &str, line: String) -> crate::backend::reactive::types::InjectionRequest {
    crate::backend::reactive::types::InjectionRequest {
        target_agent: to.to_string(),
        source_agent: Some(from.to_string()),
        message: line,
        reply: Some("none".to_string()),
        delivery_tier: Some("host".to_string()),
        ..Default::default()
    }
}

/// The latest state a checked receipt gave a message sent from here, if any.
pub fn state_of(msg: &str) -> Option<Kept> {
    ledger().kept.get(msg).cloned()
}

/// Where a message sent from here stands, as the agent that sent it is told (`Message` with action `receipt`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// `sent` (no receipt yet), `accepted`, `delivered`, `refused` or `expired`.
    pub state: &'static str,
    /// The refusal code, with `refused`.
    pub reason: Option<String>,
    /// When the receiving machine says it made the receipt; none while `sent`.
    pub at: Option<i64>,
    /// The agent the message was for.
    pub to: String,
}

/// The state of message `msg` for `from`, the agent that sent it: `None` when this machine did not send that id as a v2 message
/// for `from` (or no longer remembers it), whoever else asks.
pub fn status(from: &str, msg: &str) -> Option<Status> {
    let l = ledger();
    let sent = l.sent.get(msg).filter(|s| s.from == from.to_lowercase())?;
    let (state, reason, at) = match l.kept.get(msg) {
        None => ("sent", None, None),
        Some(k) => (
            match k.state {
                State::Accepted => "accepted",
                State::Delivered => "delivered",
                State::Refused => "refused",
                State::Expired => "expired",
            },
            k.reason.clone(),
            Some(k.at),
        ),
    };
    Some(Status { state, reason, at, to: sent.agent.clone() })
}

/// Who proved they sent a text: the agent the transport proves, and the key it proves for that agent's install.
pub struct Proof<'a> {
    pub agent: &'a str,
    /// The install the transport proves the message came from, when the route names one.
    pub install: Option<&'a str>,
    /// The public key of that install, when the transport proves one.
    pub key: Option<[u8; 32]>,
}

/// Take `text` if it is a receipt (draft part 3, section 2). Always says it was taken when it has the prefix, so the caller
/// never delivers it; whether it counted is in the result.
pub fn take(text: &str, proof: &Proof<'_>) -> Taken {
    let Some(rest) = text.strip_prefix(PREFIX) else { return Taken::NotAReceipt };
    let Some(key) = proof.key.and_then(|k| VerifyingKey::from_bytes(&k).ok()) else {
        return Taken::Dropped("the transport proved no key for the sender");
    };
    let Ok(wire) = jekt_core::envelope::parse_wire(rest.as_bytes()) else { return Taken::Dropped("not a receipt object") };
    let Some(msg) = wire.get("receipt").and_then(|r| r.get("msg")).and_then(|m| m.as_str()) else {
        return Taken::Dropped("names no message");
    };
    let sent = match ledger().sent.get(msg).cloned() {
        Some(sent) => sent,
        None => return Taken::Dropped("not a message sent from here"),
    };
    if !proof.agent.eq_ignore_ascii_case(&sent.agent) {
        return Taken::Dropped("not from the agent the message went to");
    }
    if let (Some(expected), Some(got)) = (&sent.install, proof.install) {
        if expected != got {
            return Taken::Dropped("not from the install the message went to");
        }
    }
    let receipt = match receipt::verify(&wire, &key, msg, &sent.hash) {
        Ok(receipt) => receipt,
        Err(_) => return Taken::Dropped("does not check"),
    };
    let mut l = ledger();
    if let Some(have) = l.kept.get(msg) {
        if have.state.is_terminal() || receipt.state == State::Accepted {
            return Taken::Dropped("the message already has a receipt that settles it, or this one is not newer");
        }
    }
    let kept = Kept { state: receipt.state, reason: receipt.reason, at: receipt.at };
    l.kept.insert(msg.to_string(), kept.clone());
    Taken::Kept(kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use jekt_core::{keys, receipt::Receipt, Refusal};

    const NOW: i64 = 1_796_000_000;

    fn instance() -> SigningKey {
        SigningKey::from_bytes(&[9; 32])
    }

    fn hash() -> String {
        keys::sha256_b64url(b"the signed bytes")
    }

    fn line(msg: &str, state: State, refusal: Option<Refusal>, signer: &SigningKey) -> String {
        let by = keys::instance_id(&signer.verifying_key().to_bytes());
        let signed = receipt::sign(&Receipt::new(msg, &hash(), state, refusal, NOW + 5, &by), signer).unwrap();
        format!("{PREFIX}{}", serde_json::to_string(&signed.to_value()).unwrap())
    }

    fn proof<'a>(agent: &'a str, key: &SigningKey) -> Proof<'a> {
        Proof { agent, install: None, key: Some(key.verifying_key().to_bytes()) }
    }

    #[test]
    fn a_receipt_made_here_checks_for_the_message_it_names() {
        record("ledger-msg-made", &hash(), "beeb", "parlo", None, NOW);
        let text = make(&[9; 32], "ledger-msg-made", &hash(), State::Delivered, None, NOW + 2).unwrap();
        assert!(text.starts_with(PREFIX) && !text.contains('\n'));
        assert!(matches!(take(&text, &proof("parlo", &instance())), Taken::Kept(Kept { state: State::Delivered, .. })));
        assert!(make(&[9; 32], "short", &hash(), State::Delivered, None, NOW).is_none(), "an id under the bound is not made");
    }

    #[test]
    fn the_sender_is_told_where_its_message_stands_and_no_one_else_is() {
        assert_eq!(status("beeb", "ledger-msg-status"), None, "a message this machine did not send");
        record("ledger-msg-status", &hash(), "Beeb", "parlo", None, NOW);
        let sent = status("beeb", "ledger-msg-status").unwrap();
        assert_eq!((sent.state, sent.reason.as_deref(), sent.at, sent.to.as_str()), ("sent", None, None, "parlo"));
        assert_eq!(status("korp", "ledger-msg-status"), None, "another agent is told nothing of it");
        let p = proof("parlo", &instance());
        take(&line("ledger-msg-status", State::Accepted, None, &instance()), &p);
        assert_eq!(status("beeb", "ledger-msg-status").unwrap().state, "accepted");
        take(&line("ledger-msg-status", State::Refused, Some(Refusal::Expired), &instance()), &p);
        let refused = status("beeb", "ledger-msg-status").unwrap();
        assert_eq!((refused.state, refused.reason.as_deref(), refused.at), ("refused", Some("expired"), Some(NOW + 5)));
    }

    #[test]
    fn a_text_without_the_prefix_is_not_a_receipt() {
        assert_eq!(take("hello", &proof("a", &instance())), Taken::NotAReceipt);
    }

    #[test]
    fn a_receipt_for_a_message_sent_from_here_is_kept_and_a_later_one_is_not_newer_than_the_final() {
        record("ledger-msg-1", &hash(), "beeb", "Parlo", None, NOW);
        let p = proof("parlo", &instance());
        let accepted = take(&line("ledger-msg-1", State::Accepted, None, &instance()), &p);
        assert_eq!(accepted, Taken::Kept(Kept { state: State::Accepted, reason: None, at: NOW + 5 }));
        let delivered = take(&line("ledger-msg-1", State::Delivered, None, &instance()), &p);
        assert!(matches!(delivered, Taken::Kept(Kept { state: State::Delivered, .. })));
        assert_eq!(state_of("ledger-msg-1").unwrap().state, State::Delivered);
        let again = take(&line("ledger-msg-1", State::Refused, Some(Refusal::Expired), &instance()), &p);
        assert!(matches!(again, Taken::Dropped(_)), "a second final receipt is dropped");
        let late_accepted = take(&line("ledger-msg-1", State::Accepted, None, &instance()), &p);
        assert!(matches!(late_accepted, Taken::Dropped(_)), "an accepted never replaces a final state");
    }

    #[test]
    fn a_receipt_that_does_not_belong_is_dropped_and_still_taken() {
        record("ledger-msg-2", &hash(), "beeb", "parlo", Some("install-a"), NOW);
        let text = line("ledger-msg-2", State::Delivered, None, &instance());
        let other = SigningKey::from_bytes(&[3; 32]);
        assert!(matches!(take(&text, &proof("parlo", &other)), Taken::Dropped(_)), "signed by another key than the transport proved");
        assert!(matches!(take(&text, &proof("someone-else", &instance())), Taken::Dropped(_)), "from an agent the message did not go to");
        let wrong_install = Proof { agent: "parlo", install: Some("install-b"), key: Some(instance().verifying_key().to_bytes()) };
        assert!(matches!(take(&text, &wrong_install), Taken::Dropped(_)), "from another install than the peer it went to");
        assert!(matches!(take(&text, &Proof { agent: "parlo", install: None, key: None }), Taken::Dropped(_)), "the transport proved no key");
        assert!(matches!(take(&line("never-sent-1", State::Delivered, None, &instance()), &proof("parlo", &instance())), Taken::Dropped(_)));
        assert!(matches!(take(&format!("{PREFIX}not json"), &proof("parlo", &instance())), Taken::Dropped(_)));
        assert_eq!(state_of("ledger-msg-2"), None, "nothing of it was kept");
    }

    #[test]
    fn a_receipt_for_another_message_hash_does_not_check() {
        record("ledger-msg-3", &keys::sha256_b64url(b"another message"), "beeb", "parlo", None, NOW);
        let text = line("ledger-msg-3", State::Delivered, None, &instance());
        assert!(matches!(take(&text, &proof("parlo", &instance())), Taken::Dropped(_)));
    }
}
