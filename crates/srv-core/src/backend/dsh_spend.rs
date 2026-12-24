// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent on the DeepSeek Harness has used today, read from the harness's own session logs.
//!
//! The harness talks to DeepSeek itself, so no gateway counts its calls, and its ACP stream carries only the size of the
//! context (`usage_update {used, size}`). Each model call is written to the session's log, though, as an
//! `assistant/message` record with the call's own `usage`: uncached input, output, cache-read and cache-write tokens, and
//! the model that answered. That log is `<DSH_HOME>/sessions/<folder>/<session id>/session.v4.jsonl.zstd`, one zstd
//! stream of JSON lines whose first record (`type: "session"`) names the working folder. An agent's day is every call
//! logged today in the sessions that ran in the agent's working folder, priced with DeepSeek's published rates.
//!
//! The figure is read, never added to: reading the same log twice gives the same day, so a restart or a re-read counts
//! nothing twice. Only the numbers are read; the conversation in a log is neither kept nor shown.
//!
//! An agent in a container has its harness's home in its own volume, not on the host: [`container`] reads those logs.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead as _, Read as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use crate::agents::types::TokenCounts;
use crate::backend::model_gateway::spend::Spend;
use crate::backend::token_ledger::FoundCall;
use crate::backend::usage_of::{Buckets, CallKind, CallUsage, Source};

/// The route id the agent's day is filed under in the spend table.
pub const ROUTE: &str = "dsh";

const DAY_MS: i64 = 86_400_000;

/// The most of one session log that is decompressed, of one line that is parsed, and of the calls one log may hold. A
/// container agent writes its own logs, so a log is not trusted to be of any size. A log is read a line at a time, so
/// the first bound is on the work, not on memory: it is far past what a session grows to, since a log over it is not
/// counted at all (it only grows, so today's calls are at its end).
#[cfg(not(test))]
const MOST_DECODED: u64 = 4 << 30;
/// Small in tests, so that a log over it is cheap to make.
#[cfg(test)]
const MOST_DECODED: u64 = 32 << 20;
const MOST_LINE: usize = 16 << 20;
const MOST_CALLS: usize = 500_000;

#[path = "dsh_spend_container.rs"]
pub mod container;

/// DeepSeek's published price for one model, in dollars per million tokens, at the peak rate. The page lists off-peak
/// rates at half of these (`https://api-docs.deepseek.com/quick_start/pricing`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub cache_hit: f64,
    pub cache_miss: f64,
    pub output: f64,
}

const FLASH: Price = Price { cache_hit: 0.006, cache_miss: 0.30, output: 1.20 };
const PRO: Price = Price { cache_hit: 0.044, cache_miss: 1.32, output: 3.96 };

/// The price of `model`. A model the table does not know is priced as the dearer one, so a cap errs on the side of
/// stopping early rather than late.
pub fn price_of(model: &str) -> Price {
    let m = model.to_ascii_lowercase();
    if m.contains("flash") { FLASH } else { PRO }
}

/// Whether DeepSeek's peak rate applies at `at_ms`: 01:00 to 04:00 and 06:00 to 10:00 UTC, Monday to Friday. The page
/// also makes Chinese public holidays off-peak; the calendar is not known here, so such a day is priced as peak, which
/// can only overstate it.
pub fn is_peak(at_ms: i64) -> bool {
    let hour = at_ms.rem_euclid(DAY_MS) / 3_600_000;
    // 1970-01-01 was a Thursday: day 0 is weekday 3 counting Monday as 0.
    let weekday = (at_ms.div_euclid(DAY_MS) + 3).rem_euclid(7);
    weekday < 5 && matches!(hour, 1..=3 | 6..=9)
}

/// One model call, from the usage its log record carries.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub at_ms: i64,
    pub model: String,
    pub tokens: TokenCounts,
}

impl Call {
    /// What the call cost at DeepSeek's published rates for the time it was made.
    pub fn cost_usd(&self) -> f64 {
        let price = price_of(&self.model);
        let rate = if is_peak(self.at_ms) { 1.0 } else { 0.5 };
        let per_m = |n: u64, p: f64| n as f64 * p / 1_000_000.0;
        rate * (per_m(self.tokens.input, price.cache_miss) + per_m(self.tokens.cache_read, price.cache_hit) + per_m(self.tokens.output, price.output))
    }
}

/// A session log, read: the folder it ran in and every call it made.
#[derive(Debug, Default, Clone)]
pub struct SessionLog {
    pub cwd: Option<String>,
    pub calls: Vec<Call>,
}

/// Reads a session log's JSON lines. A line that is not JSON, or a record that is not a model call, is skipped.
pub fn parse_log(jsonl: &str) -> SessionLog {
    let mut log = SessionLog::default();
    for line in jsonl.lines() {
        read_line(&mut log, line);
    }
    log
}

fn read_line(log: &mut SessionLog, line: &str) {
    if line.len() > MOST_LINE {
        return;
    }
    let Ok(row) = serde_json::from_str::<serde_json::Value>(line) else { return };
    match row.get("type").and_then(|t| t.as_str()) {
        Some("session") => log.cwd = row.get("cwd").and_then(|c| c.as_str()).map(str::to_string),
        Some("assistant/message") => log.calls.extend(call_of(&row)),
        _ => {}
    }
}

fn call_of(row: &serde_json::Value) -> Option<Call> {
    let data = row.get("data")?;
    let usage = data.get("usage")?;
    let n = |key: &str| usage.get(key).and_then(|v| v.as_u64()).unwrap_or(0);
    Some(Call {
        at_ms: row.get("time").and_then(|t| t.as_i64())?,
        model: data.pointer("/message/source/model").and_then(|m| m.as_str()).unwrap_or_default().to_string(),
        tokens: TokenCounts { input: n("inputTokens"), output: n("outputTokens"), cache_creation: n("cacheWriteTokens"), cache_read: n("cacheReadTokens") },
    })
}

/// The calls of `log` made on the UTC day of `now_ms`, as a day of spend.
pub fn day_of(log: &SessionLog, now_ms: i64) -> Spend {
    let day = now_ms.div_euclid(DAY_MS);
    let mut sum = Spend::default();
    for call in log.calls.iter().filter(|c| c.at_ms.div_euclid(DAY_MS) == day) {
        add(&mut sum, &Spend { requests: 1, tokens: call.tokens.clone(), cost_usd: call.cost_usd() });
    }
    sum
}

/// The same folder written two ways (`C:\a\b`, `C:/a/b/`) compares equal. Case counts only where the filesystem keeps it:
/// on Linux `/work/Foo` and `/work/foo` are two folders.
fn same_folder(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let s = s.replace('\\', "/").trim_end_matches('/').to_string();
        if cfg!(any(windows, target_os = "macos")) { s.to_ascii_lowercase() } else { s }
    };
    !a.is_empty() && norm(a) == norm(b)
}

/// The session logs under `dsh_home` that were written on or after the UTC day of `now_ms`.
fn logs_touched_today(dsh_home: &Path, now_ms: i64) -> Vec<(PathBuf, SystemTime, u64)> {
    let day_start = std::time::UNIX_EPOCH + std::time::Duration::from_millis((now_ms.div_euclid(DAY_MS) * DAY_MS).max(0) as u64);
    let mut found = Vec::new();
    let Ok(folders) = std::fs::read_dir(dsh_home.join("sessions")) else { return found };
    for session in folders.flatten().filter_map(|f| std::fs::read_dir(f.path()).ok()).flat_map(|d| d.flatten()) {
        let Ok(files) = std::fs::read_dir(session.path()) else { continue };
        for file in files.flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            if !(name.starts_with("session.") && name.ends_with(".jsonl.zstd")) {
                continue;
            }
            let Ok(meta) = file.metadata() else { continue };
            if let Ok(modified) = meta.modified().map_err(|_| ()).and_then(|m| if m >= day_start { Ok(m) } else { Err(()) }) {
                found.push((file.path(), modified, meta.len()));
            }
        }
    }
    found
}

/// What one log read: its folder, its day and its calls, kept until the file changes.
type Seen = (SystemTime, u64, i64, Option<String>, Spend, Arc<Vec<Call>>);

fn seen() -> &'static Mutex<HashMap<PathBuf, Seen>> {
    static SEEN: OnceLock<Mutex<HashMap<PathBuf, Seen>>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
}

/// One log's folder, day and calls, read again only when the file has changed. A log that cannot be read now (it is
/// being written) keeps what was read of it before.
fn read_one(path: &Path, modified: SystemTime, len: u64, now_ms: i64) -> Option<(Option<String>, Spend, Arc<Vec<Call>>)> {
    let day = now_ms.div_euclid(DAY_MS);
    if let Some((m, l, d, cwd, spend, calls)) = seen().lock().unwrap().get(path) {
        if *m == modified && *l == len && *d == day {
            return Some((cwd.clone(), spend.clone(), calls.clone()));
        }
    }
    // A log that cannot be decoded now (it is being written) keeps what was read of it, but only for the same day: a day
    // read yesterday is not today's.
    std::fs::File::open(path)
        .ok()
        .and_then(|file| keep(path, modified, len, now_ms, file).ok())
        .or_else(|| seen().lock().unwrap().get(path).filter(|s| s.2 == day).map(|s| (s.3.clone(), s.4.clone(), s.5.clone())))
}

/// Why a log's bytes gave nothing.
#[derive(Debug, PartialEq)]
enum Unread {
    /// Not a whole compressed stream, as one being written is not.
    Undecodable,
    /// Over [`MOST_DECODED`] or [`MOST_CALLS`].
    TooLarge,
}

/// The log `packed` holds, within the bounds. It is decompressed a line at a time, so the whole is never held.
fn decode(packed: impl std::io::Read) -> Result<SessionLog, Unread> {
    let decoder = zstd::stream::read::Decoder::new(packed).map_err(|_| Unread::Undecodable)?;
    let mut lines = std::io::BufReader::new(decoder.take(MOST_DECODED + 1));
    let mut log = SessionLog::default();
    let (mut line, mut decoded) = (Vec::new(), 0u64);
    loop {
        line.clear();
        // One byte past the most a line may be, for its newline.
        let read = (&mut lines).take(MOST_LINE as u64 + 1).read_until(b'\n', &mut line).map_err(|_| Unread::Undecodable)?;
        if read == 0 {
            break;
        }
        decoded += read as u64;
        let whole = line.strip_suffix(b"\n");
        if whole.is_none() && line.len() > MOST_LINE {
            decoded += lines.skip_until(b'\n').map_err(|_| Unread::Undecodable)? as u64;
            continue;
        }
        read_line(&mut log, &String::from_utf8_lossy(whole.unwrap_or(&line)));
        if log.calls.len() > MOST_CALLS {
            return Err(Unread::TooLarge);
        }
    }
    if decoded > MOST_DECODED {
        return Err(Unread::TooLarge);
    }
    Ok(log)
}

/// Says once for each log and day that it was not read.
fn warn_once(path: &Path, now_ms: i64, why: &str) {
    static SAID: OnceLock<Mutex<HashSet<(PathBuf, i64)>>> = OnceLock::new();
    if SAID.get_or_init(Default::default).lock().unwrap().insert((path.to_path_buf(), now_ms.div_euclid(DAY_MS))) {
        tracing::warn!(path = %path.display(), why, "a DeepSeek Harness session log was not read: the day's spend may be short");
    }
}

/// Decodes a session log and keeps what it says under `path` until the file changes. One that cannot be decoded keeps
/// nothing, so it is read again; one that is too large keeps what was read of it before, until it changes.
fn keep(path: &Path, modified: SystemTime, len: u64, now_ms: i64, packed: impl std::io::Read) -> Result<(Option<String>, Spend, Arc<Vec<Call>>), Unread> {
    let day = now_ms.div_euclid(DAY_MS);
    let (cwd, spend, calls) = match decode(packed) {
        Ok(log) => (log.cwd.clone(), day_of(&log, now_ms), Arc::new(log.calls)),
        Err(Unread::TooLarge) => {
            warn_once(path, now_ms, "it is too large");
            seen().lock().unwrap().get(path).filter(|s| s.2 == day).map(|s| (s.3.clone(), s.4.clone(), s.5.clone())).unwrap_or_default()
        }
        Err(why) => return Err(why),
    };
    seen().lock().unwrap().insert(path.to_path_buf(), (modified, len, day, cwd.clone(), spend.clone(), calls.clone()));
    Ok((cwd, spend, calls))
}

/// One log with today's calls: where it is, its day and its calls.
type Read = (PathBuf, Spend, Arc<Vec<Call>>);

/// The logs under `dsh_home` written today that ran in `cwd`.
fn host_reads(dsh_home: &Path, cwd: &str, now_ms: i64) -> Vec<Read> {
    logs_touched_today(dsh_home, now_ms)
        .into_iter()
        .filter_map(|(path, modified, len)| {
            let (log_cwd, spend, calls) = read_one(&path, modified, len, now_ms)?;
            log_cwd.as_deref().is_some_and(|c| same_folder(c, cwd)).then_some((path, spend, calls))
        })
        .collect()
}

/// Adds the day `more` to `sum`.
pub fn add(sum: &mut Spend, more: &Spend) {
    sum.requests = sum.requests.saturating_add(more.requests);
    sum.cost_usd += more.cost_usd;
    sum.tokens.input = sum.tokens.input.saturating_add(more.tokens.input);
    sum.tokens.output = sum.tokens.output.saturating_add(more.tokens.output);
    sum.tokens.cache_creation = sum.tokens.cache_creation.saturating_add(more.tokens.cache_creation);
    sum.tokens.cache_read = sum.tokens.cache_read.saturating_add(more.tokens.cache_read);
}

fn total(reads: &[Read]) -> Spend {
    let mut sum = Spend::default();
    for (_, spend, _) in reads {
        add(&mut sum, spend);
    }
    sum
}

/// What the agent whose working folder is `cwd` has used today: every call of every session log under `dsh_home` that ran
/// in that folder.
pub fn today(dsh_home: &Path, cwd: &str, now_ms: i64) -> Spend {
    total(&host_reads(dsh_home, cwd, now_ms))
}

/// What the call counts as for the per-task token ledger: the harness's four counts, in the ledger's buckets. The
/// harness reports no reasoning apart from output.
fn usage_of_call(call: &Call) -> CallUsage {
    CallUsage {
        buckets: Buckets { uncached_input: call.tokens.input, cache_read: call.tokens.cache_read, cache_write_5m: call.tokens.cache_creation, cache_write_1h: 0, output: call.tokens.output, reasoning: 0 },
        reasoning_reported: false,
        model: Some(call.model.clone()).filter(|m| !m.is_empty()),
        message_id: None,
        request_id: None,
        kind: CallKind::Main,
        source: Source::Dsh,
    }
}

/// How many calls of each session log were handed out by [`found_today`], so that a minute later only the calls the log
/// has gained are.
fn handed_out() -> &'static Mutex<HashMap<PathBuf, usize>> {
    static HANDED: OnceLock<Mutex<HashMap<PathBuf, usize>>> = OnceLock::new();
    HANDED.get_or_init(Default::default)
}

/// The calls the session logs under `dsh_home` that ran in `cwd` have gained since the last call of this, made on the UTC
/// day of `now_ms`, for the Kanban's token tally (`token_ledger::note_found`). A call's id is its session and its place in
/// the log, which only grows, so a restart (which forgets what was handed out) counts nothing twice: the ledger keeps each
/// id it counted. Earlier days are not read: the tally starts the day the reader does.
pub fn found_today(dsh_home: &Path, cwd: &str, now_ms: i64) -> Vec<FoundCall> {
    gained(host_reads(dsh_home, cwd, now_ms), now_ms)
}

/// The calls of today each of these logs has gained since it was last asked.
fn gained(reads: Vec<Read>, now_ms: i64) -> Vec<FoundCall> {
    let day = now_ms.div_euclid(DAY_MS);
    let mut found = Vec::new();
    for (path, _, calls) in reads {
        // The session's folder names it: `<home>/sessions/<folder>/<session id>/session.v4.jsonl.zstd`.
        let session = path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let from = {
            let mut handed = handed_out().lock().unwrap();
            let from = handed.get(&path).copied().unwrap_or(0).min(calls.len());
            handed.insert(path.clone(), calls.len());
            from
        };
        for (n, call) in calls.iter().enumerate().skip(from).filter(|(_, c)| c.at_ms.div_euclid(DAY_MS) == day) {
            found.push(FoundCall { id: format!("dsh|{session}|{n}"), at_ms: call.at_ms, call: usage_of_call(call) });
        }
    }
    found
}

#[cfg(test)]
#[path = "dsh_spend_tests.rs"]
mod tests;
