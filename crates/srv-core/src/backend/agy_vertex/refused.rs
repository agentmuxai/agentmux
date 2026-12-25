// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a Vertex turn that was stopped got nothing but "busy" answers. agy retries a 429 by itself and says nothing of it
//! over ACP, so a turn stopped while it retries looks like one whose first call is still being answered. Google bills the
//! second and not the first, and only agy's own log tells them apart. Anything unclear (no log, no 429 line, an answered
//! call) is not taken for refused: the turn keeps its estimate.

use std::path::{Path, PathBuf};

/// The line agy writes when a prompt reaches it: what follows is that turn's.
const PROMPT: &str = "ACP Request received: session/prompt";

/// Where the harness launched with `args` writes its logs.
pub fn log_dir(args: &[String]) -> Option<PathBuf> {
    let home = args.iter().find_map(|a| a.strip_prefix("--gemini-dir=")).map(PathBuf::from);
    let home = home.or_else(|| dirs::home_dir().map(|h| h.join(".gemini")))?;
    Some(home.join("antigravity-cli").join("log"))
}

/// Whether the harness with process id `pid`, since the last prompt it received, was refused as busy and had no call
/// answered. Its log is the one in `log_dir` whose name ends with that id.
pub fn only_refused(log_dir: &Path, pid: u32) -> bool {
    let Ok(entries) = std::fs::read_dir(log_dir) else { return false };
    let end = format!("-{pid}.log");
    // The newest of them (the name carries the start time): a process id is used again.
    let newest = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("acp-server-") && name.ends_with(&end))
        .max();
    let text = newest.and_then(|name| std::fs::read(log_dir.join(name)).ok());
    text.is_some_and(|bytes| says_only_refused(&String::from_utf8_lossy(&bytes)))
}

fn says_only_refused(log: &str) -> bool {
    let Some(at) = log.rfind(PROMPT) else { return false };
    let mut refused = false;
    for line in log[at..].lines() {
        if line.contains("/publishers/google/models/") && line.contains("ResponseID:") {
            return false;
        }
        refused |= line.contains("Run: attempt ") && line.contains("RESOURCE_EXHAUSTED (code 429)");
    }
    refused
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASKED: &str = "I1225 04:10:06.412449     438 server.go:239] ACP Request received: session/prompt\n";
    const ANSWERED: &str = "I1225 04:10:08.000000     464 http_helpers.go:974] URL: https://aiplatform.googleapis.com/v1/projects/p/locations/global/publishers/google/models/gemini-4-neon:streamGenerateContent?alt=sse ResponseID: abc\n";
    const REFUSED: &str = "I1225 04:10:06.910685     794 machine_generate.go:599] Run: attempt 1 failed (RESOURCE_EXHAUSTED (code 429): Resource exhausted. Please try again later.), retrying in 4s\n";

    #[test]
    fn a_turn_that_only_met_429s_is_refused_whatever_the_turns_before_it_got() {
        assert!(says_only_refused(&[ASKED, ANSWERED, ASKED, REFUSED, REFUSED].concat()));
    }

    #[test]
    fn a_turn_with_an_answered_call_is_not_and_neither_is_one_with_no_429() {
        assert!(!says_only_refused(&[ASKED, ANSWERED, REFUSED].concat()), "that call is billed");
        assert!(!says_only_refused(ASKED), "the first call may still be being answered");
        assert!(!says_only_refused(REFUSED), "no prompt in the log: nothing is known");
        assert!(!says_only_refused(""));
    }

    #[test]
    fn only_the_newest_log_of_that_process_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, lines: &[&str]| std::fs::write(dir.path().join(name), lines.concat()).unwrap();
        write("acp-server-20261224_010101-41.log", &[ASKED, REFUSED]);
        write("acp-server-20261225_010101-41.log", &[ASKED, ANSWERED]);
        write("acp-server-20261225_020202-77.log", &[ASKED, REFUSED]);
        write("acp-server-20261225_030303-141.log", &[ASKED, REFUSED]);
        assert!(!only_refused(dir.path(), 41), "its newest log answered; neither the older one nor process 141's counts");
        assert!(only_refused(dir.path(), 77));
        assert!(!only_refused(dir.path(), 5), "no log of its own");
        assert!(!only_refused(&dir.path().join("missing"), 77));
    }

    #[test]
    fn the_logs_are_in_the_folder_the_launch_named() {
        let args = ["acp".to_string(), "--gemini-dir=/a/home".to_string()];
        assert_eq!(log_dir(&args), Some(PathBuf::from("/a/home").join("antigravity-cli").join("log")));
        assert!(log_dir(&args[..1]).is_some_and(|d| d.ends_with("log")), "the machine's own agy home");
    }
}
