// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Per-command counters of the RPC reply path, for the `commands` group of a Debug attach observe
//! (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md, section 2.1: "a counter per command: calls, bytes, time").
//!
//! The counters run only while an attach is held: `set_on(true)` starts a fresh table, `set_on(false)` drops it, and with
//! nobody attached `note` is one atomic read. A command is named only when it is one the engine has a handler for, so the
//! table holds the fixed names of AgentMux's own commands and nothing a caller made up (and is capped anyway). What it keeps is
//! counts, bytes of the reply as it is sent, and the time the handler took: never a request, a reply or an argument.

use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// The most commands the table names; the rest are counted together as `other`.
const MAX_COMMANDS: usize = 256;
/// The commands a snapshot lists by time spent, and by reply bytes.
const TOP_BY_TIME: usize = 15;
const TOP_BY_BYTES: usize = 5;
/// Handler times are kept in doubling buckets: under 1 ms, then up to 2, 4 ... 1024 ms, then the rest.
const BUCKETS: usize = 12;

#[derive(Clone, Default)]
struct Row {
    calls: u64,
    errors: u64,
    bytes: u64,
    total_us: u64,
    max_us: u64,
    buckets: [u32; BUCKETS],
}

impl Row {
    fn add(&mut self, elapsed: Duration, bytes: u64, ok: bool) {
        let us = elapsed.as_micros().min(u64::MAX as u128) as u64;
        self.calls += 1;
        self.errors += u64::from(!ok);
        self.bytes += bytes;
        self.total_us += us;
        self.max_us = self.max_us.max(us);
        self.buckets[bucket_of(us)] += 1;
    }

    /// The time under which `share` of the calls finished, as the upper edge of its bucket (never above the slowest call).
    fn quantile_ms(&self, share: f64) -> f64 {
        let want = ((self.calls as f64) * share).ceil().max(1.0) as u64;
        let mut seen = 0u64;
        for (i, n) in self.buckets.iter().enumerate() {
            seen += u64::from(*n);
            if seen >= want {
                return ((1u64 << i) as f64).min(self.max_us as f64 / 1000.0);
            }
        }
        self.max_us as f64 / 1000.0
    }

    fn json(&self, command: &str) -> Value {
        let ms = |us: u64| (us as f64 / 10.0).round() / 100.0;
        json!({
            "command": command,
            "calls": self.calls,
            "errors": self.errors,
            "reply_bytes": self.bytes,
            "avg_ms": ms(self.total_us / self.calls.max(1)),
            "p50_ms": self.quantile_ms(0.5),
            "p95_ms": self.quantile_ms(0.95),
            "max_ms": ms(self.max_us),
            "total_ms": ms(self.total_us),
        })
    }
}

fn bucket_of(us: u64) -> usize {
    let ms = us / 1000;
    if ms == 0 {
        0
    } else {
        ((64 - ms.leading_zeros()) as usize).min(BUCKETS - 1)
    }
}

/// The counters since an attach began.
struct Table {
    since: Instant,
    rows: HashMap<String, Row>,
    other: Row,
}

impl Table {
    fn new(now: Instant) -> Self {
        Table { since: now, rows: HashMap::new(), other: Row::default() }
    }

    fn record(&mut self, command: &str, elapsed: Duration, bytes: u64, ok: bool) {
        if let Some(row) = self.rows.get_mut(command) {
            row.add(elapsed, bytes, ok);
        } else if self.rows.len() < MAX_COMMANDS {
            self.rows.entry(command.to_string()).or_default().add(elapsed, bytes, ok);
        } else {
            self.other.add(elapsed, bytes, ok);
        }
    }

    fn snapshot(&self, now: Instant) -> Value {
        let mut by_time: Vec<(&String, &Row)> = self.rows.iter().collect();
        by_time.sort_by(|a, b| b.1.total_us.cmp(&a.1.total_us).then_with(|| a.0.cmp(b.0)));
        let mut by_bytes: Vec<(&String, &Row)> = self.rows.iter().filter(|(_, r)| r.bytes > 0).collect();
        by_bytes.sort_by(|a, b| b.1.bytes.cmp(&a.1.bytes).then_with(|| a.0.cmp(b.0)));
        let calls: u64 = self.rows.values().map(|r| r.calls).sum::<u64>() + self.other.calls;
        let bytes: u64 = self.rows.values().map(|r| r.bytes).sum::<u64>() + self.other.bytes;
        let mut out = json!({
            "since_s": now.saturating_duration_since(self.since).as_secs(),
            "calls": calls,
            "reply_bytes": bytes,
            "commands_seen": self.rows.len(),
            "by_time": by_time.iter().take(TOP_BY_TIME).map(|(c, r)| r.json(c)).collect::<Vec<Value>>(),
            "largest_replies": by_bytes.iter().take(TOP_BY_BYTES).map(|(c, r)| json!({ "command": c, "reply_bytes": r.bytes, "calls": r.calls })).collect::<Vec<Value>>(),
        });
        if self.other.calls > 0 {
            out["other"] = self.other.json("other");
        }
        out
    }
}

static ON: AtomicBool = AtomicBool::new(false);
static TABLE: Mutex<Option<Table>> = Mutex::new(None);

fn table() -> MutexGuard<'static, Option<Table>> {
    TABLE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Starts counting (from a fresh table) or stops and drops the table. Counting already on is left running.
pub fn set_on(on: bool) {
    let was = ON.swap(on, Ordering::Relaxed);
    let mut t = table();
    match (was, on) {
        (false, true) => *t = Some(Table::new(Instant::now())),
        (_, false) => *t = None,
        _ => {}
    }
}

/// One answered call of the handler `command`: the reply as it will be sent (`None` for an error or a timeout) and how long the handler ran.
pub fn note(command: &str, elapsed: Duration, reply: Option<&Value>, ok: bool) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let bytes = reply.map_or(0, size_of);
    if let Some(t) = table().as_mut() {
        t.record(command, elapsed, bytes, ok);
    }
}

/// The counters now, or `None` when nobody is attached.
pub fn snapshot() -> Option<Value> {
    let now = Instant::now();
    table().as_ref().map(|t| t.snapshot(now))
}

/// The bytes `value` takes as JSON, counted without building the text.
fn size_of(value: &Value) -> u64 {
    struct Count(u64);
    impl Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len() as u64;
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn calls_errors_bytes_and_time_are_counted_per_command() {
        let t0 = Instant::now();
        let mut t = Table::new(t0);
        t.record("getmeta", ms(2), 100, true);
        t.record("getmeta", ms(40), 300, true);
        t.record("getmeta", ms(3), 0, false);
        t.record("list", ms(1), 5_000, true);
        let snap = t.snapshot(t0 + Duration::from_secs(7));
        assert_eq!(snap["calls"], 4);
        assert_eq!(snap["reply_bytes"], 5_400);
        assert_eq!(snap["since_s"], 7);
        let first = &snap["by_time"][0];
        assert_eq!(first["command"], "getmeta", "the command that spent the most time is first");
        assert_eq!((first["calls"].as_u64(), first["errors"].as_u64(), first["reply_bytes"].as_u64()), (Some(3), Some(1), Some(400)));
        assert_eq!(first["max_ms"], 40.0);
        assert_eq!(snap["largest_replies"][0]["command"], "list");
    }

    #[test]
    fn quantiles_are_bucket_edges_never_above_the_slowest() {
        let mut row = Row::default();
        for _ in 0..90 {
            row.add(ms(1), 0, true);
        }
        for _ in 0..10 {
            row.add(ms(300), 0, true);
        }
        assert_eq!(row.quantile_ms(0.5), 2.0);
        assert_eq!(row.quantile_ms(0.95), 300.0, "the bucket edge is 512 but nothing took longer than 300");
        let mut one = Row::default();
        one.add(Duration::from_micros(200), 0, true);
        assert_eq!(one.quantile_ms(0.5), 0.2);
    }

    #[test]
    fn a_command_past_the_cap_is_counted_with_the_rest() {
        let mut t = Table::new(Instant::now());
        for i in 0..MAX_COMMANDS + 5 {
            t.record(&format!("c{i}"), ms(1), 10, true);
        }
        let snap = t.snapshot(Instant::now());
        assert_eq!(snap["commands_seen"], MAX_COMMANDS);
        assert_eq!(snap["other"]["calls"], 5);
        assert_eq!(snap["calls"], MAX_COMMANDS as u64 + 5);
    }

    #[test]
    fn the_size_is_the_json_the_reply_takes() {
        let v = json!({ "a": [1, 2, 3], "b": "xy" });
        assert_eq!(size_of(&v), serde_json::to_string(&v).unwrap().len() as u64);
    }

    #[test]
    fn nothing_is_kept_unless_counting_is_on_and_the_table_goes_with_it() {
        // The one test that touches the process-wide switch.
        set_on(false);
        note("getmeta", ms(1), None, true);
        assert!(snapshot().is_none());
        set_on(true);
        note("getmeta", ms(1), Some(&json!({ "x": 1 })), true);
        assert_eq!(snapshot().unwrap()["calls"], 1);
        set_on(true);
        assert_eq!(snapshot().unwrap()["calls"], 1, "counting already on is not restarted");
        set_on(false);
        assert!(snapshot().is_none());
    }
}
