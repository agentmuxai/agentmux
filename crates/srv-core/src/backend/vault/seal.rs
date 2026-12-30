// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Vault's encryption at rest
//! (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.5).
//!
//! One random 256-bit Vault key lives in `secret_store` (the OS keychain, or
//! the headless file store); each entry's secret parts are sealed with it
//! (ChaCha20-Poly1305, a random nonce each time, the entry id as associated
//! data, so a sealed value moved to another row doesn't open) and kept in
//! the database. One keychain item rather than one per value: Windows'
//! Credential Manager caps an item at 1280 characters, and macOS asks the
//! person about every item separately.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use zeroize::{Zeroize, Zeroizing};

use crate::identity::secret_store;

/// The Vault key's id in `secret_store`.
pub(crate) const KEY_ID: &str = "vault-key";
const KEY_LEN: usize = 32;
/// The first byte of every sealed value: its format.
const FORMAT_V1: u8 = 1;

/// An entry's secret parts by name. Values are wiped when it is dropped.
#[derive(Default, serde::Deserialize)]
#[serde(transparent)]
pub struct Parts(pub BTreeMap<String, String>);

impl Drop for Parts {
    fn drop(&mut self) {
        for v in self.0.values_mut() {
            v.zeroize();
        }
    }
}

impl Parts {
    pub fn get(&self, part: &str) -> Option<&str> {
        self.0.get(part).map(String::as_str)
    }
}

pub type Key = Zeroizing<[u8; KEY_LEN]>;

/// The key, read once and then kept, so the keychain asks at most once.
static CACHED: Mutex<Option<Key>> = Mutex::new(None);

/// Set at startup when agent data sealed with the Vault key exists (an agent identity token or an agent
/// environment, in this channel's store or in the shared definition registry). A key made after that
/// would leave all of it unopenable, so none is made while this is set.
static SEALED_DATA: AtomicBool = AtomicBool::new(false);

/// Records that data sealed with the Vault key exists, so [`key`] makes no new key.
pub fn note_sealed_data() {
    SEALED_DATA.store(true, Ordering::SeqCst);
}

/// Whether [`note_sealed_data`] was called this process.
pub fn sealed_data_exists() -> bool {
    SEALED_DATA.load(Ordering::SeqCst)
}

/// Forgets that sealed data exists. Only for [`super::key_reset`], after the person discarded it and a new key
/// was made.
pub(super) fn forget_sealed_data() {
    SEALED_DATA.store(false, Ordering::SeqCst);
}

/// A new random key, not stored anywhere yet.
pub(super) fn random_key() -> Result<Key, String> {
    let mut key: Key = Zeroizing::new([0u8; KEY_LEN]);
    SystemRandom::new().fill(&mut key[..]).map_err(|_| "the system's random source failed".to_string())?;
    Ok(key)
}

/// Why no new Vault key may be made, if `sealed_data` is set: said in the person's terms.
fn refuse_new_key(sealed_data: bool) -> Option<String> {
    sealed_data.then(|| {
        format!(
            "the Vault key is missing from the {}, and agent data sealed with it exists: a new key is not made, because it could not open that data. Restore the Vault key from the keychain (on a headless host, from the backup of the same build){}",
            secret_store::backend_name(),
            super::key_holder::where_it_is()
        )
    })
}

/// The Vault key. `create` makes one when the keychain has none, which is
/// right only while the Vault has no entries and no sealed agent data exists:
/// a new key can't open what an old one sealed.
pub fn key(create: bool) -> Result<Key, String> {
    let mut cached = CACHED.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(k) = cached.as_ref() {
        return Ok(k.clone());
    }
    let mut made = false;
    let key = match secret_store::get_optional(KEY_ID).map_err(|e| explain_key_error(&e))? {
        Some(hex_key) => decode_key(&hex_key)?,
        None if create => {
            made = true;
            if let Some(refused) = refuse_new_key(sealed_data_exists()) {
                return Err(refused);
            }
            let k = random_key()?;
            let encoded = Zeroizing::new(hex::encode(&k[..]));
            secret_store::put_plain(KEY_ID, &encoded)?;
            tracing::info!(backend = secret_store::backend_name(), "vault: created the Vault key");
            k
        }
        None => {
            return Err(format!(
                "the Vault key is missing from the {}: the Vault's entries can't be opened{}",
                secret_store::backend_name(),
                super::key_holder::where_it_is()
            ))
        }
    };
    *cached = Some(key.clone());
    drop(cached);
    super::key_holder::note(&key, made);
    // The key is readable now: the file store (headless) seals what it already holds with it,
    // where systemd-creds was not usable and the entries are plain 0600 files.
    crate::identity::secret_store::seal_plain_file_entries(&key);
    Ok(key)
}

/// The Vault key if it has already been read this process, without touching the keychain. A caller that
/// must not ask (a spawn, a store read) seals only when this answers; the boot pass through
/// [`key`] is what makes it answer.
pub fn cached() -> Option<Key> {
    CACHED.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Reads the Vault key for a shared Vault on a machine that has not read it yet, with no person at it, by the rule a start follows: the key
/// is read where the keychain may be read in the background, and made only while the Vault holds no entry (`entries`) and no sealed data
/// exists. An `Err` says in the person's terms why not.
pub fn prime_for_sync(entries: i64) -> Result<(), String> {
    if cached().is_some() {
        return Ok(());
    }
    if !crate::backend::storage::may_run_boot_pass() {
        return Err("on this computer the Vault key is read when the Vault is opened".to_string());
    }
    if stored_key()?.is_some() {
        return Ok(());
    }
    if entries > 0 || sealed_data_exists() {
        return Err("the Vault key is missing, and the Vault holds entries that a new key could not open".to_string());
    }
    key(true).map(|_| ())
}

/// The stored Vault key, if there is one: read from the secret store and cached, never created.
/// `Ok(None)` when no key is stored yet. An unreadable key (the wrong build's, damaged) is an error.
pub fn stored_key() -> Result<Option<Key>, String> {
    let mut cached = CACHED.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(k) = cached.as_ref() {
        return Ok(Some(k.clone()));
    }
    let key = match secret_store::get_optional(KEY_ID).map_err(|e| explain_key_error(&e))? {
        Some(hex_key) => decode_key(&hex_key)?,
        None => return Ok(None),
    };
    *cached = Some(key.clone());
    drop(cached);
    super::key_holder::note(&key, false);
    crate::identity::secret_store::seal_plain_file_entries(&key);
    Ok(Some(key))
}

/// Puts `key` in the process cache after a restore installed it in the secret store, and seals any
/// file-store entries still plain with it (as reading a key does).
pub(crate) fn install_key(key: Key) {
    let mut cached = CACHED.lock().unwrap_or_else(|p| p.into_inner());
    *cached = Some(key.clone());
    drop(cached);
    super::key_holder::note(&key, true);
    crate::identity::secret_store::seal_plain_file_entries(&key);
}

/// The key as stored now, read from the secret store without using or setting the cache and never
/// created; `Ok(None)` when none is stored. An unreadable key (consent, damage) is an error in the
/// Vault's words, as [`stored_key`] gives it.
pub(crate) fn stored_key_fresh() -> Result<Option<Key>, String> {
    match secret_store::get_optional(KEY_ID).map_err(|e| explain_key_error(&e))? {
        Some(hex_key) => decode_key(&hex_key).map(Some),
        None => Ok(None),
    }
}

/// The stored key as read now for a restore: `(Some(key), true)` for a valid stored key, `(None, true)` when
/// an item is stored but does not decode as a Vault key (a wrong or damaged item a restore may replace), and
/// `(None, false)` when none is stored. A read error (consent, keychain) is still an error.
pub(crate) fn stored_key_fresh_or_damaged() -> Result<(Option<Key>, bool), String> {
    let raw = secret_store::get_optional(KEY_ID).map_err(|e| explain_key_error(&e))?;
    Ok(decode_stored(raw.as_ref().map(|h| h.as_str())))
}

/// [`stored_key_fresh_or_damaged`]'s decode step: a value that is not a valid key is `(None, true)` (an
/// item is stored, damaged), not a read error.
fn decode_stored(raw: Option<&str>) -> (Option<Key>, bool) {
    match raw {
        Some(hex_key) => (decode_key(hex_key).ok(), true),
        None => (None, false),
    }
}

/// The stored key as hex text, as backup writes it; `None` when no key exists.
pub(crate) fn stored_key_hex() -> Result<Option<Zeroizing<String>>, String> {
    Ok(stored_key_fresh()?.map(|key| Zeroizing::new(hex::encode(&key[..]))))
}

/// A key from its hex text (a backup file's `key`), the same checks as a stored key.
pub(crate) fn key_from_hex(hex_key: &str) -> Result<Key, String> {
    decode_key(hex_key)
}

/// A keychain error reading the Vault key, in the Vault's words. On macOS an item
/// another build wrote can't be read here without asking (a `task dev` or unsigned
/// build sharing the key); the generic advice, to save it again, is wrong for the
/// Vault: a new key would not open the entries the old one sealed.
fn explain_key_error(err: &str) -> String {
    if secret_store::is_needs_consent(err) {
        "the Vault key was saved by a different AgentMux build than this one (this one is likely a development or unsigned build), which macOS won't let this build read without asking: restore it from the keychain of the build that created it, normally the installed, signed AgentMux. Nothing was changed, and the entries are safe."
            .to_string()
    } else {
        err.to_string()
    }
}

fn decode_key(hex_key: &str) -> Result<Key, String> {
    let bytes = Zeroizing::new(hex::decode(hex_key.trim()).map_err(|_| "the stored Vault key is damaged".to_string())?);
    if bytes.len() != KEY_LEN {
        return Err("the stored Vault key is damaged".into());
    }
    let mut k: Key = Zeroizing::new([0u8; KEY_LEN]);
    k.copy_from_slice(&bytes);
    Ok(k)
}

fn aead_key(key: &Key) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &key[..]).expect("a 32-byte key"))
}

fn aad(entry_id: &str) -> Vec<u8> {
    format!("agentmux-vault-v1:{entry_id}").into_bytes()
}

/// Seals `parts` for the entry `entry_id`.
pub fn seal(key: &Key, entry_id: &str, parts: &Parts) -> Result<Vec<u8>, String> {
    let mut nonce = [0u8; NONCE_LEN];
    SystemRandom::new().fill(&mut nonce).map_err(|_| "the system's random source failed".to_string())?;
    let mut buf = Zeroizing::new(serde_json::to_vec(&parts.0).map_err(|e| e.to_string())?);
    aead_key(key)
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(aad(entry_id)), &mut *buf)
        .map_err(|_| "sealing failed".to_string())?;
    let mut out = Vec::with_capacity(1 + NONCE_LEN + buf.len());
    out.push(FORMAT_V1);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&buf);
    Ok(out)
}

/// Seals `plain` under the Vault key for `context` (what it belongs to: a sync collection's key and its epoch). The same cipher
/// and layout as an entry's value, with associated data of its own, so a sealed value of one kind never opens as the other.
pub fn seal_bytes(key: &Key, context: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
    let mut nonce = [0u8; NONCE_LEN];
    SystemRandom::new().fill(&mut nonce).map_err(|_| "the system's random source failed".to_string())?;
    let mut buf = Zeroizing::new(plain.to_vec());
    aead_key(key)
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(format!("agentmux-vault-bytes-v1:{context}").into_bytes()), &mut *buf)
        .map_err(|_| "sealing failed".to_string())?;
    let mut out = Vec::with_capacity(1 + NONCE_LEN + buf.len());
    out.push(FORMAT_V1);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&buf);
    Ok(out)
}

/// Opens what [`seal_bytes`] sealed for `context`; fails on any change to it, on another context and on another Vault key.
pub fn open_bytes(key: &Key, context: &str, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if sealed.len() < 1 + NONCE_LEN || sealed[0] != FORMAT_V1 {
        return None;
    }
    let nonce = Nonce::try_assume_unique_for_key(&sealed[1..1 + NONCE_LEN]).ok()?;
    let mut buf = Zeroizing::new(sealed[1 + NONCE_LEN..].to_vec());
    let plain_len = aead_key(key).open_in_place(nonce, Aad::from(format!("agentmux-vault-bytes-v1:{context}").into_bytes()), &mut *buf).ok()?.len();
    buf.truncate(plain_len);
    Some(buf)
}

/// Opens what [`seal`] sealed for `entry_id`. Fails on any change to it,
/// and on a value sealed for another entry.
pub fn open(key: &Key, entry_id: &str, sealed: &[u8]) -> Result<Parts, String> {
    let damaged = || format!("entry {entry_id} can't be opened: it was changed, or sealed with another Vault key");
    if sealed.len() < 1 + NONCE_LEN || sealed[0] != FORMAT_V1 {
        return Err(damaged());
    }
    let nonce = Nonce::try_assume_unique_for_key(&sealed[1..1 + NONCE_LEN]).map_err(|_| damaged())?;
    let mut buf = Zeroizing::new(sealed[1 + NONCE_LEN..].to_vec());
    let plain = aead_key(key).open_in_place(nonce, Aad::from(aad(entry_id)), &mut *buf).map_err(|_| damaged())?;
    let map: BTreeMap<String, String> = serde_json::from_slice(plain).map_err(|_| damaged())?;
    Ok(Parts(map))
}

/// Puts [`test_key`] in a test's stand-in keychain, as a run that made the Vault key leaves it: a later read finds it.
#[cfg(any(test, feature = "test-support"))]
pub fn store_test_key() {
    crate::identity::secret_store::put_plain(KEY_ID, &hex::encode(&test_key()[..])).expect("the stand-in keychain takes the key");
}

#[cfg(any(test, feature = "test-support"))]
pub fn test_key() -> Key {
    Zeroizing::new([7u8; KEY_LEN])
}

/// Empties the process's copy of the key, as a new process would start.
#[cfg(any(test, feature = "test-support"))]
pub fn forget_cached() {
    *CACHED.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

/// Tests use [`test_key`] instead of the keychain.
#[cfg(any(test, feature = "test-support"))]
pub fn use_test_key() {
    *CACHED.lock().unwrap_or_else(|p| p.into_inner()) = Some(test_key());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(pairs: &[(&str, &str)]) -> Parts {
        Parts(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    #[test]
    fn a_sealed_entry_opens_and_holds_no_plaintext() {
        let key = test_key();
        let sealed = seal(&key, "e1", &parts(&[("value", "123-45-6789")])).unwrap();
        assert!(!sealed.windows(11).any(|w| w == b"123-45-6789"));
        assert_eq!(open(&key, "e1", &sealed).unwrap().get("value"), Some("123-45-6789"));
    }

    #[test]
    fn a_keychain_that_wont_let_this_build_read_the_key_says_so_in_the_vaults_terms() {
        let said = explain_key_error(secret_store::NEEDS_CONSENT);
        assert!(said.contains("different AgentMux build than this one") && said.contains("entries are safe"), "{said}");
        assert!(!said.contains("  "), "single spaces only: {said}");
        // Not the generic advice to save it again: a new key would not open the old entries.
        assert!(!said.contains("save it again") && !said.contains("re-enter"), "{said}");
        assert_eq!(explain_key_error("keychain: locked"), "keychain: locked");
    }

    #[test]
    fn no_new_key_is_made_while_sealed_agent_data_exists() {
        assert!(refuse_new_key(false).is_none());
        let said = refuse_new_key(true).unwrap();
        assert!(said.contains("sealed with it exists") && said.contains("a new key is not made"), "{said}");
    }

    /// Reading a locked item opens the system's dialog and waits on it: no read of the stored key is made, and the
    /// refusal isn't kept, so the key reads as before once the keyring is unlocked.
    #[test]
    fn a_locked_keyring_is_not_read_for_the_vault_key_and_the_key_is_back_once_unlocked() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        crate::identity::secret_store::stand_in::keep_to_the_keychain();
        use crate::identity::linux_keyring::fake;
        forget_cached();
        secret_store::put_plain(KEY_ID, &hex::encode(&test_key()[..])).unwrap();

        fake::set_locked(true);
        let reads = [
            key(false).map(|_| ()),
            key(true).map(|_| ()),
            stored_key().map(|_| ()),
            stored_key_fresh().map(|_| ()),
            stored_key_fresh_or_damaged().map(|_| ()),
        ];
        for read in reads {
            let refused = read.unwrap_err();
            assert!(refused.contains("unlock your keyring"), "{refused}");
        }
        assert!(cached().is_none());
        assert_eq!(fake::dialogs(), 0);

        fake::set_locked(false);
        assert!(*key(false).unwrap() == *test_key());
    }

    /// The pane's list says nothing of its own about a locked keyring: the pane has its strip for that, with Unlock.
    #[test]
    fn the_panes_list_reports_no_problem_for_a_locked_keyring() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        use super::super::{create_in, list_for_pane, NewEntry, Store};
        use crate::backend::storage::vault::PERSONAL_VAULT;
        use crate::identity::linux_keyring::fake;
        forget_cached();
        secret_store::put_plain(KEY_ID, &hex::encode(&test_key()[..])).unwrap();
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        let note = NewEntry { kind: "note".into(), label: "made-up".into(), fields: Default::default(), tags: Vec::new(), parts: parts(&[("text", "made-up text")]) };
        create_in(&store, note, PERSONAL_VAULT).unwrap();

        forget_cached();
        fake::set_locked(true);
        let (entries, problem) = list_for_pane(&store).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(problem, None);
        assert_eq!(fake::dialogs(), 0);

        fake::set_locked(false);
        let (entries, problem) = list_for_pane(&store).unwrap();
        assert_eq!(problem, None);
        assert_eq!(entries[0].parts_set, ["text"]);
    }

    /// The strip is shown for any lock, and says whether the Vault still opens: it does while its key is already read.
    #[test]
    fn the_pane_is_told_of_a_lock_after_the_vault_key_was_read() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        use super::super::keyring_state;
        use crate::identity::linux_keyring::fake;
        forget_cached();
        secret_store::put_plain(KEY_ID, &hex::encode(&test_key()[..])).unwrap();

        fake::set_locked(true);
        let state = keyring_state();
        assert!(state.keyring_locked && !state.vault_opens);

        fake::set_locked(false);
        key(false).unwrap();
        assert!(!keyring_state().keyring_locked);

        fake::set_locked(true);
        let state = keyring_state();
        assert!(state.keyring_locked && state.vault_opens);
        assert_eq!(fake::dialogs(), 0);
        fake::set_locked(false);
    }

    /// With the key already read a login's parts open, so a code that isn't there is missing and not locked away.
    #[test]
    fn a_missing_code_is_told_as_missing_while_the_vault_still_opens() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        use super::super::no_code_seed;
        use crate::identity::linux_keyring::fake;
        forget_cached();
        secret_store::put_plain(KEY_ID, &hex::encode(&test_key()[..])).unwrap();
        key(false).unwrap();
        fake::set_locked(true);
        assert!(no_code_seed("no such part".into()).contains("no one-time code seed"));
        fake::set_locked(false);
    }

    #[test]
    fn a_locked_keyring_is_not_told_as_a_login_without_a_code() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        use super::super::no_code_seed;
        use crate::identity::linux_keyring::fake;
        forget_cached();
        fake::set_locked(true);
        assert_eq!(no_code_seed("the keyring is locked".into()), "the keyring is locked");
        fake::set_locked(false);
        assert!(no_code_seed("no such part".into()).contains("no one-time code seed"));
    }

    /// A locked keyring is never taken for an empty one: a provider may hide locked items, so no key is made.
    #[test]
    fn no_vault_key_is_made_while_the_keyring_is_locked() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        crate::identity::secret_store::stand_in::keep_to_the_keychain();
        secret_store::delete(KEY_ID).unwrap();
        use crate::identity::linux_keyring::fake;
        forget_cached();

        fake::set_locked(true);
        assert!(key(true).is_err());

        fake::set_locked(false);
        assert!(stored_key().unwrap().is_none(), "nothing was made while it was locked");
    }

    #[test]
    fn sealing_twice_differs() {
        let key = test_key();
        let p = parts(&[("value", "x")]);
        assert_ne!(seal(&key, "e1", &p).unwrap(), seal(&key, "e1", &p).unwrap());
    }

    #[test]
    fn a_value_moved_to_another_entry_or_changed_doesnt_open() {
        let key = test_key();
        let mut sealed = seal(&key, "e1", &parts(&[("value", "secret")])).unwrap();
        assert!(open(&key, "e2", &sealed).is_err(), "bound to its entry");
        let last = sealed.len() - 1;
        sealed[last] ^= 1;
        assert!(open(&key, "e1", &sealed).is_err(), "tampering is caught");
        let other: Key = Zeroizing::new([8u8; KEY_LEN]);
        let sealed = seal(&key, "e1", &parts(&[("value", "secret")])).unwrap();
        assert!(open(&other, "e1", &sealed).is_err(), "another key can't open it");
    }

    #[test]
    fn a_damaged_stored_key_is_refused() {
        assert!(decode_key("zz").is_err());
        assert!(decode_key(&"ab".repeat(16)).is_err(), "16 bytes is too short");
        assert!(decode_key(&"ab".repeat(32)).is_ok());
        // A restore reads a damaged stored item as `(None, true)` (an item exists, replaceable), never as a
        // read error, and no item as `(None, false)`.
        let (key, existed) = decode_stored(Some("zz"));
        assert!(key.is_none() && existed);
        let (key, existed) = decode_stored(Some(&"ab".repeat(32)));
        assert!(key.is_some() && existed);
        let (key, existed) = decode_stored(None);
        assert!(key.is_none() && !existed);
    }
}
