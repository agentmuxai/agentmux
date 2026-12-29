// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading the Linux Secret Service lock state without unlocking it.
//!
//! A fresh install's first agent mints a signing key (and an agent token), and that mint may need the
//! Vault key. On Linux the OS keyring can be locked, and the keyring store behind `secret_store`
//! unlocks a locked collection before writing (which can show a dialog). A mint must never be what
//! shows that dialog: it reads the default collection's `Locked` property first (reading it does not
//! prompt), and when locked it refuses with a line naming what the person can do, instead of calling
//! Unlock. The next mint succeeds once the keyring is unlocked, with Unlock in the Vault or by another program.
//!
//! The probe reads no secret, so its session is a plain one: no key is negotiated with the keyring
//! daemon for a call that may be given up half way.
//!
//! The probe runs under a short deadline: a Secret Service that does not answer must not stall an
//! agent spawn or a key rotation. A timeout counts as unknown (`None`), and the store reports its own
//! error if it is then asked to read the key.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How long the lock probe may take before it is treated as unknown.
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

#[cfg(target_os = "linux")]
async fn read_locked() -> Option<bool> {
    let service = secret_service::SecretService::connect(secret_service::EncryptionType::Plain).await.ok()?;
    let collection = service.get_default_collection().await.ok()?;
    collection.is_locked().await.ok()
}

/// On Linux, whether the default Secret Service collection is locked. Reads the collection's Locked
/// property only and never unlocks. `None` on another platform, or when the service or the property
/// cannot be reached in time.
#[cfg(target_os = "linux")]
pub fn secret_service_locked() -> Option<bool> {
    if super::secret_store::answers::is_silent() {
        return None;
    }
    match tokio::runtime::Handle::try_current() {
        // A multi-thread runtime can be blocked in place: the probe is awaited with a timeout there.
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(|| {
                handle.block_on(async { tokio::time::timeout(PROBE_TIMEOUT, read_locked()).await.ok().flatten() })
            })
        }
        // A current-thread runtime must not be blocked on its own handle: run the blocking client in a
        // thread and wait a bounded time for it. (Not the shape srv runs its handlers in.)
        Ok(_) => probe_in_thread(),
        Err(_) => {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
            runtime.block_on(async { tokio::time::timeout(PROBE_TIMEOUT, read_locked()).await.ok().flatten() })
        }
    }
}

#[cfg(target_os = "linux")]
fn probe_in_thread() -> Option<bool> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let value = secret_service::blocking::SecretService::connect(secret_service::EncryptionType::Plain)
            .ok()
            .and_then(|service| {
                let collection = service.get_default_collection().ok()?;
                collection.is_locked().ok()
            });
        let _ = tx.send(value);
    });
    rx.recv_timeout(PROBE_TIMEOUT).ok().flatten()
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
        "the OS keyring is locked: it is unlocked with Unlock in the Vault; no key was created and nothing was written in plaintext",
    )
}

/// What a keychain call is refused with while the keyring is locked. An agent reads it too: it says who can unlock, and
/// that asking again before then gets the same answer.
const LOCKED_READ: &str = "keychain read failed: the keyring is locked — unlock your keyring with Unlock in the Vault, which only the person at this computer can do; until then this fails the same way";

/// What the last look before a background read found.
static SEEN_LOCKED: AtomicBool = AtomicBool::new(false);

/// Whether the last background read was refused for a locked keyring.
pub fn seen_locked() -> bool {
    SEEN_LOCKED.load(Ordering::SeqCst)
}

/// Set while an unlock dialog the person asked for is waiting for its answer.
static ASKING: AtomicBool = AtomicBool::new(false);

/// Asks the keyring to unlock, which may show the system's dialog: for a person's click, never for a background read.
/// Waits on a thread of its own, holding no lock, for as long as the dialog is open, then calls `done` with whether the
/// keyring is unlocked. False, with `done` not called, while a dialog asked for earlier is still open.
pub fn ask_unlock(done: impl FnOnce(bool) + Send + 'static) -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if fake::is_locked() {
        fake::answer_dialog();
        done(true);
        return true;
    }
    if ASKING.swap(true, Ordering::SeqCst) {
        return false;
    }
    std::thread::spawn(move || {
        let unlocked = unlock_now();
        if unlocked {
            SEEN_LOCKED.store(false, Ordering::SeqCst);
        }
        ASKING.store(false, Ordering::SeqCst);
        done(unlocked);
    });
    true
}

#[cfg(target_os = "linux")]
fn unlock_now() -> bool {
    // A test program keeps its entries in memory: it never asks this machine's keyring for anything.
    #[cfg(any(test, feature = "test-support"))]
    if !super::secret_store::stand_in::real_is_asked_for() {
        return false;
    }
    let unlocked = secret_service::blocking::SecretService::connect(secret_service::EncryptionType::Plain).ok().and_then(|service| {
        let collection = service.get_default_collection().ok()?;
        collection.unlock().ok()?;
        collection.is_locked().ok()
    });
    unlocked == Some(false)
}

#[cfg(not(target_os = "linux"))]
fn unlock_now() -> bool {
    false
}

/// Whether the lock is why something sealed with the Vault key can't be read: it isn't once the key has been read.
pub fn keeps_the_vault_key() -> bool {
    crate::backend::vault::seal::cached().is_none() && is_locked()
}

/// What a person is told to do when something sealed with the Vault key can't be read.
pub fn vault_key_fix() -> &'static str {
    if keeps_the_vault_key() {
        return "unlock your keyring with Unlock in the Vault and open it again";
    }
    "restore the Vault key and open it again"
}

/// [`refuse_while_locked`] for a write or a delete, worded for it.
pub fn refuse_call_while_locked(op: &str) -> Result<(), String> {
    refuse_while_locked().map_err(|read| read.replacen("read", op, 1))
}

/// Refuses a background read while the keyring is locked. Reading a locked item opens an unlock dialog and waits on it
/// for as long as nobody answers, so it isn't made; the first one after an unlock succeeds by itself.
pub fn refuse_while_locked() -> Result<(), &'static str> {
    let locked = locked_now();
    SEEN_LOCKED.store(locked, Ordering::SeqCst);
    if locked {
        Err(LOCKED_READ)
    } else {
        Ok(())
    }
}

/// Whether the keyring the secrets are in is locked now. Reads the lock state only: no dialog, and nothing noted.
pub fn is_locked() -> bool {
    locked_now()
}

fn locked_now() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if fake::is_locked() {
        return true;
    }
    // A test program keeps its entries in memory: this machine's keyring says nothing about them.
    #[cfg(any(test, feature = "test-support"))]
    if !super::secret_store::stand_in::real_is_asked_for() {
        return false;
    }
    super::secret_store::backend_name() == "keychain" && secret_service_locked() == Some(true)
}

/// A keyring a test locks and unlocks, for the test's own thread.
#[cfg(any(test, feature = "test-support"))]
pub mod fake {
    use std::cell::Cell;

    thread_local!(static LOCKED: Cell<bool> = const { Cell::new(false) });
    thread_local!(static DIALOGS: Cell<u32> = const { Cell::new(0) });

    /// How many unlock dialogs were opened.
    pub(crate) fn dialogs() -> u32 {
        DIALOGS.with(Cell::get)
    }

    /// The person answers an unlock dialog: the keyring is unlocked.
    pub(super) fn answer_dialog() {
        DIALOGS.with(|d| d.set(d.get() + 1));
        set_locked(false);
    }

    pub fn set_locked(locked: bool) {
        LOCKED.with(|l| l.set(locked));
    }

    pub(super) fn is_locked() -> bool {
        LOCKED.with(Cell::get)
    }

    /// Whether this test has locked its keyring.
    pub(crate) fn is_locked_here() -> bool {
        is_locked()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_locked_keyring_is_told_to_be_unlocked_not_restored() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        crate::backend::vault::seal::forget_cached();
        super::fake::set_locked(true);
        assert!(super::vault_key_fix().contains("Unlock in the Vault"), "{}", super::vault_key_fix());
        super::fake::set_locked(false);
        assert!(super::vault_key_fix().contains("restore the Vault key"));
    }

    /// A pane restarted after a restart, and a memory write, meet the lock as a sealed environment.
    #[test]
    fn a_sealed_environment_is_told_of_the_lock_too() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        use crate::backend::blockcontroller::{refuse_sealed_env, META_KEY_CMD_ENV};
        use crate::backend::obj::MetaMapType;
        use crate::backend::memory::native_files::unreadable_env_write_refusal;
        let sealed = format!("{}00ff", crate::backend::storage::block_env_seal::PREFIX);
        let mut meta = MetaMapType::new();
        meta.insert(META_KEY_CMD_ENV.to_string(), serde_json::json!({ "TOKEN": sealed }));
        crate::backend::vault::seal::forget_cached();
        for locked in [true, false] {
            super::fake::set_locked(locked);
            for said in [refuse_sealed_env("blk-9", &meta).unwrap_err(), unreadable_env_write_refusal("agent-1")] {
                assert_eq!(said.contains("Unlock in the Vault"), locked, "{said}");
                assert_eq!(said.to_lowercase().contains("restore the vault key"), !locked, "{said}");
            }
        }
        super::fake::set_locked(false);
    }

    /// With the Vault key read, what still won't open was sealed with another key: an unlock would not help.
    #[test]
    fn with_the_vault_key_read_a_lock_is_told_as_a_key_to_restore() {
        use crate::backend::blockcontroller::{refuse_sealed_env, META_KEY_CMD_ENV};
        use crate::backend::memory::native_files::unreadable_env_write_refusal;
        use crate::backend::obj::MetaMapType;
        crate::backend::vault::seal::use_test_key();
        let sealed = format!("{}00ff", crate::backend::storage::block_env_seal::PREFIX);
        let mut meta = MetaMapType::new();
        meta.insert(META_KEY_CMD_ENV.to_string(), serde_json::json!({ "TOKEN": sealed }));
        super::fake::set_locked(true);
        for said in [super::vault_key_fix().to_string(), refuse_sealed_env("blk-9", &meta).unwrap_err(), unreadable_env_write_refusal("agent-1")] {
            assert!(!said.contains("Unlock in the Vault"), "{said}");
            assert!(said.to_lowercase().contains("restore the vault key"), "{said}");
        }
        super::fake::set_locked(false);
    }

    #[test]
    fn a_locked_keyring_refuses_a_mint_without_unlocking() {
        assert!(super::locked_keyring_error("keychain", Some(true)).is_some(), "the OS keyring is locked");
        assert!(super::locked_keyring_error("keychain", Some(false)).is_none(), "an unlocked keyring may be used");
        assert!(super::locked_keyring_error("file", Some(true)).is_none(), "the file store has no keyring to unlock");
        assert!(super::locked_keyring_error("keychain", None).is_none(), "unknown: the store reports its own error");
    }
}
