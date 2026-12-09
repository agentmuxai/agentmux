// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Jekt v2 envelope carried in a message's text (Jekt v2 draft, part 2, section 1).
//!
//! A message to a peer that advertises version 2 is sent as `amx-jekt-v2:` and the signed wire object on one line. The
//! transport's own signature is made over that text, so it covers the envelope. The receiving machine, once it has the
//! key the transport proves for the sender, checks the envelope with `jekt-core`, and hands the agent the envelope's
//! body and the values the envelope's signature proves (kind, reply, priority, expiry).
//!
//! A message with no key to check against is unwrapped to its text and shown as version 1: nothing of the envelope but
//! the words is taken from it.

use ed25519_dalek::{SigningKey, VerifyingKey};
use jekt_core::envelope::{self, Envelope, Kind, Priority, Recipient, Reply, Sender, VerifyOptions};
use jekt_core::{keys, Refusal};

/// What starts a message that is a v2 envelope.
pub const PREFIX: &str = "amx-jekt-v2:";

/// The lease feature an install advertises through the cloud relay when it opens Jekt v2 envelopes.
pub const FEATURE: &str = "jekt-v2";

/// The Jekt versions this build speaks, as a peer advertises them (`jekt_versions`).
pub const VERSIONS: [u64; 2] = [1, 2];

/// Whether a peer's advertised `jekt_versions` includes 2.
pub fn peer_speaks_v2(versions: Option<&[u64]>) -> bool {
    versions.is_some_and(|v| v.contains(&2))
}

/// What a v2 message proved, as the marker shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    /// `work`, `info`, `question`, `result` or `status`.
    pub kind: &'static str,
    /// `none`, `optional` or `required`.
    pub reply: &'static str,
    /// `normal` or `urgent`.
    pub priority: &'static str,
    /// When the message stops being deliverable, if the sender said.
    pub expires: Option<i64>,
}

/// A message about to leave this machine.
pub struct Outgoing<'a> {
    pub msgid: &'a str,
    pub source: &'a str,
    pub target: &'a str,
    /// This install's instance id.
    pub instance_id: &'a str,
    pub created: i64,
    pub text: &'a str,
    pub priority: Option<&'a str>,
    pub reply_none: bool,
    pub in_reply_to: Option<&'a str>,
}

/// The text to send in place of `out.text`, signed with the sending agent's 32-byte key seed; `None` when the message can't
/// be a v2 envelope (a key of the wrong size, an id or text outside the envelope's bounds), in which case it goes as v1.
pub fn wrap(out: &Outgoing<'_>, seed: &[u8]) -> Option<String> {
    let seed: [u8; 32] = seed.try_into().ok()?;
    let key = SigningKey::from_bytes(&seed);
    let from = Sender { agent: out.source.to_string(), key: keys::key_id(&key.verifying_key().to_bytes()), instance: out.instance_id.to_string() };
    let to = Recipient { agent: out.target.to_string(), instance: None };
    // Until the sender can name a kind (Message arguments), a message that asks for no reply is `info` and any other is `work`.
    let kind = if out.reply_none { Kind::Info } else { Kind::Work };
    let mut env = Envelope::new(out.msgid, from, to, out.created, kind, out.text);
    env.reply = if out.reply_none { Reply::Never } else { Reply::Optional };
    env.priority = Priority::normalise(out.priority.unwrap_or("normal"));
    env.in_reply_to = out.in_reply_to.map(str::to_string);
    let signed = envelope::sign(&env, &key).ok()?;
    let line = serde_json::to_string(&signed.to_value()).ok()?;
    if line.len() > jekt_core::MAX_WIRE_BYTES {
        return None;
    }
    Some(format!("{PREFIX}{line}"))
}

/// What the receiving machine knows about a message that arrived.
pub struct Expect<'a> {
    pub msgid: &'a str,
    pub source: &'a str,
    pub target: &'a str,
    /// The public key the transport proves for the sender, when it proves one.
    pub key: Option<&'a [u8]>,
    pub now: i64,
    /// How old `created` may be: the transport's signature window.
    pub window_secs: i64,
}

/// The result of looking at an arrived message.
#[derive(Debug, PartialEq, Eq)]
pub enum Inbound {
    /// Not an envelope: a v1 message.
    Plain,
    /// An envelope with no key to check it against: its words, shown as version 1.
    Unsigned(String),
    /// A checked envelope: its words and what its signature proves.
    V2 { text: String, delivery: Delivery },
    /// An envelope that failed a check: nothing is delivered.
    Refused(Refusal),
}

/// Look at `message` as the draft's section 1.2 says.
pub fn open(message: &str, expect: &Expect<'_>) -> Inbound {
    let Some(rest) = message.strip_prefix(PREFIX) else { return Inbound::Plain };
    let wire = match envelope::parse_wire(rest.as_bytes()) {
        Ok(wire) => wire,
        Err(refusal) => return Inbound::Refused(refusal),
    };
    let key = expect.key.and_then(|k| <[u8; 32]>::try_from(k).ok()).and_then(|k| VerifyingKey::from_bytes(&k).ok());
    let Some(key) = key else {
        return match wire.get("envelope").and_then(|e| e.get("body")).and_then(|b| b.get("text")).and_then(|t| t.as_str()) {
            Some(text) => Inbound::Unsigned(text.to_string()),
            None => Inbound::Refused(Refusal::Malformed),
        };
    };
    let mut opts = VerifyOptions::new(expect.now);
    opts.window_secs = expect.window_secs;
    let env = match envelope::verify(&wire, &key, &opts) {
        Ok(env) => env,
        Err(refusal) => return Inbound::Refused(refusal),
    };
    // The transport's own facts and the envelope's must agree (draft part 2, section 1.3).
    let same = env.id == expect.msgid && env.from.agent.eq_ignore_ascii_case(expect.source) && env.to.agent.eq_ignore_ascii_case(expect.target);
    if !same {
        return Inbound::Refused(Refusal::Malformed);
    }
    let delivery = Delivery { kind: env.kind.as_str(), reply: env.reply.as_str(), priority: env.priority.as_str(), expires: env.expires };
    Inbound::V2 { text: env.body.text, delivery }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_796_000_000;
    const INSTANCE: &str = "abcdefghijklmnopqrstuvwxyz";

    fn seed() -> [u8; 32] {
        [7; 32]
    }

    fn public() -> [u8; 32] {
        SigningKey::from_bytes(&seed()).verifying_key().to_bytes()
    }

    fn out<'a>(text: &'a str) -> Outgoing<'a> {
        Outgoing { msgid: "1796000000000-42-0", source: "beeb", target: "parlo", instance_id: INSTANCE, created: NOW, text, priority: None, reply_none: false, in_reply_to: None }
    }

    fn expect<'a>(key: Option<&'a [u8]>) -> Expect<'a> {
        Expect { msgid: "1796000000000-42-0", source: "beeb", target: "parlo", key, now: NOW + 5, window_secs: 600 }
    }

    #[test]
    fn a_wrapped_message_opens_to_its_words_and_what_the_signature_proves() {
        let mut o = out("the words,\nas written");
        o.priority = Some("urgent");
        o.reply_none = true;
        let wire = wrap(&o, &seed()).unwrap();
        assert!(wire.starts_with(PREFIX) && !wire.contains('\n'));
        let pk = public();
        match open(&wire, &expect(Some(&pk))) {
            Inbound::V2 { text, delivery } => {
                assert_eq!(text, "the words,\nas written");
                assert_eq!(delivery, Delivery { kind: "info", reply: "none", priority: "urgent", expires: None });
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_message_that_is_not_an_envelope_is_plain() {
        assert_eq!(open("hello", &expect(None)), Inbound::Plain);
        assert_eq!(open("an amx-jekt-v2: in the middle", &expect(None)), Inbound::Plain);
    }

    #[test]
    fn with_no_key_only_the_words_come_out_and_nothing_else_is_taken() {
        let wire = wrap(&out("hello"), &seed()).unwrap();
        assert_eq!(open(&wire, &expect(None)), Inbound::Unsigned("hello".into()));
        let not_a_key = [1u8; 7];
        assert_eq!(open(&wire, &expect(Some(&not_a_key))), Inbound::Unsigned("hello".into()));
    }

    #[test]
    fn a_wrong_key_an_altered_message_and_a_prefix_with_junk_are_refused() {
        let wire = wrap(&out("hello"), &seed()).unwrap();
        let other = SigningKey::from_bytes(&[9; 32]).verifying_key().to_bytes();
        assert_eq!(open(&wire, &expect(Some(&other))), Inbound::Refused(Refusal::SignatureInvalid));
        let pk = public();
        let altered = wire.replace("hello", "hullo");
        assert_eq!(open(&altered, &expect(Some(&pk))), Inbound::Refused(Refusal::SignatureInvalid));
        assert_eq!(open(&format!("{PREFIX}not json"), &expect(Some(&pk))), Inbound::Refused(Refusal::Malformed));
        assert_eq!(open(PREFIX, &expect(Some(&pk))), Inbound::Refused(Refusal::Malformed));
    }

    #[test]
    fn the_envelope_must_agree_with_the_transport_about_who_sent_what_to_whom() {
        let wire = wrap(&out("hello"), &seed()).unwrap();
        let pk = public();
        for (id, source, target) in [("1796000000000-42-1", "beeb", "parlo"), ("1796000000000-42-0", "lazo", "parlo"), ("1796000000000-42-0", "beeb", "lazo")] {
            let mut e = expect(Some(&pk));
            (e.msgid, e.source, e.target) = (id, source, target);
            assert_eq!(open(&wire, &e), Inbound::Refused(Refusal::Malformed), "{id} {source} {target}");
        }
        let mut shouted = expect(Some(&pk));
        (shouted.source, shouted.target) = ("BEEB", "Parlo");
        assert!(matches!(open(&wire, &shouted), Inbound::V2 { .. }), "names compare without case");
    }

    #[test]
    fn an_old_message_is_refused_and_one_in_the_window_is_not() {
        let wire = wrap(&out("hello"), &seed()).unwrap();
        let pk = public();
        let mut late = expect(Some(&pk));
        late.now = NOW + 601;
        assert_eq!(open(&wire, &late), Inbound::Refused(Refusal::TooOld));
        late.now = NOW + 600;
        assert!(matches!(open(&wire, &late), Inbound::V2 { .. }), "the limit is inclusive");
    }

    #[test]
    fn a_message_the_envelope_cannot_hold_goes_as_v1() {
        assert!(wrap(&out("hello"), &[1; 5]).is_none(), "a key of the wrong size");
        let mut short_id = out("hello");
        short_id.msgid = "x";
        assert!(wrap(&short_id, &seed()).is_none(), "an id under the envelope's bounds");
        assert!(wrap(&out("bell\u{7}"), &seed()).is_none(), "a control character in the body");
        let huge = "x".repeat(jekt_core::MAX_WIRE_BYTES);
        assert!(wrap(&out(&huge), &seed()).is_none(), "over the wire limit");
    }

    #[test]
    fn peers_are_v2_only_when_they_say_so() {
        assert!(peer_speaks_v2(Some(&[1, 2])));
        assert!(!peer_speaks_v2(Some(&[1])));
        assert!(!peer_speaks_v2(None));
    }
}
