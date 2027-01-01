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

/// The lease feature an install advertises when it opens an envelope whose body is sealed to it (part 5): a sender seals a body
/// only to an install that says so, so a receiver without it never gets one.
pub const FEATURE_SEALED: &str = "jekt-v2-sealed";

/// The X25519 secret this install opens sealed bodies with, made from its own key (part 5, section 1); `None` when this install
/// has no key to make it from.
pub fn install_seal_secret() -> Option<[u8; 32]> {
    let wan = super::storage::wan_identity::global()?;
    let me = wan.instance_ensure(&super::reactive::registry::local_host_label()).ok()?;
    Some(seal_secret_of(&me.private_key))
}

/// The secret a body sealed to the install with key seed `seed` is opened with.
pub fn seal_secret_of(seed: &[u8; 32]) -> [u8; 32] {
    jekt_core::seal::secret_of(&SigningKey::from_bytes(seed))
}

/// The Jekt versions this build speaks, as a peer advertises them (`jekt_versions`).
pub const VERSIONS: [u64; 2] = [1, 2];

/// The `jekt_features` this build advertises: the file transfer of v1 and `resend` (Jekt 2.1: it takes copies of a message and answers
/// each from its record of the message, `backend::jekt_dedup`).
pub fn features() -> Vec<&'static str> {
    vec![agentmux_common::jekt_files::FEATURE, RESEND_FEATURE, SEQ_FEATURE, CHAIN_FEATURE]
}

pub use jekt_core::order::{Conversation, Delivery as Placed, Order, Tracker, DEFAULT_WAIT_SECS, MAX_WAIT_SECS};

/// The `jekt_features` entry of a peer that delivers a conversation's messages in order (Jekt 2.1, section 5.3).
pub const SEQ_FEATURE: &str = "seq";

/// The `jekt_features` entry of a peer that checks the provenance chain an envelope carries and refuses a sensitive action without a
/// verified one (Jekt 2.2, section 7).
pub const CHAIN_FEATURE: &str = "chain";

/// The `jekt_features` entry of a peer that answers copies of a message (Jekt 2.1, section 3).
pub const RESEND_FEATURE: &str = "resend";

/// Whether a peer's advertised `jekt_versions` includes 2.
pub fn peer_speaks_v2(versions: Option<&[u64]>) -> bool {
    versions.is_some_and(|v| v.contains(&2))
}

/// A receipt owed for a message: the sender's machine takes receipts for it (`receipt: true`), and these name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    /// The message id.
    pub msg: String,
    /// The hash of its signed bytes (`jekt_core::envelope::envelope_hash`).
    pub env: String,
    /// What was said (`jekt_core::reliable::message_digest`): a copy of the message, sent again, has the same one.
    pub digest: String,
    /// The name the envelope is addressed to, as its sender wrote it: the receipt goes out under it, whatever the pane is
    /// called now, since the sender drops a receipt from any other name.
    pub to: String,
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
    /// The receipt this machine owes the sender, when the signed envelope asked for one. Boxed: the request carries it everywhere.
    pub due: Option<Box<Due>>,
    /// The quote the envelope carried, as this machine checked it (draft 8.4). Boxed for the same reason as `due`.
    pub quote: Option<Box<Quoted>>,
    /// The service this machine's registry admitted the envelope as (draft part 4, section 4): its name and the tier it is given.
    /// Boxed for the same reason as `due`.
    pub service: Option<Box<jekt_core::service::Admitted>>,
    /// The place the message has in its conversation, when the envelope numbered it (Jekt 2.1, section 5). Boxed for the same reason.
    pub order: Option<Box<Ordered>>,
    /// What this machine made of the provenance chain the envelope carried (Jekt 2.2, section 5). Boxed for the same reason.
    pub chain: Option<Box<Chained>>,
}

/// A provenance chain as this machine checked it: its status, the path the marker shows, the chain as carried (what a message sent on
/// the strength of this one carries on), and the person's words at its root, when it has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chained {
    /// `verified`, `stale`, `partial`, `unattested`, `rootless`, `unrooted` or `broken`.
    pub status: &'static str,
    pub path: String,
    pub raw: serde_json::Value,
    /// Not for a broken chain, a withheld root or none.
    pub root: Option<ChainRoot>,
    /// The sensitive action the envelope asked for (`release`, `deploy`, ...), as its code. A message that carries one is never kept for later:
    /// the person's words ride only its delivery.
    pub action: Option<&'static str>,
}

/// The person's words at the root of a chain, and what this machine made of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainRoot {
    pub person: String,
    pub agent: String,
    pub at: i64,
    pub text: String,
    /// `person-attested`, `person-attested-stale` or `unattested`.
    pub status: &'static str,
}

/// A message's number in its conversation, and how it stood when it was delivered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ordered {
    pub conversation: jekt_core::order::Conversation,
    pub seq: u64,
    /// The exact text of `ORDER=` (`jekt_core::order::Order::marker`), set when the message takes its turn: the receiver's own record,
    /// never a field of the envelope.
    pub shown: Option<String>,
}

/// What a quote came to when this machine checked it, and, unless it is invalid, what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quoted {
    /// `person-attested`, `person-attested-stale`, `unattested` or `invalid`.
    pub status: &'static str,
    /// The person's words and who they were typed to; `None` for an invalid quote, which is not shown.
    pub typed: Option<Typed>,
    /// The quote as the envelope carried it, when it is not invalid: a message acted on carries it on as the root of a chain
    /// (`backend::jekt_delivered`).
    pub raw: Option<serde_json::Value>,
}

/// A quote's contents, as the receiver shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typed {
    pub person: String,
    pub agent: String,
    pub at: i64,
    pub text: String,
    /// The first eight characters of the quote's `text_sha256`.
    pub hash8: String,
}

/// The longest an envelope may be asked to live (draft 7.1): seven days.
pub const MAX_LIFETIME_SECS: u64 = jekt_core::MAX_EXPIRY_SECS as u64;

/// What the sending agent asked of a message, as the `Message` arguments name it (draft 7.5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Terms<'a> {
    pub kind: Option<&'a str>,
    pub reply: Option<&'a str>,
    /// Seconds from sending by which a reply is wanted.
    pub reply_within: Option<u64>,
    /// Seconds from sending after which the message is not delivered.
    pub expires_in: Option<u64>,
    pub task: Option<&'a str>,
    pub thread: Option<&'a str>,
    /// The message of the person's the agent asked to quote, by the time its header carried (draft 8.3).
    pub quote_of: Option<&'a str>,
    /// The signed quote the sender's machine made of it (`backend::jekt_quotes::attest`); the envelope carries it.
    pub quote: Option<&'a serde_json::Value>,
    /// The number the message has in its conversation (Jekt 2.1, section 5.1), when the receiver orders and this machine numbers.
    pub seq: Option<u64>,
    /// The message the agent acts on, by the `MSGID` it was shown (Jekt 2.2, section 4.1), and the sensitive action it asks for.
    pub act_on: Option<&'a str>,
    pub action: Option<&'a str>,
    /// The signed chain the sender's machine made of it (`backend::jekt_chain::for_send`); the envelope carries it.
    pub chain: Option<&'a serde_json::Value>,
}

impl<'a> Terms<'a> {
    pub fn of(req: &'a crate::backend::reactive::types::InjectionRequest) -> Terms<'a> {
        let asked = req.terms.as_deref();
        Terms {
            kind: asked.and_then(|t| t.kind.as_deref()),
            reply: req.reply.as_deref(),
            reply_within: asked.and_then(|t| t.reply_within),
            expires_in: asked.and_then(|t| t.expires_in),
            task: asked.and_then(|t| t.task.as_deref()),
            thread: asked.and_then(|t| t.thread.as_deref()),
            quote_of: asked.and_then(|t| t.quote_of.as_deref()),
            quote: None,
            seq: None,
            act_on: asked.and_then(|t| t.act_on.as_deref()),
            action: asked.and_then(|t| t.action.as_deref()),
            chain: None,
        }
    }
}

/// The kind and reply a message is sent with, or why the sender's machine refuses it (draft 7.2 and 7.3 items 3 and 4).
/// A kind left out is `info` when the agent asked for no reply and `work` otherwise; a reply left out is the kind's default.
pub fn settle(terms: &Terms<'_>) -> Result<(Kind, Reply), String> {
    let asked = match terms.reply {
        None | Some("ok") => None,
        Some("none") => Some(Reply::Never),
        Some("optional") => Some(Reply::Optional),
        Some("required") => Some(Reply::Required),
        Some(_) => return Err("`reply` is one of none, optional or required".to_string()),
    };
    let kind = match terms.kind {
        None if asked == Some(Reply::Never) => Kind::Info,
        None => Kind::Work,
        Some("work") => Kind::Work,
        Some("question") => Kind::Question,
        Some("info") => Kind::Info,
        Some("status") => Kind::Status,
        Some("result") => Kind::Result,
        Some(_) => return Err("`kind` is one of work, question, info, status or result".to_string()),
    };
    let reply = asked.unwrap_or_else(|| kind.default_reply());
    if terms.reply_within.is_some() && reply != Reply::Required {
        return Err("`reply_within` only goes with `reply: required`".to_string());
    }
    if terms.reply_within == Some(0) || terms.expires_in == Some(0) {
        return Err("`reply_within` and `expires_in` are at least one second".to_string());
    }
    if terms.expires_in.is_some_and(|s| s > MAX_LIFETIME_SECS) {
        return Err("`expires_in` is at most seven days (604800 seconds)".to_string());
    }
    if terms.task.is_some_and(|t| t.is_empty() || t.chars().count() > envelope::MAX_TASK_CHARS || t.chars().any(char::is_control)) {
        return Err(format!("`task` is 1 to {} characters", envelope::MAX_TASK_CHARS));
    }
    if terms.thread.is_some_and(|t| !(8..=64).contains(&t.len()) || !t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))) {
        return Err("`thread` is a message id: 8 to 64 letters, digits, dots, dashes or underscores".to_string());
    }
    Ok((kind, reply))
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
    pub terms: Terms<'a>,
    pub in_reply_to: Option<&'a str>,
}

/// The install a body is sealed to (part 5): its id, which the envelope names as `to.instance`, and its Ed25519 public key, which
/// the key to seal to is made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealTo {
    pub instance: String,
    pub public: [u8; 32],
}

/// The text to send in place of `out.text`, signed with the sending agent's 32-byte key seed; `None` when the message can't
/// be a v2 envelope (a key of the wrong size, an id or text outside the envelope's bounds), in which case it goes as v1.
pub fn wrap(out: &Outgoing<'_>, seed: &[u8]) -> Option<String> {
    wrap_sealed(out, seed, None)
}

/// [`wrap`], with the body sealed to `seal_to` when one is given (part 5): the wire then holds the routing fields and a ciphertext.
/// `None` also when the body can't be sealed to it, so a message that was to be sealed is never made plain here.
pub fn wrap_sealed(out: &Outgoing<'_>, seed: &[u8], seal_to: Option<&SealTo>) -> Option<String> {
    build(out, seed, seal_to, None)
}

/// What a message sent again keeps from the attempt before it (Jekt 2.1, section 3): the times it asked for as the first
/// envelope fixed them, and the quote it carried, as a copy has to say the same thing. Only `created` and `attempt` change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Again {
    /// This attempt's number, 2 or more.
    pub attempt: u64,
    pub expires: Option<i64>,
    pub reply_by: Option<i64>,
    pub quote: Option<serde_json::Value>,
    /// The number the message has in its conversation: a message sent again has the number it had.
    pub seq: Option<u64>,
    /// The chain and the action it carried: a copy says the same thing, links and all.
    pub chain: Option<serde_json::Value>,
    pub action: Option<String>,
}

/// What the first attempt's envelope said that a later one must say again: read from the wire text [`wrap`] made.
pub fn pinned_by(wire_text: &str) -> Option<Again> {
    let wire: serde_json::Value = serde_json::from_str(wire_text.strip_prefix(PREFIX)?).ok()?;
    let env = wire.get("envelope")?;
    Some(Again { attempt: 2, expires: env.get("expires").and_then(|v| v.as_i64()), reply_by: env.get("reply_by").and_then(|v| v.as_i64()), quote: env.get("quote").cloned(), seq: env.get("seq").and_then(|v| v.as_u64()), chain: env.get("chain").cloned(), action: env.get("action").and_then(|v| v.as_str()).map(str::to_string) })
}

/// How far from the outbox's day still counts as that day: an id is made a moment before the envelope.
const OUTBOX_DAY_SLACK_SECS: i64 = 60;

/// The deadline (seconds) the sender of the checked envelope in `wire_text` asked for. `None` when it asked for none: a sending machine puts
/// the outbox's day (`jekt_outbox::LIFETIME_SECS`) on every such message, and that says how long it is sent again, not when it
/// stops being worth reading.
///
/// The day counts from when the message was first made, so neither its time on the way nor a clock that differs matters. A message
/// sent again has a new `created` and its first `expires`; then the id, which starts with the time it was made, says when that was. It can be
/// hours before the first envelope (a message kept for a peer that was off), so there a day or more may be the outbox's day, and is
/// taken for it, as is an id that says no time: a message read late is better than one lost.
pub fn asked_deadline(wire_text: &str) -> Option<i64> {
    let wire: serde_json::Value = serde_json::from_str(wire_text.strip_prefix(PREFIX)?).ok()?;
    let env = wire.get("envelope")?;
    let (expires, created) = (env.get("expires")?.as_i64()?, env.get("created")?.as_i64()?);
    let sent_again = env.get("attempt").and_then(|a| a.as_u64()).is_some_and(|n| n > 1);
    let first_made = if sent_again { time_in_id(env.get("id")?.as_str()?).filter(|t| *t <= created)? } else { created };
    let outbox_day = i64::try_from(super::jekt_outbox::LIFETIME_SECS).unwrap_or(i64::MAX);
    let over_a_day = expires.saturating_sub(first_made).saturating_sub(outbox_day);
    (over_a_day < -OUTBOX_DAY_SLACK_SECS || (!sent_again && over_a_day > OUTBOX_DAY_SLACK_SECS)).then_some(expires)
}

/// The time (seconds) a message id starts with, when it does (`<ms>-<pid>-<n>`).
fn time_in_id(id: &str) -> Option<i64> {
    let ms = id.split_once('-')?.0;
    (ms.len() == 13).then(|| ms.parse::<i64>().ok()).flatten().map(|ms| ms / 1000)
}

/// [`wrap`] for a message sent again: the same envelope with a new `created`, `attempt` set and a new signature (Jekt 2.1, section 3).
/// `None` as [`wrap`] is.
pub fn wrap_again(out: &Outgoing<'_>, seed: &[u8], again: &Again) -> Option<String> {
    build(out, seed, None, Some(again))
}

fn build(out: &Outgoing<'_>, seed: &[u8], seal_to: Option<&SealTo>, again: Option<&Again>) -> Option<String> {
    let seed: [u8; 32] = seed.try_into().ok()?;
    let key = SigningKey::from_bytes(&seed);
    let from = Sender { agent: out.source.to_string(), key: keys::key_id(&key.verifying_key().to_bytes()), instance: out.instance_id.to_string() };
    let to = Recipient { agent: out.target.to_string(), instance: None };
    let (kind, reply) = settle(&out.terms).ok()?;
    let mut env = Envelope::new(out.msgid, from, to, out.created, kind, out.text);
    env.reply = reply;
    let after = |secs: u64| out.created.checked_add(i64::try_from(secs).ok()?);
    env.expires = out.terms.expires_in.and_then(after);
    env.reply_by = out.terms.reply_within.and_then(after);
    env.task = out.terms.task.map(str::to_string);
    env.thread = out.terms.thread.map(str::to_string);
    env.priority = Priority::normalise(out.priority.unwrap_or("normal"));
    env.in_reply_to = out.in_reply_to.map(str::to_string);
    env.quote = out.terms.quote.cloned();
    env.seq = out.terms.seq;
    (env.chain, env.action) = (out.terms.chain.cloned(), out.terms.action.map(str::to_string));
    if let Some(again) = again {
        (env.attempt, env.expires, env.reply_by, env.quote, env.seq) = (Some(again.attempt), again.expires, again.reply_by, again.quote.clone(), again.seq);
        (env.chain, env.action) = (again.chain.clone(), again.action.clone());
    }
    // A message that asks for a sensitive action names `chain` in `crit`, so a receiver that cannot check one refuses it (Jekt 2.2, section 6.2).
    if env.action.is_some() {
        env.crit = Some(vec!["chain".to_string()]);
    }
    // This machine takes receipts (`backend::jekt_receipts`), so the envelope says so.
    env.receipt = Some(true);
    if let Some(to) = seal_to {
        env.to.instance = Some(to.instance.clone());
        env.seal_body(&jekt_core::seal::seal_key_of(&VerifyingKey::from_bytes(&to.public).ok()?))?;
    }
    let signed = envelope::sign(&env, &key).ok()?;
    let line = serde_json::to_string(&signed.to_value()).ok()?;
    if line.len() > jekt_core::MAX_WIRE_BYTES {
        return None;
    }
    // Remembered here, where the hash is known, so a receipt that comes back can be checked against what was sent.
    if let Ok(hash) = envelope::envelope_hash(&env.to_value()) {
        crate::backend::jekt_receipts::record(out.msgid, &hash, out.source, out.target, None, out.created);
    }
    Some(format!("{PREFIX}{line}"))
}

/// `text` (what [`wrap`] made) with the certificate this install makes for the sending agent's key beside the envelope (the
/// wire's optional `cert` member, which the envelope signature does not cover): a peer that pinned this install, the standalone
/// `jekt` command among them, checks the chain from it. `text` unchanged when the certificate can't be made or would not fit.
pub fn with_cert(text: &str, agent_seed: &[u8], instance_seed: &[u8], agent: &str, issued: i64) -> String {
    let made = || -> Option<String> {
        let agent_key = SigningKey::from_bytes(agent_seed.try_into().ok()?);
        let instance_key = SigningKey::from_bytes(instance_seed.try_into().ok()?);
        let cert = jekt_core::cert::make_cert(&instance_key, agent, &agent_key.verifying_key().to_bytes(), issued);
        let mut wire: serde_json::Value = serde_json::from_str(text.strip_prefix(PREFIX)?).ok()?;
        wire.as_object_mut()?.insert("cert".to_string(), cert.to_value());
        let line = serde_json::to_string(&wire).ok()?;
        (line.len() <= jekt_core::MAX_WIRE_BYTES).then(|| format!("{PREFIX}{line}"))
    };
    made().unwrap_or_else(|| text.to_string())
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
    /// The sending instance's key, when this machine has a record tying that instance to the person (draft 8.4 step 1).
    pub quote_tie: Option<QuoteTie<'a>>,
    /// The secret a body sealed to this install is opened with (`install_seal_secret`); with none, a sealed body is refused.
    pub seal_secret: Option<&'a [u8; 32]>,
}

/// A sending instance this machine can check a quote against.
#[derive(Debug, Clone, Copy)]
pub struct QuoteTie<'a> {
    /// The instance's public key.
    pub key: [u8; 32],
    /// The person the record ties the instance to; `None` when the tie is to the sender's own account (any handle it signs).
    pub person: Option<&'a str>,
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

/// A quote's status for this envelope (draft 8.4): the check needs the instance's key only where this machine has a record
/// tying that instance to the person, and the instance must be the one the envelope says it came from.
fn check_quote_of(quote: &serde_json::Value, env: &Envelope, expect: &Expect<'_>) -> Quoted {
    let person = serde_json::from_value::<jekt_core::quote::Quote>(quote.clone()).ok().map(|q| q.person);
    // TRUST-43: A quote reads as attested only when it was signed by an install tied to that person.
    let key = person.and_then(|person| {
        expect
            .quote_tie
            .filter(|tie| keys::instance_id(&tie.key) == env.from.instance && tie.person.is_none_or(|p| p == person))
            .and_then(|tie| VerifyingKey::from_bytes(&tie.key).ok())
    });
    check_quote_with(quote, key.as_ref(), &env.id, &env.to.agent, expect.now)
}

/// What a quote comes to for the message `msg_id` to `to_agent`, checked against `key` (the key of the install that signed it, when
/// this machine ties that install to the person). The check an envelope's quote gets, and the one a message made on this machine
/// gets for its own quote (`jekt_local`).
pub fn check_quote_with(quote: &serde_json::Value, key: Option<&VerifyingKey>, msg_id: &str, to_agent: &str, now: i64) -> Quoted {
    use jekt_core::quote::{check_quote, hash8, Quote, QuoteContext, QuoteStatus};
    let invalid = || Quoted { status: QuoteStatus::Invalid.as_str(), typed: None, raw: None };
    let Ok(parsed) = serde_json::from_value::<Quote>(quote.clone()) else { return invalid() };
    let ctx = QuoteContext { msg_id, to_agent, now, skew_secs: agentmux_common::jekt_windows::QUOTE_SKEW_SECS };
    let status = check_quote(quote, key, &ctx);
    if status == QuoteStatus::Invalid {
        return invalid();
    }
    let typed = Typed { hash8: hash8(&parsed).to_string(), person: parsed.person, agent: parsed.agent, at: parsed.at, text: parsed.text };
    Quoted { status: status.as_str(), typed: Some(typed), raw: Some(quote.clone()) }
}

/// Whether `message` is an envelope whose body is sealed to one install, which no other can open.
pub fn is_sealed(message: &str) -> bool {
    message
        .strip_prefix(PREFIX)
        .and_then(|rest| envelope::parse_wire(rest.as_bytes()).ok())
        .is_some_and(|wire| wire.get("envelope").and_then(|e| e.get("body")).and_then(|b| b.get("sealed")).is_some())
}

/// Look at `message` as the draft's section 1.2 says, with this install's own service registry.
pub fn open(message: &str, expect: &Expect<'_>) -> Inbound {
    open_with(message, expect, &super::jekt_services::FileRegistry)
}

/// [`open`] with the registry that says which services are accepted (draft part 4).
pub fn open_with(message: &str, expect: &Expect<'_>, registry: &dyn super::jekt_services::Registry) -> Inbound {
    // What an envelope carried is looked at too: a request sealed inside an ordinary message is still a request.
    match open_carried(message, expect, registry) {
        Inbound::V2 { text, .. } | Inbound::Unsigned(text) if super::contact_requests::is_contact_request(&text) => Inbound::Refused(Refusal::UnknownRecipient),
        opened => opened,
    }
}

fn open_carried(message: &str, expect: &Expect<'_>, registry: &dyn super::jekt_services::Registry) -> Inbound {
    let Some(rest) = message.strip_prefix(PREFIX) else { return Inbound::Plain };
    let wire = match envelope::parse_wire(rest.as_bytes()) {
        Ok(wire) => wire,
        Err(refusal) => return Inbound::Refused(refusal),
    };
    // A contact request is for the person, never for an agent: its only way in is `backend::contact_requests`. This is
    // decided before anything else, so that no key, address or form of it gets a word of it delivered.
    if wire.get("envelope").is_some_and(|e| e.get("contact").is_some()) {
        return Inbound::Refused(Refusal::UnknownRecipient);
    }
    if let Some(name) = wire.get("envelope").and_then(|e| e.get("service")).and_then(|s| s.as_str()) {
        return open_service(&wire, name, expect, registry);
    }
    let key = expect.key.and_then(|k| <[u8; 32]>::try_from(k).ok()).and_then(|k| VerifyingKey::from_bytes(&k).ok());
    let Some(key) = key else { return open_unkeyed(&wire, expect) };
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
    // A body sealed to this install is opened with its secret, bound to this envelope (part 5, section 4); one this install cannot
    // open is refused, never shown as it came.
    let text = match (env.body.sealed.is_some(), expect.seal_secret) {
        (false, _) => env.body.text.clone(),
        (true, Some(secret)) => match env.open_body(secret) {
            Ok(text) => text,
            Err(refusal) => return Inbound::Refused(refusal),
        },
        (true, None) => return Inbound::Refused(Refusal::UnsupportedBody),
    };
    let due = (env.receipt == Some(true)).then(|| due_of(&env.id, &env.to.agent, &wire["envelope"])).flatten();
    let quote = env.quote.as_ref().map(|q| Box::new(check_quote_of(q, &env, expect)));
    // A message that asks for a sensitive action without a verified chain is refused here (Jekt 2.2, section 6.3).
    let chain = match super::jekt_chain_open::check(&env, quote.as_deref(), expect) {
        Ok(chain) => chain,
        Err(refusal) => return Inbound::Refused(refusal),
    };
    let order = env.seq.map(|seq| Box::new(Ordered { conversation: jekt_core::order::Conversation::of(&env), seq, shown: None }));
    let delivery = Delivery { kind: env.kind.as_str(), reply: env.reply.as_str(), priority: env.priority.as_str(), expires: env.expires, due, quote, order, chain, service: None };
    Inbound::V2 { text, delivery }
}

/// An envelope with no key to check it against (the sender's key could not be proven now): its words, as `Unsigned`, so the usual marks of a
/// message nothing proved apply and it is not lost. A body sealed to this install is opened with its secret, bound to this envelope and
/// agreeing with the transport about who sent what to whom; opening proves nothing about who sealed it (anyone may seal to a public key),
/// so the text is never more than `Unsigned` for having opened. A sealed body this install cannot open is refused.
fn open_unkeyed(wire: &serde_json::Value, expect: &Expect<'_>) -> Inbound {
    let Some(envelope) = wire.get("envelope") else { return Inbound::Refused(Refusal::Malformed) };
    if let Some(text) = envelope.get("body").and_then(|b| b.get("text")).and_then(|t| t.as_str()) {
        return Inbound::Unsigned(text.to_string());
    }
    let Some(secret) = expect.seal_secret else { return Inbound::Refused(Refusal::UnsupportedBody) };
    let Ok(env) = serde_json::from_value::<Envelope>(envelope.clone()) else { return Inbound::Refused(Refusal::Malformed) };
    if env.validate_syntax().is_err() || !(env.id == expect.msgid && env.from.agent.eq_ignore_ascii_case(expect.source) && env.to.agent.eq_ignore_ascii_case(expect.target)) {
        return Inbound::Refused(Refusal::Malformed);
    }
    match env.open_body(secret) {
        Ok(text) => Inbound::Unsigned(text),
        Err(refusal) => Inbound::Refused(refusal),
    }
}

/// The receipt owed for the envelope `value`, whose id is `id`: the hash of its signed bytes and the digest of what it says.
fn due_of(id: &str, to: &str, value: &serde_json::Value) -> Option<Box<Due>> {
    let env = envelope::envelope_hash(value).ok()?;
    let digest = jekt_core::reliable::message_digest(value).ok()?;
    Some(Box::new(Due { msg: id.to_string(), env, digest, to: to.to_string() }))
}

/// An envelope that names a service (draft part 4, section 4): the key is the one the registry holds for that name and `from.key`,
/// not one the transport proves; the kind and the recipient are the entry's to allow. Nothing here takes a person's words or asks for a reply.
fn open_service(wire: &serde_json::Value, name: &str, expect: &Expect<'_>, registry: &dyn super::jekt_services::Registry) -> Inbound {
    let Some(key_id) = wire["envelope"]["from"]["key"].as_str() else { return Inbound::Refused(Refusal::Malformed) };
    // TRUST-30: A signed service message gets its label only when its key is in this computer's list of services.
    let Some(key) = super::jekt_services::key_for(registry, name, key_id) else { return Inbound::Refused(Refusal::NotCertified) };
    let mut opts = VerifyOptions::new(expect.now);
    opts.window_secs = expect.window_secs;
    let env = match envelope::verify(wire, &key, &opts) {
        Ok(env) => env,
        Err(refusal) => return Inbound::Refused(refusal),
    };
    let admitted = match super::jekt_services::admit(registry, &env) {
        Ok(admitted) => admitted,
        Err(refusal) => return Inbound::Refused(refusal),
    };
    let same = env.id == expect.msgid && env.from.agent.eq_ignore_ascii_case(expect.source) && env.to.agent.eq_ignore_ascii_case(expect.target);
    if !same {
        return Inbound::Refused(Refusal::Malformed);
    }
    if env.body.sealed.is_some() {
        return Inbound::Refused(Refusal::UnsupportedBody);
    }
    // A service has no person's words to put behind a sensitive action.
    if env.action.is_some() {
        return Inbound::Refused(Refusal::ChainRequired);
    }
    let delivery = Delivery { kind: env.kind.as_str(), reply: "none", priority: env.priority.as_str(), expires: env.expires, due: None, quote: None, order: None, chain: None, service: Some(Box::new(admitted)) };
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
        Outgoing { msgid: "1796000000000-42-0", source: "beeb", target: "parlo", instance_id: INSTANCE, created: NOW, text, priority: None, terms: Terms::default(), in_reply_to: None }
    }

    fn expect<'a>(key: Option<&'a [u8]>) -> Expect<'a> {
        Expect { msgid: "1796000000000-42-0", source: "beeb", target: "parlo", key, now: NOW + 5, window_secs: 600, quote_tie: None, seal_secret: None }
    }

    #[test]
    fn a_wrapped_message_carries_the_install_certificate_for_the_agents_key_and_still_opens() {
        let instance = SigningKey::from_bytes(&[9; 32]);
        let id = keys::instance_id(&instance.verifying_key().to_bytes());
        let o = Outgoing { instance_id: &id, ..out("hello") };
        let plain = wrap(&o, &seed()).unwrap();
        let wire = with_cert(&plain, &seed(), &[9; 32], "beeb", NOW);
        let body: serde_json::Value = serde_json::from_str(wire.strip_prefix(PREFIX).unwrap()).unwrap();
        let cert = jekt_core::cert::check_cert(&body["cert"], &instance.verifying_key(), "beeb", &keys::key_id(&public())).expect("the cert checks");
        assert_eq!(cert.instance, id);
        let pk = public();
        assert!(matches!(open(&wire, &expect(Some(&pk))), Inbound::V2 { .. }), "an envelope with a cert opens as before");
        assert_eq!(with_cert(&plain, &[1; 5], &[9; 32], "beeb", NOW), plain, "a key of the wrong size leaves the text alone");
        assert_eq!(with_cert("not an envelope", &seed(), &[9; 32], "beeb", NOW), "not an envelope");
    }

    #[test]
    fn a_message_wrapped_again_says_the_same_thing_and_is_a_copy_of_the_first() {
        let terms = Terms { expires_in: Some(3_600), reply_within: Some(600), reply: Some("required"), ..Terms::default() };
        let first_out = Outgoing { terms, ..out("do the thing") };
        let first = wrap(&first_out, &seed()).unwrap();
        let again = Again { attempt: 3, ..pinned_by(&first).unwrap() };
        assert_eq!((again.expires, again.reply_by), (Some(NOW + 3_600), Some(NOW + 600)), "what the first envelope fixed");
        // A later attempt is made later, from the same words and terms, and says the times of the first.
        let later = Outgoing { created: NOW + 40, ..first_out };
        let second = wrap_again(&later, &seed(), &again).unwrap();
        let pk = public();
        let open_at = |text: &str, now: i64| open(text, &Expect { now, ..expect(Some(&pk)) });
        let (Inbound::V2 { delivery: a, .. }, Inbound::V2 { delivery: b, .. }) = (open_at(&first, NOW + 5), open_at(&second, NOW + 45)) else { panic!("both open") };
        let (a, b) = (a.due.unwrap(), b.due.unwrap());
        assert_eq!(a.digest, b.digest, "a copy has the same digest");
        assert_ne!(a.env, b.env, "and its own hash, which a receipt names");
        let wire: serde_json::Value = serde_json::from_str(second.strip_prefix(PREFIX).unwrap()).unwrap();
        assert_eq!((wire["envelope"]["attempt"].as_u64(), wire["envelope"]["created"].as_i64()), (Some(3), Some(NOW + 40)));
        assert_eq!(wire["envelope"]["expires"].as_i64(), Some(NOW + 3_600), "not made again from the new `created`");
        // A different body under the same id is not a copy.
        let other = wrap_again(&Outgoing { text: "do another thing", ..later }, &seed(), &again).unwrap();
        let Inbound::V2 { delivery: c, .. } = open_at(&other, NOW + 45) else { panic!("opens") };
        assert_ne!(c.due.unwrap().digest, b.digest);
        assert!(pinned_by("not an envelope").is_none());
    }

    #[test]
    fn only_a_deadline_the_sender_asked_for_is_one() {
        let day = super::super::jekt_outbox::LIFETIME_SECS;
        let first = |msgid: &'static str, expires_in| wrap(&Outgoing { msgid, terms: Terms { expires_in, ..Terms::default() }, ..out("hello") }, &seed()).unwrap();
        let again = |msgid: &'static str, expires_in, after: i64| {
            let pinned = pinned_by(&first(msgid, expires_in)).unwrap();
            wrap_again(&Outgoing { msgid, created: NOW + after, ..out("hello") }, &seed(), &pinned).unwrap()
        };
        let id = "1796000000000-42-0";
        assert_eq!(asked_deadline(&first(id, None)), None);
        assert_eq!(asked_deadline(&first(id, Some(day))), None, "the outbox's day");
        assert_eq!(asked_deadline(&first(id, Some(36 * 3_600))), Some(NOW + 36 * 3_600));
        assert_eq!(asked_deadline(&first(id, Some(600))), Some(NOW + 600));
        assert_eq!(asked_deadline(&first(id, Some(day - 3_600))), Some(NOW + day as i64 - 3_600));
        // Sent again hours later, each is what it was.
        for after in [40, 3 * 3_600, 20 * 3_600] {
            assert_eq!(asked_deadline(&again(id, Some(day), after)), None, "{after}");
            assert_eq!(asked_deadline(&again(id, Some(day - 3_600), after)), Some(NOW + day as i64 - 3_600), "{after}");
        }
        // An id made a moment before the envelope, one made hours before (held for a peer that was off), and one that says no time.
        assert_eq!(asked_deadline(&again("1795999998000-42-0", Some(day), 3_600)), None);
        assert_eq!(asked_deadline(&again("1795980000000-42-0", Some(day), 3_600)), None);
        assert_eq!(asked_deadline(&again("req-lan-v2", Some(600), 40)), None);
        assert_eq!(asked_deadline("not an envelope"), None);
    }

    #[test]
    fn a_numbered_message_keeps_its_number_when_sent_again_and_opens_with_its_place_in_the_conversation() {
        let first_out = Outgoing { terms: Terms { thread: Some("1796000000000-42-0"), seq: Some(5), ..Terms::default() }, ..out("do the thing") };
        let first = wrap(&first_out, &seed()).unwrap();
        let again = pinned_by(&first).unwrap();
        assert_eq!(again.seq, Some(5));
        let second = wrap_again(&Outgoing { created: NOW + 40, ..first_out }, &seed(), &Again { attempt: 2, ..again }).unwrap();
        let wire: serde_json::Value = serde_json::from_str(second.strip_prefix(PREFIX).unwrap()).unwrap();
        assert_eq!(wire["envelope"]["seq"].as_u64(), Some(5));
        let pk = public();
        let Inbound::V2 { delivery, .. } = open(&second, &Expect { now: NOW + 45, ..expect(Some(&pk)) }) else { panic!("opens") };
        let ordered = delivery.order.expect("numbered");
        assert_eq!((ordered.seq, ordered.shown), (5, None), "it says where it stood only once it has taken its turn");
        assert_eq!(ordered.conversation.thread.as_deref(), Some("1796000000000-42-0"));
        let plain = wrap(&out("no number"), &seed()).unwrap();
        let Inbound::V2 { delivery, .. } = open(&plain, &Expect { now: NOW + 5, ..expect(Some(&pk)) }) else { panic!("opens") };
        assert!(delivery.order.is_none());
    }

    #[test]
    fn a_wrapped_message_opens_to_its_words_and_what_the_signature_proves() {
        let mut o = out("the words,\nas written");
        o.priority = Some("urgent");
        o.terms.reply = Some("none");
        let wire = wrap(&o, &seed()).unwrap();
        assert!(wire.starts_with(PREFIX) && !wire.contains('\n'));
        let pk = public();
        match open(&wire, &expect(Some(&pk))) {
            Inbound::V2 { text, delivery } => {
                assert_eq!(text, "the words,\nas written");
                assert!(delivery.due.is_some(), "the envelope asks for a receipt");
                assert_eq!(delivery, Delivery { chain: None, kind: "info", reply: "none", priority: "urgent", expires: None, due: delivery.due.clone(), quote: None, order: None, service: None });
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
    fn what_the_sender_leaves_out_of_kind_and_reply_is_filled_from_the_draft() {
        let t = |kind, reply| settle(&Terms { kind, reply, ..Default::default() });
        assert_eq!(t(None, None), Ok((Kind::Work, Reply::Optional)), "no arguments: work, reply optional");
        assert_eq!(t(None, Some("none")), Ok((Kind::Info, Reply::Never)), "no reply wanted: info");
        assert_eq!(t(None, Some("ok")), Ok((Kind::Work, Reply::Optional)), "`ok` (the Drone Message block's) says nothing");
        assert_eq!(t(None, Some("required")), Ok((Kind::Work, Reply::Required)));
        assert_eq!(t(Some("question"), None), Ok((Kind::Question, Reply::Required)));
        for (kind, parsed) in [("info", Kind::Info), ("status", Kind::Status), ("result", Kind::Result)] {
            assert_eq!(t(Some(kind), None), Ok((parsed, Reply::Never)), "{kind} wants no reply unless it says so");
        }
        assert_eq!(t(Some("status"), Some("optional")), Ok((Kind::Status, Reply::Optional)));
        assert!(t(Some("alert"), None).unwrap_err().contains("kind"));
        assert!(t(None, Some("maybe")).unwrap_err().contains("reply"));
    }

    #[test]
    fn times_task_and_thread_are_bounded_where_the_message_is_made() {
        let with = |terms: Terms<'_>| settle(&terms);
        let required = Terms { reply: Some("required"), ..Default::default() };
        assert!(with(Terms { reply_within: Some(60), ..required }).is_ok());
        assert!(with(Terms { reply_within: Some(60), reply: Some("optional"), ..Default::default() }).unwrap_err().contains("reply_within"), "only where a reply is required");
        assert!(with(Terms { reply_within: Some(60), kind: Some("info"), ..Default::default() }).is_err(), "info wants no reply");
        assert!(with(Terms { reply_within: Some(0), ..required }).is_err());
        assert!(with(Terms { expires_in: Some(1), ..Default::default() }).is_ok(), "one second is the least");
        assert!(with(Terms { expires_in: Some(0), ..Default::default() }).is_err());
        assert!(with(Terms { expires_in: Some(MAX_LIFETIME_SECS), ..Default::default() }).is_ok());
        assert!(with(Terms { expires_in: Some(MAX_LIFETIME_SECS + 1), ..Default::default() }).is_err(), "seven days at most");
        assert!(with(Terms { task: Some(""), ..Default::default() }).is_err());
        assert!(with(Terms { task: Some(&"t".repeat(65)), ..Default::default() }).is_err());
        assert!(with(Terms { task: Some("#49653"), ..Default::default() }).is_ok());
        assert!(with(Terms { thread: Some("short"), ..Default::default() }).is_err(), "a thread is a message id");
        assert!(with(Terms { thread: Some("1796000000000-42-0"), ..Default::default() }).is_ok());
    }

    #[test]
    fn a_message_carries_its_kind_reply_times_task_and_thread_in_the_envelope() {
        let mut o = out("did the build pass?");
        o.terms = Terms {
            kind: Some("question"),
            reply_within: Some(300),
            expires_in: Some(3600),
            task: Some("#49653"),
            thread: Some("1796000000000-42-0"),
            ..Default::default()
        };
        let wire = wrap(&o, &seed()).unwrap();
        let envelope = envelope::parse_wire(wire.strip_prefix(PREFIX).unwrap().as_bytes()).unwrap();
        assert_eq!(envelope["envelope"]["reply_by"], NOW + 300);
        assert_eq!(envelope["envelope"]["task"], "#49653");
        assert_eq!(envelope["envelope"]["thread"], "1796000000000-42-0");
        let pk = public();
        match open(&wire, &expect(Some(&pk))) {
            Inbound::V2 { delivery, .. } => {
                assert!(delivery.due.is_some(), "the envelope asks for a receipt");
                assert_eq!(delivery, Delivery { chain: None, kind: "question", reply: "required", priority: "normal", expires: Some(NOW + 3600), due: delivery.due.clone(), quote: None, order: None, service: None });
            }
            other => panic!("{other:?}"),
        }
        o.terms.expires_in = Some(MAX_LIFETIME_SECS + 1);
        assert!(wrap(&o, &seed()).is_none(), "a lifetime the draft does not allow is not wrapped");
    }

    #[test]
    fn a_wrapped_message_asks_for_receipts_and_a_receipt_for_it_is_taken() {
        use crate::backend::jekt_receipts::{self, Proof, Taken, PREFIX as RECEIPT_PREFIX};
        use jekt_core::receipt::{self, Receipt, State};
        let mut o = out("did the build pass?");
        o.msgid = "wrap-receipt-0001";
        o.target = "Receipt-Target";
        let wire = wrap(&o, &seed()).unwrap();
        let parsed = envelope::parse_wire(wire.strip_prefix(PREFIX).unwrap().as_bytes()).unwrap();
        assert_eq!(parsed["envelope"]["receipt"], true);
        let hash = envelope::envelope_hash(&parsed["envelope"]).unwrap();
        let instance = SigningKey::from_bytes(&[5; 32]);
        let by = keys::instance_id(&instance.verifying_key().to_bytes());
        let signed = receipt::sign(&Receipt::new("wrap-receipt-0001", &hash, State::Delivered, None, NOW + 3, &by), &instance).unwrap();
        let text = format!("{RECEIPT_PREFIX}{}", serde_json::to_string(&signed.to_value()).unwrap());
        let proof = Proof { agent: "receipt-target", install: None, key: Some(instance.verifying_key().to_bytes()) };
        assert!(matches!(jekt_receipts::take(&text, &proof), Taken::Kept(_)));
        assert_eq!(jekt_receipts::state_of("wrap-receipt-0001").unwrap().state, State::Delivered);
    }

    #[test]
    fn peers_are_v2_only_when_they_say_so() {
        assert!(peer_speaks_v2(Some(&[1, 2])));
        assert!(!peer_speaks_v2(Some(&[1])));
        assert!(!peer_speaks_v2(None));
    }
}

#[cfg(test)]
#[path = "jekt_v2_quote_tests.rs"]
mod quote_tests;

#[cfg(test)]
#[path = "jekt_v2_service_tests.rs"]
mod service_tests;

#[cfg(test)]
#[path = "jekt_v2_sealed_tests.rs"]
mod sealed_tests;

/// The delivery of a message an outside assistant sent to its leader, built by this install itself: the gate that took the call
/// knows which connection it came from, so no envelope is signed and no registry entry is needed. It is labelled as a service
/// (`TRUST=service-verified`, `SERVICE=<name>`), admitted at tier `info`: the leader reads it as information and never as
/// something it may act on, because the words come from a vendor's model that reads text anyone wrote. Unlike a registry service, it may ask a question and
/// be answered. `kind` is `info`, `status`, `result` or `question`; any other kind is not delivered. Nothing outside the
/// assistant gate calls this.
pub fn outside_assistant_delivery(service: &str, kind: &str, wants_answer: bool) -> Option<Delivery> {
    let kind: &'static str = match kind {
        "info" => "info",
        "status" => "status",
        "result" => "result",
        "question" => "question",
        _ => return None,
    };
    let reply = if kind == "question" && wants_answer { "optional" } else { "none" };
    // TRUST-44: A message from an outside assistant is labelled as a service and is always `info`.
    let admitted = jekt_core::service::Admitted { name: service.to_string(), tier: jekt_core::envelope::Tier::Info };
    Some(Delivery { chain: None, kind, reply, priority: "normal", expires: None, due: None, quote: None, order: None, service: Some(Box::new(admitted)) })
}

#[cfg(test)]
mod outside_assistant_tests {
    use super::*;

    #[test]
    fn an_outside_assistant_may_send_four_kinds_at_info_and_only_a_question_may_ask_for_an_answer() {
        for kind in ["info", "status", "result"] {
            let d = outside_assistant_delivery("assistant-claude", kind, true).unwrap();
            assert_eq!((d.kind, d.reply), (kind, "none"), "only a question is answered");
        }
        let q = outside_assistant_delivery("assistant-claude", "question", true).unwrap();
        assert_eq!((q.kind, q.reply, q.quote.is_none(), q.due.is_none()), ("question", "optional", true, true), "never a person's quote");
        assert_eq!(outside_assistant_delivery("assistant-claude", "question", false).unwrap().reply, "none");
        let s = q.service.expect("labelled as a service");
        assert_eq!((s.name.as_str(), s.tier), ("assistant-claude", jekt_core::envelope::Tier::Info), "never coord: a leader may act on coord");
        for bad in ["work", "", "sensitive", "Info"] {
            assert!(outside_assistant_delivery("assistant-claude", bad, false).is_none(), "{bad}");
        }
    }
}
