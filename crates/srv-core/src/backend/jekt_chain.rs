// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The sending side of a provenance chain (Jekt 2.2, sections 4 and 6.2): the signed link this machine makes when an agent sends a
//! message on the strength of one it was delivered, and the refusal to send a message that asks for a sensitive action without the
//! person's own words behind it.
//!
//! The agent supplies a message id (`act_on`) and, for a sensitive action, the word for it (`action`). Everything a link says comes
//! from this machine's record of the delivery (`jekt_delivered`): who sent it, which message, a digest of its words, the trust value
//! this machine gave it, and the quote it carried. The link is signed with the install's instance key, which no agent can reach.

use ed25519_dalek::SigningKey;
use jekt_core::chain::{self, Action, ChainError, LinkSource, Prior};
use jekt_core::quote::FRESH_SECS;
use serde_json::Value;

use crate::backend::jekt_delivered::{self, Delivered};
use crate::backend::jekt_quotes;
use crate::backend::jekt_v2::Terms;

/// Whether the delivered message carries a root that is the person's own words and still fresh (Jekt 2.2, section 6.2): attested when
/// this machine received it, and typed within the last day.
fn fresh_root(delivered: &Delivered, now: i64) -> bool {
    // A quote has its own `at`; a chain has it at its root.
    let typed_at = |carried: &Option<Value>| carried.as_ref().and_then(|v| v.get("root").unwrap_or(v).get("at")).and_then(Value::as_i64).is_some_and(|at| now - at <= FRESH_SECS);
    let by_quote = delivered.quote_status.as_deref() == Some("person-attested") && typed_at(&delivered.quote);
    let by_chain = delivered.chain_status.as_deref().is_some_and(super::jekt_chain_open::is_verified) && typed_at(&delivered.chain);
    by_quote || by_chain
}

/// Whether `terms` can be sent, from where the message is made (before anything is sent): the message `act_on` names must be one this
/// machine delivered to the agent, and a message that asks for a sensitive action must have a fresh message of the person's behind
/// it, named by `quote_of` (words the person typed to this agent) or carried by the message `act_on` names. `Err` is the sentence to
/// tell the agent.
pub fn check_terms(source: &str, terms: &Terms<'_>, now: i64) -> Result<(), String> {
    let acted_on = terms.act_on.map(|id| jekt_delivered::find(source, id, now)).transpose()?;
    let Some(word) = terms.action else { return Ok(()) };
    let action = Action::from_code(word).ok_or_else(|| "`sensitive_action` is one of release, deploy, spend or delete_secret".to_string())?;
    let direct = terms.quote_of.map(|q| jekt_quotes::find(source, q, now)).transpose()?.is_some_and(|heard| now - heard.at <= FRESH_SECS);
    if direct || acted_on.as_ref().is_some_and(|d| fresh_root(d, now)) {
        return Ok(());
    }
    Err(format!(
        "`sensitive_action: {}` goes only with your person's own words from the last 24 hours behind it: give `quote_of` (a message your person typed to you) or `act_on` (the MSGID of a message you were shown that carries them). If you have neither, ask your person",
        action.code()
    ))
}

/// The `chain` member for the envelope `msg` going to `to`, when the agent named a message to act on (`act_on`): this machine's link
/// after whatever the message carried. `None` when it named none. The checks of [`check_terms`] are made again here, because the
/// record may have changed since the send was accepted.
pub fn for_send(source: &str, terms: &Terms<'_>, msg: &str, to: &str, now: i64, instance_seed: Option<&[u8]>) -> Result<Option<Value>, String> {
    let Some(act_on) = terms.act_on else { return Ok(None) };
    check_terms(source, terms, now)?;
    let delivered = jekt_delivered::find(source, act_on, now)?;
    let seed: [u8; 32] = instance_seed.and_then(|s| s.try_into().ok()).ok_or_else(|| "this machine has no instance key to sign a link with".to_string())?;
    // The chain the message carried goes on; failing that, the plain quote becomes the root.
    let prior = match (&delivered.chain, &delivered.quote) {
        (Some(chain), _) => Prior::Chain(chain),
        (None, Some(quote)) => Prior::Quote(quote),
        _ => Prior::Nothing,
    };
    let link = LinkSource { agent: source, from: &delivered.from, on: &delivered.msg, digest: &delivered.digest, seen: &delivered.trust, msg, to, at: now };
    chain::extend(prior, &link, &SigningKey::from_bytes(&seed)).map(Some).map_err(|e| match e {
        ChainError::TooLong => "the chain behind that message is already as long as a chain may be (8 links): ask your person instead".to_string(),
        other => format!("the message you act on cannot be linked ({other})"),
    })
}

/// [`for_send`] to a computer that knows this one by `known_as`.
pub fn for_send_as(source: &str, terms: &Terms<'_>, msg: &str, to: &str, now: i64, instance_seed: Option<&[u8]>, known_as: Option<&str>) -> Result<Option<Value>, String> {
    let _ = known_as;
    for_send(source, terms, msg, to, now, instance_seed)
}

#[cfg(test)]
#[path = "jekt_chain_tests.rs"]
mod tests;
