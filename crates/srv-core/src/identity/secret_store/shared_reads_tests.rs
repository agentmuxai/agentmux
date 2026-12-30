// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reads of one account share the platform call, and a caller waits for it a bounded time.

use super::*;

const SHORT: Duration = Duration::from_millis(50);
const LONG: Duration = Duration::from_secs(10);

/// A fake platform read: counts how often it's called, and each call
/// blocks until `open`, like a read held by an unanswered dialog.
struct Gate {
    calls: std::sync::atomic::AtomicUsize,
    open: Mutex<bool>,
    opened: Condvar,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self { calls: Default::default(), open: Mutex::new(false), opened: Condvar::new() })
    }
    fn read(self: &Arc<Self>, value: &'static str) -> impl FnOnce() -> ReadResult + Send + 'static {
        let gate = self.clone();
        move || {
            gate.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            drop(gate.opened.wait_while(lock(&gate.open), |open| !*open).unwrap());
            Ok(Some(Zeroizing::new(value.to_string())))
        }
    }
    fn open(&self) {
        *lock(&self.open) = true;
        self.opened.notify_all();
    }
    fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

fn secret(value: &str) -> ReadResult {
    Ok(Some(Zeroizing::new(value.to_string())))
}

#[test]
fn a_read_that_finishes_in_time_returns_its_value() {
    let reads = SharedReads::new();
    assert_eq!(reads.read("a", LONG, || secret("v")), Ok(secret("v")));
    assert_eq!(reads.read("b", LONG, || Ok(None)), Ok(Ok(None)));
}

#[test]
fn retries_behind_an_unanswered_read_share_it_instead_of_queueing_more() {
    // 2026-10-08: once-a-minute retries behind one open dialog queued a
    // read each, and every Deny showed the next one's dialog.
    let reads = SharedReads::new();
    let gate = Gate::new();
    for _ in 0..5 {
        assert_eq!(reads.read("muxbus", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
    }
    std::thread::sleep(SHORT);
    assert_eq!(gate.calls(), 1, "each retry started its own platform read");
    gate.open();
}

/// srv's start reads the Vault key in several passes: with nobody to answer, they wait for it once.
#[test]
fn a_read_that_ran_out_of_time_is_not_waited_for_again() {
    let reads = SharedReads::new();
    let gate = Gate::new();
    assert_eq!(reads.read("vault", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
    let started = std::time::Instant::now();
    assert_eq!(reads.read("vault", LONG, gate.read("v")), Err(RunOutcome::TimedOut));
    assert!(started.elapsed() < LONG / 2, "waited {:?} again", started.elapsed());
    // Its answer still counts: the next read starts its own.
    gate.open();
    std::thread::sleep(SHORT);
    assert_eq!(reads.read("vault", LONG, gate.read("v")), Ok(secret("v")));
}

#[test]
fn callers_that_join_a_read_all_get_its_answer() {
    let reads = Arc::new(SharedReads::new());
    let gate = Gate::new();
    let waiters: Vec<_> = (0..3)
        .map(|_| {
            let (reads, read) = (reads.clone(), gate.read("secret"));
            std::thread::spawn(move || reads.read("acct", LONG, read))
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300)); // all three are waiting
    gate.open();
    for waiter in waiters {
        assert_eq!(waiter.join().unwrap(), Ok(secret("secret")));
    }
    assert_eq!(gate.calls(), 1);
}

#[test]
fn a_read_after_the_answer_reads_again() {
    // No caching: a later read must see a later value.
    let reads = SharedReads::new();
    let gate = Gate::new();
    gate.open();
    assert_eq!(reads.read("acct", LONG, gate.read("v")), Ok(secret("v")));
    assert_eq!(reads.read("acct", LONG, gate.read("v")), Ok(secret("v")));
    assert_eq!(gate.calls(), 2);
}

#[test]
fn accounts_are_read_separately() {
    let reads = SharedReads::new();
    let gate = Gate::new();
    assert_eq!(reads.read("a", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
    assert_eq!(reads.read("b", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
    std::thread::sleep(SHORT);
    assert_eq!(gate.calls(), 2);
    gate.open();
}

#[test]
fn after_forget_the_next_read_starts_its_own_and_later_ones_share_that() {
    let reads = SharedReads::new();
    let (old, new) = (Gate::new(), Gate::new());
    assert_eq!(reads.read("acct", SHORT, old.read("before")), Err(RunOutcome::TimedOut));
    reads.forget("acct"); // a write happened
    assert_eq!(reads.read("acct", SHORT, new.read("after")), Err(RunOutcome::TimedOut));
    // The old read finishing must not drop the new one from the map.
    old.open();
    std::thread::sleep(SHORT);
    assert_eq!(reads.read("acct", SHORT, new.read("after")), Err(RunOutcome::TimedOut));
    std::thread::sleep(SHORT);
    assert_eq!((old.calls(), new.calls()), (1, 1));
    new.open();
}

#[test]
fn only_a_write_that_succeeded_stops_sharing_the_waiting_read() {
    let reads = SharedReads::new();
    let gate = Gate::new();
    assert_eq!(reads.read("acct", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
    // A failed write changed nothing: retries keep joining the waiting read.
    let _ = reads.after_write("acct", Err::<(), _>("keychain write failed".to_string()));
    assert_eq!(reads.read("acct", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
    std::thread::sleep(SHORT);
    assert_eq!(gate.calls(), 1, "a failed write let a retry start a second read");
    // A write that succeeded did: the next read starts its own.
    let _ = reads.after_write("acct", Ok(()));
    assert_eq!(reads.read("acct", SHORT, gate.read("v")), Err(RunOutcome::TimedOut));
    std::thread::sleep(SHORT);
    assert_eq!(gate.calls(), 2);
    gate.open();
}

#[test]
fn a_read_whose_thread_cannot_start_fails_and_does_not_block_the_next() {
    let reads = SharedReads::new();
    let refuse = |_: Box<dyn FnOnce() + Send>| Err(std::io::Error::other("no threads left"));
    let failed = reads.read_with("acct", LONG, || Ok(None), refuse).unwrap();
    assert!(failed.unwrap_err().contains("no threads left"));
    // Not left waiting on a read that never started.
    assert_eq!(reads.read("acct", LONG, || secret("v")), Ok(secret("v")));
}

#[test]
fn a_panicking_read_is_reported_as_such_and_the_next_read_tries_again() {
    // A panic must not be reported as "timed out": it failed at once,
    // not after the full deadline.
    let reads = SharedReads::new();
    assert_eq!(
        reads.read("acct", LONG, || panic!("simulated worker panic")),
        Err(RunOutcome::WorkerPanicked)
    );
    assert_eq!(reads.read("acct", LONG, || Ok(None)), Ok(Ok(None)));
}

#[test]
fn run_outcome_message_distinguishes_timeout_from_panic() {
    assert!(run_outcome_message("read", RunOutcome::TimedOut).contains("timed out"));
    assert!(run_outcome_message("read", RunOutcome::WorkerPanicked).contains("panicked"));
}
