// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A key or token made before a start with a locked keyring is the same one after the unlock, and no other is made in its
//! place while it is locked (Linux).

use super::error::StoreError;
use super::store::Store;
use crate::backend::vault::seal;
use crate::identity::linux_keyring::fake;
use crate::identity::secret_store;

fn same_after_unlock<T: PartialEq + std::fmt::Debug>(ensure: impl Fn(&Store) -> Result<T, StoreError>) {
    if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
    seal::forget_cached();
    secret_store::put_plain(seal::KEY_ID, &hex::encode(&seal::test_key()[..])).unwrap();
    let store = Store::open_in_memory().unwrap();
    let before = ensure(&store).unwrap();

    seal::forget_cached(); // a start: nothing read yet
    fake::set_locked(true);
    assert!(ensure(&store).is_err(), "none is given or made while it is locked");
    assert_eq!(fake::dialogs(), 0);

    fake::set_locked(false);
    seal::stored_key().unwrap(); // what noticing the unlock does
    assert_eq!(ensure(&store).unwrap(), before);
}

#[test]
fn an_agents_token() {
    same_after_unlock(|store| store.agent_token_ensure("made-up-uid"));
}

#[test]
fn an_agents_message_key() {
    same_after_unlock(|store| store.agent_jekt_key_ensure("made-up-agent"));
}

#[test]
fn an_agents_lan_keypair() {
    same_after_unlock(|store| store.agent_lan_key_ensure("made-up-agent").map(|k| (k.public_key, k.private_key)));
}

#[test]
fn an_agents_wan_keypair() {
    same_after_unlock(|store| store.agent_wan_key_ensure("made-up-agent").map(|k| (k.public_key, k.private_key)));
}
