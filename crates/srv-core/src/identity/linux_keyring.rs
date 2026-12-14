// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading the Linux Secret Service lock state without unlocking it.
//!
//! A fresh install's first agent mints a signing key (and an agent token), and that mint may need the
//! Vault key. On Linux the OS keyring can be locked, and the keyring store behind `secret_store`
//! unlocks a locked collection before writing (which can show a dialog). A mint must never be what
//! shows that dialog: it reads the default collection's `Locked` property first (reading it does not
//! prompt), and when locked it refuses with a line naming what the person can do, instead of calling
//! Unlock. Unlocking the keyring, or using the Vault once, makes the next mint succeed.

/// On Linux, whether the default Secret Service collection is locked. Reads the collection's Locked
/// property only and never unlocks. `None` on another platform, or when the service or the property
/// cannot be reached.
#[cfg(target_os = "linux")]
pub fn secret_service_locked() -> Option<bool> {
    let service = secret_service::blocking::SecretService::connect(secret_service::EncryptionType::Dh).ok()?;
    let collection = service.get_default_collection().ok()?;
    collection.is_locked().ok()
}

#[cfg(not(target_os = "linux"))]
pub fn secret_service_locked() -> Option<bool> {
    None
}

/// What a mint does about the keyring's lock state: on Linux with the OS keyring, a locked Secret
/// Service collection refuses the mint with this sentence instead of unlocking. `None` when the mint
/// may go on and try the store, which reports its own error.
pub fn locked_keyring_error(backend: &str, locked: Option<bool>) -> Option<&'static str> {
    if backend != "keychain" || locked != Some(true) {
        return None;
    }
    Some(
        "the OS keyring is locked: unlock it, or open the Vault once, then try again; no key was created and nothing was written in plaintext",
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_locked_keyring_refuses_a_mint_without_unlocking() {
        assert!(super::locked_keyring_error("keychain", Some(true)).is_some(), "the OS keyring is locked");
        assert!(super::locked_keyring_error("keychain", Some(false)).is_none(), "an unlocked keyring may be used");
        assert!(super::locked_keyring_error("file", Some(true)).is_none(), "the file store has no keyring to unlock");
        assert!(super::locked_keyring_error("keychain", None).is_none(), "unknown: the store reports its own error");
    }
}
