// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A member's sealed copy of what opens a cloud copy: the key of the current epoch and the secret of the record ids, each
//! sealed to the member's box key and bound to the collection and the epoch. It travels in the member list, which a
//! member signs; a reader checks that list before it opens anything from it.

use base64::Engine;
use zeroize::Zeroizing;

use agentmux_common::jekt_sign::wan_key_fingerprint;

use super::canon;
use super::ids::IdSecret;
use crate::backend::jekt_seal::{self, Recipient};
use crate::backend::vault::seal::Key;

fn key_place(epoch: u32) -> String {
    format!("cloud-epoch-{epoch}")
}

fn ids_place(epoch: u32) -> String {
    format!("cloud-ids-{epoch}")
}

/// The copy for the member whose signing key is `member` and whose box key is `box_key`.
pub fn seal_for(key: &Key, secret: &IdSecret, collection: &str, epoch: u32, member: &[u8; 32], box_key: [u8; 32]) -> Option<String> {
    let to = Recipient { key: box_key, key_fp: wan_key_fingerprint(member), install: None };
    let epoch_key = jekt_seal::wrap(key, &to, collection, &key_place(epoch))?;
    let ids = jekt_seal::wrap(secret.bytes(), &to, collection, &ids_place(epoch))?;
    Some(canon::b64u(format!("{epoch_key}\n{ids}").as_bytes()))
}

/// What the copy holds, opened with this machine's instance key; nothing when it was sealed to another machine, for
/// another collection or epoch, or altered.
pub fn open_mine(sealed: &str, collection: &str, epoch: u32, seed: &[u8; 32]) -> Option<(Key, IdSecret)> {
    let text = String::from_utf8(base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(sealed).ok()?).ok()?;
    let (epoch_key, ids) = text.split_once('\n')?;
    let public = canon::public_of(seed);
    let open = |sealed: &str, place: String| jekt_seal::unwrap(sealed, &public, seed, collection, &place).ok().map(Zeroizing::new);
    Some((open(epoch_key, key_place(epoch))?, IdSecret::from_bytes(open(ids, ids_place(epoch))?)))
}
