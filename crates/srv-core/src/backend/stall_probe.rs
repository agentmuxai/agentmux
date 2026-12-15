// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Three small probes the stall watch (`stall_watch`) starts when a stall begins, each on a thread of its own, to say which
//! resource srv's runtime was waiting on. A stall with an idle CPU, an empty queue and no I/O says only that a worker is
//! blocked; it does not say on what. These ask the likely suspects directly and the log says how long each took:
//!
//! - `file`: create a small file in the data folder and write to it, then `fsync` it (a frozen volume, as during a
//!   shadow-copy snapshot, holds both);
//! - `stderr`: write one line to stderr, which the launcher reads and logs line by line (a launcher that is slow to read,
//!   or a full pipe, holds it);
//! - `blocking`: run an empty closure on the runtime's blocking pool (a pool that is full or stuck holds it).
//!
//! A probe that is much slower than the others, or still waiting when the stall ends, names the frozen resource. A probe that
//! finishes in a few milliseconds is not it. Nothing here touches anything but its own file, which is removed at once.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// A probe that has not finished.
const PENDING: u64 = u64::MAX;

/// The results of the probes of one stall, filled in by their threads as each finishes.
#[derive(Debug)]
pub struct Probes {
    file_ms: AtomicU64,
    fsync_ms: AtomicU64,
    stderr_ms: AtomicU64,
    blocking_ms: AtomicU64,
}

/// What the probes had come to when it was read: milliseconds from the start of the probe, or `None` while it waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub file_ms: Option<u64>,
    pub fsync_ms: Option<u64>,
    pub stderr_ms: Option<u64>,
    pub blocking_ms: Option<u64>,
}

fn done(v: u64) -> Option<u64> {
    (v != PENDING).then_some(v)
}

impl Reading {
    /// The fields of the log line, with a leading space: a number of milliseconds, or `pending` for a probe still waiting.
    pub fn fields(&self) -> String {
        let f = |name: &str, v: Option<u64>| format!(" probe_{name}_ms={}", v.map_or("pending".to_string(), |ms| ms.to_string()));
        format!("{}{}{}{}", f("file", self.file_ms), f("fsync", self.fsync_ms), f("stderr", self.stderr_ms), f("blocking", self.blocking_ms))
    }
}

impl Probes {
    fn new() -> Self {
        Self { file_ms: AtomicU64::new(PENDING), fsync_ms: AtomicU64::new(PENDING), stderr_ms: AtomicU64::new(PENDING), blocking_ms: AtomicU64::new(PENDING) }
    }

    pub fn reading(&self) -> Reading {
        Reading {
            file_ms: done(self.file_ms.load(Ordering::Relaxed)),
            fsync_ms: done(self.fsync_ms.load(Ordering::Relaxed)),
            stderr_ms: done(self.stderr_ms.load(Ordering::Relaxed)),
            blocking_ms: done(self.blocking_ms.load(Ordering::Relaxed)),
        }
    }

    /// Start the probes. `dir` is the folder the file probe uses (the data folder, where srv's own files are), or `None` to
    /// skip it. Each probe runs on a thread of its own, so a frozen one holds nothing else, including the caller.
    pub fn start(dir: Option<PathBuf>, runtime: &tokio::runtime::Handle) -> Arc<Self> {
        let probes = Arc::new(Self::new());
        if let Some(dir) = dir {
            let p = probes.clone();
            spawn("stall-probe-file", move || probe_file(&p, &dir));
        }
        let p = probes.clone();
        spawn("stall-probe-stderr", move || {
            let t = Instant::now();
            let _ = writeln!(std::io::stderr().lock(), "{} probe: stderr write", super::stall_watch::PREFIX);
            p.stderr_ms.store(ms(t), Ordering::Relaxed);
        });
        let (p, t) = (probes.clone(), Instant::now());
        // The closure runs on the blocking pool; the time is from here, so the wait for a thread of the pool counts.
        drop(runtime.spawn_blocking(move || p.blocking_ms.store(ms(t), Ordering::Relaxed)));
        probes
    }
}

fn ms(t: Instant) -> u64 {
    t.elapsed().as_millis() as u64
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    // A thread that cannot be made leaves its probe pending, which the line says.
    let _ = std::thread::Builder::new().name(name.into()).spawn(f);
}

/// Create a file, write a byte to it and `fsync` it: the two times are separate, since a write can be taken by the cache
/// while the flush waits for the volume.
fn probe_file(p: &Probes, dir: &std::path::Path) {
    let path = dir.join(format!("stall-probe-{}.tmp", std::process::id()));
    let t = Instant::now();
    let file = std::fs::File::create(&path).and_then(|mut f| f.write_all(b"x").map(|()| f));
    p.file_ms.store(ms(t), Ordering::Relaxed);
    let t = Instant::now();
    if let Ok(f) = file {
        let _ = f.sync_all();
        drop(f);
    }
    p.fsync_ms.store(ms(t), Ordering::Relaxed);
    let _ = std::fs::remove_file(&path);
}

#[cfg(test)]
#[path = "stall_probe_tests.rs"]
mod tests;
