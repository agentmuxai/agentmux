// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Does this Linux machine have a keychain the server can use? `agentmux setup` asks on a first run, so the keychain is the
//! default wherever one works and owner-only files are only where none does. A session bus plus a screen proves nothing (a bare
//! window-manager session has both and no Secret Service), so the answer comes from a real try: `agentmux-srv probe-keychain`
//! stores, reads back and deletes one test entry through the backend the server would use, and says which of these it found.
//! This command does not link the server, so it runs that program and reads the one line it prints.

// Only a Linux first run tries the keychain; elsewhere the answer is known without trying.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::path::Path;
use std::time::{Duration, Instant};

use super::settings::SecretStore;

/// How long the server's own probe may take before it says nothing answered. A locked keyring that wants a prompt waits for a
/// person, which a headless run does not have.
pub const PROBE_WAIT: Duration = Duration::from_secs(8);

/// What the try of the keychain found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    /// A test entry was stored, read back and deleted.
    Works,
    /// No Secret Service could be reached (no session bus, no keyring daemon).
    Absent,
    /// It did not answer in time: usually a locked keyring waiting for a prompt nobody can answer.
    NoAnswer,
    /// It answered, but a test entry could not be stored or read back.
    RoundTripFailed,
    /// The probe could not be run, or said something this command does not know.
    Unknown(String),
}

/// What the probe program prints: one word, `works`, `absent`, `no-answer` or `failed`, then optionally `: why` (kept out of this
/// command's words: the reason is ours to say, not the backend's).
pub fn parse(stdout: &str) -> Probe {
    let word = stdout.trim().split(':').next().unwrap_or("").trim();
    match word {
        "works" => Probe::Works,
        "absent" => Probe::Absent,
        "no-answer" => Probe::NoAnswer,
        "failed" => Probe::RoundTripFailed,
        other => Probe::Unknown(other.chars().take(40).collect()),
    }
}

/// The store a first run takes for what the probe found, and, when it is files, the one line that says why.
pub fn store_for(probe: &Probe) -> (SecretStore, Option<String>) {
    let why = match probe {
        Probe::Works => return (SecretStore::Keychain, None),
        Probe::Absent => "no keychain (Secret Service) answered on this session".to_string(),
        Probe::NoAnswer => "the keychain did not answer in time (it may be locked, waiting for a prompt nobody can answer here)".to_string(),
        Probe::RoundTripFailed => "the keychain answered but a test entry could not be stored and read back".to_string(),
        Probe::Unknown(_) => "the keychain could not be tried".to_string(),
    };
    (SecretStore::File, Some(why))
}

/// Run the server's probe, waiting a little longer than it waits itself, and read what it says.
pub fn run(srv: &Path) -> Probe {
    use agentmux_common::win32::NoWindow;
    let spawned = std::process::Command::new(srv)
        .no_window()
        .arg("probe-keychain")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = spawned else { return Probe::Unknown("could not run the server program".into()) };
    let until = Instant::now() + PROBE_WAIT + Duration::from_secs(4);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Probe::NoAnswer;
            }
        }
    }
    let mut out = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        use std::io::Read;
        let _ = stdout.take(512).read_to_string(&mut out);
    }
    parse(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_probe_line_is_read_whatever_the_reason_after_it() {
        assert_eq!(parse("works\n"), Probe::Works);
        assert_eq!(parse("absent: no such bus\n"), Probe::Absent);
        assert_eq!(parse("no-answer"), Probe::NoAnswer);
        assert_eq!(parse("failed: write: locked"), Probe::RoundTripFailed);
        assert!(matches!(parse(""), Probe::Unknown(_)), "nothing said is not a keychain");
        assert!(matches!(parse("banana"), Probe::Unknown(_)));
    }

    #[test]
    fn the_keychain_only_where_the_try_worked_and_files_say_why() {
        assert_eq!(store_for(&Probe::Works), (SecretStore::Keychain, None));
        for probe in [Probe::Absent, Probe::NoAnswer, Probe::RoundTripFailed, Probe::Unknown("x".into())] {
            let (store, why) = store_for(&probe);
            assert_eq!(store, SecretStore::File, "{probe:?}");
            let why = why.expect("files come with a reason");
            assert!(!why.contains('\n') && !why.is_empty(), "one line: {why:?}");
        }
        assert_ne!(store_for(&Probe::Absent).1, store_for(&Probe::NoAnswer).1, "each outcome has its own words");
    }

    #[test]
    fn a_program_that_cannot_run_is_unknown_not_a_keychain() {
        assert!(matches!(run(Path::new("/no/such/agentmux-srv")), Probe::Unknown(_)));
    }
}
