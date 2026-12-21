// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The receiving side of a provenance chain (Jekt 2.2, sections 5 and 6.3): what this machine makes of the `chain` an envelope carries,
//! and the refusal of a message that asks for a sensitive action without a verified one.
//!
//! The check is `jekt_core::chain`'s. What this machine adds is what it knows: the instance that sent the envelope (the transport
//! proved it), the installs it is paired with, and which of them signed the person's words at the root.

use ed25519_dalek::VerifyingKey;
use jekt_core::chain::{self, Action, ChainContext, ChainStatus};
use jekt_core::envelope::Envelope;
use jekt_core::keys;
use jekt_core::quote::QuoteStatus;
use jekt_core::Refusal;
use serde_json::Value;

use crate::backend::jekt_v2::{ChainRoot, Chained, Expect, QuoteTie, Quoted};
use crate::backend::storage::wan_identity::pairings::Relation;

/// An install this machine ties to a person or to its own fleet: its key, and the person a quote of its must name (none for one of
/// the person's own machines, whatever handle it signs: as for a quote).
struct Known {
    key: [u8; 32],
    person: Option<String>,
}

/// What this machine knows of other installs: the sender of this envelope, and every pairing.
struct Ties(Vec<Known>);

impl Ties {
    fn load(sender: Option<QuoteTie<'_>>) -> Ties {
        let mut known = Vec::new();
        let pairings = crate::backend::storage::wan_identity::global().and_then(|w| w.lan_pairings_list().ok()).unwrap_or_default();
        for p in pairings {
            let Some(key) = agentmux_common::jekt_sign::decode_public_key_b64(&p.public_key) else { continue };
            let person = match p.relation {
                Relation::Own => None,
                Relation::Other => Some(p.person_id),
            };
            known.push(Known { key, person });
        }
        let own = crate::backend::storage::wan_identity::global()
            .and_then(|w| w.instance_ensure(&crate::backend::reactive::registry::local_host_label()).ok())
            .map(|me| ed25519_dalek::SigningKey::from_bytes(&me.private_key).verifying_key().to_bytes());
        Ties::with(sender, known, own)
    }

    /// The sender of the envelope, the installs paired with this one, and this install itself: a chain that went out and came back
    /// has its own words at the root and its own links in it.
    fn with(sender: Option<QuoteTie<'_>>, paired: Vec<Known>, own: Option<[u8; 32]>) -> Ties {
        let mut all: Vec<Known> = sender.into_iter().map(|t| Known { key: t.key, person: t.person.map(str::to_string) }).collect();
        all.extend(paired);
        all.extend(own.map(|key| Known { key, person: None }));
        Ties(all)
    }

    /// Whether this machine ties the instance to a person or fleet it trusts.
    fn knows(&self, instance: &str) -> bool {
        self.0.iter().any(|k| keys::instance_id(&k.key) == instance)
    }

    /// The key of the install that signed the root `quote`, when this machine has a record tying it to the quote's person.
    fn root_key(&self, quote: &Value) -> Option<VerifyingKey> {
        let key_id = quote.get("key")?.as_str()?;
        let person = quote.get("person")?.as_str()?;
        let known = self.0.iter().find(|k| keys::key_id(&k.key) == key_id && k.person.as_deref().is_none_or(|p| p == person))?;
        VerifyingKey::from_bytes(&known.key).ok()
    }
}

fn status_of(quote: &Quoted) -> QuoteStatus {
    match quote.status {
        "person-attested" => QuoteStatus::PersonAttested,
        "person-attested-stale" => QuoteStatus::PersonAttestedStale,
        "unattested" => QuoteStatus::Unattested,
        _ => QuoteStatus::Invalid,
    }
}

/// What the chain of `env` came to, and the refusal of a message that asks for a sensitive action it does not satisfy (section 6.3).
/// `quote` is what this machine made of the envelope's own `quote`. A chain that is too long or malformed is delivered without,
/// unless the message asks for an action; nothing is checked for a message with neither a chain nor an action.
pub fn check(env: &Envelope, quote: Option<&Quoted>, expect: &Expect<'_>) -> Result<Option<Box<Chained>>, Refusal> {
    let ids = Ids { msg_id: &env.id, to_agent: &env.to.agent, from_agent: &env.from.agent, from_instance: &env.from.instance };
    check_parts(env.chain.as_ref(), env.action.as_deref(), &ids, quote, expect.now, || Ties::load(expect.quote_tie))
}

/// The chain of a message made on this machine for an agent on it (`jekt_local`), checked as an envelope's is, against the ties this
/// machine has (its own install among them).
pub fn check_local(chain: Option<&Value>, action: Option<&str>, ids: &Ids<'_>, quote: Option<&Quoted>, now: i64) -> Result<Option<Box<Chained>>, Refusal> {
    check_parts(chain, action, ids, quote, now, || Ties::load(None))
}

/// Who a message is from and for, as the chain's links name them.
pub struct Ids<'a> {
    pub msg_id: &'a str,
    pub to_agent: &'a str,
    pub from_agent: &'a str,
    pub from_instance: &'a str,
}

fn check_parts(
    chain_value: Option<&Value>,
    action: Option<&str>,
    ids: &Ids<'_>,
    quote: Option<&Quoted>,
    now: i64,
    ties: impl FnOnce() -> Ties,
) -> Result<Option<Box<Chained>>, Refusal> {
    let action = action.and_then(Action::from_code);
    if chain_value.is_none() && action.is_none() {
        return Ok(None);
    }
    let ties = ties();
    let known = |instance: &str| ties.knows(instance);
    let root_key = chain_value.and_then(|c| c.get("root")).and_then(|root| ties.root_key(root));
    let ctx = ChainContext {
        msg_id: ids.msg_id,
        to_agent: ids.to_agent,
        from_agent: ids.from_agent,
        from_instance: ids.from_instance,
        now,
        skew_secs: agentmux_common::jekt_windows::QUOTE_SKEW_SECS,
        root_key: root_key.as_ref(),
        knows_instance: &known,
    };
    let checked = chain_value.map(|c| chain::check(c, &ctx));
    chain::required(action, checked.as_ref(), quote.map(status_of))?;
    let (Some(Ok(got)), Some(raw)) = (checked, chain_value) else { return Ok(None) };
    let path = got.path_text();
    let root = got.root_words.zip(got.root_status).zip(got.person).map(|((text, status), person)| {
        let quote = raw.get("root");
        let agent = quote.and_then(|q| q.get("agent")).and_then(Value::as_str).unwrap_or_default().to_string();
        ChainRoot { person, agent, at: quote.and_then(|q| q.get("at")).and_then(Value::as_i64).unwrap_or_default(), text, status: status.as_str() }
    });
    Ok(Some(Box::new(Chained { status: got.status.as_str(), path, raw: raw.clone(), root, action: action.map(|a| a.code()) })))
}

/// Whether a chain's status says the person's words are behind it as far as the machine could prove (section 5.2).
pub fn is_verified(status: &str) -> bool {
    status == ChainStatus::Verified.as_str()
}

#[cfg(test)]
#[path = "jekt_chain_open_tests.rs"]
mod tests;
