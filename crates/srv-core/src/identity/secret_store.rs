// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! srv's secret storage: account API keys, OAuth accounts, MuxBus
//! credentials, browser-pane logins.
//!
//! Backs `SecretRef::Keychain { service, account }`, which names an entry in
//! *this store*, wherever it keeps secrets; the DB holds just the pointer plus
//! non-secret metadata + a masked tail. Reads return a `Zeroizing<String>` so
//! the plaintext is wiped from memory on drop.
//!
//! **Two backends**, chosen once at startup:
//! - **The OS keychain** (macOS Keychain / Windows Credential Manager / Linux
//!   Secret Service via the `keyring-core` crate). The default, and what the
//!   desktop app always uses.
//! - **A file store** ([`use_file_store`]): one `0600` file per entry in a
//!   `0700` directory, for machines with no keychain — a container, a
//!   server, CI. Headless srv uses it unless told otherwise
//!   (docs/specs/SPEC_SRV_HEADLESS_MODE_2026_09_26.md §3.6). Secrets are
//!   protected by file permissions (and the volume's own encryption), not
//!   encrypted by srv: a key kept beside them would add nothing. Where
//!   `systemd-creds` is usable, headless srv seals each entry with it
//!   ([`super::secret_sealing`]); everywhere else the files stay plain.
//!
//! There is no silent downgrade from one to the other: failures surface as
//! errors. See docs/specs/archive/SPEC_TRUST_CENTER_2026_06_15.md §7 and §12.2.
//!
//! The rest of this comment is about the keychain backend.
//!
//! **macOS: srv never shows the keychain's consent dialog**
//! ([`keychain_without_dialogs`]). A keychain item trusts the code identity
//! that wrote it, plus any the person allowed. One written by a build with
//! another identity (every srv before v0.59.16 had a versioned one; a
//! `task dev` build changes identity on each rebuild) used to bring up "AgentMux
//! Server wants to use your confidential information…" unasked, at startup,
//! after an upgrade. Now such a read fails at once with [`NEEDS_CONSENT`],
//! and each caller decides: the MuxBus sign-in counts as signed out
//! ([`get_optional_if_trusted`]; signing in again writes a fresh entry), and
//! everything else reports it. A write
//! over such an item replaces it ([`put`]), so the new one trusts this build.
//! docs/analysis/ANALYSIS_MACOS_KEYCHAIN_PROMPT_AFTER_UPGRADE_2026_10_21.md.
//!
//! **Reads are bounded by [`TIMEOUT`]; writes are not — see below.** Every
//! operation here can require interactive OS consent ("App wants to access
//! your confidential information...") the first time a given code
//! signature touches a given entry, and that consent call has no
//! cancellation mechanism: an unanswered prompt (headless process, dialog
//! on another Space, no attached display session) blocks the underlying
//! platform call indefinitely. Confirmed live — see
//! `docs/retro/retro-macos-muxbus-keychain-prompt-storm-2026-08-19.md` §5.
//!
//! `get`/`get_optional` run the real platform call on a detached thread and
//! give up waiting after `TIMEOUT`, so a stuck prompt bounds how long the
//! CALLER waits (and any lock it's holding) instead of hanging it forever.
//! This is safe specifically because a read has no side effect: if the
//! timeout fires, the detached thread's eventual (possibly much later)
//! result is just discarded — nothing acts on a stale read. At most one
//! read per account is in flight ([`SharedReads`]): a retry while one is
//! still waiting on a dialog joins it rather than queueing another dialog
//! behind it.
//!
//! `put`/`delete` deliberately do NOT use this timeout (reagent + Codex,
//! PR #2679 round 2): the same "detached thread keeps running after the
//! caller gives up" behavior is unsafe for a MUTATION. A caller that treats
//! a timed-out write as failure and proceeds — e.g. skipping a dependent DB
//! write, or a rollback in `muxbus.rs` writing a different value to the
//! same entry — can have the orphaned original write land afterward and
//! silently clobber whatever the caller did next, with no ordering
//! guarantee between them. There is no cancellation-equivalent compensation
//! available (the platform call truly cannot be cancelled), so until one
//! exists, an unbounded wait — the pre-existing, safe-if-slow behavior — is
//! the correct tradeoff for anything that mutates state. A stuck consent
//! prompt on a write still blocks its caller indefinitely; only reads are
//! protected today.
//!
//! **A caller that must answer a person may bound its own wait for a write,
//! without bounding the write** (the MuxBus sign-in: `finish_login` in
//! `crates/srv/src/server/muxbus_handlers.rs`). It stops waiting after a
//! deadline and says the keychain hasn't taken it yet, while the write runs
//! to the end on its own thread; the cloud subscriber adopts the sign-in
//! when it lands. That is safe for this caller specifically because the value
//! written is the one it wanted, and it does not roll anything back after
//! giving up — the hazard above is a caller acting as if a write failed and
//! then writing again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use keyring_core::Entry;
use zeroize::Zeroizing;

/// Keychain service string — constant across all AgentMux secrets.
pub const SERVICE: &str = "agentmux";

/// How long a caller waits for a keychain operation before giving up. Long
/// enough for a real user to notice and answer a genuine first-time consent
/// prompt if they're looking at their screen; short enough that an
/// unanswered/unanswerable one doesn't wedge whatever the caller is holding
/// (e.g. `muxbus_save_lock`) indefinitely. See this module's doc comment.
const TIMEOUT: Duration = Duration::from_secs(15);

/// Why `run_with_timeout` gave up waiting — reagent P2: collapsing these
/// into one outcome made a closure PANIC (sender dropped without sending,
/// `mpsc::RecvTimeoutError::Disconnected`) misreport as "timed out after
/// 15s" — actively misleading, since the operation actually failed
/// immediately, not after waiting the full deadline.
#[derive(Debug, PartialEq)]
enum RunOutcome {
    /// The deadline elapsed with no answer yet — the likely "stuck consent
    /// prompt" case this module exists to bound.
    TimedOut,
    /// The worker thread's sender was dropped without sending — it panicked
    /// before calling `f` to completion.
    WorkerPanicked,
}

/// What a keychain read returns: `Ok(None)` when there's no entry.
type ReadResult = Result<Option<Zeroizing<String>>, String>;

/// Keychain reads, at most one in flight per account.
///
/// A read runs on a detached thread, and its caller gives up after a
/// timeout; the platform call underneath can't be cancelled and stays
/// queued behind an unanswered consent dialog. Without this, every retry
/// queued another one: on 2026-10-08 an hour of once-a-minute retries
/// behind one open dialog meant each Deny showed the next queued read's
/// dialog, six in two seconds. Now a read of an account that already has
/// one in flight waits on that one, under its own timeout, so an open
/// dialog stays one dialog. Nothing is cached: a read that starts after the
/// answer arrived reads again.
struct SharedReads {
    in_flight: Arc<Mutex<HashMap<String, Arc<PendingRead>>>>,
}

#[derive(Default)]
struct PendingRead {
    /// `None` until the read finishes; `Err(())` if it panicked.
    result: Mutex<Option<Result<ReadResult, ()>>>,
    done: Condvar,
}

impl SharedReads {
    fn new() -> Self {
        Self { in_flight: Arc::new(Mutex::new(HashMap::new())) }
    }

    /// Wait up to `timeout` for `account_id`'s read, starting it with `read`
    /// unless one is already in flight. The `RunOutcome` is separate from
    /// any error the read itself returns; callers fold it into their own
    /// message (`run_outcome_message`).
    fn read(
        &self,
        account_id: &str,
        timeout: Duration,
        read: impl FnOnce() -> ReadResult + Send + 'static,
    ) -> Result<ReadResult, RunOutcome> {
        let spawn = |work: Box<dyn FnOnce() + Send>| {
            std::thread::Builder::new().name("keychain-read".into()).spawn(work).map(drop)
        };
        self.read_with(account_id, timeout, read, spawn)
    }

    /// [`read`](Self::read) with the thread start passed in, so a test can
    /// make it fail.
    fn read_with(
        &self,
        account_id: &str,
        timeout: Duration,
        read: impl FnOnce() -> ReadResult + Send + 'static,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
    ) -> Result<ReadResult, RunOutcome> {
        let pending = {
            let mut in_flight = lock(&self.in_flight);
            match in_flight.get(account_id) {
                Some(pending) => pending.clone(),
                None => {
                    let pending = Arc::new(PendingRead::default());
                    in_flight.insert(account_id.to_string(), pending.clone());
                    let (worker, map, id) = (pending.clone(), self.in_flight.clone(), account_id.to_string());
                    let started = spawn(Box::new(move || {
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).map_err(|_| ());
                        // Leave the map first, so a read that starts once the
                        // answer is out reads again. Only if this is still the
                        // account's entry: `forget` may have replaced it.
                        let mut in_flight = lock(&map);
                        if in_flight.get(&id).is_some_and(|p| Arc::ptr_eq(p, &worker)) {
                            in_flight.remove(&id);
                        }
                        drop(in_flight);
                        *lock(&worker.result) = Some(result);
                        worker.done.notify_all();
                    }));
                    if let Err(e) = started {
                        // Nothing will ever answer this entry: drop it, or every
                        // later read of the account would wait on it and time out.
                        in_flight.remove(account_id);
                        return Ok(Err(format!("keychain read failed: could not start a thread: {e}")));
                    }
                    pending
                }
            }
        };
        let result = lock(&pending.result);
        let (result, _) = pending
            .done
            .wait_timeout_while(result, timeout, |r| r.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        match result.as_ref() {
            None => Err(RunOutcome::TimedOut),
            Some(Err(())) => Err(RunOutcome::WorkerPanicked),
            Some(Ok(answer)) => Ok(answer.clone()),
        }
    }

    /// Stop sharing `account_id`'s in-flight read: the next read starts its
    /// own. Called after a write, so no read that starts after it can get
    /// the value from before it.
    fn forget(&self, account_id: &str) {
        lock(&self.in_flight).remove(account_id);
    }

    /// Pass a write's result through, forgetting the account's in-flight
    /// read only if the write succeeded. A failed write changed nothing, and
    /// forgetting then would let the next retry start a second read beside
    /// the one still blocked on a dialog.
    fn after_write<T>(&self, account_id: &str, written: Result<T, String>) -> Result<T, String> {
        if written.is_ok() {
            self.forget(account_id);
        }
        written
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn shared_reads() -> &'static SharedReads {
    static READS: OnceLock<SharedReads> = OnceLock::new();
    READS.get_or_init(SharedReads::new)
}

/// Install the OS credential store `keyring-core` hands entries to: the
/// Keychain on macOS, the Credential Manager on Windows, the Secret Service on
/// Linux. Until it has worked, every call tries again: the Secret Service
/// connects when the store is made, and a session bus or keyring daemon that
/// wasn't up yet shouldn't leave this process without credentials until restart.
/// On Linux every call makes a new store, as keyring 2 connected on every call:
/// the store keeps one Secret Service session and doesn't reconnect, so one
/// kept for the life of the process would fail for good after the keyring
/// daemon restarts.
/// The stores name an entry the way keyring 2 did (service and user; on Windows
/// the target `user.service`), so what it stored is found.
fn credential_store() -> Result<(), String> {
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.load(Ordering::Acquire) && !cfg!(target_os = "linux") {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    let store = apple_native_keyring_store::keychain::Store::new();
    #[cfg(windows)]
    let store = windows_native_keyring_store::Store::new();
    #[cfg(target_os = "linux")]
    let store = zbus_secret_service_keyring_store::Store::new();
    #[cfg(any(target_os = "macos", windows, target_os = "linux"))]
    {
        keyring_core::set_default_store(store.map_err(|e| format!("keychain unavailable: {e}"))?);
        INSTALLED.store(true, Ordering::Release);
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    Err("keychain unavailable: no OS credential store on this platform".to_string())
}

fn entry(account_id: &str) -> Result<Entry, String> {
    keychain_without_dialogs()?;
    credential_store()?;
    Entry::new(SERVICE, &account_key(account_id))
        .map_err(|e| format!("keychain entry init failed: {e}"))
}

/// What a keychain read or write of an item this build isn't trusted for
/// fails with on macOS, instead of asking the person ([`is_needs_consent`]).
pub const NEEDS_CONSENT: &str = "keychain: this entry was saved by an older AgentMux build, which macOS won't let this one \
     read without asking; save it again (sign in again, or re-enter the key) and this build keeps it from then on";

/// Whether `err` (from [`get`], [`get_optional`] or [`put`]) is
/// [`NEEDS_CONSENT`]: the entry exists, but this build may not use it
/// without the person's consent. Not a transient failure, and not "no entry".
pub fn is_needs_consent(err: &str) -> bool {
    err.contains(NEEDS_CONSENT)
}

/// Turn off the keychain's consent and unlock dialogs for this process.
/// macOS only (`SecKeychainSetUserInteractionAllowed`, process-wide): a call
/// that would show one fails at once instead, with `errSecAuthFailed` for an
/// item that doesn't trust this build, or `errSecInteractionNotAllowed` when
/// the keychain is locked. Until it has worked, every keychain call tries
/// again first and is refused if it still can't: never a call with dialogs on.
fn keychain_without_dialogs() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        static OFF: OnceLock<()> = OnceLock::new();
        if OFF.get().is_none() {
            let lock = security_framework::os::macos::keychain::SecKeychain::disable_user_interaction()
                .map_err(|e| format!("keychain unavailable: couldn't turn off its dialogs: {e}"))?;
            // The lock turns the dialogs back on when dropped; keep them off.
            std::mem::forget(lock);
            let _ = OFF.set(());
        }
    }
    Ok(())
}

/// How a keychain error is reported: [`NEEDS_CONSENT`] for an item this build
/// isn't trusted for, a locked keychain said plainly, anything else as is.
fn keychain_error(op: &str, e: &keyring_core::Error) -> String {
    match keychain_status(e) {
        Some(ERR_SEC_AUTH_FAILED) => NEEDS_CONSENT.to_string(),
        Some(ERR_SEC_INTERACTION_NOT_ALLOWED) => format!("keychain {op} failed: the keychain is locked ({e})"),
        // Linux's Secret Service answers `IsLocked` (rather than showing a
        // prompt) when the keyring is locked: name the person's fix.
        _ if is_locked_keyring(&e.to_string()) => format!("keychain {op} failed: the keyring is locked — unlock your keyring and try again ({e})"),
        _ => format!("keychain {op} failed: {e}"),
    }
}

/// Whether an error's words say the OS keyring is locked. Linux's Secret
/// Service has no dialog for a locked collection: it answers `IsLocked` (on
/// the collection, or as `org.freedesktop.Secret.Error.IsLocked`), while
/// macOS uses `errSecInteractionNotAllowed` (handled by status above).
fn is_locked_keyring(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("is locked") || message.contains("locked keyring") || message.contains("islocked") || message.contains("not unlocked")
}

/// `errSecAuthFailed`: with dialogs off, the item doesn't trust this build.
const ERR_SEC_AUTH_FAILED: i32 = -25293;
/// `errSecInteractionNotAllowed`: with dialogs off, the keychain is locked.
const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;
/// `errSecDuplicateItem`: what a write over an item that doesn't trust this
/// build ends in (it can't be read to be updated, so a new one is added).
const ERR_SEC_DUPLICATE_ITEM: i32 = -25299;
/// `errSecInvalidOwnerEdit`: what the Keychain store's delete (`SecItemDelete`)
/// ends in for an item that doesn't trust this build. keyring 2 deleted by
/// item reference, which needs no consent, so it never met this.
const ERR_SEC_INVALID_OWNER_EDIT: i32 = -25244;

/// Delete the keychain item for `account` without reading it, which an item
/// that doesn't trust this build allows: found by reference, never by its
/// secret (`keyring-core`'s delete asks for the item's owner rights). `Ok(false)` when
/// there is none. macOS only.
#[cfg(target_os = "macos")]
fn delete_without_reading(account: &str) -> Result<bool, String> {
    use security_framework::item::{ItemClass, ItemSearchOptions, Reference, SearchResult};
    let find = || {
        ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(SERVICE)
            .account(account)
            .load_refs(true)
            .search()
    };
    let items = match find() {
        Ok(items) => items,
        Err(e) if e.code() == -25300 => return Ok(false), // errSecItemNotFound
        Err(e) => return Err(format!("keychain delete failed: {e}")),
    };
    for found in items {
        if let SearchResult::Ref(Reference::KeychainItem(item)) = found {
            item.delete();
        }
    }
    match find() {
        Err(e) if e.code() == -25300 => Ok(true),
        Ok(_) => Err("keychain delete failed: the entry is still there".to_string()),
        Err(e) => Err(format!("keychain delete failed: {e}")),
    }
}

/// Whether a failed keychain call means the item exists but doesn't trust
/// this build: a read says `errSecAuthFailed`, a write `errSecDuplicateItem`,
/// a delete `errSecInvalidOwnerEdit`.
fn untrusted_item(e: &keyring_core::Error) -> bool {
    matches!(keychain_status(e), Some(ERR_SEC_AUTH_FAILED | ERR_SEC_DUPLICATE_ITEM | ERR_SEC_INVALID_OWNER_EDIT))
}

/// [`delete_without_reading`] as a `keyring_core` result, for [`replace_untrusted`].
fn delete_untrusted(account_id: &str) -> Result<(), keyring_core::Error> {
    #[cfg(target_os = "macos")]
    {
        delete_without_reading(&account_key(account_id))
            .map(|_| ())
            .map_err(|e| keyring_core::Error::PlatformFailure(Box::new(std::io::Error::other(e))))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = account_id;
        Err(keyring_core::Error::NoEntry)
    }
}

/// The macOS `OSStatus` behind a keychain error, if it carries one.
fn keychain_status(e: &keyring_core::Error) -> Option<i32> {
    #[cfg(target_os = "macos")]
    if let keyring_core::Error::PlatformFailure(inner) | keyring_core::Error::NoStorageAccess(inner) = e {
        return inner.downcast_ref::<security_framework::base::Error>().map(|se| se.code());
    }
    let _ = e;
    None
}

/// Write with `set`; when the existing item doesn't trust this build
/// (`needs_consent`), `delete` it and write again, so the new item does.
/// Deleting needs no consent. `missing` is "no such item" for the delete.
fn replace_untrusted<E>(
    set: impl Fn() -> Result<(), E>,
    delete: impl Fn() -> Result<(), E>,
    needs_consent: impl Fn(&E) -> bool,
    missing: impl Fn(&E) -> bool,
) -> Result<(), E> {
    match set() {
        Err(e) if needs_consent(&e) => match delete() {
            Ok(()) => set(),
            Err(d) if missing(&d) => set(),
            Err(d) => Err(d),
        },
        other => other,
    }
}

/// Build the keychain account string for an identity-account id.
pub fn account_key(account_id: &str) -> String {
    format!("acct:{account_id}")
}

/// Set when [`use_file_store`] chose the file store; unset means the keychain.
static FILE_STORE: OnceLock<PathBuf> = OnceLock::new();

/// Keep every secret in files under `dir` instead of the OS keychain, for
/// the rest of this process. Called once at startup, before anything reads
/// or writes a secret. Creates `dir` (mode `0700`) if needed.
pub fn use_file_store(dir: PathBuf) -> Result<(), String> {
    file::prepare_dir(&dir)?;
    FILE_STORE
        .set(dir)
        .map_err(|_| "the secret store was already chosen".to_string())
}

/// Seal what the file store already holds now that the Vault key is readable: `seal::key` calls this
/// the first time it reads or makes the key. No-op when the file store is not in use (a keychain store
/// is already sealed by the OS).
pub(crate) fn seal_plain_file_entries(key: &crate::backend::vault::seal::Key) {
    let Some(dir) = FILE_STORE.get() else { return };
    if let Err(e) = file::seal_plain(dir, key) {
        tracing::warn!(error = %e, "secret store: could not seal every entry already in the file store");
    }
}

/// The file store's folder when the file store is in use, for a restore's verification of its entries.
pub(crate) fn file_store_dir() -> Option<&'static std::path::Path> {
    FILE_STORE.get().map(|p| p.as_path())
}

/// Seal any plain entry the file store already holds, at headless startup: with the way startup found usable
/// (`systemd-creds`, or Windows DPAPI; the Vault key's own file is sealed too), else by reading the Vault key (which
/// seals them; see [`crate::backend::vault::seal::key`]). A failure leaves the entries where they were and is told to the
/// start-up log.
pub fn seal_plain_entries_at_startup() {
    let Some(dir) = FILE_STORE.get() else { return };
    if crate::identity::secret_sealing::active() {
        match file::seal_plain_system(dir) {
            Ok((sealed, problem)) => crate::identity::secret_sealing::note_migration(sealed, problem),
            Err(e) => crate::identity::secret_sealing::note_migration(0, Some(e)),
        }
    } else if file::has_plain(dir, false) {
        // Never create the Vault key here: a new key cannot open what an old one sealed, and the Vault's
        // own first entry is what may create one. With no key readable the entries stay as they are, and
        // the pass runs again the first time a key is read (`seal::key` calls it).
        if let Err(e) = crate::backend::vault::seal::key(false) {
            tracing::info!(error = %e, "secret store: no Vault key is readable, so the plain entries stay as they are");
        }
    }
}

/// Write `account_id`'s secret as it is, never sealed. Only the Vault key's own entry uses this:
/// sealing it would mean reading the key in order to write the key.
pub(crate) fn put_plain(account_id: &str, secret: &str) -> Result<(), String> {
    // The same registration `put` does, so a key made in this process is withheld from transcripts
    // before it is ever read back.
    crate::backend::transcript::withhold_sources::keychain(account_id, secret);
    if let Some(dir) = FILE_STORE.get() {
        return file::put_plain(dir, &account_key(account_id), secret);
    }
    put(account_id, secret)
}

/// Where an isolated instance keeps its secrets: files under its own shared folder, or `None` only when it is not
/// isolated (no `AGENTMUX_HOME_OVERRIDE`) or the keychain was asked for (`AGENTMUX_SECRET_STORE=keychain`, for a
/// test of the keychain itself).
fn isolated_secrets_dir(home_override: Option<&std::ffi::OsStr>, store: Option<&str>, shared_dir: Option<PathBuf>) -> Option<PathBuf> {
    let home = home_override.filter(|h| !h.is_empty())?;
    if store.is_some_and(|s| s.trim().eq_ignore_ascii_case("keychain")) {
        return None;
    }
    // The launcher's folders when it exported them; else the override's own `shared`: an instance started with only the
    // override is isolated all the same, and never falls back to the keychain.
    let shared = shared_dir.unwrap_or_else(|| PathBuf::from(home).join("shared"));
    Some(shared.join("secrets"))
}

/// An isolated instance (started with `AGENTMUX_HOME_OVERRIDE`, as `task dev` always is) keeps its secrets in files
/// under its own home and never in the person's OS keychain. The keychain is the person's: a test build that saved the
/// first Vault entry would make the real Vault key there, trusted only by that build, and the person's own AgentMux
/// could not read it (nor would an account key it saved be theirs). Called once at startup, before anything reads a
/// secret; true when it chose the file store.
pub fn isolate_for_home_override() -> Result<bool, String> {
    let shared = agentmux_common::DataPaths::from_env().map(|p| p.shared_dir);
    let home = std::env::var_os("AGENTMUX_HOME_OVERRIDE");
    let store = std::env::var("AGENTMUX_SECRET_STORE").ok();
    match isolated_secrets_dir(home.as_deref(), store.as_deref(), shared) {
        Some(dir) if FILE_STORE.get().is_none() => use_file_store(dir).map(|()| true),
        _ => Ok(false),
    }
}

/// What a try of the OS keychain found ([`probe_keychain`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeychainProbe {
    /// A test entry was stored, read back and deleted.
    Works,
    /// The store could not be made: no Secret Service on the session bus, or no OS keychain at all.
    Absent(String),
    /// Nothing came back in time: a locked keyring waiting for a prompt, which a headless run has nobody to answer.
    NoAnswer,
    /// The store answered, but the test entry could not be stored, read back or deleted.
    RoundTripFailed(String),
}

/// Try the OS keychain as the server would use it: make the store, then store one test entry, read it back and delete it,
/// giving up after `wait`. A call that waits on a prompt is left running on its own thread (the caller is a short program that
/// then ends), never waited for.
pub fn probe_keychain(wait: Duration) -> KeychainProbe {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(probe_now());
    });
    rx.recv_timeout(wait).unwrap_or(KeychainProbe::NoAnswer)
}

fn probe_now() -> KeychainProbe {
    const SECRET: &str = "probe";
    if let Err(e) = credential_store() {
        return KeychainProbe::Absent(e);
    }
    let id = format!("keychain-probe-{}", std::process::id());
    if let Err(e) = put(&id, SECRET) {
        return KeychainProbe::RoundTripFailed(format!("write: {e}"));
    }
    let read = get_optional(&id);
    let deleted = delete(&id);
    match read {
        Ok(Some(v)) if v.as_str() == SECRET => match deleted {
            Ok(()) => KeychainProbe::Works,
            Err(e) => KeychainProbe::RoundTripFailed(format!("delete: {e}")),
        },
        Ok(_) => KeychainProbe::RoundTripFailed("read back: not what was stored".to_string()),
        Err(e) => KeychainProbe::RoundTripFailed(format!("read back: {e}")),
    }
}

/// Which backend this process uses, for logs: `"keychain"` or `"file"`.
pub fn backend_name() -> &'static str {
    if FILE_STORE.get().is_some() {
        "file"
    } else {
        "keychain"
    }
}

/// Store (or overwrite) the secret for `account_id` in the OS keychain.
///
/// Deliberately unbounded — see this module's doc comment for why a
/// timeout is unsafe for a mutation specifically (a timed-out-but-later-
/// completing write can land after the caller has already acted on the
/// assumption it failed).
pub fn put(account_id: &str, secret: &str) -> Result<(), String> {
    // From the moment srv holds the value, whether or not the write below succeeds.
    crate::backend::transcript::withhold_sources::keychain(account_id, secret);
    if let Some(dir) = FILE_STORE.get() {
        return file::put(dir, &account_key(account_id), secret);
    }
    let e = entry(account_id)?;
    // An entry saved by a build macOS doesn't trust for it can't be written
    // over without consent: replace it, so the new one trusts this build.
    let written = replace_untrusted(
        || e.set_password(secret),
        || delete_untrusted(account_id),
        untrusted_item,
        |err| matches!(err, keyring_core::Error::NoEntry),
    )
    .map_err(|err| keychain_error("write", &err));
    shared_reads().after_write(account_id, written)
}

/// Read the secret for `account_id`. Returned wrapped in `Zeroizing` so it
/// is wiped on drop. Resolved at agent spawn time when injecting env vars.
pub fn get(account_id: &str) -> Result<Zeroizing<String>, String> {
    if FILE_STORE.get().is_some() {
        return get_optional(account_id)?.ok_or_else(|| "secret store read failed: no entry for this account".to_string());
    }
    get_optional(account_id)?
        .ok_or_else(|| format!("keychain read failed: {}", keyring_core::Error::NoEntry))
}

/// Read the secret for `account_id`, distinguishing "no entry stored yet"
/// (`Ok(None)`) from a real storage failure (`Err`) — a locked keychain, no
/// Secret Service daemon running, permission denied, etc. `get` collapses
/// both into the same `Err` variant, which is correct for its own callers
/// (a spawn-time credential resolve should fail either way), but is the
/// wrong shape for a caller that needs to tell "genuinely never logged in"
/// apart from "storage is transiently broken" — treating a transient
/// failure as "no credential" can silently present as a full logout. Use
/// this variant when that distinction matters.
pub fn get_optional(account_id: &str) -> Result<Option<Zeroizing<String>>, String> {
    let read = read_optional(account_id)?;
    if let Some(secret) = &read {
        crate::backend::transcript::withhold_sources::keychain(account_id, secret);
    }
    Ok(read)
}

fn read_optional(account_id: &str) -> Result<Option<Zeroizing<String>>, String> {
    if let Some(dir) = FILE_STORE.get() {
        return file::get_optional(dir, &account_key(account_id));
    }
    let id = account_id.to_string();
    match shared_reads().read(account_id, TIMEOUT, move || get_optional_now(&id)) {
        Ok(result) => result,
        Err(outcome) => Err(run_outcome_message("read", outcome)),
    }
}

/// [`get_optional`], except that an entry this build may not read without
/// asking ([`NEEDS_CONSENT`]) counts as absent, and is logged. For the MuxBus
/// sign-in: one saved by an older build is then signed out, and signing in
/// again writes a fresh entry this build owns, so no dialog ever shows.
/// Never for a key whose absence makes the caller create a new one (the Vault).
pub fn get_optional_if_trusted(account_id: &str) -> Result<Option<Zeroizing<String>>, String> {
    match get_optional(account_id) {
        Err(e) if is_needs_consent(&e) => {
            tracing::warn!(account = %account_key(account_id), "secret store: {e}; treating it as absent");
            Ok(None)
        }
        other => other,
    }
}

fn get_optional_now(account_id: &str) -> Result<Option<Zeroizing<String>>, String> {
    match entry(account_id)?.get_password() {
        Ok(pw) => Ok(Some(Zeroizing::new(pw))),
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(e) => Err(keychain_error("read", &e)),
    }
}

/// Delete the secret for `account_id`. A missing entry is treated as
/// success (idempotent delete).
///
/// Deliberately unbounded — see this module's doc comment for why a
/// timeout is unsafe for a mutation specifically.
pub fn delete(account_id: &str) -> Result<(), String> {
    if let Some(dir) = FILE_STORE.get() {
        return file::delete(dir, &account_key(account_id));
    }
    let deleted = match entry(account_id)?.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring_core::Error::NoEntry) => Ok(()),
        // It can't be read, which keyring-core's delete needs; it can be deleted.
        Err(e) if untrusted_item(&e) => delete_untrusted(account_id).map_err(|e| keychain_error("delete", &e)),
        Err(e) => Err(keychain_error("delete", &e)),
    };
    shared_reads().after_write(account_id, deleted)
}

fn run_outcome_message(op: &str, outcome: RunOutcome) -> String {
    match outcome {
        RunOutcome::TimedOut => format!(
            "keychain {op} timed out after {TIMEOUT:?} — the OS keychain never answered: an unanswered access-consent \
             prompt, or (on Linux) a locked keyring; unlock your keyring (or answer the prompt) and this retries on \
             its own (see docs/retro/retro-macos-muxbus-keychain-prompt-storm-2026-08-19.md §5)"
        ),
        RunOutcome::WorkerPanicked => {
            format!("keychain {op} failed: the background thread performing it panicked")
        }
    }
}

/// The file store. Each entry is one file named by the SHA-256 of its
/// account key, so no key text (ids, hostnames) reaches a file name and no
/// key can escape the directory. No timeouts: file operations don't wait
/// on a user.
pub mod file {
    use super::*;
    use crate::identity::secret_sealing;
    use sha2::{Digest, Sha256};
    use std::io::Write;

    /// An entry's file name, which is also the name a sealed entry is bound to (`secret_sealing`).
    fn name_of(key: &str) -> String {
        Sha256::digest(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
    }

    pub(super) fn path_for(dir: &Path, key: &str) -> PathBuf {
        dir.join(name_of(key))
    }

    /// Create `dir` if needed and make it owner-only (`0700`; on Windows, an
    /// access list of this account and the system), also when it already
    /// existed with wider permissions.
    pub(super) fn prepare_dir(dir: &Path) -> Result<(), String> {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(dir)
            .map_err(|e| format!("secret store: cannot create {}: {e}", dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("secret store: cannot restrict {}: {e}", dir.display()))?;
        }
        // What is already in the folder follows its list. A file system that has no lists leaves it as it is.
        #[cfg(windows)]
        if let Err(e) = agentmux_common::owner_only::restrict_to_user(dir) {
            tracing::warn!(error = %e, "secret store: could not limit the folder to this account");
        }
        Ok(())
    }

    /// Write via a fresh `0600` temp file and a rename, so a reader never
    /// sees a partial secret and a crash never leaves one behind.
    pub(super) fn put(dir: &Path, key: &str, secret: &str) -> Result<(), String> {
        // Read the Vault key before taking the write lock: `seal::key` holds the key's own lock while
        // it creates the key and writes it with `put_plain`, so taking that lock inside ours could
        // deadlock the two.
        let vault_key = if secret_sealing::active() { None } else { crate::backend::vault::seal::cached() };
        let _writing = writing(dir)?;
        // Sealed by the way startup found usable (headless srv: `systemd-creds`, or Windows DPAPI) — every entry, the
        // Vault key's included, since neither needs another secret. Else by the Vault key once it has been read; the
        // Vault key's own entry then stays plain, because it is what opens the others and sealing it with itself is
        // impossible.
        let body = if let Some(body) = secret_sealing::seal_active(&name_of(key), secret)? {
            body
        } else if is_root(key) {
            secret.as_bytes().to_vec()
        } else if let Some(vault_key) = vault_key {
            secret_sealing::vault_seal(&vault_key, &name_of(key), secret)?
        } else {
            secret.as_bytes().to_vec()
        };
        write_body(dir, &path_for(dir, key), &body)
    }

    /// The name of the lock file in the secrets folder. It is not an entry (an entry's name is 64 hex digits) and not
    /// a temp file, so no pass over the folder touches it, and it is never removed: deleting it while another writer
    /// waits would give two writers two different locks.
    pub(super) const LOCK_FILE: &str = ".lock";

    /// How long a write waits for another writer's turn. A turn is one small file's read, seal and rename.
    const LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
    const LOCK_RETRY: std::time::Duration = std::time::Duration::from_millis(10);

    /// Holds the store's write turn: this process's lock and the OS lock on the folder's lock file.
    /// Both are released when it is dropped (the OS drops the file lock if its holder dies).
    pub(super) struct Turn {
        _file: Option<std::fs::File>,
        _process: std::sync::MutexGuard<'static, ()>,
    }

    /// Serializes the store's writes (a put, a delete, a sealing pass), so two of them can never
    /// overwrite one another: the sealing pass reads a file, seals it and renames it back. The
    /// in-process lock keeps this process's writers apart; an exclusive OS lock on `dir`'s lock file
    /// keeps them apart from another srv sharing the folder (an installed instance and a dev one),
    /// which would otherwise let the older value win.
    fn writing(dir: &Path) -> Result<Turn, String> {
        writing_within(dir, LOCK_TIMEOUT)
    }

    pub(super) fn writing_within(dir: &Path, timeout: std::time::Duration) -> Result<Turn, String> {
        static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let process = WRITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let file = match opts.open(dir.join(LOCK_FILE)) {
            Ok(file) => file,
            // No folder yet: nothing is stored to race over, and a write fails on its own.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Turn { _file: None, _process: process }),
            Err(e) => return Err(format!("secret store lock failed: {e}")),
        };
        let started = std::time::Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Turn { _file: Some(file), _process: process }),
                Err(std::fs::TryLockError::WouldBlock) if started.elapsed() < timeout => std::thread::sleep(LOCK_RETRY),
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err("secret store is locked by another AgentMux process".to_string())
                }
                Err(std::fs::TryLockError::Error(e)) => return Err(format!("secret store lock failed: {e}")),
            }
        }
    }

    /// Write `body` to `path` through a fresh `0600` temp file and a rename.
    fn write_body(dir: &Path, path: &Path, body: &[u8]) -> Result<(), String> {
        let tmp = dir.join(format!("{TEMP_PREFIX}{}", uuid::Uuid::new_v4().simple()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let written = opts
            .open(&tmp)
            .and_then(|mut f| f.write_all(body).and_then(|()| f.sync_all()))
            .and_then(|()| std::fs::rename(&tmp, path));
        written.map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("secret store write failed: {e}")
        })
    }

    /// The start of the name of a file a write is still making.
    const TEMP_PREFIX: &str = ".tmp-";

    /// Seal what an older build left plain, with the way startup chose, and say how many were sealed. An entry is sealed
    /// only when what was written opens back to the same value; any entry that cannot be sealed stays exactly as it was.
    /// Only a file this store made (named by a SHA-256, as [`name_of`] makes it) is touched, never a temp file a write is
    /// still making. Called once at startup, before anything else reads or writes a secret.
    pub(super) fn seal_plain_system(dir: &Path) -> Result<(usize, Option<String>), String> {
        let _writing = writing(dir)?;
        seal_plain_counting(dir, &secret_sealing::seal_active, &|name, body| secret_sealing::open(&secret_sealing::SystemCreds, name, body))
    }

    /// What seals a plain value for a file name (`None`: no way is usable), and what opens a sealed file's bytes.
    type Sealer<'a> = &'a dyn Fn(&str, &str) -> Result<Option<Vec<u8>>, String>;
    type Opener<'a> = &'a dyn Fn(&str, Vec<u8>) -> Result<Zeroizing<String>, String>;

    /// [`seal_plain_system`] with the way to seal and to open in hand, so a test needs neither `systemd-creds` nor Windows:
    /// how many entries it sealed, or the first reason when none could be.
    pub(super) fn seal_plain_with(dir: &Path, seal: Sealer, open: Opener) -> Result<usize, String> {
        match seal_plain_counting(dir, seal, open)? {
            (sealed, Some(e)) if sealed == 0 => Err(e),
            (sealed, _) => Ok(sealed),
        }
    }

    /// How many entries were sealed and the first reason one could not be (it stays as it was), so the start-up line can
    /// say a pass was partial. An error only where the folder cannot be read.
    pub(super) fn seal_plain_counting(dir: &Path, seal: Sealer, open: Opener) -> Result<(usize, Option<String>), String> {
        let mut sealed = 0;
        let mut first_error = None;
        for entry in std::fs::read_dir(dir).map_err(|e| format!("secret store read failed: {e}"))?.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
            if !is_entry_name(&name) || !path.is_file() {
                continue;
            }
            match seal_one(dir, &path, &name, seal, open) {
                Ok(true) => sealed += 1,
                Ok(false) => {}
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        Ok((sealed, first_error))
    }

    /// Whether `name` is one this store makes: 64 hex digits, the SHA-256 of an entry's key.
    fn is_entry_name(name: &str) -> bool {
        name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
    }

    /// Seals the file `path` if it is a plain entry; true when it did.
    fn seal_one(dir: &Path, path: &Path, name: &str, seal: Sealer, open: Opener) -> Result<bool, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("secret store read failed: {e}"))?;
        if bytes.is_empty() || secret_sealing::is_sealed(&bytes) {
            return Ok(false);
        }
        let Ok(plain) = String::from_utf8(bytes) else { return Ok(false) };
        let plain = Zeroizing::new(plain);
        let Some(body) = seal(name, &plain)? else { return Ok(false) };
        // What is about to replace the plain file must give the value back.
        let back = open(name, body.clone())?;
        if back.as_str() != plain.as_str() {
            return Err("a sealed entry did not open back to its value; it stays as it was".to_string());
        }
        // Another server of this install shares the folder: an entry it wrote or removed since it was read is not
        // replaced by the stale value.
        match std::fs::read(path) {
            Ok(now) if now == plain.as_bytes() => {}
            Ok(_) => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(format!("secret store read failed: {e}")),
        }
        write_body(dir, path, &body)?;
        Ok(true)
    }

    pub(super) fn get_optional(dir: &Path, key: &str) -> Result<Option<Zeroizing<String>>, String> {
        match std::fs::read(path_for(dir, key)) {
            Ok(bytes) if bytes.starts_with(secret_sealing::VAULT_MARKER) => {
                secret_sealing::vault_open(&name_of(key), bytes).map(Some)
            }
            Ok(bytes) => secret_sealing::open(&secret_sealing::SystemCreds, &name_of(key), bytes).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("secret store read failed: {e}")),
        }
    }

    /// The Vault key's own entry, which opens the others and so is never sealed. A caller passes the
    /// file store's key (`acct:` and the account id), as [`super::account_key`] makes it.
    pub(super) fn is_root(key: &str) -> bool {
        key == super::account_key(crate::backend::vault::seal::KEY_ID)
    }

    /// Write the Vault key's own entry. It is plain unless systemd-creds can seal it: sealing it with
    /// the Vault key itself is impossible, and creating the key must not read it.
    pub(super) fn put_plain(dir: &Path, key: &str, secret: &str) -> Result<(), String> {
        let _writing = writing(dir)?;
        let body = secret_sealing::seal_active(&name_of(key), secret)?.unwrap_or_else(|| secret.as_bytes().to_vec());
        write_body(dir, &path_for(dir, key), &body)
    }

    /// Seal every plain entry in the store with `key`. Called once the key is readable, so a store
    /// written before this release stops holding plain entries. The Vault key's own file is left as
    /// it is: it cannot be sealed with itself.
    pub(super) fn seal_plain(dir: &Path, key: &crate::backend::vault::seal::Key) -> Result<(), String> {
        seal_plain_using(dir, false, |name, secret| secret_sealing::vault_seal(key, name, secret))
    }

    /// Whether any entry is still a plain file (the Vault key's own only when `include_root`).
    pub(super) fn has_plain(dir: &Path, include_root: bool) -> bool {
        plain_paths(dir, include_root).next().is_some()
    }

    /// Every entry file that is still plain text. Only an entry's own file counts: a name is the
    /// SHA-256 of the key (64 hex characters), so a temp file a write left behind, or anything else
    /// in the folder, is not an entry and is never sealed as one.
    fn plain_paths(dir: &Path, include_root: bool) -> impl Iterator<Item = PathBuf> + '_ {
        let root = path_for(dir, &account_key(crate::backend::vault::seal::KEY_ID));
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(move |path| {
                if !path.is_file() || (path == &root && !include_root) {
                    return false;
                }
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return false };
                if name.len() != 64 || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return false;
                }
                let Ok(bytes) = std::fs::read(path) else { return false };
                !bytes.is_empty() && !secret_sealing::is_sealed(&bytes)
            })
    }

    fn seal_plain_using(
        dir: &Path,
        include_root: bool,
        seal: impl Fn(&str, &str) -> Result<Vec<u8>, String>,
    ) -> Result<(), String> {
        let _writing = writing(dir)?;
        let mut first_error = None;
        for path in plain_paths(dir, include_root) {
            let Ok(bytes) = std::fs::read(&path) else { continue };
            let Ok(plain) = String::from_utf8(bytes) else { continue };
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            match seal(name, &plain).and_then(|body| write_body(dir, &path, &body)) {
                Ok(()) => {}
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        match first_error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    pub(super) fn delete(dir: &Path, key: &str) -> Result<(), String> {
        let _writing = writing(dir)?;
        match std::fs::remove_file(path_for(dir, key)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("secret store delete failed: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{secret_dpapi, secret_sealing};

    #[test]
    fn a_write_over_an_entry_that_does_not_trust_this_build_replaces_it() {
        use std::cell::RefCell;
        // (calls, set results in order, delete result)
        let run = |sets: Vec<Result<(), &'static str>>, del: Result<(), &'static str>| {
            let calls = RefCell::new(Vec::new());
            let sets = RefCell::new(sets.into_iter());
            let out = replace_untrusted(
                || {
                    calls.borrow_mut().push("set");
                    sets.borrow_mut().next().unwrap()
                },
                || {
                    calls.borrow_mut().push("delete");
                    del
                },
                |e| *e == "consent",
                |e| *e == "missing",
            );
            (out, calls.into_inner())
        };
        assert_eq!(run(vec![Ok(())], Ok(())), (Ok(()), vec!["set"]));
        assert_eq!(run(vec![Err("consent"), Ok(())], Ok(())), (Ok(()), vec!["set", "delete", "set"]));
        assert_eq!(run(vec![Err("consent"), Ok(())], Err("missing")), (Ok(()), vec!["set", "delete", "set"]));
        assert_eq!(run(vec![Err("consent")], Err("locked")), (Err("locked"), vec!["set", "delete"]));
        // Any other failure is reported as it is, and nothing is deleted.
        assert_eq!(run(vec![Err("locked")], Ok(())), (Err("locked"), vec!["set"]));
    }

    #[test]
    fn needs_consent_is_told_apart_from_other_failures() {
        assert!(is_needs_consent(NEEDS_CONSENT));
        assert!(is_needs_consent(&format!("muxbus: keychain read failed: {NEEDS_CONSENT}")));
        assert!(!is_needs_consent("keychain read failed: the keychain is locked"));
    }

    /// A locked keyring is answered with what the person can do, and a read
    /// that never answers names the locked keyring too.
    #[test]
    fn a_locked_keyring_is_named_with_the_fix() {
        for message in [
            "org.freedesktop.Secret.Error.IsLocked: the collection is locked",
            "the keyring is locked",
            "Secret Service: collection not unlocked",
        ] {
            assert!(is_locked_keyring(message), "{message}");
        }
        assert!(!is_locked_keyring("keychain entry not found"));
        assert!(!is_locked_keyring("no such entry"));
        let timed = run_outcome_message("read", RunOutcome::TimedOut);
        assert!(timed.contains("unlock your keyring"), "{timed}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_codes_map_to_needs_consent_or_locked() {
        let err = |code| keyring_core::Error::PlatformFailure(Box::new(security_framework::base::Error::from_code(code)));
        assert_eq!(keychain_error("read", &err(ERR_SEC_AUTH_FAILED)), NEEDS_CONSENT);
        assert!(keychain_error("read", &err(ERR_SEC_INTERACTION_NOT_ALLOWED)).contains("locked"));
        assert!(!is_needs_consent(&keychain_error("read", &err(-25299))));
        // A delete of an item saved by another build ends in errSecInvalidOwnerEdit
        // (Keychain store 1.0.2 deletes with SecItemDelete); it is deleted by reference instead.
        assert!(untrusted_item(&err(ERR_SEC_INVALID_OWNER_EDIT)));
        assert!(!untrusted_item(&err(ERR_SEC_INTERACTION_NOT_ALLOWED)));
        assert!(!is_needs_consent(&keychain_error("read", &keyring_core::Error::NoEntry)));
    }

    /// Against the real login keychain: an `agentmux` entry that trusts no
    /// app (as one saved by an older srv looks to this build) is reported as
    /// NEEDS_CONSENT at once, with no dialog, and a write replaces it with one
    /// this build can read. `cargo test -p agentmux-srv-core -- --ignored needs_consent_live`
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "uses the real login keychain"]
    fn needs_consent_live_against_the_login_keychain() {
        let id = format!("test-needs-consent-{}", uuid::Uuid::new_v4().simple());
        let account = account_key(&id);
        let added = std::process::Command::new("/usr/bin/security")
            .args(["add-generic-password", "-s", SERVICE, "-a", &account, "-w", "old", "-T", ""])
            .status()
            .unwrap();
        assert!(added.success());
        let started = std::time::Instant::now();
        let read = get_optional(&id).map(|v| v.map(|z| z.to_string()));
        let fast = started.elapsed() < std::time::Duration::from_secs(2);
        let lenient = get_optional_if_trusted(&id).map(|v| v.map(|z| z.to_string()));
        let replaced = put(&id, "new");
        let after = get_optional(&id).map(|v| v.map(|z| z.to_string()));
        let _ = delete(&id);
        assert!(matches!(&read, Err(e) if is_needs_consent(e)), "{read:?}");
        assert!(fast, "no dialog was waited on");
        assert_eq!(lenient, Ok(None), "an entry this build may not read counts as absent");
        assert_eq!(replaced, Ok(()));
        assert_eq!(after, Ok(Some("new".to_string())));
    }

    #[test]
    fn file_store_round_trips_overwrites_and_deletes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("secrets");
        file::prepare_dir(&dir).unwrap();
        let key = account_key("abc");
        assert!(file::get_optional(&dir, &key).unwrap().is_none());
        file::put(&dir, &key, "first").unwrap();
        assert_eq!(file::get_optional(&dir, &key).unwrap().as_deref().map(String::as_str), Some("first"));
        file::put(&dir, &key, "second").unwrap();
        assert_eq!(file::get_optional(&dir, &key).unwrap().as_deref().map(String::as_str), Some("second"));
        file::delete(&dir, &key).unwrap();
        assert!(file::get_optional(&dir, &key).unwrap().is_none());
        // Deleting what isn't there is fine, as with the keychain.
        file::delete(&dir, &key).unwrap();
        // Only the entries themselves are left: no temp files.
        file::put(&dir, &key, "x").unwrap();
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|name| name != file::LOCK_FILE)
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
    }

    /// What another srv sharing the folder does: its own handle on the lock file, held with the OS lock.
    fn hold_the_folder_lock_like_another_process(dir: &Path) -> std::fs::File {
        let other = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join(file::LOCK_FILE)).unwrap();
        other.lock().unwrap();
        other
    }

    #[test]
    fn a_writer_waits_while_another_process_holds_the_folder_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let key = account_key("abc");
        file::put(&dir, &key, "old").unwrap();
        let other = hold_the_folder_lock_like_another_process(&dir);
        // While the other process writes, this one's turn is refused, and nothing is overwritten.
        let refused = file::writing_within(&dir, std::time::Duration::from_millis(50));
        assert!(refused.is_err(), "a second writer took the turn");
        assert_eq!(file::get_optional(&dir, &key).unwrap().as_deref().map(String::as_str), Some("old"));
        // A put started now waits for the other process to finish, then writes.
        let writer = {
            let (dir, key) = (dir.clone(), key.clone());
            std::thread::spawn(move || file::put(&dir, &key, "new"))
        };
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(file::get_optional(&dir, &key).unwrap().as_deref().map(String::as_str), Some("old"), "the put did not wait");
        drop(other);
        writer.join().unwrap().unwrap();
        assert_eq!(file::get_optional(&dir, &key).unwrap().as_deref().map(String::as_str), Some("new"));
    }

    #[test]
    fn a_sealing_pass_and_a_delete_wait_for_the_other_process_too() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let key = account_key("abc");
        file::put(&dir, &key, "kept").unwrap();
        let other = hold_the_folder_lock_like_another_process(&dir);
        let deleter = {
            let (dir, key) = (dir.clone(), key.clone());
            std::thread::spawn(move || file::delete(&dir, &key))
        };
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert!(file::get_optional(&dir, &key).unwrap().is_some(), "the delete did not wait");
        drop(other);
        deleter.join().unwrap().unwrap();
        assert!(file::get_optional(&dir, &key).unwrap().is_none());
    }

    #[test]
    fn the_lock_file_is_not_an_entry_and_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        file::put(&dir, &account_key("abc"), "x").unwrap();
        assert!(dir.join(file::LOCK_FILE).is_file());
        file::delete(&dir, &account_key("abc")).unwrap();
        assert!(dir.join(file::LOCK_FILE).is_file(), "the lock file is never removed");
    }

    #[test]
    fn file_store_entries_are_separate_and_named_by_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        // Keys with separators and traversal text stay inside the directory.
        let (a, b) = ("muxbus:global", "browser-auth:id:../../etc/passwd");
        file::put(&dir, a, "A").unwrap();
        file::put(&dir, b, "B").unwrap();
        assert_eq!(file::get_optional(&dir, a).unwrap().as_deref().map(String::as_str), Some("A"));
        assert_eq!(file::get_optional(&dir, b).unwrap().as_deref().map(String::as_str), Some("B"));
        for key in [a, b] {
            let p = file::path_for(&dir, key);
            assert_eq!(p.parent(), Some(dir.as_path()));
            let name = p.file_name().unwrap().to_str().unwrap().to_string();
            assert_eq!(name.len(), 64);
            assert!(name.bytes().all(|c| c.is_ascii_hexdigit()));
        }
    }

    /// What a test seals with: the fake DPAPI, so no `systemd-creds` and no Windows is needed.
    fn fake_seal(name: &str, secret: &str) -> Result<Option<Vec<u8>>, String> {
        secret_sealing::seal_dpapi(&secret_dpapi::fake::Fake::working(), secret_dpapi::Scope::User, name, secret).map(Some)
    }

    fn fake_open(name: &str, body: Vec<u8>) -> Result<Zeroizing<String>, String> {
        secret_sealing::open_with(&secret_sealing::SystemCreds, &secret_dpapi::fake::Fake::working(), name, body)
    }

    fn plain_dir() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("secrets");
        file::prepare_dir(&dir).unwrap();
        (tmp, dir)
    }

    #[test]
    fn startup_seals_every_plain_entry_the_vault_key_included_and_only_once() {
        let (_tmp, dir) = plain_dir();
        let root = account_key("vault-key");
        std::fs::write(file::path_for(&dir, &root), b"0123abcd").unwrap();
        std::fs::write(file::path_for(&dir, "muxbus:global"), b"plain-token").unwrap();

        assert_eq!(file::seal_plain_with(&dir, &fake_seal, &fake_open).unwrap(), 2);
        for (key, value) in [(root.as_str(), "0123abcd"), ("muxbus:global", "plain-token")] {
            let body = std::fs::read(file::path_for(&dir, key)).unwrap();
            assert!(body.starts_with(secret_sealing::DPAPI_MARKER), "{key} is sealed");
            assert!(!String::from_utf8_lossy(&body).contains(value), "{key} holds no plain text");
            let name = file::path_for(&dir, key).file_name().unwrap().to_string_lossy().into_owned();
            assert_eq!(fake_open(&name, body).unwrap().as_str(), value);
        }
        assert_eq!(file::seal_plain_with(&dir, &fake_seal, &fake_open).unwrap(), 0, "a sealed entry is not sealed again");
    }

    #[test]
    fn startup_leaves_a_temp_file_and_a_file_this_store_did_not_make_alone() {
        let (_tmp, dir) = plain_dir();
        std::fs::write(dir.join(".tmp-0123456789abcdef"), b"half a secret").unwrap();
        std::fs::write(dir.join("README"), b"not an entry").unwrap();
        assert_eq!(file::seal_plain_with(&dir, &fake_seal, &fake_open).unwrap(), 0);
        assert_eq!(std::fs::read(dir.join(".tmp-0123456789abcdef")).unwrap(), b"half a secret");
        assert_eq!(std::fs::read(dir.join("README")).unwrap(), b"not an entry");
    }

    #[test]
    fn an_entry_that_cannot_be_sealed_stays_as_it_was_and_the_others_are_sealed() {
        let (_tmp, dir) = plain_dir();
        std::fs::write(file::path_for(&dir, "a"), b"value-a").unwrap();
        std::fs::write(file::path_for(&dir, "b"), b"value-b").unwrap();
        let bad = file::path_for(&dir, "a").file_name().unwrap().to_string_lossy().into_owned();
        let seal = |name: &str, secret: &str| if name == bad { Err("no key".to_string()) } else { fake_seal(name, secret) };
        assert_eq!(file::seal_plain_with(&dir, &seal, &fake_open).unwrap(), 1);
        assert_eq!(std::fs::read(file::path_for(&dir, "a")).unwrap(), b"value-a", "left exactly as it was");
        assert!(std::fs::read(file::path_for(&dir, "b")).unwrap().starts_with(secret_sealing::DPAPI_MARKER));
    }

    #[test]
    fn a_sealed_value_that_does_not_open_back_is_never_written_over_the_plain_one() {
        let (_tmp, dir) = plain_dir();
        std::fs::write(file::path_for(&dir, "a"), b"value-a").unwrap();
        let wrong = |_: &str, _: Vec<u8>| Ok(Zeroizing::new("something else".to_string()));
        assert!(file::seal_plain_with(&dir, &fake_seal, &wrong).is_err());
        assert_eq!(std::fs::read(file::path_for(&dir, "a")).unwrap(), b"value-a");
    }

    #[test]
    fn with_no_way_to_seal_the_store_is_left_alone() {
        let (_tmp, dir) = plain_dir();
        std::fs::write(file::path_for(&dir, "a"), b"value-a").unwrap();
        assert_eq!(file::seal_plain_with(&dir, &|_: &str, _: &str| Ok(None), &fake_open).unwrap(), 0);
        assert_eq!(std::fs::read(file::path_for(&dir, "a")).unwrap(), b"value-a");
    }

    #[test]
    fn an_entry_another_server_rewrote_while_it_was_being_sealed_is_left_as_that_server_wrote_it() {
        let (_tmp, dir) = plain_dir();
        let path = file::path_for(&dir, "a");
        std::fs::write(&path, b"old-value").unwrap();
        // The sealing way is asked after the file was read: a rotation lands in between.
        let seal = |name: &str, secret: &str| {
            std::fs::write(&path, b"rotated-value").unwrap();
            fake_seal(name, secret)
        };
        assert_eq!(file::seal_plain_with(&dir, &seal, &fake_open).unwrap(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), b"rotated-value", "the stale value does not replace it");
    }

    #[test]
    fn a_partial_pass_says_how_many_were_sealed_and_why_one_was_not() {
        let (_tmp, dir) = plain_dir();
        std::fs::write(file::path_for(&dir, "a"), b"value-a").unwrap();
        std::fs::write(file::path_for(&dir, "b"), b"value-b").unwrap();
        let a_name = file::path_for(&dir, "a").file_name().unwrap().to_str().unwrap().to_string();
        let seal = |name: &str, secret: &str| if name == a_name { Err("cannot seal this one".to_string()) } else { fake_seal(name, secret) };
        let (sealed, problem) = file::seal_plain_counting(&dir, &seal, &fake_open).unwrap();
        assert_eq!(sealed, 1);
        assert_eq!(problem.as_deref(), Some("cannot seal this one"));
        assert_eq!(std::fs::read(file::path_for(&dir, "a")).unwrap(), b"value-a", "the one that failed stays as it was");
    }

    #[test]
    fn a_file_store_entry_is_sealed_with_the_vault_key_and_the_key_entry_stays_plain() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("secrets");
        file::prepare_dir(&dir).unwrap();
        crate::backend::vault::seal::use_test_key();
        file::put(&dir, "muxbus:global", "token-123").unwrap();
        let body = std::fs::read(file::path_for(&dir, "muxbus:global")).unwrap();
        assert!(body.starts_with(crate::identity::secret_sealing::VAULT_MARKER), "sealed, not plain");
        assert!(!String::from_utf8_lossy(&body).contains("token-123"), "no plain text in the file");
        assert_eq!(file::get_optional(&dir, "muxbus:global").unwrap().unwrap().as_str(), "token-123");
        // The Vault key's own entry is what opens the others: it is never sealed, and never could be.
        let root = account_key(crate::backend::vault::seal::KEY_ID);
        file::put(&dir, &root, "abcd").unwrap();
        assert_eq!(std::fs::read(file::path_for(&dir, &root)).unwrap(), b"abcd");
    }

    #[test]
    fn a_plain_entry_is_sealed_when_the_key_is_read() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("secrets");
        file::prepare_dir(&dir).unwrap();
        // An entry an older install left as a plain 0600 file.
        std::fs::write(file::path_for(&dir, "muxbus:global"), b"plain-token").unwrap();
        crate::backend::vault::seal::use_test_key();
        let key = crate::backend::vault::seal::cached().expect("the test key");
        file::seal_plain(&dir, &key).unwrap();
        let body = std::fs::read(file::path_for(&dir, "muxbus:global")).unwrap();
        assert!(body.starts_with(crate::identity::secret_sealing::VAULT_MARKER));
        assert!(!String::from_utf8_lossy(&body).contains("plain-token"));
        assert_eq!(file::get_optional(&dir, "muxbus:global").unwrap().unwrap().as_str(), "plain-token");
    }

    #[test]
    fn reading_the_vault_key_seals_the_file_store() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("secrets");
        // Another test in the same process may own the one global store; then this test has nothing to check.
        if use_file_store(dir.clone()).is_err() {
            return;
        }
        // A key another test in this process already read would seal the write below; nothing to check then.
        if crate::backend::vault::seal::cached().is_some() {
            return;
        }
        put("muxbus:global", "plain-token").unwrap();
        let entry = file::path_for(&dir, &account_key("muxbus:global"));
        assert_eq!(std::fs::read(&entry).unwrap(), b"plain-token", "written before the key was read");
        let _key = crate::backend::vault::seal::key(true).unwrap();
        let body = std::fs::read(&entry).unwrap();
        assert!(body.starts_with(crate::identity::secret_sealing::VAULT_MARKER), "sealed once the key is read");
        assert_eq!(get("muxbus:global").unwrap().as_str(), "plain-token");
    }

    #[test]
    fn a_temp_file_is_not_an_entry_and_is_never_sealed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("secrets");
        file::prepare_dir(&dir).unwrap();
        crate::backend::vault::seal::use_test_key();
        let key = crate::backend::vault::seal::cached().expect("the test key");
        // A write's temp file, left behind by a crash: a name that is not an entry's 64 hex characters.
        let leftover = dir.join(".tmp-a-write-that-never-finished");
        std::fs::write(&leftover, b"partial").unwrap();
        assert!(!file::has_plain(&dir, false), "a temp file does not make the store look unsealed");
        file::seal_plain(&dir, &key).unwrap();
        assert_eq!(std::fs::read(&leftover).unwrap(), b"partial", "and the pass leaves it alone");
    }

    #[cfg(unix)]
    #[test]
    fn file_store_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("secrets");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        // An existing, wider directory is tightened.
        file::prepare_dir(&dir).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        file::put(&dir, "k", "v").unwrap();
        assert_eq!(mode(&file::path_for(&dir, "k")), 0o600);
    }

    #[cfg(windows)]
    #[test]
    fn file_store_is_owner_only() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("secrets");
        file::prepare_dir(&dir).unwrap();
        file::put(&dir, "k", "v").unwrap();
        for path in [file::path_for(&dir, "k"), dir] {
            let sddl = agentmux_common::owner_only::sddl_of(&path).unwrap();
            assert!(!sddl.contains(";;;BA)"), "{sddl}");
            assert!(agentmux_common::owner_only::others_who_can_open(&path).unwrap().is_empty(), "{sddl}");
        }
    }

    #[test]
    fn an_isolated_home_keeps_its_secrets_in_files_unless_the_keychain_is_asked_for() {
        use std::ffi::OsStr;
        let shared = Some(PathBuf::from("/iso/shared"));
        let over = Some(OsStr::new("/iso"));
        assert_eq!(isolated_secrets_dir(over, None, shared.clone()), Some(PathBuf::from("/iso/shared/secrets")));
        assert_eq!(isolated_secrets_dir(over, Some("file"), shared.clone()), Some(PathBuf::from("/iso/shared/secrets")));
        assert_eq!(isolated_secrets_dir(over, Some(" Keychain "), shared.clone()), None, "a test of the keychain asks for it");
        assert_eq!(isolated_secrets_dir(None, None, shared.clone()), None, "the person's own instance keeps the keychain");
        assert_eq!(isolated_secrets_dir(Some(OsStr::new("")), None, shared.clone()), None, "an empty override is none");
        assert_eq!(isolated_secrets_dir(over, None, None), Some(PathBuf::from("/iso").join("shared").join("secrets")), "started with only the override: its own shared folder");
    }

    #[test]
    fn account_key_is_namespaced() {
        assert_eq!(account_key("abc123"), "acct:abc123");
    }

    const SHORT: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(10);

    /// A fake platform read: counts how often it's called, and each call
    /// blocks until `open`, like a read held by an unanswered dialog.
    struct Gate {
        calls: std::sync::atomic::AtomicUsize,
        open: Mutex<bool>,
        opened: Condvar,
    }

    impl Gate {
        fn new() -> Arc<Self> {
            Arc::new(Self { calls: Default::default(), open: Mutex::new(false), opened: Condvar::new() })
        }
        fn read(self: &Arc<Self>, value: &'static str) -> impl FnOnce() -> ReadResult + Send + 'static {
            let gate = self.clone();
            move || {
                gate.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                drop(gate.opened.wait_while(lock(&gate.open), |open| !*open).unwrap());
                Ok(Some(Zeroizing::new(value.to_string())))
            }
        }
        fn open(&self) {
            *lock(&self.open) = true;
            self.opened.notify_all();
        }
        fn calls(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn secret(value: &str) -> ReadResult {
        Ok(Some(Zeroizing::new(value.to_string())))
    }

    #[test]
    fn a_read_that_finishes_in_time_returns_its_value() {
        let reads = SharedReads::new();
        assert_eq!(reads.read("a", LONG, || secret("v")), Ok(secret("v")));
        assert_eq!(reads.read("b", LONG, || Ok(None)), Ok(Ok(None)));
    }

    #[test]
    fn retries_behind_an_unanswered_read_share_it_instead_of_queueing_more() {
        // 2026-10-08: once-a-minute retries behind one open dialog queued a
        // read each, and every Deny showed the next one's dialog.
        let reads = SharedReads::new();
        let gate = Gate::new();
        for _ in 0..5 {
            assert_eq!(reads.read("muxbus", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
        }
        std::thread::sleep(SHORT);
        assert_eq!(gate.calls(), 1, "each retry started its own platform read");
        gate.open();
    }

    #[test]
    fn callers_that_join_a_read_all_get_its_answer() {
        let reads = Arc::new(SharedReads::new());
        let gate = Gate::new();
        let waiters: Vec<_> = (0..3)
            .map(|_| {
                let (reads, read) = (reads.clone(), gate.read("secret"));
                std::thread::spawn(move || reads.read("acct", LONG, read))
            })
            .collect();
        std::thread::sleep(Duration::from_millis(300)); // all three are waiting
        gate.open();
        for waiter in waiters {
            assert_eq!(waiter.join().unwrap(), Ok(secret("secret")));
        }
        assert_eq!(gate.calls(), 1);
    }

    #[test]
    fn a_read_after_the_answer_reads_again() {
        // No caching: a later read must see a later value.
        let reads = SharedReads::new();
        let gate = Gate::new();
        gate.open();
        assert_eq!(reads.read("acct", LONG, gate.read("v")), Ok(secret("v")));
        assert_eq!(reads.read("acct", LONG, gate.read("v")), Ok(secret("v")));
        assert_eq!(gate.calls(), 2);
    }

    #[test]
    fn accounts_are_read_separately() {
        let reads = SharedReads::new();
        let gate = Gate::new();
        assert_eq!(reads.read("a", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
        assert_eq!(reads.read("b", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
        std::thread::sleep(SHORT);
        assert_eq!(gate.calls(), 2);
        gate.open();
    }

    #[test]
    fn after_forget_the_next_read_starts_its_own_and_later_ones_share_that() {
        let reads = SharedReads::new();
        let (old, new) = (Gate::new(), Gate::new());
        assert_eq!(reads.read("acct", SHORT, old.read("before")), Err(RunOutcome::TimedOut));
        reads.forget("acct"); // a write happened
        assert_eq!(reads.read("acct", SHORT, new.read("after")), Err(RunOutcome::TimedOut));
        // The old read finishing must not drop the new one from the map.
        old.open();
        std::thread::sleep(SHORT);
        assert_eq!(reads.read("acct", SHORT, new.read("after")), Err(RunOutcome::TimedOut));
        std::thread::sleep(SHORT);
        assert_eq!((old.calls(), new.calls()), (1, 1));
        new.open();
    }

    #[test]
    fn only_a_write_that_succeeded_stops_sharing_the_waiting_read() {
        let reads = SharedReads::new();
        let gate = Gate::new();
        assert_eq!(reads.read("acct", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
        // A failed write changed nothing: retries keep joining the waiting read.
        let _ = reads.after_write("acct", Err::<(), _>("keychain write failed".to_string()));
        assert_eq!(reads.read("acct", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
        std::thread::sleep(SHORT);
        assert_eq!(gate.calls(), 1, "a failed write let a retry start a second read");
        // A write that succeeded did: the next read starts its own.
        let _ = reads.after_write("acct", Ok(()));
        assert_eq!(reads.read("acct", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
        std::thread::sleep(SHORT);
        assert_eq!(gate.calls(), 2);
        gate.open();
    }

    #[test]
    fn a_read_whose_thread_cannot_start_fails_and_does_not_block_the_next() {
        let reads = SharedReads::new();
        let refuse = |_: Box<dyn FnOnce() + Send>| Err(std::io::Error::other("no threads left"));
        let failed = reads.read_with("acct", LONG, || Ok(None), refuse).unwrap();
        assert!(failed.unwrap_err().contains("no threads left"));
        // Not left waiting on a read that never started.
        assert_eq!(reads.read("acct", LONG, || secret("v")), Ok(secret("v")));
    }

    #[test]
    fn a_panicking_read_is_reported_as_such_and_the_next_read_tries_again() {
        // A panic must not be reported as "timed out": it failed at once,
        // not after the full deadline.
        let reads = SharedReads::new();
        assert_eq!(
            reads.read("acct", LONG, || panic!("simulated worker panic")),
            Err(RunOutcome::WorkerPanicked)
        );
        assert_eq!(reads.read("acct", LONG, || Ok(None)), Ok(Ok(None)));
    }

    #[test]
    fn run_outcome_message_distinguishes_timeout_from_panic() {
        assert!(run_outcome_message("read", RunOutcome::TimedOut).contains("timed out"));
        assert!(run_outcome_message("read", RunOutcome::WorkerPanicked).contains("panicked"));
    }
}
