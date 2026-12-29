// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent on the DeepSeek Harness has used today, read from the harness's own session logs.
//!
//! The harness talks to DeepSeek itself, so no gateway counts its calls, and its ACP stream carries only the size of the
//! context (`usage_update {used, size}`). Each model call is written to the session's log, though, as an
//! `assistant/message` record with the call's own `usage`: uncached input, output, cache-read and cache-write tokens, and
//! the model that answered. That log is `<DSH_HOME>/sessions/<folder>/<session id>/session.v4.jsonl.zstd`, one zstd
//! stream of JSON lines whose first record (`type: "session"`) names the working folder. An agent's day is every call
//! logged today in its own sessions that ran in its working folder, priced with DeepSeek's published rates. A helper
//! session, whose header names the session that started it, is that one's. Where no other agent on the harness runs in the
//! folder, a session nobody is recorded for is the agent's too ([`Sessions`]).
//!
//! The figure is read, never added to: reading the same log twice gives the same day, so a restart or a re-read counts
//! nothing twice. Only the numbers are read; the conversation in a log is neither kept nor shown.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead as _, Read as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use crate::agents::types::TokenCounts;
use crate::backend::model_gateway::spend::Spend;
use crate::backend::token_ledger::FoundCall;
use crate::backend::usage_of::{Buckets, CallKind, CallUsage, Source};

/// The logs of a harness that runs in its agent's container.
pub mod container;

/// The route id the agent's day is filed under in the spend table.
pub const ROUTE: &str = "dsh";

const DAY_MS: i64 = 86_400_000;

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

/// Adds what one line of a session log says to `log`.
fn read_line(log: &mut SessionLog, line: &str) {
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
        sum.requests += 1;
        sum.cost_usd += call.cost_usd();
        sum.tokens.input += call.tokens.input;
        sum.tokens.output += call.tokens.output;
        sum.tokens.cache_creation += call.tokens.cache_creation;
        sum.tokens.cache_read += call.tokens.cache_read;
    }
    sum
}

/// The same folder written two ways (`C:\a\b`, `C:/a/b/`) compares equal. Case counts only where the filesystem keeps it:
/// on Linux `/work/Foo` and `/work/foo` are two folders.
pub fn same_folder(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let s = s.replace('\\', "/").trim_end_matches('/').to_string();
        if cfg!(any(windows, target_os = "macos")) { s.to_ascii_lowercase() } else { s }
    };
    !a.is_empty() && norm(a) == norm(b)
}

/// Which of the session logs in a folder are one agent's. The default, for an agent alone in its folder with nothing
/// recorded, is all of them.
#[derive(Debug, Default)]
pub struct Sessions {
    /// The session ids recorded as this agent's.
    pub own: HashSet<String>,
    /// The ones recorded as other agents'.
    pub others: HashSet<String>,
    /// Another agent on the harness runs in this folder, so a session nobody is recorded for is no one's.
    pub shared_folder: bool,
}

impl Sessions {
    /// Whether the log is the agent's: it goes to whoever is recorded for the first recorded session up its chain of
    /// parents, and by the folder when the chain ends (or loops) with none.
    fn counts(&self, dsh_home: &Path, log: &Path) -> bool {
        // Nothing to tell apart, so no header is read.
        if !self.shared_folder && self.others.is_empty() {
            return true;
        }
        let (mut id, mut file, mut passed) = (session_of(log), Some(log.to_path_buf()), HashSet::new());
        while passed.insert(id.clone()) {
            if self.own.contains(&id) {
                return true;
            }
            if self.others.contains(&id) {
                return false;
            }
            let Some(parent) = file.take().or_else(|| log_of(dsh_home, &id)).and_then(|f| parent_of(&f)) else { break };
            id = parent;
        }
        !self.shared_folder
    }
}

/// The session that started a log's, as its header (its first line) says: a helper an agent delegates to gets a log of
/// its own.
fn parent_of(log: &Path) -> Option<String> {
    let packed = std::fs::File::open(log).ok()?;
    let mut header = String::new();
    std::io::BufReader::new(zstd::Decoder::new(packed).ok()?.take(MAX_LINE as u64)).read_line(&mut header).ok()?;
    serde_json::from_str::<serde_json::Value>(&header).ok()?.get("parentSession")?.as_str().map(str::to_string)
}

/// The log of session `id`, under whichever folder holds it: a parent's may be from an earlier day.
fn log_of(dsh_home: &Path, id: &str) -> Option<PathBuf> {
    // An id is one directory's name: one that is a path is not followed.
    if Path::new(id).file_name() != Some(std::ffi::OsStr::new(id)) {
        return None;
    }
    let folders = std::fs::read_dir(dsh_home.join("sessions")).ok()?;
    folders.flatten().find_map(|folder| {
        let files = std::fs::read_dir(folder.path().join(id)).ok()?;
        files.flatten().find(|f| is_log(&f.file_name().to_string_lossy())).map(|f| f.path())
    })
}

/// Whether a file in a session's directory is its log.
fn is_log(name: &str) -> bool {
    name.starts_with("session.") && name.ends_with(".jsonl.zstd")
}

/// The session a log is of, which its folder names: `<home>/sessions/<folder>/<session id>/session.v4.jsonl.zstd`.
fn session_of(log: &Path) -> String {
    log.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The session logs under `dsh_home` that were written on or after the UTC day of `now_ms`: those not read yet today
/// first, then the newest first. One never read is missing all of its spend, one that grew only its latest calls, so a
/// log that keeps growing does not use a read's whole total before the others have had a turn.
fn logs_touched_today(dsh_home: &Path, now_ms: i64) -> Vec<(PathBuf, SystemTime, u64)> {
    let day_start = std::time::UNIX_EPOCH + std::time::Duration::from_millis((now_ms.div_euclid(DAY_MS) * DAY_MS).max(0) as u64);
    let mut found = Vec::new();
    let Ok(folders) = std::fs::read_dir(dsh_home.join("sessions")) else { return found };
    for session in folders.flatten().filter_map(|f| std::fs::read_dir(f.path()).ok()).flat_map(|d| d.flatten()) {
        let Ok(files) = std::fs::read_dir(session.path()) else { continue };
        for file in files.flatten() {
            if !is_log(&file.file_name().to_string_lossy()) {
                continue;
            }
            let Ok(meta) = file.metadata() else { continue };
            if let Ok(modified) = meta.modified().map_err(|_| ()).and_then(|m| if m >= day_start { Ok(m) } else { Err(()) }) {
                found.push((file.path(), modified, meta.len()));
            }
        }
    }
    let day = now_ms.div_euclid(DAY_MS);
    found.sort_by_cached_key(|(path, modified, _)| (seen().lock().unwrap().get(path).is_some_and(|s| s.2 == day), std::cmp::Reverse(*modified)));
    found
}

/// The most of one log that is unpacked: a log copied out of a container is the agent's own file, and a small one can
/// unpack to any size. A log is read a line at a time, so this bounds the work, not what is held. It is far past what a
/// session grows to, since what is cut off is the newest calls.
#[cfg(not(test))]
const MAX_LOG: u64 = 4 << 30;
/// Small in tests, so that a log over it is cheap to make.
#[cfg(test)]
const MAX_LOG: u64 = 32 << 20;

/// The most of one line that is parsed, and of the calls kept from one log.
const MAX_LINE: usize = 16 << 20;
const MAX_CALLS: usize = 500_000;

/// How much one read of the logs unpacks before it starts no more: there can be many, once a minute. The newest are read
/// first, and a log once started is read to its end, so this never costs a log its newest calls. One not started is read
/// the next time, the newer ones being kept by then.
const MAX_READ: u64 = 512 << 20;

/// What a log says, unpacked a line at a time so that the whole is never held, and what it unpacked taken from `left`.
/// `None` when nothing is `left`: the log is then not taken as read.
fn decode(path: &Path, left: &mut u64) -> std::io::Result<Option<SessionLog>> {
    if *left == 0 {
        return Ok(None);
    }
    unpack(std::fs::File::open(path)?, path, left)
}

/// [`decode`] for a log's compressed bytes from anywhere; `path` names it where something is said about it.
fn unpack(packed: impl std::io::Read, path: &Path, left: &mut u64) -> std::io::Result<Option<SessionLog>> {
    if *left == 0 {
        return Ok(None);
    }
    let mut lines = std::io::BufReader::new(zstd::Decoder::new(packed)?.take(MAX_LOG));
    let (mut log, mut line, mut decoded) = (SessionLog::default(), Vec::new(), 0u64);
    let read = loop {
        line.clear();
        // One byte past the most a line may be, for its newline.
        match (&mut lines).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line) {
            Ok(0) => break Ok(()),
            Ok(n) => decoded += n as u64,
            Err(e) => break Err(e),
        }
        let whole = line.strip_suffix(b"\n");
        if whole.is_none() && line.len() > MAX_LINE {
            match lines.skip_until(b'\n') {
                Ok(n) => decoded += n as u64,
                Err(e) => break Err(e),
            }
            continue;
        }
        read_line(&mut log, &String::from_utf8_lossy(whole.unwrap_or(&line)));
        if log.calls.len() >= MAX_CALLS {
            tracing::warn!(path = %path.display(), "a session log holds more calls than are kept, so its newest are not counted");
            break Ok(());
        }
    };
    *left = left.saturating_sub(decoded);
    read?;
    if decoded >= MAX_LOG {
        tracing::warn!(path = %path.display(), "a session log is larger than is read, so its newest calls are not counted");
    } else if *left == 0 {
        tracing::warn!(path = %path.display(), "one read of the session logs reached its limit, so any older logs not read before are not counted yet");
    }
    Ok(Some(log))
}

/// What one log read: its folder, its day and its calls, kept until the file changes.
type Seen = (SystemTime, u64, i64, Option<String>, Spend, Arc<Vec<Call>>);

fn seen() -> &'static Mutex<HashMap<PathBuf, Seen>> {
    static SEEN: OnceLock<Mutex<HashMap<PathBuf, Seen>>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
}

/// One log's folder, day and calls, read again only when the file has changed. A log that cannot be read now (it is
/// being written) keeps what was read of it before.
fn read_one(path: &Path, modified: SystemTime, len: u64, now_ms: i64, left: &mut u64) -> Option<(Option<String>, Spend, Arc<Vec<Call>>)> {
    let day = now_ms.div_euclid(DAY_MS);
    if let Some((m, l, d, cwd, spend, calls)) = seen().lock().unwrap().get(path) {
        if *m == modified && *l == len && *d == day {
            return Some((cwd.clone(), spend.clone(), calls.clone()));
        }
    }
    let read = decode(path, left).ok().flatten();
    // A log that cannot be decoded now (it is being written) keeps what was read of it, but only for the same day: a day
    // read yesterday is not today's.
    let Some(log) = read else { return seen().lock().unwrap().get(path).filter(|s| s.2 == day).map(|s| (s.3.clone(), s.4.clone(), s.5.clone())) };
    let spend = day_of(&log, now_ms);
    let calls = Arc::new(log.calls);
    seen().lock().unwrap().insert(path.to_path_buf(), (modified, len, day, log.cwd.clone(), spend.clone(), calls.clone()));
    Some((log.cwd, spend, calls))
}

/// What the agent whose working folder is `cwd` has used today: every call of every session log under `dsh_home` that ran
/// in that folder.
pub fn today(dsh_home: &Path, cwd: &str, now_ms: i64) -> Spend {
    today_of(dsh_home, cwd, now_ms, &Sessions::default())
}

/// [`today`], of the logs that are the agent's by `sessions`.
pub fn today_of(dsh_home: &Path, cwd: &str, now_ms: i64, sessions: &Sessions) -> Spend {
    today_within(dsh_home, cwd, now_ms, MAX_READ, sessions)
}

/// [`today_of`], unpacking no more than `left` bytes of logs.
fn today_within(dsh_home: &Path, cwd: &str, now_ms: i64, mut left: u64, sessions: &Sessions) -> Spend {
    let mut sum = Spend::default();
    for (path, modified, len) in logs_touched_today(dsh_home, now_ms) {
        let Some((log_cwd, spend, _)) = read_one(&path, modified, len, now_ms, &mut left) else { continue };
        if !log_cwd.as_deref().is_some_and(|c| same_folder(c, cwd)) || !sessions.counts(dsh_home, &path) {
            continue;
        }
        add(&mut sum, &spend);
    }
    sum
}

/// Adds `more` to `sum`.
pub fn add(sum: &mut Spend, more: &Spend) {
    sum.requests += more.requests;
    sum.cost_usd += more.cost_usd;
    sum.tokens.input += more.tokens.input;
    sum.tokens.output += more.tokens.output;
    sum.tokens.cache_creation += more.tokens.cache_creation;
    sum.tokens.cache_read += more.tokens.cache_read;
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

/// Appends the calls of the log at `path` made on `day` that were not handed out before.
fn gained(path: &Path, calls: &[Call], day: i64, found: &mut Vec<FoundCall>) {
    let session = session_of(path);
    let from = {
        let mut handed = handed_out().lock().unwrap();
        let from = handed.get(path).copied().unwrap_or(0).min(calls.len());
        handed.insert(path.to_path_buf(), calls.len());
        from
    };
    for (n, call) in calls.iter().enumerate().skip(from).filter(|(_, c)| c.at_ms.div_euclid(DAY_MS) == day) {
        found.push(FoundCall { id: format!("dsh|{session}|{n}"), at_ms: call.at_ms, call: usage_of_call(call) });
    }
}

/// The calls the session logs under `dsh_home` that ran in `cwd` have gained since the last call of this, made on the UTC
/// day of `now_ms`, for the Kanban's token tally (`token_ledger::note_found`). A call's id is its session and its place in
/// the log, which only grows, so a restart (which forgets what was handed out) counts nothing twice: the ledger keeps each
/// id it counted. Earlier days are not read: the tally starts the day the reader does.
pub fn found_today(dsh_home: &Path, cwd: &str, now_ms: i64) -> Vec<FoundCall> {
    found_today_of(dsh_home, cwd, now_ms, &Sessions::default())
}

/// [`found_today`], of the logs that are the agent's by `sessions`.
pub fn found_today_of(dsh_home: &Path, cwd: &str, now_ms: i64, sessions: &Sessions) -> Vec<FoundCall> {
    let day = now_ms.div_euclid(DAY_MS);
    let mut found = Vec::new();
    let mut left = MAX_READ;
    for (path, modified, len) in logs_touched_today(dsh_home, now_ms) {
        let Some((log_cwd, _, calls)) = read_one(&path, modified, len, now_ms, &mut left) else { continue };
        if !log_cwd.as_deref().is_some_and(|c| same_folder(c, cwd)) || !sessions.counts(dsh_home, &path) {
            continue;
        }
        gained(&path, &calls, day, &mut found);
    }
    found
}

#[cfg(test)]
#[path = "dsh_spend_tests.rs"]
mod tests;
