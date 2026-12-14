// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Sealing the file store's entries with `systemd-creds`, where the machine can
//! (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md §6).
//!
//! The file store (headless srv, containers, servers) keeps one `0600` file per entry. When `systemd-creds` is usable,
//! a file holds the entry sealed by `systemd-creds encrypt --user`, and is opened by `systemd-creds decrypt --user`. The
//! value goes by standard input and output, never in an argument or a file name; the credential's name is the entry's
//! file name (the SHA-256 of its key), so a sealed file copied under another name does not open.
//!
//! **What it protects against, plainly.** A copy of the secrets folder alone (a backup, a synced home, an image layer)
//! cannot be opened. With a TPM2 the disk taken out of the machine cannot either; with only the host key
//! (`/var/lib/systemd/credential.secret`, root only) it could be, by someone who also takes `/var/lib/systemd`. It is no
//! barrier between programs running as the same user: they can ask the same service to open it.
//!
//! **Usable** means `systemd-creds` is on the path, its systemd is 256 or later (the release that added `--user`), and a
//! round trip of a random test value works: the self-test is the gate, not the version. Where it is not usable, the file
//! store seals each entry with the Vault key instead (see [`vault_seal`]), from the moment the key is read; only the
//! Vault key's own file stays plain, because it is what opens the others. **The limit, plainly:** that file sits in the
//! same folder, so no single entry can be read on its own, but a copy of the whole secrets folder is enough to open them,
//! exactly to the protection of the folder's `0700`/`0600`. There is no silent change either way: a store that holds
//! sealed files and cannot open them reports it, and never falls back to anything else.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::time::Duration;

use agentmux_common::win32::NoWindow;
use zeroize::Zeroizing;

use super::secret_dpapi::{self, Dpapi, Scope, WindowsDpapi};

/// The first line of a sealed file. A file without it is a plain entry (written before sealing, or where it was not usable).
pub const MARKER: &[u8] = b"agentmux-sealed-v1\n";

/// The first line of a file protected by Windows DPAPI ([`secret_dpapi`]), the Windows counterpart of [`MARKER`].
pub const DPAPI_MARKER: &[u8] = b"agentmux-sealed-dpapi-v1\n";

/// The first systemd that has `systemd-creds --user`.
const MIN_SYSTEMD: u32 = 256;

/// How long one `systemd-creds` call may take: it may ask the TPM, which is slow but not minutes.
const CALL_WAIT: Duration = Duration::from_secs(20);

/// What seals and opens, so the rest can be tested without systemd.
pub trait Creds {
    /// systemd's major version, from `systemd-creds --version`.
    fn systemd_version(&self) -> Result<u32, String>;
    /// The sealed text for `plain`, bound to `name`.
    fn encrypt(&self, name: &str, plain: &[u8]) -> Result<String, String>;
    /// The value inside `sealed`, which must have been sealed for `name`.
    fn decrypt(&self, name: &str, sealed: &str) -> Result<Zeroizing<Vec<u8>>, String>;
}

/// The machine's own `systemd-creds`.
pub struct SystemCreds;

/// Runs `program`, writes `input` to its standard input and returns its standard output. A program still running at
/// [`CALL_WAIT`] is killed and reaped, so a stuck credential service leaves nothing behind.
fn run(program: &str, args: &[String], input: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    let mut command = Command::new(program);
    // Nothing of this instance's identity is passed on, and no console window opens where srv has none.
    crate::backend::pane_env::sanitize_external_std_command(&mut command);
    let mut child = command
        .no_window()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{program} could not start: {e}"))?;
    let mut stdin = child.stdin.take().ok_or_else(|| format!("{program} has no standard input"))?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let data = Zeroizing::new(input.to_vec());
    // Each pipe has its own thread, so a long value cannot fill one while this thread waits on the program.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let out_reader = std::thread::spawn(move || read_all(stdout));
    let err_reader = std::thread::spawn(move || read_all(stderr));
    let deadline = std::time::Instant::now() + CALL_WAIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!("{program} did not answer within {CALL_WAIT:?}"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => break Err(format!("{program} could not be waited for: {e}")),
        }
    };
    let _ = writer.join();
    let (out, err) = (out_reader.join().unwrap_or_else(|_| Zeroizing::new(Vec::new())), err_reader.join().unwrap_or_else(|_| Zeroizing::new(Vec::new())));
    if !status?.success() {
        let said = String::from_utf8_lossy(&err);
        return Err(format!("{program} failed: {}", said.lines().next().unwrap_or("no reason given").chars().take(200).collect::<String>()));
    }
    Ok(out)
}

fn read_all(pipe: Option<impl std::io::Read>) -> Zeroizing<Vec<u8>> {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        let _ = pipe.read_to_end(&mut bytes);
    }
    Zeroizing::new(bytes)
}

impl Creds for SystemCreds {
    fn systemd_version(&self) -> Result<u32, String> {
        let out = run("systemd-creds", &["--version".to_string()], b"")?;
        parse_version(&String::from_utf8_lossy(&out))
    }

    fn encrypt(&self, name: &str, plain: &[u8]) -> Result<String, String> {
        let args = ["encrypt", "--user", &format!("--name={name}"), "--with-key=auto", "-", "-"].map(str::to_string);
        let out = run("systemd-creds", &args, plain)?;
        let text = String::from_utf8(out.to_vec()).map_err(|_| "systemd-creds gave text that is not UTF-8".to_string())?;
        Ok(text.trim().to_string())
    }

    fn decrypt(&self, name: &str, sealed: &str) -> Result<Zeroizing<Vec<u8>>, String> {
        let args = ["decrypt", "--user", &format!("--name={name}"), "-", "-"].map(str::to_string);
        run("systemd-creds", &args, sealed.as_bytes())
    }
}

/// `systemd 257 (257.4-1)` is 257.
fn parse_version(text: &str) -> Result<u32, String> {
    text.lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|n| n.parse::<u32>().ok())
        .ok_or_else(|| "systemd-creds did not say which systemd it is".to_string())
}

/// Whether sealing can be used on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sealing {
    /// Entries written from now are sealed by `systemd-creds`.
    Sealed,
    /// Entries written from now are protected by Windows DPAPI, for this scope.
    Dpapi(Scope),
    /// `systemd-creds` is not usable (and why): the entries are sealed with the Vault key once it is read, and until
    /// then are plain `0600` files.
    Plain(String),
    /// Neither `systemd-creds` nor DPAPI is usable here, and why: the entries are sealed with the Vault key once it is
    /// read, and until then only the file's owner-only permissions protect them.
    FilesOnly(String),
}

impl Sealing {
    /// The line the startup log and `doctor` show.
    pub fn summary(&self) -> String {
        match self {
            Sealing::Sealed => "secrets: sealed by systemd-creds".to_string(),
            Sealing::Dpapi(Scope::User) => "secrets: protected by Windows DPAPI (this account only)".to_string(),
            Sealing::Dpapi(Scope::Machine) => "secrets: protected by Windows DPAPI (this machine: any account on it can open them)".to_string(),
            Sealing::Plain(why) => {
                format!("secrets: systemd-creds not usable ({why}); entries are sealed with the Vault key once it is read")
            }
            Sealing::FilesOnly(why) => {
                format!("secrets: no system sealing here ({why}); entries are sealed with the Vault key once it is read")
            }
        }
    }
}

/// The self-test: the version, then a round trip of a random value that must come back the same.
pub fn probe(creds: &dyn Creds) -> Sealing {
    let version = match creds.systemd_version() {
        Ok(v) => v,
        Err(e) => return Sealing::Plain(e),
    };
    if version < MIN_SYSTEMD {
        return Sealing::Plain(format!("systemd {version} is older than {MIN_SYSTEMD}, which added --user"));
    }
    let test = uuid::Uuid::new_v4().simple().to_string();
    let sealed = match creds.encrypt("agentmux-self-test", test.as_bytes()) {
        Ok(s) => s,
        Err(e) => return Sealing::Plain(format!("the test value could not be sealed: {e}")),
    };
    match creds.decrypt("agentmux-self-test", &sealed) {
        Ok(back) if back.as_slice() == test.as_bytes() => Sealing::Sealed,
        Ok(_) => Sealing::Plain("the test value did not come back the same".to_string()),
        Err(e) => Sealing::Plain(format!("the test value could not be opened: {e}")),
    }
}

/// How the file store seals what it writes: set once at startup by [`enable`], never by a test.
/// 0 not sealed, 1 `systemd-creds`, 2 Windows DPAPI for this account, 3 Windows DPAPI for this machine.
static WAY: AtomicU8 = AtomicU8::new(0);

/// What [`enable`] found, kept for the start-up log, which is not running yet when the store is chosen.
static FOUND: std::sync::OnceLock<Sealing> = std::sync::OnceLock::new();

/// What [`note_migration`] was told at startup, for the same log.
static MIGRATED: AtomicUsize = AtomicUsize::new(0);
static MIGRATION_PROBLEM: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// What this machine can seal with: DPAPI on Windows, `systemd-creds` on Linux (the self-test is the gate), and on any
/// other system, files only.
pub fn probe_this_machine() -> Sealing {
    if cfg!(windows) {
        return match secret_dpapi::probe(&WindowsDpapi) {
            Ok(scope) => Sealing::Dpapi(scope),
            Err(why) => Sealing::FilesOnly(format!("Windows DPAPI is not usable: {why}")),
        };
    }
    if cfg!(target_os = "linux") {
        return probe(&SystemCreds);
    }
    Sealing::FilesOnly("this system has no sealing for files; its keychain is the protected store, chosen with --secret-store keychain".to_string())
}

/// Tries sealing on this machine and, where it works, seals what the file store writes from now on.
pub fn enable() -> Sealing {
    let sealing = probe_this_machine();
    let way = match sealing {
        Sealing::Sealed => 1,
        Sealing::Dpapi(Scope::User) => 2,
        Sealing::Dpapi(Scope::Machine) => 3,
        Sealing::Plain(_) | Sealing::FilesOnly(_) => 0,
    };
    WAY.store(way, Ordering::Relaxed);
    let _ = FOUND.set(sealing.clone());
    sealing
}

/// Records what the startup pass that seals the entries older builds left plain did: how many it sealed, and the first
/// reason one could not be.
pub fn note_migration(sealed: usize, problem: Option<String>) {
    MIGRATED.store(sealed, Ordering::Relaxed);
    if let Some(problem) = problem {
        let _ = MIGRATION_PROBLEM.set(problem);
    }
}

/// The line for the start-up log: what [`enable`] found, or that sealing was not tried (not headless, or not the file store).
pub fn summary() -> String {
    let mut line = FOUND.get().map_or_else(|| "secrets: sealing not used".to_string(), Sealing::summary);
    let sealed = MIGRATED.load(Ordering::Relaxed);
    if sealed > 0 {
        line.push_str(&format!("; {sealed} entries an older build left plain are sealed now"));
    }
    if let Some(problem) = MIGRATION_PROBLEM.get() {
        line.push_str(&format!("; some entries could not be sealed and stay as they were: {problem}"));
    }
    line
}

/// Whether the file store seals what it writes.
pub fn active() -> bool {
    WAY.load(Ordering::Relaxed) != 0
}

/// The bytes of a sealed file for `secret`, bound to `name`, by the way startup chose; `None` where the store writes the
/// value as it is.
pub fn seal_active(name: &str, secret: &str) -> Result<Option<Vec<u8>>, String> {
    match WAY.load(Ordering::Relaxed) {
        1 => seal(&SystemCreds, name, secret).map(Some),
        2 => seal_dpapi(&WindowsDpapi, Scope::User, name, secret).map(Some),
        3 => seal_dpapi(&WindowsDpapi, Scope::Machine, name, secret).map(Some),
        _ => Ok(None),
    }
}

/// The bytes of a file DPAPI protected for `secret`, bound to `name`.
pub fn seal_dpapi(dpapi: &dyn Dpapi, scope: Scope, name: &str, secret: &str) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    let blob = dpapi.protect(name, secret.as_bytes(), scope).map_err(|e| format!("secret store write failed: could not protect the entry: {e}"))?;
    let mut bytes = DPAPI_MARKER.to_vec();
    bytes.extend_from_slice(base64::engine::general_purpose::STANDARD.encode(blob).as_bytes());
    Ok(bytes)
}

/// The bytes of a sealed file for `secret`, bound to `name`.
pub fn seal(creds: &dyn Creds, name: &str, secret: &str) -> Result<Vec<u8>, String> {
    let sealed = creds.encrypt(name, secret.as_bytes()).map_err(|e| format!("secret store write failed: could not seal the entry: {e}"))?;
    let mut bytes = MARKER.to_vec();
    bytes.extend_from_slice(sealed.as_bytes());
    Ok(bytes)
}

/// The value in a file's bytes: opened when sealed, as it is when plain. A sealed file that cannot be opened is an
/// error, never read as plain text.
pub fn open(creds: &dyn Creds, name: &str, bytes: Vec<u8>) -> Result<Zeroizing<String>, String> {
    open_with(creds, &WindowsDpapi, name, bytes)
}

/// [`open`] with the DPAPI in hand too, so a test can open a file DPAPI protected without Windows.
pub fn open_with(creds: &dyn Creds, dpapi: &dyn Dpapi, name: &str, bytes: Vec<u8>) -> Result<Zeroizing<String>, String> {
    let utf8 = |plain: Vec<u8>| String::from_utf8(plain).map(Zeroizing::new).map_err(|_| "secret store read failed: the entry is not valid UTF-8".to_string());
    if let Some(sealed) = bytes.strip_prefix(DPAPI_MARKER) {
        use base64::Engine as _;
        let blob = base64::engine::general_purpose::STANDARD
            .decode(sealed)
            .map_err(|_| "secret store read failed: the protected entry is damaged".to_string())?;
        let plain = dpapi
            .unprotect(name, &blob)
            .map_err(|e| format!("secret store read failed: this entry is protected by Windows DPAPI and cannot be opened here: {e}"))?;
        return utf8(plain.to_vec());
    }
    let Some(sealed) = bytes.strip_prefix(MARKER) else {
        return utf8(bytes);
    };
    let sealed = std::str::from_utf8(sealed).map_err(|_| "secret store read failed: the sealed entry is damaged".to_string())?;
    let plain = creds
        .decrypt(name, sealed)
        .map_err(|e| format!("secret store read failed: this entry is sealed by systemd-creds and cannot be opened here: {e}"))?;
    utf8(plain.to_vec())
}

/// Whether a file's bytes are an entry a sealing way wrote (`systemd-creds`, DPAPI or the Vault key), rather than a plain one.
pub fn is_sealed(bytes: &[u8]) -> bool {
    bytes.starts_with(MARKER) || bytes.starts_with(DPAPI_MARKER) || bytes.starts_with(VAULT_MARKER)
}

/// The first line of a file the Vault key sealed: the fallback where `systemd-creds` is not usable, so a headless
/// file store holds no plain entry once the key is readable.
pub const VAULT_MARKER: &[u8] = b"agentmux-sealed-vault-v1\n";

/// The bytes of a file sealed with the Vault key, bound to `name` (its file name, so a sealed file copied under
/// another name does not open).
pub fn vault_seal(key: &crate::backend::vault::seal::Key, name: &str, secret: &str) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    let parts = crate::backend::vault::seal::Parts(std::collections::BTreeMap::from([("value".to_string(), secret.to_string())]));
    let sealed = crate::backend::vault::seal::seal(key, &format!("secret-store:{name}"), &parts)
        .map_err(|e| format!("secret store write failed: could not seal the entry with the Vault key: {e}"))?;
    let mut bytes = VAULT_MARKER.to_vec();
    bytes.extend_from_slice(base64::engine::general_purpose::STANDARD.encode(sealed).as_bytes());
    Ok(bytes)
}

/// The value in a file the Vault key sealed. A key that cannot be read is an error, never read as plain text.
pub fn vault_open(name: &str, bytes: Vec<u8>) -> Result<Zeroizing<String>, String> {
    let key = crate::backend::vault::seal::key(false)
        .map_err(|e| format!("secret store read failed: this entry is sealed with the Vault key, which cannot be read: {e}"))?;
    vault_open_with(&key, name, bytes)
}

/// [`vault_open`] with the key given (a restore checking its candidate key against the file store).
pub(crate) fn vault_open_with(key: &crate::backend::vault::seal::Key, name: &str, bytes: Vec<u8>) -> Result<Zeroizing<String>, String> {
    use base64::Engine as _;
    let sealed = bytes
        .strip_prefix(VAULT_MARKER)
        .ok_or_else(|| "secret store read failed: this entry is not sealed with the Vault key".to_string())?;
    let sealed = base64::engine::general_purpose::STANDARD
        .decode(sealed)
        .map_err(|_| "secret store read failed: the sealed entry is damaged".to_string())?;
    let parts = crate::backend::vault::seal::open(key, &format!("secret-store:{name}"), &sealed)
        .map_err(|e| format!("secret store read failed: this entry is sealed with the Vault key and cannot be opened: {e}"))?;
    parts
        .0
        .get("value")
        .cloned()
        .map(Zeroizing::new)
        .ok_or_else(|| "secret store read failed: the sealed entry has no value".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in that "seals" by hex, bound to the name, so a wrong name fails as systemd's does.
    struct Fake {
        version: Result<u32, String>,
        broken_round_trip: bool,
        fail_decrypt: bool,
    }

    impl Fake {
        fn working() -> Self {
            Fake { version: Ok(257), broken_round_trip: false, fail_decrypt: false }
        }
    }

    impl Creds for Fake {
        fn systemd_version(&self) -> Result<u32, String> {
            self.version.clone()
        }
        fn encrypt(&self, name: &str, plain: &[u8]) -> Result<String, String> {
            Ok(format!("{name}.{}", hex::encode(plain)))
        }
        fn decrypt(&self, name: &str, sealed: &str) -> Result<Zeroizing<Vec<u8>>, String> {
            if self.fail_decrypt {
                return Err("no key".to_string());
            }
            let (bound, body) = sealed.split_once('.').ok_or("damaged")?;
            if bound != name {
                return Err("the credential is for another name".to_string());
            }
            let mut plain = hex::decode(body).map_err(|e| e.to_string())?;
            if self.broken_round_trip {
                plain.push(b'x');
            }
            Ok(Zeroizing::new(plain))
        }
    }

    #[test]
    fn the_version_is_read_from_systemds_first_line() {
        assert_eq!(parse_version("systemd 257 (257.4-1)\n+PAM +AUDIT").unwrap(), 257);
        assert_eq!(parse_version("systemd 255 (255.4-1ubuntu8)").unwrap(), 255);
        assert!(parse_version("").is_err());
        assert!(parse_version("something else entirely").is_err());
    }

    #[test]
    fn a_working_systemd_with_a_round_trip_is_usable() {
        assert_eq!(probe(&Fake::working()), Sealing::Sealed);
    }

    #[test]
    fn an_older_systemd_keeps_the_plain_files_and_says_why() {
        let Sealing::Plain(why) = probe(&Fake { version: Ok(255), ..Fake::working() }) else { panic!("255 has no --user") };
        assert!(why.contains("255") && why.contains("256"), "{why}");
    }

    #[test]
    fn the_round_trip_is_the_gate_not_the_version() {
        assert!(matches!(probe(&Fake { broken_round_trip: true, ..Fake::working() }), Sealing::Plain(_)));
        assert!(matches!(probe(&Fake { fail_decrypt: true, ..Fake::working() }), Sealing::Plain(_)));
        assert!(matches!(probe(&Fake { version: Err("systemd-creds could not start".into()), ..Fake::working() }), Sealing::Plain(_)));
    }

    #[test]
    fn the_summary_names_the_store() {
        assert_eq!(Sealing::Sealed.summary(), "secrets: sealed by systemd-creds");
        assert_eq!(
            Sealing::Plain("no tpm".into()).summary(),
            "secrets: systemd-creds not usable (no tpm); entries are sealed with the Vault key once it is read"
        );
    }

    #[test]
    fn a_sealed_file_opens_to_the_value_and_holds_no_plain_text() {
        let bytes = seal(&Fake::working(), "abc", "sk-secret-value").unwrap();
        assert!(bytes.starts_with(MARKER));
        assert!(!String::from_utf8_lossy(&bytes).contains("sk-secret-value"));
        assert_eq!(open(&Fake::working(), "abc", bytes).unwrap().as_str(), "sk-secret-value");
    }

    #[test]
    fn a_sealed_file_copied_under_another_name_does_not_open() {
        let bytes = seal(&Fake::working(), "abc", "sk-secret-value").unwrap();
        assert!(open(&Fake::working(), "other", bytes).is_err());
    }

    #[test]
    fn a_plain_file_is_still_read_as_it_is() {
        assert_eq!(open(&Fake::working(), "abc", b"sk-plain-value".to_vec()).unwrap().as_str(), "sk-plain-value");
    }

    #[test]
    fn a_sealed_file_that_cannot_be_opened_is_an_error_and_never_read_as_plain_text() {
        let bytes = seal(&Fake::working(), "abc", "sk-secret-value").unwrap();
        let err = open(&Fake { fail_decrypt: true, ..Fake::working() }, "abc", bytes).unwrap_err();
        assert!(err.contains("sealed by systemd-creds") && !err.contains("sk-secret-value"), "{err}");
    }

    #[test]
    fn the_summary_says_how_the_entries_are_kept_on_each_way() {
        assert_eq!(Sealing::Dpapi(Scope::User).summary(), "secrets: protected by Windows DPAPI (this account only)");
        assert!(Sealing::Dpapi(Scope::Machine).summary().contains("any account on it can open them"));
        let files = Sealing::FilesOnly("no sealing".into()).summary();
        assert!(files.contains("no system sealing here") && files.contains("no sealing") && files.contains("sealed with the Vault key"), "{files}");
    }

    #[test]
    fn a_dpapi_file_opens_to_the_value_and_holds_no_plain_text() {
        let fake = secret_dpapi::fake::Fake::working();
        let bytes = seal_dpapi(&fake, Scope::User, "abc", "sk-secret-value").unwrap();
        assert!(bytes.starts_with(DPAPI_MARKER) && is_sealed(&bytes));
        assert!(!String::from_utf8_lossy(&bytes).contains("sk-secret-value"));
        assert_eq!(open_with(&Fake::working(), &fake, "abc", bytes).unwrap().as_str(), "sk-secret-value");
    }

    #[test]
    fn a_dpapi_file_copied_under_another_name_does_not_open() {
        let fake = secret_dpapi::fake::Fake::working();
        let bytes = seal_dpapi(&fake, Scope::User, "abc", "sk-secret-value").unwrap();
        assert!(open_with(&Fake::working(), &fake, "other", bytes).is_err());
    }

    #[test]
    fn a_dpapi_file_that_cannot_be_opened_is_an_error_and_never_read_as_plain_text() {
        let bytes = seal_dpapi(&secret_dpapi::fake::Fake::working(), Scope::User, "abc", "sk-secret-value").unwrap();
        let broken = secret_dpapi::fake::Fake { fail_unprotect: true, ..secret_dpapi::fake::Fake::working() };
        let err = open_with(&Fake::working(), &broken, "abc", bytes).unwrap_err();
        assert!(err.contains("Windows DPAPI") && !err.contains("sk-secret-value"), "{err}");
    }

    #[test]
    fn a_plain_file_is_not_sealed_and_still_opens_beside_dpapi() {
        assert!(!is_sealed(b"sk-plain-value"));
        let fake = secret_dpapi::fake::Fake::working();
        assert_eq!(open_with(&Fake::working(), &fake, "abc", b"sk-plain-value".to_vec()).unwrap().as_str(), "sk-plain-value");
    }

    #[cfg(not(windows))]
    #[test]
    fn a_dpapi_file_on_another_system_is_an_error_naming_dpapi() {
        let bytes = seal_dpapi(&secret_dpapi::fake::Fake::working(), Scope::User, "abc", "sk-secret-value").unwrap();
        let err = open(&Fake::working(), "abc", bytes).unwrap_err();
        assert!(err.contains("Windows DPAPI"), "{err}");
    }

    #[test]
    fn sealing_is_off_until_startup_turns_it_on() {
        assert!(!active());
    }

    #[test]
    fn a_file_sealed_with_the_vault_key_opens_and_holds_no_plain_text() {
        crate::backend::vault::seal::use_test_key();
        let key = crate::backend::vault::seal::cached().expect("the test key");
        let bytes = vault_seal(&key, "abc", "sk-secret-value").unwrap();
        assert!(bytes.starts_with(VAULT_MARKER));
        assert!(!String::from_utf8_lossy(&bytes).contains("sk-secret-value"));
        assert_eq!(vault_open("abc", bytes).unwrap().as_str(), "sk-secret-value");
    }

    #[test]
    fn a_vault_sealed_file_copied_under_another_name_does_not_open() {
        crate::backend::vault::seal::use_test_key();
        let key = crate::backend::vault::seal::cached().expect("the test key");
        let bytes = vault_seal(&key, "abc", "sk-secret-value").unwrap();
        assert!(vault_open("other", bytes).is_err());
    }

    #[test]
    fn a_plain_file_is_not_mistaken_for_a_vault_sealed_one() {
        assert!(vault_open("abc", b"sk-plain-value".to_vec()).is_err());
    }
}
