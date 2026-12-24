// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The session logs of a harness that runs in its agent's container. They are in the agent's own volume, so they are
//! listed and read through the running container, counted from memory, and never written to the host. The volume is the
//! one agent's, so every session in it is that agent's, whatever folder it ran in.
//!
//! The logs are the agent's own to write: the figure is only as honest as they are. Their names, sizes and times are
//! checked, and how much of them is read and held is bounded.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{gained, keep, seen, total, warn_once, Read, DAY_MS, MOST_CALLS};
use crate::backend::container::acp_start::provider_home;
use crate::backend::container::mounts::read_exec;
use crate::backend::model_gateway::spend::Spend;
use crate::backend::token_ledger::FoundCall;

/// Lists the logs under `$1` written since `$2` (Unix seconds): size, time and path. No folder yet is no log.
const LIST: &str = r#"cd "$1" 2>/dev/null || exit 0; exec find . -type f -name 'session.*.jsonl.zstd' -newermt "@$2" -printf '%s %T@ %P\n'"#;
/// The most the list of logs, and one log, may be.
const MOST_LISTED: usize = 1 << 20;
const MOST_LOG: usize = 64 << 20;
/// How long the container may take to answer each.
const LIMIT: Duration = Duration::from_secs(30);

/// Logs that did not decode, with the time and size they had: not copied out again until one of those changes.
fn undecoded() -> &'static Mutex<HashMap<PathBuf, (SystemTime, u64)>> {
    static UNDECODED: OnceLock<Mutex<HashMap<PathBuf, (SystemTime, u64)>>> = OnceLock::new();
    UNDECODED.get_or_init(Default::default)
}

/// The name the logs of `container` are kept under. No host path starts with it.
fn kept_under(container: &str) -> PathBuf {
    Path::new("dsh-container").join(container)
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

/// Reads the logs of `container` that were written today and have changed since they were last read. `Err` when the
/// container gave no list, as one that is not running does; a single log that cannot be read is left for the next time.
pub async fn sync(container: &str, now_ms: i64) -> Result<(), String> {
    let sessions = format!("{}/sessions", provider_home("dsh"));
    let since = (now_ms.div_euclid(DAY_MS) * DAY_MS / 1000).to_string();
    let argv = ["sh", "-c", LIST, "sh", sessions.as_str(), since.as_str()].map(str::to_string);
    let listed = read_exec::read(container, &argv, &[], LIMIT, MOST_LISTED).await?;
    if listed.exit != Some(0) {
        return Err(format!(
            "listing the session logs failed ({:?}): {}",
            listed.exit,
            String::from_utf8_lossy(&listed.stderr).trim()
        ));
    }
    let logs: Vec<(u64, SystemTime, String)> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| entry(line).map(|(len, at, path)| (len, at, path.to_string())))
        .collect();
    let mut held: usize = reads(container, now_ms)
        .iter()
        .map(|(_, _, calls)| calls.len())
        .sum();
    for (len, modified, path) in logs {
        let key = kept_under(container).join(&path);
        let day = now_ms.div_euclid(DAY_MS);
        if seen()
            .lock()
            .unwrap()
            .get(&key)
            .is_some_and(|s| s.0 == modified && s.1 == len && s.2 == day)
        {
            continue;
        }
        if undecoded().lock().unwrap().get(&key) == Some(&(modified, len)) {
            continue;
        }
        if len > MOST_LOG as u64 {
            warn_once(&key, now_ms, "it is too large");
            continue;
        }
        if held > MOST_CALLS {
            warn_once(
                &kept_under(container),
                now_ms,
                "its logs hold too many calls",
            );
            break;
        }
        let argv = [
            "cat".to_string(),
            "--".to_string(),
            format!("{sessions}/{path}"),
        ];
        match read_exec::read(container, &argv, &[], LIMIT, MOST_LOG).await {
            Ok(read) if read.exit == Some(0) => {
                // What this log held before is in `held` already.
                let before = seen().lock().unwrap().get(&key).filter(|s| s.2 == day).map_or(0, |s| s.5.len());
                // Decompressing a log can take seconds, so not on the async worker.
                let (under, packed) = (key.clone(), read.stdout);
                let kept = tokio::task::spawn_blocking(move || {
                    keep(&under, modified, len, now_ms, packed.as_slice()).map(|(_, _, calls)| calls.len())
                });
                match kept.await {
                    Ok(Ok(calls)) => held = held.saturating_sub(before) + calls,
                    // One being written does not decode yet; what was read of it before stands.
                    _ => {
                        undecoded().lock().unwrap().insert(key, (modified, len));
                    }
                }
            }
            other => warn_once(&key, now_ms, &format!("{:?}", other.map(|o| o.exit))),
        }
    }
    Ok(())
}

/// The logs of `container` read today.
fn reads(container: &str, now_ms: i64) -> Vec<Read> {
    let (under, day) = (kept_under(container), now_ms.div_euclid(DAY_MS));
    let seen = seen().lock().unwrap();
    seen.iter()
        .filter(|(path, s)| path.starts_with(&under) && s.2 == day)
        .map(|(path, s)| (path.clone(), s.4.clone(), s.5.clone()))
        .collect()
}

/// What the agent in `container` has used today, as far as its logs have been read ([`sync`]).
pub fn today(container: &str, now_ms: i64) -> Spend {
    total(&reads(container, now_ms))
}

/// [`super::found_today`] for the logs read from `container`.
pub fn found_today(container: &str, now_ms: i64) -> Vec<FoundCall> {
    gained(reads(container, now_ms), now_ms)
}

/// For tests here and in srv: keeps `jsonl` as a log read from `container`, as [`sync`] would.
#[cfg(any(test, feature = "test-support"))]
pub fn keep_for_test(container: &str, path: &str, jsonl: &str, now_ms: i64) {
    let packed = zstd::encode_all(jsonl.as_bytes(), 3).expect("a test log is compressed");
    keep(
        &kept_under(container).join(path),
        UNIX_EPOCH,
        packed.len() as u64,
        now_ms,
        packed.as_slice(),
    )
    .expect("a test log is read");
}

#[cfg(test)]
#[path = "dsh_spend_container_tests.rs"]
mod tests;
