// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The person's own login password as a way to confirm them (Linux), checked by the system through PAM (pam.rs)
// (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md §4.3, §4.4).
//
// A wrong password here can count against the person's own account (many systems lock it after a few), so this way
// allows two wrong answers in 15 minutes, then pauses for 15. The count is kept in `vault-confirm-state.json`.

use std::path::Path;

use super::passphrase::{counts, save_counts, Answer};

/// How long wrong answers are remembered, and how long the way pauses once the allowance is used.
const WINDOW_SECS: u64 = 15 * 60;
/// Wrong answers allowed in the window when the system's lockout says nothing lower.
const ALLOWED: u32 = 2;

/// The PAM service to ask: ours when the administrator has one, else the system's `login`.
pub fn choose_service(has_agentmux: bool, has_login: bool) -> Option<&'static str> {
    if has_agentmux {
        Some("agentmux")
    } else if has_login {
        Some("login")
    } else {
        None
    }
}

/// Which PAM service would be asked, or why this way is not available here.
pub fn availability() -> Result<&'static str, String> {
    let service = choose_service(Path::new("/etc/pam.d/agentmux").is_file(), Path::new("/etc/pam.d/login").is_file())
        .ok_or_else(|| "this system has neither /etc/pam.d/agentmux nor /etc/pam.d/login".to_string())?;
    super::pam::check_library()?;
    Ok(service)
}

/// `deny` from the text of `faillock.conf` (`deny = 3`), or `None` when it names none.
pub fn parse_faillock_deny(text: &str) -> Option<u32> {
    text.lines().find_map(|line| {
        let line = line.split('#').next().unwrap_or("").trim();
        let (key, value) = line.split_once('=')?;
        (key.trim() == "deny").then(|| value.trim().parse::<u32>().ok()).flatten()
    })
}

/// Wrong answers this way allows in a window: two, or one fewer than the system's lockout when that is lower (never under one).
pub fn allowance(deny: Option<u32>) -> u32 {
    match deny {
        Some(d) => ALLOWED.min(d.saturating_sub(1)).max(1),
        None => ALLOWED,
    }
}

/// The allowance on this system: its `faillock.conf` where it can be read.
pub fn allowance_here() -> u32 {
    allowance(std::fs::read_to_string("/etc/security/faillock.conf").ok().as_deref().and_then(parse_faillock_deny))
}

/// Seconds this way is paused for at `now_ms` (0 when it is not).
pub fn paused_for(dir: &Path, now_ms: u64) -> u64 {
    counts(dir).pw_until_ms.saturating_sub(now_ms).div_ceil(1000)
}

/// A right answer: the count starts over.
pub fn right(dir: &Path) -> Result<(), String> {
    let mut c = counts(dir);
    if c.pw_wrong != 0 || c.pw_until_ms != 0 || c.pw_window_ms != 0 {
        c.pw_wrong = 0;
        c.pw_until_ms = 0;
        c.pw_window_ms = 0;
        save_counts(dir, &c)?;
    }
    Ok(())
}

/// A wrong answer: counts it, and pauses the way when the allowance is used. `allowed` is [`allowance_here`].
pub fn wrong(dir: &Path, now_ms: u64, allowed: u32) -> Result<Answer, String> {
    let mut c = counts(dir);
    if c.pw_window_ms == 0 || now_ms.saturating_sub(c.pw_window_ms) > WINDOW_SECS * 1000 {
        c.pw_wrong = 0;
        c.pw_window_ms = now_ms;
    }
    c.pw_wrong += 1;
    let used_up = c.pw_wrong >= allowed;
    c.pw_until_ms = if used_up { now_ms + WINDOW_SECS * 1000 } else { 0 };
    if used_up {
        // The next window starts after the pause, with a full allowance.
        c.pw_wrong = 0;
        c.pw_window_ms = 0;
    }
    save_counts(dir, &c)?;
    Ok(Answer::Wrong { free: if used_up { 0 } else { allowed - c.pw_wrong }, wait_secs: if used_up { WINDOW_SECS } else { 0 } })
}

/// The system itself says the account is locked: pause this way at once, so no more tries are spent against it.
pub fn locked_by_system(dir: &Path, now_ms: u64) -> Result<Answer, String> {
    let mut c = counts(dir);
    c.pw_wrong = 0;
    c.pw_window_ms = 0;
    c.pw_until_ms = now_ms + WINDOW_SECS * 1000;
    save_counts(dir, &c)?;
    Ok(Answer::Paused { wait_secs: WINDOW_SECS })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;

    #[test]
    fn our_service_is_used_when_there_is_one_else_login() {
        assert_eq!(choose_service(true, true), Some("agentmux"));
        assert_eq!(choose_service(true, false), Some("agentmux"));
        assert_eq!(choose_service(false, true), Some("login"));
        assert_eq!(choose_service(false, false), None);
    }

    #[test]
    fn the_lockout_is_read_from_faillock_conf() {
        assert_eq!(parse_faillock_deny("# comment\ndeny = 3\n"), Some(3));
        assert_eq!(parse_faillock_deny("fail_interval = 900\ndeny=5 # five\n"), Some(5));
        assert_eq!(parse_faillock_deny("# deny = 9\n"), None);
        assert_eq!(parse_faillock_deny("deny = lots\n"), None);
        assert_eq!(parse_faillock_deny(""), None);
    }

    #[test]
    fn the_allowance_is_two_or_one_under_the_systems_lockout_and_never_zero() {
        assert_eq!(allowance(None), 2);
        assert_eq!(allowance(Some(10)), 2);
        assert_eq!(allowance(Some(3)), 2);
        assert_eq!(allowance(Some(2)), 1);
        assert_eq!(allowance(Some(1)), 1);
        assert_eq!(allowance(Some(0)), 1);
    }

    #[test]
    fn two_wrong_answers_pause_it_for_fifteen_minutes() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(wrong(d.path(), 1_000, 2).unwrap(), Answer::Wrong { free: 1, wait_secs: 0 });
        assert_eq!(paused_for(d.path(), 2_000), 0);
        assert_eq!(wrong(d.path(), 2_000, 2).unwrap(), Answer::Wrong { free: 0, wait_secs: 900 });
        assert_eq!(paused_for(d.path(), 2_000), 900);
        assert_eq!(paused_for(d.path(), 2_000 + 15 * MIN), 0);
    }

    #[test]
    fn wrong_answers_older_than_the_window_are_forgotten() {
        let d = tempfile::tempdir().unwrap();
        wrong(d.path(), 1_000, 2).unwrap();
        assert_eq!(wrong(d.path(), 1_000 + 16 * MIN, 2).unwrap(), Answer::Wrong { free: 1, wait_secs: 0 });
    }

    #[test]
    fn a_right_answer_clears_the_count() {
        let d = tempfile::tempdir().unwrap();
        wrong(d.path(), 1_000, 2).unwrap();
        right(d.path()).unwrap();
        assert_eq!(wrong(d.path(), 2_000, 2).unwrap(), Answer::Wrong { free: 1, wait_secs: 0 });
    }

    #[test]
    fn the_systems_own_lockout_pauses_it_at_once_and_survives_a_restart() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(locked_by_system(d.path(), 5_000).unwrap(), Answer::Paused { wait_secs: 900 });
        // A new process reads the same file.
        assert_eq!(paused_for(d.path(), 5_000), 900);
    }

    #[test]
    fn a_new_passphrase_does_not_clear_the_passwords_pause() {
        let d = tempfile::tempdir().unwrap();
        locked_by_system(d.path(), 5_000).unwrap();
        super::super::passphrase::set(d.path(), "a passphrase of mine").unwrap();
        assert_eq!(paused_for(d.path(), 5_000), 900);
    }

    #[test]
    fn a_lower_allowance_pauses_on_the_first_wrong_answer() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(wrong(d.path(), 1_000, 1).unwrap(), Answer::Wrong { free: 0, wait_secs: 900 });
    }
}
