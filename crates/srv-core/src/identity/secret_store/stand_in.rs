// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The keychain of a test program: a store in its own memory. An entry's name is the same for every AgentMux of the person
//! (`muxbus:global` is their sign-in), so a test that read or wrote the real one would use, replace or delete theirs.
//!
//! A test of the real keychain is `#[ignore]`d, uses names of its own, and is run by hand with
//! `AGENTMUX_SECRET_STORE=keychain`, as an isolated instance is.

#[cfg(test)]
use std::cell::Cell;
use std::sync::Once;

#[cfg(test)]
thread_local!(static KEYCHAIN_HERE: Cell<bool> = const { Cell::new(false) });

/// For a test of what only the keychain does (the lock). In a process where an earlier test chose the file store, this
/// thread's entries are kept in the stand-in keychain all the same.
#[cfg(test)]
pub(crate) fn keep_to_the_keychain() {
    KEYCHAIN_HERE.with(|k| k.set(true));
}

#[cfg(test)]
pub(super) fn keychain_here() -> bool {
    KEYCHAIN_HERE.with(Cell::get)
}

/// Was this test program started to test the real keychain?
pub(crate) fn real_is_asked_for() -> bool {
    std::env::var("AGENTMUX_SECRET_STORE").is_ok_and(|s| s.trim().eq_ignore_ascii_case("keychain"))
}

/// Make the store in memory the one that entries are kept in. False when the real keychain was asked for.
pub(super) fn install() -> bool {
    static INSTALLED: Once = Once::new();
    if real_is_asked_for() {
        return false;
    }
    INSTALLED.call_once(|| keyring_core::set_default_store(keyring_core::mock::Store::new().expect("a store in memory")));
    true
}

/// The start of a test of the real keychain, which would test nothing on the stand-in.
#[cfg(test)]
pub(crate) fn only_with_the_real_keychain() {
    assert!(real_is_asked_for(), "this test is about the real keychain: run it with AGENTMUX_SECRET_STORE=keychain");
}

#[cfg(test)]
mod tests {
    use crate::identity::secret_store::{delete, get_optional, put, FILE_STORE};

    /// The sign-in's own name, which every AgentMux of this person shares: what a test keeps there stays in the test.
    #[test]
    fn a_test_keeps_the_sign_ins_own_entry_in_its_memory() {
        // Never on the real keychain, where this name is the person's own sign-in. Another test in the same process may also have
        // chosen the file store; then the keychain is not used at all.
        if !super::install() || FILE_STORE.get().is_some() {
            return;
        }
        assert_eq!(get_optional("muxbus:global").unwrap().as_deref(), None, "a test starts with no sign-in, whatever this machine has");
        put("muxbus:global", "a test's").unwrap();
        assert_eq!(get_optional("muxbus:global").unwrap().as_deref().map(String::as_str), Some("a test's"));
        let store = keyring_core::get_default_store().expect("a store is installed");
        assert!(store.vendor().starts_with("Mock store"), "{}", store.vendor());
        delete("muxbus:global").unwrap();
        assert_eq!(get_optional("muxbus:global").unwrap().as_deref(), None);
    }
}
