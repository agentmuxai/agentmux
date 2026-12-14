// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault passphrase: a way to confirm the person where the system has no prompt of its own
// (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md §4.4).
//
// Not the Vault's key: it encrypts no entry. `vault-confirm.json` holds a fixed text sealed with
// ChaCha20-Poly1305 under an Argon2id key, so a wrong passphrase is a failed tag. Wrong answers and waits
// are counted in `vault-confirm-state.json`. The passphrase never leaves this process.

use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use ring::rand::SystemRandom;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const FILE: &str = "vault-confirm.json";
const STATE_FILE: &str = "vault-confirm-state.json";

/// What the file seals: any fixed text will do.
const CHECK_TEXT: &[u8] = b"agentmux vault confirm v1";

/// The Argon2id cost: RFC 9106's second recommended option (64 MiB, 3 passes, 4 lanes).
const MEMORY_KIB: u32 = 64 * 1024;
const PASSES: u32 = 3;
const LANES: u32 = 4;
/// What a file may say its cost is: a damaged one must not be able to ask for the machine's memory.
const MOST_MEMORY_KIB: u32 = 256 * 1024;
const MOST_PASSES: u32 = 10;
const MOST_LANES: u32 = 16;

/// A passphrase is at least this many characters.
pub const MIN_LEN: usize = 8;
/// The first wrong answers that cost nothing.
const FREE_WRONG: u32 = 3;
/// The wait after the fourth wrong answer, doubling after each, up to the cap.
const FIRST_WAIT_SECS: u64 = 1;
const MOST_WAIT_SECS: u64 = 15 * 60;
/// Wrong answers in a row that pause this way for an hour.
const PAUSE_AFTER: u32 = 10;
const PAUSE_SECS: u64 = 60 * 60;
/// How long a forgotten passphrase waits before a new one can be set.
pub const FORGOT_WAIT_SECS: u64 = 24 * 60 * 60;

#[derive(Serialize, Deserialize)]
struct Sealed {
    v: u32,
    kdf: String,
    m: u32,
    t: u32,
    p: u32,
    salt: String,
    nonce: String,
    sealed: String,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
pub(super) struct Counts {
    /// Wrong answers since the last right one.
    wrong: u32,
    /// No answer is taken before this time (ms since the epoch); 0 when none is waited for.
    until_ms: u64,
    /// When "Forgot it" was pressed (ms since the epoch), or 0.
    forgot_at_ms: u64,
    /// The login password's own count (password.rs): wrong answers in the current window, when it began, and the pause.
    #[serde(default)]
    pub(super) pw_wrong: u32,
    #[serde(default)]
    pub(super) pw_window_ms: u64,
    #[serde(default)]
    pub(super) pw_until_ms: u64,
}

/// What came of an answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Right,
    /// Wrong. `free` answers are left before the first wait; `wait_secs` is how long to wait (0 for none).
    Wrong { free: u32, wait_secs: u64 },
    /// Not taken: the way is paused for `wait_secs`.
    Paused { wait_secs: u64 },
    /// No passphrase has been set.
    NotSet,
}

fn file(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

fn state_file(dir: &Path) -> PathBuf {
    dir.join(STATE_FILE)
}

/// Whether a passphrase has been set.
pub fn is_set(dir: &Path) -> bool {
    file(dir).is_file()
}

fn aad(v: u32, m: u32, t: u32, p: u32) -> String {
    format!("agentmux-vault-confirm;v={v};kdf=argon2id;m={m};t={t};p={p}")
}

fn derive(passphrase: &str, salt: &[u8], m: u32, t: u32, p: u32) -> Result<Zeroizing<Vec<u8>>, String> {
    let config = argon2::Config {
        variant: argon2::Variant::Argon2id,
        version: argon2::Version::Version13,
        mem_cost: m,
        time_cost: t,
        lanes: p,
        hash_length: 32,
        ..argon2::Config::default()
    };
    argon2::hash_raw(passphrase.as_bytes(), salt, &config).map(Zeroizing::new).map_err(|_| "the passphrase couldn't be checked on this computer".to_string())
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    ring::rand::generate::<[u8; N]>(&SystemRandom::new()).map(|r| r.expose()).map_err(|_| "this computer gave no random numbers".to_string())
}

fn key(raw: &[u8]) -> Result<LessSafeKey, String> {
    UnboundKey::new(&CHACHA20_POLY1305, raw).map(LessSafeKey::new).map_err(|_| "the passphrase couldn't be checked on this computer".to_string())
}

/// Writes `bytes` to `path` as one step: a file of its own beside it, then a rename, private to the owner where the system has such a thing.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    let dir = path.parent().ok_or("no folder to keep the passphrase in")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("couldn't make the folder for the passphrase: {e}"))?;
    let tmp = path.with_extension("tmp");
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        open.mode(0o600);
    }
    let mut f = open.open(&tmp).map_err(|e| format!("couldn't save the passphrase: {e}"))?;
    f.write_all(bytes).and_then(|_| f.sync_all()).map_err(|e| format!("couldn't save the passphrase: {e}"))?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(|e| format!("couldn't save the passphrase: {e}"))
}

pub(super) fn counts(dir: &Path) -> Counts {
    std::fs::read(state_file(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub(super) fn save_counts(dir: &Path, c: &Counts) -> Result<(), String> {
    write_private(&state_file(dir), &serde_json::to_vec(c).map_err(|e| e.to_string())?)
}

/// Sets (or replaces) the passphrase. The caller has already checked who is asking.
fn write_new(dir: &Path, passphrase: &str) -> Result<(), String> {
    if passphrase.chars().count() < MIN_LEN {
        return Err(format!("a passphrase is at least {MIN_LEN} characters"));
    }
    let salt = random::<16>()?;
    let nonce_bytes = random::<12>()?;
    let raw = derive(passphrase, &salt, MEMORY_KIB, PASSES, LANES)?;
    let mut buf = CHECK_TEXT.to_vec();
    key(&raw)?
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce_bytes), Aad::from(aad(1, MEMORY_KIB, PASSES, LANES).as_bytes()), &mut buf)
        .map_err(|_| "the passphrase couldn't be saved".to_string())?;
    let doc = Sealed {
        v: 1,
        kdf: "argon2id".into(),
        m: MEMORY_KIB,
        t: PASSES,
        p: LANES,
        salt: B64.encode(salt),
        nonce: B64.encode(nonce_bytes),
        sealed: B64.encode(&buf),
    };
    write_private(&file(dir), &serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?)?;
    // A new passphrase starts with a clean count and no forgotten-wait; the login password's count is not its to clear.
    let old = counts(dir);
    save_counts(dir, &Counts { pw_wrong: old.pw_wrong, pw_window_ms: old.pw_window_ms, pw_until_ms: old.pw_until_ms, ..Counts::default() })
}

/// The first passphrase. Refused if one is already set (it is changed with [`change`]).
pub fn set(dir: &Path, passphrase: &str) -> Result<(), String> {
    if is_set(dir) {
        return Err("a passphrase is already set".into());
    }
    write_new(dir, passphrase)
}

/// Whether `passphrase` opens the file. Takes no part in counting.
fn opens(dir: &Path, passphrase: &str) -> Result<bool, String> {
    let bytes = std::fs::read(file(dir)).map_err(|_| "the passphrase file can't be read".to_string())?;
    let doc: Sealed = serde_json::from_slice(&bytes).map_err(|_| "the passphrase file is damaged".to_string())?;
    let damaged = || "the passphrase file is damaged".to_string();
    if doc.v != 1 || doc.kdf != "argon2id" || doc.m == 0 || doc.m > MOST_MEMORY_KIB || doc.t == 0 || doc.t > MOST_PASSES || doc.p == 0 || doc.p > MOST_LANES {
        return Err(damaged());
    }
    let salt = B64.decode(&doc.salt).map_err(|_| damaged())?;
    let nonce: [u8; 12] = B64.decode(&doc.nonce).map_err(|_| damaged())?.try_into().map_err(|_| damaged())?;
    let mut sealed = B64.decode(&doc.sealed).map_err(|_| damaged())?;
    let raw = derive(passphrase, &salt, doc.m, doc.t, doc.p)?;
    let opened = key(&raw)?.open_in_place(Nonce::assume_unique_for_key(nonce), Aad::from(aad(doc.v, doc.m, doc.t, doc.p).as_bytes()), &mut sealed).is_ok();
    Ok(opened)
}

/// Seconds the way is paused for at `now_ms`, or 0.
fn paused_secs(c: &Counts, now_ms: u64) -> u64 {
    c.until_ms.saturating_sub(now_ms).div_ceil(1000)
}

/// Seconds to wait before the next try, after `wrong` wrong answers in a row.
fn wait_after(wrong: u32) -> u64 {
    if wrong <= FREE_WRONG {
        return 0;
    }
    FIRST_WAIT_SECS.saturating_mul(1u64 << (wrong - FREE_WRONG - 1).min(20)).min(MOST_WAIT_SECS)
}

/// Checks an answer, and counts it: a right one clears the count, a wrong one adds to it and may start a wait.
pub fn check(dir: &Path, passphrase: &str, now_ms: u64) -> Result<Answer, String> {
    if !is_set(dir) {
        return Ok(Answer::NotSet);
    }
    let mut c = counts(dir);
    let paused = paused_secs(&c, now_ms);
    if paused > 0 {
        return Ok(Answer::Paused { wait_secs: paused });
    }
    if opens(dir, passphrase)? {
        c.wrong = 0;
        c.until_ms = 0;
        save_counts(dir, &c)?;
        return Ok(Answer::Right);
    }
    c.wrong += 1;
    let wait = if c.wrong >= PAUSE_AFTER {
        // Ten in a row: an hour, and the count starts over at the free ones, so the waits grow again from one second.
        c.wrong = FREE_WRONG;
        PAUSE_SECS
    } else {
        wait_after(c.wrong)
    };
    c.until_ms = if wait > 0 { now_ms + wait * 1000 } else { 0 };
    save_counts(dir, &c)?;
    Ok(Answer::Wrong { free: FREE_WRONG.saturating_sub(c.wrong), wait_secs: wait })
}

/// Replaces the passphrase, given the old one (counted like any answer).
pub fn change(dir: &Path, old: &str, new: &str, now_ms: u64) -> Result<Answer, String> {
    if new.chars().count() < MIN_LEN {
        return Err(format!("a passphrase is at least {MIN_LEN} characters"));
    }
    match check(dir, old, now_ms)? {
        Answer::Right => {
            write_new(dir, new)?;
            Ok(Answer::Right)
        }
        other => Ok(other),
    }
}

/// "Forgot it": starts the wait, after which a new passphrase can be set without the old one. Pressing it again does not restart it.
pub fn forgot_start(dir: &Path, now_ms: u64) -> Result<u64, String> {
    let mut c = counts(dir);
    if c.forgot_at_ms == 0 {
        c.forgot_at_ms = now_ms;
        save_counts(dir, &c)?;
    }
    Ok(forgot_left_secs(dir, now_ms).unwrap_or(0))
}

/// Ends the wait: the person remembered it.
pub fn forgot_cancel(dir: &Path) -> Result<(), String> {
    let mut c = counts(dir);
    if c.forgot_at_ms != 0 {
        c.forgot_at_ms = 0;
        save_counts(dir, &c)?;
    }
    Ok(())
}

/// Seconds left of the "Forgot it" wait; `None` when it was not started, `Some(0)` when it is over.
pub fn forgot_left_secs(dir: &Path, now_ms: u64) -> Option<u64> {
    let at = counts(dir).forgot_at_ms;
    (at != 0).then(|| (at + FORGOT_WAIT_SECS * 1000).saturating_sub(now_ms).div_ceil(1000))
}

/// A new passphrase once the "Forgot it" wait is over. Nothing is lost: no entry is sealed by it.
pub fn reset_after_wait(dir: &Path, new: &str, now_ms: u64) -> Result<(), String> {
    match forgot_left_secs(dir, now_ms) {
        Some(0) => write_new(dir, new),
        Some(_) => Err("the wait for a forgotten passphrase isn't over yet".into()),
        None => Err("start \"Forgot it\" first".into()),
    }
}

/// How long the way is paused for now, in seconds (0 when it is not).
pub fn paused_for(dir: &Path, now_ms: u64) -> u64 {
    paused_secs(&counts(dir), now_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn a_passphrase_is_set_and_checked() {
        let d = dir();
        assert!(!is_set(d.path()));
        assert_eq!(check(d.path(), "anything at all", NOW).unwrap(), Answer::NotSet);
        set(d.path(), "correct horse battery").unwrap();
        assert!(is_set(d.path()));
        assert_eq!(check(d.path(), "correct horse battery", NOW).unwrap(), Answer::Right);
        assert!(matches!(check(d.path(), "wrong horse battery", NOW).unwrap(), Answer::Wrong { .. }));
    }

    #[test]
    fn a_short_passphrase_is_refused_and_a_second_set_too() {
        let d = dir();
        assert!(set(d.path(), "short").unwrap_err().contains("at least 8"));
        set(d.path(), "correct horse battery").unwrap();
        assert!(set(d.path(), "another long one").is_err());
    }

    #[test]
    fn the_file_holds_no_passphrase_and_no_plain_text() {
        let d = dir();
        set(d.path(), "correct horse battery").unwrap();
        let text = std::fs::read_to_string(file(d.path())).unwrap();
        assert!(!text.contains("correct horse"));
        assert!(!text.contains("agentmux vault confirm"));
        assert!(text.contains("argon2id"));
    }

    #[cfg(unix)]
    #[test]
    fn the_files_are_private_to_the_owner() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = dir();
        set(d.path(), "correct horse battery").unwrap();
        for f in [file(d.path()), state_file(d.path())] {
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600, "{f:?}");
        }
    }

    #[test]
    fn a_changed_parameter_fails_the_tag() {
        let d = dir();
        set(d.path(), "correct horse battery").unwrap();
        let text = std::fs::read_to_string(file(d.path())).unwrap();
        // The cost is part of what the tag covers: lowering it by hand opens nothing.
        std::fs::write(file(d.path()), text.replace("\"t\": 3", "\"t\": 2")).unwrap();
        assert!(matches!(check(d.path(), "correct horse battery", NOW).unwrap(), Answer::Wrong { .. }));
    }

    #[test]
    fn a_damaged_file_or_a_huge_cost_is_refused_by_name() {
        let d = dir();
        set(d.path(), "correct horse battery").unwrap();
        let text = std::fs::read_to_string(file(d.path())).unwrap();
        std::fs::write(file(d.path()), text.replace("\"m\": 65536", "\"m\": 4000000")).unwrap();
        assert!(check(d.path(), "correct horse battery", NOW).unwrap_err().contains("damaged"));
        std::fs::write(file(d.path()), b"not json").unwrap();
        assert!(check(d.path(), "correct horse battery", NOW).unwrap_err().contains("damaged"));
    }

    #[test]
    fn the_first_three_wrong_answers_cost_nothing_then_the_wait_doubles() {
        let d = dir();
        set(d.path(), "correct horse battery").unwrap();
        let mut now = NOW;
        for left in [2, 1, 0] {
            assert_eq!(check(d.path(), "nope nope nope", now).unwrap(), Answer::Wrong { free: left, wait_secs: 0 });
        }
        for wait in [1, 2, 4, 8, 16, 32] {
            assert_eq!(check(d.path(), "nope nope nope", now).unwrap(), Answer::Wrong { free: 0, wait_secs: wait });
            // Inside the wait nothing is taken, not even the right answer.
            assert_eq!(check(d.path(), "correct horse battery", now).unwrap(), Answer::Paused { wait_secs: wait });
            now += wait * 1000;
        }
    }

    #[test]
    fn ten_wrong_in_a_row_pause_it_for_an_hour() {
        let d = dir();
        set(d.path(), "correct horse battery").unwrap();
        let mut now = NOW;
        let mut last = Answer::NotSet;
        for _ in 0..PAUSE_AFTER {
            last = check(d.path(), "nope nope nope", now).unwrap();
            if let Answer::Wrong { wait_secs, .. } = last {
                if wait_secs < PAUSE_SECS {
                    now += wait_secs * 1000;
                }
            }
        }
        assert_eq!(last, Answer::Wrong { free: 0, wait_secs: PAUSE_SECS });
        assert_eq!(paused_for(d.path(), now), PAUSE_SECS);
        assert_eq!(check(d.path(), "correct horse battery", now + 30 * 60 * 1000).unwrap(), Answer::Paused { wait_secs: 30 * 60 });
        assert_eq!(check(d.path(), "correct horse battery", now + PAUSE_SECS * 1000).unwrap(), Answer::Right);
    }

    #[test]
    fn the_wait_is_capped_at_fifteen_minutes() {
        assert_eq!(wait_after(FREE_WRONG), 0);
        assert_eq!(wait_after(FREE_WRONG + 1), 1);
        assert_eq!(wait_after(FREE_WRONG + 30), MOST_WAIT_SECS);
    }

    #[test]
    fn the_count_survives_a_restart_and_a_right_answer_clears_it() {
        let d = dir();
        set(d.path(), "correct horse battery").unwrap();
        check(d.path(), "nope nope nope", NOW).unwrap();
        check(d.path(), "nope nope nope", NOW).unwrap();
        // "A restart" is reading the same folder with nothing held in memory.
        assert_eq!(counts(d.path()).wrong, 2);
        assert_eq!(check(d.path(), "correct horse battery", NOW).unwrap(), Answer::Right);
        assert_eq!(counts(d.path()).wrong, 0);
    }

    #[test]
    fn a_passphrase_is_changed_with_the_old_one() {
        let d = dir();
        set(d.path(), "correct horse battery").unwrap();
        assert!(matches!(change(d.path(), "wrong horse battery", "a brand new one", NOW).unwrap(), Answer::Wrong { .. }));
        assert_eq!(check(d.path(), "correct horse battery", NOW).unwrap(), Answer::Right);
        assert_eq!(change(d.path(), "correct horse battery", "a brand new one", NOW).unwrap(), Answer::Right);
        assert_eq!(check(d.path(), "a brand new one", NOW).unwrap(), Answer::Right);
        assert!(matches!(check(d.path(), "correct horse battery", NOW).unwrap(), Answer::Wrong { .. }));
        assert!(change(d.path(), "a brand new one", "short", NOW).unwrap_err().contains("at least 8"));
    }

    #[test]
    fn a_forgotten_passphrase_waits_a_day_and_the_wait_can_be_dropped() {
        let d = dir();
        set(d.path(), "correct horse battery").unwrap();
        assert_eq!(forgot_left_secs(d.path(), NOW), None);
        assert!(reset_after_wait(d.path(), "a brand new one", NOW).unwrap_err().contains("Forgot it"));
        assert_eq!(forgot_start(d.path(), NOW).unwrap(), FORGOT_WAIT_SECS);
        // Pressing it again does not restart the wait.
        assert_eq!(forgot_start(d.path(), NOW + 3_600_000).unwrap(), FORGOT_WAIT_SECS - 3_600);
        assert!(reset_after_wait(d.path(), "a brand new one", NOW + 3_600_000).unwrap_err().contains("isn't over"));
        forgot_cancel(d.path()).unwrap();
        assert_eq!(forgot_left_secs(d.path(), NOW), None);
        forgot_start(d.path(), NOW).unwrap();
        let later = NOW + FORGOT_WAIT_SECS * 1000;
        reset_after_wait(d.path(), "a brand new one", later).unwrap();
        assert_eq!(check(d.path(), "a brand new one", later).unwrap(), Answer::Right);
        assert_eq!(forgot_left_secs(d.path(), later), None, "a new passphrase ends the wait");
    }

    #[test]
    fn nothing_the_person_typed_is_in_an_error() {
        let d = dir();
        set(d.path(), "correct horse battery").unwrap();
        std::fs::write(file(d.path()), b"{}").unwrap();
        let e = check(d.path(), "a secret typed here", NOW).unwrap_err();
        assert!(!e.contains("a secret typed here"), "{e}");
    }
}
