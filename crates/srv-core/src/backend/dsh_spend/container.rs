// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The session logs of a harness that runs in its agent's container. They are in the agent's own volume, so they are
//! listed and read through the running container, only those that changed, counted from memory and never written to this
//! computer. Every session in the volume is that agent's, whatever folder it ran in.
//!
//! The logs are the agent's own to write: the figure is only as honest as they are. Their names, sizes and times are
//! checked, and how much of them is read and held is bounded. Where a bound leaves some of a day out, the read says so.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{add, day_of, gained, seen, unpack, Call, SessionLog, DAY_MS, MAX_CALLS, MAX_READ};
use crate::backend::container::acp_start::provider_home;
use crate::backend::container::mounts::read_exec;
use crate::backend::model_gateway::spend::Spend;
use crate::backend::token_ledger::FoundCall;

/// Lists the logs under `$1` written since `$2` (Unix seconds): size, time and path. No folder yet is no log.
const LIST: &str = r#"cd "$1" 2>/dev/null || exit 0; exec find . -type f -name 'session.*.jsonl.zstd' -newermt "@$2" -printf '%s %T@ %P\n'"#;
/// The most the list of logs may be.
const MOST_LISTED: usize = 1 << 20;
/// The most one log may be as it is stored, compressed, to be copied out. Each is copied by itself: there is no total.
const MOST_PACKED: usize = 64 << 20;
/// The most calls held for one agent in all.
const MOST_HELD: usize = 1_000_000;
/// How long the container may take to answer each.
const LIMIT: Duration = Duration::from_secs(30);

/// Logs that are not counted, too large or not decoding, with the time and size they had: neither copied out nor warned
/// about again until one of those changes.
fn left_out() -> &'static Mutex<HashMap<PathBuf, (SystemTime, u64)>> {
    static LEFT_OUT: OnceLock<Mutex<HashMap<PathBuf, (SystemTime, u64)>>> = OnceLock::new();
    LEFT_OUT.get_or_init(Default::default)
}

/// The name an agent's container logs are kept under. Under the agent and not the container, so that two containers that
/// hold the same volume count a session once. No host path starts with it.
fn kept_under(def_id: &str) -> PathBuf {
    Path::new("dsh-container").join(def_id)
}

/// One line of the list: the log's size, when it was written and its path under the sessions folder.
fn entry(line: &str) -> Option<(u64, SystemTime, &str)> {
    let mut parts = line.splitn(3, ' ');
    let len = parts.next()?.parse().ok()?;
    let secs: f64 = parts.next()?.parse().ok()?;
    // Both are the agent's to set: a time past what the clock holds must not be added, and a part that reads as a drive
    // or a separator on Windows would replace the name the log is kept under.
    let modified = UNIX_EPOCH.checked_add(Duration::try_from_secs_f64(secs).ok()?)?;
    let path = parts.next()?;
    path.split('/')
        .all(|part| !matches!(part, "" | "." | "..") && !part.contains(['\\', ':']))
        .then_some((len, modified, path))
}

fn keep(key: PathBuf, modified: SystemTime, len: u64, now_ms: i64, log: SessionLog) {
    let spend = day_of(&log, now_ms);
    seen().lock().unwrap().insert(key, (modified, len, now_ms.div_euclid(DAY_MS), log.cwd, spend, Arc::new(log.calls)));
}

/// The logs of `def_id`'s containers read today: each one's name, its day and its calls.
fn reads(def_id: &str, now_ms: i64) -> Vec<(PathBuf, Spend, Arc<Vec<Call>>)> {
    let (under, day) = (kept_under(def_id), now_ms.div_euclid(DAY_MS));
    let seen = seen().lock().unwrap();
    seen.iter().filter(|(path, s)| path.starts_with(&under) && s.2 == day).map(|(path, s)| (path.clone(), s.4.clone(), s.5.clone())).collect()
}

/// What `def_id` has used today in its containers, as far as their logs have been read ([`sync`]).
pub fn today(def_id: &str, now_ms: i64) -> Spend {
    let mut sum = Spend::default();
    for (_, spend, _) in reads(def_id, now_ms) {
        add(&mut sum, &spend);
    }
    sum
}

/// [`super::found_today`] for the logs read from `def_id`'s containers.
pub fn found_today(def_id: &str, now_ms: i64) -> Vec<FoundCall> {
    let mut found = Vec::new();
    for (path, _, calls) in reads(def_id, now_ms) {
        gained(&path, &calls, now_ms.div_euclid(DAY_MS), &mut found);
    }
    found
}

/// Reads the logs of `container`, one of `def_id`'s, that were written today and have changed since they were last read.
/// `Ok(false)` when some of the day in them is not counted. `Err` when the container gave no list, as one that is not
/// running does: what was read before stands. Decompresses as it goes, so it is not for an async worker.
pub async fn sync(def_id: &str, container: &str, now_ms: i64) -> Result<bool, String> {
    let sessions = format!("{}/sessions", provider_home("dsh"));
    let day = now_ms.div_euclid(DAY_MS);
    let since = (day * DAY_MS / 1000).to_string();
    let argv = ["sh", "-c", LIST, "sh", sessions.as_str(), since.as_str()].map(str::to_string);
    let listed = match read_exec::read(container, &argv, &[], LIMIT, MOST_LISTED).await {
        // More logs than a list holds: some of the day is not counted.
        Err(why) if why.contains("more than can be read") => return Ok(false),
        other => other?,
    };
    if listed.exit != Some(0) {
        return Err(format!("listing the session logs failed ({:?}): {}", listed.exit, String::from_utf8_lossy(&listed.stderr).trim()));
    }
    let under = kept_under(def_id);
    let mut logs: Vec<_> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(entry)
        .map(|(len, modified, path)| {
            let key = under.join(path);
            // The time, size and number of calls of what was read of it today.
            let before = seen().lock().unwrap().get(&key).filter(|s| s.2 == day).map(|s| (s.0, s.1, s.5.len()));
            (key, path.to_string(), modified, len, before)
        })
        .collect();
    // Those never read go first: what is missing of one of them is all of its spend, of a changed one only its latest.
    logs.sort_by_key(|log| (log.4.is_some(), Reverse(log.2)));
    let mut held: usize = reads(def_id, now_ms).iter().map(|(_, _, calls)| calls.len()).sum();
    let (mut left, mut whole) = (MAX_READ, true);
    for (key, path, modified, len, before) in logs {
        if before.is_some_and(|b| (b.0, b.1) == (modified, len)) {
            continue;
        }
        if left_out().lock().unwrap().get(&key) == Some(&(modified, len)) {
            whole = false;
            continue;
        }
        if len > MOST_PACKED as u64 {
            tracing::warn!(def_id, path = %path, "a container's session log is too large to copy out, so it is not counted");
            left_out().lock().unwrap().insert(key, (modified, len));
            whole = false;
            continue;
        }
        if left == 0 || held >= MOST_HELD {
            whole = false;
            continue;
        }
        let argv = ["cat".to_string(), "--".to_string(), format!("{sessions}/{path}")];
        let packed = match read_exec::read(container, &argv, &[], LIMIT, MOST_PACKED).await {
            Ok(out) if out.exit == Some(0) => out.stdout,
            other => {
                tracing::debug!(def_id, path = %path, got = ?other.map(|o| o.exit), "a container's session log was not read");
                whole &= before.is_some();
                continue;
            }
        };
        match unpack(packed.as_slice(), &key, &mut left) {
            Ok(Some(log)) => {
                whole &= log.calls.len() < MAX_CALLS;
                held = held.saturating_sub(before.map_or(0, |b| b.2)) + log.calls.len();
                keep(key, modified, len, now_ms, log);
            }
            // One being written does not decode yet, and is another size the next time. What was read of it stands.
            _ => {
                left_out().lock().unwrap().insert(key, (modified, len));
                whole &= before.is_some();
            }
        }
    }
    Ok(whole)
}

/// For tests here and in srv: keeps `jsonl` as a log read from a container of `def_id`'s, as [`sync`] would.
#[cfg(any(test, feature = "test-support"))]
pub fn keep_for_test(def_id: &str, path: &str, jsonl: &str, now_ms: i64) {
    keep(kept_under(def_id).join(path), UNIX_EPOCH, 0, now_ms, super::parse_log(jsonl));
}

#[cfg(test)]
#[path = "container_tests.rs"]
mod tests;
