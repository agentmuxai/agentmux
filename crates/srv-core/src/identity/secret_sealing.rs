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
//! round trip of a random test value works: the self-test is the gate, not the version. Otherwise the store stays plain
//! files, and says why. There is no silent change either way: a store that holds sealed files and cannot open them
//! reports it, and never falls back to anything else.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use zeroize::Zeroizing;

/// The first line of a sealed file. A file without it is a plain entry (written before sealing, or where it was not usable).
pub const MARKER: &[u8] = b"agentmux-sealed-v1\n";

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

/// Runs `program`, writes `input` to its standard input and returns its standard output.
fn run(program: &str, args: &[String], input: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{program} could not start: {e}"))?;
    let mut stdin = child.stdin.take().ok_or_else(|| format!("{program} has no standard input"))?;
    let data = Zeroizing::new(input.to_vec());
    // Written on its own thread, so a long value cannot fill the pipe while this one waits for the answer.
    std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(CALL_WAIT) {
        Ok(Ok(out)) if out.status.success() => Ok(Zeroizing::new(out.stdout)),
        Ok(Ok(out)) => {
            let said = String::from_utf8_lossy(&out.stderr);
            Err(format!("{program} failed: {}", said.lines().next().unwrap_or("no reason given").chars().take(200).collect::<String>()))
        }
        Ok(Err(e)) => Err(format!("{program} could not be read: {e}")),
        Err(_) => Err(format!("{program} did not answer within {CALL_WAIT:?}")),
    }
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
    /// Entries written from now are sealed.
    Sealed,
    /// Entries stay plain `0600` files, and why.
    Plain(String),
}

impl Sealing {
    /// The line the startup log and `doctor` show.
    pub fn summary(&self) -> String {
        match self {
            Sealing::Sealed => "secrets: sealed by systemd-creds".to_string(),
            Sealing::Plain(why) => format!("secrets: plain files (systemd-creds not usable: {why})"),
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

/// Whether the file store seals what it writes: set once at startup by [`enable`], never by a test.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Tries sealing on this machine and, where it works, seals what the file store writes from now on.
pub fn enable() -> Sealing {
    let sealing = probe(&SystemCreds);
    ACTIVE.store(sealing == Sealing::Sealed, Ordering::Relaxed);
    sealing
}

/// Whether the file store seals what it writes.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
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
    let Some(sealed) = bytes.strip_prefix(MARKER) else {
        return String::from_utf8(bytes).map(Zeroizing::new).map_err(|_| "secret store read failed: the entry is not valid UTF-8".to_string());
    };
    let sealed = std::str::from_utf8(sealed).map_err(|_| "secret store read failed: the sealed entry is damaged".to_string())?;
    let plain = creds
        .decrypt(name, sealed)
        .map_err(|e| format!("secret store read failed: this entry is sealed by systemd-creds and cannot be opened here: {e}"))?;
    String::from_utf8(plain.to_vec()).map(Zeroizing::new).map_err(|_| "secret store read failed: the entry is not valid UTF-8".to_string())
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
        assert_eq!(Sealing::Plain("no tpm".into()).summary(), "secrets: plain files (systemd-creds not usable: no tpm)");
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
    fn sealing_is_off_until_startup_turns_it_on() {
        assert!(!active());
    }
}
