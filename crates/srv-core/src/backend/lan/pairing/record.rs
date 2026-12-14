// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The record each side signs once the two people have answered (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 4.1 step 6) and the pairing it
//! becomes: checked here, so a record that does not hold never becomes a pairing.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

use super::session::Peer;
use super::wire::{self, SealRecord, Side, Signed};
use crate::backend::lan_seal;
use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};

/// A peer's text as it is kept and shown: control characters out, cut to `max` characters.
pub fn clean(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

/// What a peer's hello or accept says of it, checked: its person id, name and host, and its sealing key signed by its install key.
pub fn peer_of(from: &str, key: [u8; 32], person_id: &str, name: &str, host: &str, seal_pub: &str, seal_sig: &str) -> Result<Peer, &'static str> {
    if !super::person::valid(person_id) {
        return Err("the other machine's person id is not one this build knows");
    }
    let Some(seal) = lan_seal::check_offer(&key, seal_pub, seal_sig) else {
        return Err("the other machine's sealing key is not signed by its install key");
    };
    let name = clean(name, 64);
    Ok(Peer {
        install_id: from.to_string(),
        key,
        person_id: person_id.to_string(),
        name: if name.is_empty() { "someone".to_string() } else { name },
        host: clean(host, 96),
        seal_pub: seal,
        seal_pub_b64: seal_pub.to_string(),
        seal_sig_b64: seal_sig.to_string(),
        same_account: false,
    })
}

/// This install, as a record names it.
pub struct Mine<'a> {
    pub install_id: &'a str,
    pub key: &'a [u8; 32],
    pub seed: &'a [u8; 32],
    pub person_id: &'a str,
    pub name: &'a str,
}

fn side_of_me(me: &Mine<'_>) -> Option<Side> {
    let (seal_pub, seal_sig) = lan_seal::offer(me.seed)?;
    Some(Side { install_id: me.install_id.to_string(), key: BASE64.encode(me.key), person_id: me.person_id.to_string(), name: me.name.to_string(), seal_pub, seal_sig })
}

fn side_of_peer(peer: &Peer) -> Side {
    Side {
        install_id: peer.install_id.clone(),
        key: BASE64.encode(peer.key),
        person_id: peer.person_id.clone(),
        name: peer.name.clone(),
        seal_pub: peer.seal_pub_b64.clone(),
        seal_sig: peer.seal_sig_b64.clone(),
    }
}

/// The record this install signs of a pairing with `peer`, made `now`.
pub fn sign(me: &Mine<'_>, peer: &Peer, relation: Relation, now: i64) -> Option<Signed> {
    Some(wire::sign_record(me.seed, side_of_me(me)?, side_of_peer(peer), relation, now))
}

/// The other machine's record, checked: signed by the install it is a pairing with, naming this one, with the relation both answered, the person
/// the hello showed and a sealing key that install signed. The sentence says what did not hold.
pub fn check(me: &Mine<'_>, peer: &Peer, relation: Relation, record: &Signed) -> Result<SealRecord, &'static str> {
    let (read, key) = wire::open_record(record).map_err(|e| e.reason())?;
    if key != peer.key || read.signer.install_id != peer.install_id {
        return Err("the record is not signed by the machine being paired with");
    }
    if read.other.install_id != me.install_id || read.other.key != BASE64.encode(me.key) {
        return Err("the record is for another machine");
    }
    if read.relation != relation {
        return Err("the two machines do not agree on whose machine it is");
    }
    if read.signer.person_id != peer.person_id {
        return Err("the record names another person than the one that asked");
    }
    if lan_seal::check_offer(&key, &read.signer.seal_pub, &read.signer.seal_sig).is_none() {
        return Err("the record's sealing key is not signed by its install key");
    }
    Ok(read)
}

/// The pairing a checked record makes, as this machine keeps it: the peer's own record is what is stored, and what `lan_seal` reads its key from.
pub fn pairing_of(peer: &Peer, person_id: &str, relation: Relation, theirs: &Signed, nickname: &str, now: i64) -> Result<Pairing, String> {
    Ok(Pairing {
        install_id: peer.install_id.clone(),
        public_key: BASE64.encode(peer.key),
        host_hint: peer.host.clone(),
        person_id: person_id.to_string(),
        person_name: peer.name.clone(),
        nickname: nickname.to_string(),
        relation,
        made: Made::Code,
        paired_at: now,
        last_seen_at: now,
        seal: serde_json::to_string(theirs).map_err(|e| e.to_string())?,
    })
}
