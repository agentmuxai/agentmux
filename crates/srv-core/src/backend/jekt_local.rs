// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent's message carries to a receiver on the same machine (Jekt 2.2): the person's words it quotes and the chain it acts on.
//!
//! A message to another machine travels as a signed envelope, and its receiver checks the quote and the chain it carries. A message
//! to an agent on this machine used to travel as plain words, so the receiver saw neither: a `quote_of` or a `sensitive_action`
//! the sender asked for was accepted and then invisible. This makes the same signed quote and chain, with this install's own key,
//! checks them as a receiver would (this install is among the ties it knows), and returns what the marker shows: `QUOTE=`, `CHAIN=`
//! and the quoted words. The quote and chain are this machine's own record of what the person typed and what it delivered; nothing
//! in them comes from the message.

use ed25519_dalek::SigningKey;

use super::jekt_chain_open::Ids;
use super::jekt_v2::{self, Delivery, Terms};
use super::reactive::types::InjectionRequest;

/// The delivery `req` has when it is made here for an agent here, or `None` when it asked for neither a quote nor a chain.
/// `Err` is the sentence to tell the sender: nothing is sent then (a message that asks for a sensitive action is never sent as
/// words alone).
pub fn delivery_for(req: &InjectionRequest, msgid: &str, instance_seed: Option<&[u8]>, now: i64) -> Result<Option<Delivery>, String> {
    let terms = Terms::of(req);
    if terms.quote_of.is_none() && terms.act_on.is_none() && terms.action.is_none() {
        return Ok(None);
    }
    let Some(source) = req.source_agent.as_deref().filter(|s| !s.is_empty()) else { return Ok(None) };
    let (kind, reply) = jekt_v2::settle(&terms)?;
    // The sender is told in the words the send's own check uses: a sensitive action needs a fresh message of the person's behind it.
    super::jekt_chain::check_terms(source, &terms, now)?;
    let Some(seed) = instance_seed.and_then(|s| <[u8; 32]>::try_from(s).ok()) else {
        // A quote alone goes as words without it, as it does to another machine; a message that acts on one, or asks for a sensitive
        // action, is never sent as words.
        if terms.act_on.is_some() || terms.action.is_some() {
            return Err("this machine has no instance key to sign the person's words with".to_string());
        }
        tracing::warn!(source = %source, target = %req.target_agent, "a quote was asked for and goes without: this machine has no instance key");
        return Ok(None);
    };
    let own = SigningKey::from_bytes(&seed).verifying_key();
    let quote = super::jekt_quotes::for_send(source, terms.quote_of, msgid, &req.target_agent, now, Some(&seed));
    let chain = super::jekt_chain::for_send(source, &terms, msgid, &req.target_agent, now, Some(&seed))?;
    let quoted = quote.as_ref().map(|q| Box::new(jekt_v2::check_quote_with(q, Some(&own), msgid, &req.target_agent, now)));
    let instance = jekt_core::keys::instance_id(&own.to_bytes());
    let ids = Ids { msg_id: msgid, to_agent: &req.target_agent, from_agent: source, from_instance: &instance };
    let chained = super::jekt_chain_open::check_local(chain.as_ref(), terms.action, &ids, quoted.as_deref(), now)
        .map_err(|why| format!("the person's words behind this message did not check out ({})", why.code()))?;
    let priority = if req.priority.as_deref() == Some("urgent") { "urgent" } else { "normal" };
    Ok(Some(Delivery { kind: kind.as_str(), reply: reply.as_str(), priority, expires: None, due: None, quote: quoted, service: None, order: None, chain: chained }))
}

#[cfg(test)]
#[path = "jekt_local_tests.rs"]
mod tests;
