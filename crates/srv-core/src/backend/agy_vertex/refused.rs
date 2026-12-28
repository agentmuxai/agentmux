// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a Vertex turn that was stopped got nothing but "busy" answers. agy retries a 429 by itself and says nothing of it
//! over ACP, so a turn stopped while it retries looks like one whose first call is still being answered. Google bills the
//! second and not the first, and only agy's own log tells them apart. It says when a call is refused and how long it waits to
//! try again, not when it tries. Anything unclear (no log, no 429 line, an answered call, a wait that is over, so the next
//! try may be under way) is not taken for refused: the turn keeps its estimate.

use std::path::{Path, PathBuf};

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime};

/// The line agy writes when a prompt reaches it: what follows is that turn's.
const PROMPT: &str = "ACP Request received: session/prompt";

/// Where the harness launched with `args` writes its logs.
pub fn log_dir(args: &[String]) -> Option<PathBuf> {
    let home = args.iter().find_map(|a| a.strip_prefix("--gemini-dir=")).map(PathBuf::from);
    let home = home.or_else(|| agentmux_common::home::dir().map(|h| h.join(".gemini")))?;
    Some(home.join("antigravity-cli").join("log"))
}

/// Whether the harness with process id `pid`, since the last prompt it received, was refused as busy, had no call
/// answered and is still waiting to try again. Its log is the one in `log_dir` whose name ends with that id.
pub fn only_refused(log_dir: &Path, pid: u32) -> bool {
    only_refused_at(log_dir, pid, chrono::Local::now().naive_local())
}

fn only_refused_at(log_dir: &Path, pid: u32, now: NaiveDateTime) -> bool {
    let Ok(entries) = std::fs::read_dir(log_dir) else { return false };
    let end = format!("-{pid}.log");
    // The newest of them (the name carries the start time): a process id is used again.
    let newest = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("acp-server-") && name.ends_with(&end))
        .max();
    let text = newest.and_then(|name| std::fs::read(log_dir.join(name)).ok());
    text.is_some_and(|bytes| says_only_refused(&String::from_utf8_lossy(&bytes), now))
}

fn says_only_refused(log: &str, now: NaiveDateTime) -> bool {
    let Some(at) = log.rfind(PROMPT) else { return false };
    let mut last_refusal = None;
    for line in log[at..].lines() {
        if line.contains("/publishers/google/models/") && line.contains("ResponseID:") {
            return false;
        }
        if line.contains("Run: attempt ") && line.contains("RESOURCE_EXHAUSTED (code 429)") {
            last_refusal = Some(line);
        }
    }
    last_refusal.is_some_and(|line| waiting_to_retry(line, now))
}

/// Whether, at `now`, the harness is still waiting to send the retry a 429 line announced.
fn waiting_to_retry(line: &str, now: NaiveDateTime) -> bool {
    let Some(written) = written_at(line, now.year()) else { return false };
    let wait = line.split_once("retrying in ").and_then(|(_, rest)| go_duration(rest.split_whitespace().next()?));
    wait.is_some_and(|wait| now >= written && now - written < wait)
}

/// The local time at the head of a log line (`I1225 04:10:06.910685`). The line names no year.
fn written_at(line: &str, year: i32) -> Option<NaiveDateTime> {
    let mut words = line.split_whitespace();
    let day = words.find(|w| w.len() == 5 && w.starts_with(['I', 'W', 'E', 'F']) && w[1..].bytes().all(|b| b.is_ascii_digit()))?;
    let date = NaiveDate::from_ymd_opt(year, day[1..3].parse().ok()?, day[3..].parse().ok()?)?;
    Some(date.and_time(NaiveTime::parse_from_str(words.next()?, "%H:%M:%S%.f").ok()?))
}

/// A Go duration as the harness prints it: `4s`, `1.446244586s`, `1m4s`, `500ms`. A full stop after it is the sentence's.
fn go_duration(text: &str) -> Option<Duration> {
    let mut rest = text.trim_end_matches(['.', ',']);
    let mut seconds = 0.0_f64;
    while !rest.is_empty() {
        let at = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        let (number, tail) = rest.split_at(at);
        let end = tail.find(|c: char| c.is_ascii_digit()).unwrap_or(tail.len());
        let scale = match &tail[..end] {
            "h" => 3600.0,
            "m" => 60.0,
            "s" => 1.0,
            "ms" => 1e-3,
            "us" | "\u{b5}s" => 1e-6,
            "ns" => 1e-9,
            _ => return None,
        };
        seconds += number.parse::<f64>().ok()? * scale;
        rest = &tail[end..];
    }
    (seconds > 0.0).then(|| Duration::microseconds((seconds * 1e6) as i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASKED: &str = "I1225 04:10:06.412449     438 server.go:239] ACP Request received: session/prompt\n";
    const ANSWERED: &str = "I1225 04:10:08.000000     464 http_helpers.go:974] URL: https://aiplatform.googleapis.com/v1/projects/p/locations/global/publishers/google/models/gemini-4-neon:streamGenerateContent?alt=sse ResponseID: abc\n";
    const REFUSED: &str = "I1225 04:10:06.910685     794 machine_generate.go:599] Run: attempt 1 failed (RESOURCE_EXHAUSTED (code 429): Resource exhausted. Please try again later.), retrying in 4s\n";

    /// A time on the day of the lines above. `REFUSED` waits from 04:10:06.9 to 04:10:10.9.
    fn at(time: &str) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 25).unwrap().and_time(NaiveTime::parse_from_str(time, "%H:%M:%S").unwrap())
    }

    #[test]
    fn a_turn_that_only_met_429s_is_refused_whatever_the_turns_before_it_got() {
        assert!(says_only_refused(&[ASKED, ANSWERED, ASKED, REFUSED, REFUSED].concat(), at("04:10:08")));
    }

    #[test]
    fn once_the_wait_is_over_the_retry_may_be_under_way() {
        let log = [ASKED, REFUSED].concat();
        assert!(says_only_refused(&log, at("04:10:10")));
        assert!(!says_only_refused(&log, at("04:10:11")), "the next try may be being answered");
        assert!(!says_only_refused(&log, at("04:10:06")), "a line from after now says nothing");
        let gave_up = log.replace(", retrying in 4s", "");
        assert!(!says_only_refused(&gave_up, at("04:10:08")), "no wait announced: nothing is known");
    }

    #[test]
    fn the_wait_is_read_as_the_harness_prints_it() {
        assert_eq!(go_duration("4s"), Some(Duration::seconds(4)));
        assert_eq!(go_duration("1.5s."), Some(Duration::milliseconds(1500)));
        assert_eq!(go_duration("1m4s"), Some(Duration::seconds(64)));
        assert_eq!(go_duration("500ms"), Some(Duration::milliseconds(500)));
        assert_eq!(go_duration("soon"), None);
    }

    #[test]
    fn a_turn_with_an_answered_call_is_not_and_neither_is_one_with_no_429() {
        let now = at("04:10:08");
        assert!(!says_only_refused(&[ASKED, ANSWERED, REFUSED].concat(), now), "that call is billed");
        assert!(!says_only_refused(ASKED, now), "the first call may still be being answered");
        assert!(!says_only_refused(REFUSED, now), "no prompt in the log: nothing is known");
        assert!(!says_only_refused("", now));
    }

    #[test]
    fn only_the_newest_log_of_that_process_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, lines: &[&str]| std::fs::write(dir.path().join(name), lines.concat()).unwrap();
        write("acp-server-20261224_010101-41.log", &[ASKED, REFUSED]);
        write("acp-server-20261225_010101-41.log", &[ASKED, ANSWERED]);
        write("acp-server-20261225_020202-77.log", &[ASKED, REFUSED]);
        write("acp-server-20261225_030303-141.log", &[ASKED, REFUSED]);
        let now = at("04:10:08");
        assert!(!only_refused_at(dir.path(), 41, now), "its newest log answered; neither the older one nor process 141's counts");
        assert!(only_refused_at(dir.path(), 77, now));
        assert!(!only_refused_at(dir.path(), 5, now), "no log of its own");
        assert!(!only_refused_at(&dir.path().join("missing"), 77, now));
    }

    #[test]
    fn the_logs_are_in_the_folder_the_launch_named() {
        let args = ["acp".to_string(), "--gemini-dir=/a/home".to_string()];
        assert_eq!(log_dir(&args), Some(PathBuf::from("/a/home").join("antigravity-cli").join("log")));
        assert!(log_dir(&args[..1]).is_some_and(|d| d.ends_with("log")), "the machine's own agy home");
    }
}
