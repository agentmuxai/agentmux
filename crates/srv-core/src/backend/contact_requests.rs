// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Receiving a contact request (Jekt 2.3): a signed introduction from someone the person has not accepted. It is filed in
//! the Secure Lobby (`storage::contact_lobby`) and is never a message to an agent. This is its only way in; every path
//! that delivers a message refuses one (`backend::jekt_v2::open_with`).
//!
//! No transport calls this yet: the lobby is closed until the person opens it.

use jekt_core::contact::{self, MAX_REQUEST_BYTES};
use jekt_core::envelope::{self, VerifyOptions};
use jekt_core::Refusal;

use crate::backend::jekt_v2::PREFIX;
use crate::backend::storage::contact_lobby::{Filing, Received};
use crate::backend::storage::store::Store;
use crate::backend::storage::StoreError;
use crate::backend::vault::seal;

/// Whether `text` is a contact request however it was carried: as it travels, with the version 2 mark or without it, with
/// anything after it. Every delivery asks, so that a request reaches no agent as the words of an ordinary message.
pub fn is_contact_request(text: &str) -> bool {
    let rest = text.trim_start();
    let rest = rest.strip_prefix(PREFIX).unwrap_or(rest).trim_start();
    rest.starts_with('{')
        && serde_json::Deserializer::from_str(rest)
            .into_iter::<serde_json::Value>()
            .next()
            .is_some_and(|wire| wire.is_ok_and(|w| w.get("envelope").is_some_and(|e| e.get("contact").is_some())))
}

/// The one form of address this computer sends to a contact at: what the relay makes, 22 characters of base64url. An
/// address is the other side's text, so a URL, a host, a path or a pipe is not one.
pub fn is_relay_address(address: &str) -> bool {
    address.len() == 22 && address.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// The lobby as it stands when a request arrives.
pub struct Lobby<'a> {
    /// Whether the person takes requests at all. Off unless they turned it on.
    pub open: bool,
    /// This machine's instance id.
    pub instance: &'a str,
    /// The stamp asked of a request that proves no invitation; 0 for none.
    pub stamp_bits: u32,
    pub now: i64,
    /// How old a request may be: the transport's signature window.
    pub window_secs: i64,
    pub vault: &'a seal::Key,
    /// The X25519 secret of this install (`jekt_core::seal::secret_of` its instance key): a request's name and
    /// introduction are sealed to it.
    pub secret: &'a [u8; 32],
}

/// Take a message addressed to `_contact`. `Ok(Ok(_))` is answered `accepted` whatever became of it; `Ok(Err(_))` is the
/// refusal the sender is told.
pub fn receive(store: &Store, message: &str, lobby: &Lobby<'_>) -> Result<Result<Filing, Refusal>, StoreError> {
    if !lobby.open {
        return Ok(Err(Refusal::UnknownRecipient));
    }
    let Some(rest) = message.strip_prefix(PREFIX).filter(|_| message.len() <= MAX_REQUEST_BYTES) else {
        return Ok(Err(Refusal::Malformed));
    };
    let mut options = VerifyOptions::new(lobby.now);
    options.window_secs = lobby.window_secs;
    let verified = envelope::parse_wire(rest.as_bytes()).and_then(|wire| contact::verify(&wire, &options).map(|env| (wire, env)));
    let (wire, env) = match verified {
        Ok(verified) => verified,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let Some(signed) = wire.get("envelope") else {
        return Ok(Err(Refusal::Malformed));
    };
    store.contact_file(&Received { vault: lobby.vault, secret: lobby.secret, envelope: &env, signed, instance: lobby.instance, stamp_bits: lobby.stamp_bits, now: lobby.now })
}

#[cfg(test)]
#[path = "contact_requests_tests.rs"]
mod tests;
