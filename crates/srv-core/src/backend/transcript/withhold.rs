// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The values srv holds secret (its instance key, an agent's token, a Vault value it handed to an agent's process) are
//! never written into an agent's transcript, and never served to a paired device from one: a line that carries one is
//! stored, and shown to a device, with the value replaced by [`MARK`]. A value is matched as it is and in its ordinary
//! spellings (base64, URL-encoded, hex, as JSON holds it: `vault::scrub::forms`).
//!
//! The values are registered where srv learns them (a token is minted or loaded, the instance key is made, a Vault value
//! is handed to a process). The registry holds only what can still be used:
//! - [`register`] keeps a value for the life of the process;
//! - [`hold`] keeps a value for an owner, until its expiry, until the owner is [`release`]d (its token revoked, its
//!   container removed, its device unpaired) or until the owner holds another value in its place;
//! - [`hold_until`] keeps a value that works until a given time, and keeps it until then even when a renewed one
//!   follows it: the value that was replaced still works, so it stays hidden until it expires;
//! - [`hold_kept`] keeps a value with no known expiry (a refresh token, an API key) and keeps the values an owner held
//!   before it, up to [`KEPT_PER_OWNER`], oldest dropped first;
//! - a batch of registrations ([`register_all`]) costs one rebuild of the matcher, made when a line next needs it.
//!
//! The registry is bounded and never fails open. A value up to [`MAX_POOLED_LEN`] goes into the one pattern, and the
//! registry holds at most [`MAX_TOTAL_BYTES`] of those; a larger value (a certificate bundle, a key file) is held apart
//! and matched by an exact search, up to [`MAX_VALUE_LEN`] each and [`MAX_LARGE_BYTES`] in all. Within a budget the
//! oldest values an owner holds make room first; a value that does not fit is refused, counted and logged. A pattern
//! that cannot be built is replaced by an exact search over the same values, and if even that is over its limit every
//! line is read as the mark ([`MARK`]) in place of its text. Either state is logged once with the counts and reported
//! to the hook ([`set_alert`]).

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use regex::{NoExpand, Regex, RegexBuilder};

use crate::backend::vault::scrub;

/// What a withheld value is replaced by.
pub const MARK: &str = "[withheld]";

/// Shorter values are not registered: matching them would mangle ordinary text.
pub const MIN_LEN: usize = 8;

/// How many values with no known expiry an owner keeps with [`hold_kept`].
pub const KEPT_PER_OWNER: usize = 8;

/// How many values an owner holds with [`hold_until`] at once: past it the one that expires first is dropped (the
/// value just held never is), so what one owner is given cannot crowd out the values of the others.
pub const UNTIL_PER_OWNER: usize = 16;

/// The longest a value is trusted to keep working (ms from now): an expiry beyond it is not believed, and the value is
/// held as one with no known expiry ([`hold_kept`]).
pub const MAX_TRUSTED_LIFE_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// The longest value the registry takes (bytes): a longer one is refused.
pub const MAX_VALUE_LEN: usize = 4 * 1024 * 1024;

/// The longest value that goes into the one pattern; a longer one is held apart and matched by an exact search.
pub const MAX_POOLED_LEN: usize = 32 * 1024;

/// The most the pattern's values hold (bytes of values, not of spellings): past it the oldest values an owner holds
/// make room.
pub const MAX_TOTAL_BYTES: usize = 2 * 1024 * 1024;

/// The most the values over [`MAX_POOLED_LEN`] hold in all (bytes). Each is kept in every spelling, about 15 times its
/// size, so this bounds what the exact search holds.
pub const MAX_LARGE_BYTES: usize = 4 * 1024 * 1024;

/// The most the values registered while a matcher is out of date hold (bytes, and how many): past it matching is closed
/// until the next matcher is swapped in.
const EXTRA_LIMIT: usize = 4 * 1024 * 1024;
const EXTRA_COUNT: usize = 4096;

/// The size limit of the one-pattern matcher, and of the exact search that replaces it (bytes of spellings).
const REGEX_LIMIT: usize = 64 << 20;
const EXACT_LIMIT: usize = 32 << 20;

/// How many values were refused, and how many times the one-pattern matcher could not be built.
static REFUSED: AtomicU64 = AtomicU64::new(0);
/// How many values stopped being held to make room for newer ones.
static EVICTED: AtomicU64 = AtomicU64::new(0);
static FALLBACKS: AtomicU64 = AtomicU64::new(0);

/// How the registry matches.
#[derive(Clone)]
enum Matcher {
    /// One pattern over every value in every spelling.
    Pattern(Arc<Regex>),
    /// The same spellings, longest first, searched one at a time: slower, and with no size limit but [`EXACT_LIMIT`].
    Exact(Arc<Vec<String>>),
    /// Neither could be used: every line reads as [`MARK`].
    Closed,
}

/// What the registry matches with: the pattern (or its fallbacks) for the pooled values, and the large values apart.
#[derive(Clone)]
struct Built {
    small: Option<Matcher>,
    /// The spellings of the values over [`MAX_POOLED_LEN`], the same as the pooled values have (`vault::scrub::forms`).
    large: Arc<Vec<String>>,
    /// The values registered since this matcher's values were taken, searched exactly until the next matcher is
    /// swapped in.
    extra: Arc<Interim>,
}

impl Built {
    fn closed(&self) -> bool {
        matches!(self.small, Some(Matcher::Closed))
    }
}

/// Values registered since the matcher in use was built. Their spellings are made by the first reader that needs them,
/// with no lock held, and kept for the readers after it.
#[derive(Default)]
struct Interim {
    values: Vec<Arc<str>>,
    spelled: OnceLock<Vec<String>>,
}

impl Interim {
    fn new(values: Vec<Arc<str>>) -> Self {
        Self { values, spelled: OnceLock::new() }
    }

    fn push(&mut self, value: Arc<str>) {
        self.values.push(value);
        self.spelled = OnceLock::new();
    }

    /// Every spelling of every value, longest first.
    fn spelled(&self) -> &[String] {
        self.spelled.get_or_init(|| {
            let mut needles: Vec<String> = self.values.iter().flat_map(|v| spellings(v)).collect();
            needles.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
            needles.dedup();
            needles
        })
    }
}

/// Every text that stands for `value`: its ordinary spellings, and, for a value of several lines (a private key), each
/// line of it that [`is_secret_line`], since a tool can print it with line numbers or in part. A value over
/// [`MAX_POOLED_LEN`] is searched one spelling at a time, so its lines are not added: they would be tens of thousands.
fn spellings(value: &str) -> Vec<String> {
    let mut out = scrub::forms(value);
    out.retain(|f| f.len() >= MIN_LEN);
    if value.len() <= MAX_POOLED_LEN && value.lines().nth(1).is_some() {
        for line in value.lines().map(str::trim).filter(|l| is_secret_line(l)) {
            // As it is, and as JSON holds it.
            let quoted = serde_json::Value::String(line.to_string()).to_string();
            out.push(quoted[1..quoted.len() - 1].to_string());
            out.push(line.to_string());
        }
    }
    out
}

/// A line of a value that is withheld on its own: key material, not the words and punctuation around it, which stand in
/// ordinary text too. That is one word of mixed characters, or a line holding a long encoded run (a key inside JSON).
/// A line is taken from the length the Vault's scrubber takes one ([`scrub::MIN_LINE`]). The `BEGIN` and `END` lines of
/// a key say nothing and are left.
fn is_secret_line(line: &str) -> bool {
    const RUN: usize = 32;
    let mixed = |s: &str| {
        s.bytes().any(|b| b.is_ascii_digit())
            || (s.bytes().any(|b| b.is_ascii_uppercase()) && s.bytes().any(|b| b.is_ascii_lowercase()))
    };
    let encoded = |c: char| c.is_ascii_alphanumeric() || "+/=_-".contains(c);
    line.len() >= scrub::MIN_LINE
        && !line.starts_with("-----")
        && ((!line.contains(char::is_whitespace) && mixed(line))
            || line.split(|c: char| !encoded(c)).any(|run| run.len() >= RUN && mixed(run)))
}

/// The state of the registry, for a health read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    /// `none` (nothing registered), `pattern`, `exact`, `closed`, or `large` (only values over [`MAX_POOLED_LEN`]).
    pub mode: &'static str,
    pub values: usize,
    /// How many of the values are over [`MAX_POOLED_LEN`].
    pub large: usize,
    pub bytes: usize,
    /// Values refused since the process started.
    pub refused: u64,
    /// Values that stopped being held, since the process started, to make room for newer ones.
    pub evicted: u64,
    /// Times the one-pattern matcher could not be built.
    pub fallbacks: u64,
}

struct Entry {
    /// Who holds the value; `None` for one kept for the life of the process.
    owner: Option<String>,
    value: String,
    /// Unix ms from which the value no longer works and is dropped.
    expires_at: Option<i64>,
}

impl Entry {
    /// Whether this is a value `base` holds with [`hold_until`]: held under `{base}#{its expiry}` and nothing else, so an
    /// owner whose own name starts with `{base}#` is not mistaken for it.
    fn is_until_of(&self, base: &str) -> bool {
        let Some(at) = self.expires_at else { return false };
        let suffix = self.owner.as_deref().and_then(|o| o.strip_prefix(base)).and_then(|rest| rest.strip_prefix('#'));
        suffix.is_some_and(|rest| rest.parse::<i64>().ok() == Some(at))
    }
}

#[derive(Default)]
struct Registry {
    entries: Vec<Entry>,
    matcher: Option<Built>,
    /// Told to the alert hook once the lock is released.
    alerts: Vec<String>,
    /// The sizes the matcher is built under (`None`: the constants), so a test can force a failure.
    limits: Option<(usize, usize)>,
    /// The values changed since `matcher` was built.
    stale: bool,
    /// The earliest expiry among the entries.
    next_expiry: Option<i64>,
    /// How many times the matcher has been built.
    rebuilds: usize,
    /// A matcher is being built, off the lock, from the values as they were when it began.
    building: bool,
    /// The values registered since the matcher was last swapped in, in the order they came.
    extra: Vec<Arc<str>>,
    /// How many of `extra` the build in progress already covers.
    extra_covered: usize,
    /// The bytes of `extra`.
    extra_bytes: usize,
    /// More was registered since the matcher was swapped in than `extra` holds ([`EXTRA_LIMIT`]): the matcher in use
    /// cannot be relied on until a build that began after it is swapped in, and every line reads as [`MARK`] meanwhile.
    overflow: bool,
    /// The same, for what was registered before the build in progress began (which that build covers).
    overflow_pre: bool,
}

/// What a build needs, taken under the lock so the build itself runs without it.
struct BuildJob {
    values: Vec<String>,
    limits: (usize, usize),
}

impl BuildJob {
    fn run(&self) -> Option<Built> {
        let values: Vec<&str> = self.values.iter().map(String::as_str).collect();
        build(&values, self.limits.0, self.limits.1)
    }
}

impl Registry {
    fn bytes(&self) -> usize {
        self.entries.iter().map(|e| e.value.len()).sum()
    }

    /// Counts a refusal and queues a line for the log and the alert hook: the first, then each power of two.
    fn refuse(&mut self, why: &str, len: usize) {
        let n = REFUSED.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            let line = format!("transcript withhold: a value was refused ({why}, {len} bytes); {n} refused since start");
            tracing::warn!(refused = n, len, why, "{line}");
            self.alerts.push(line);
        }
    }

    /// Counts `n` values that stopped being held to make room, and queues a line for the log and the alert hook when
    /// the count first reaches or passes a power of two.
    fn evicted(&mut self, n: u64) {
        let total = EVICTED.fetch_add(n, Ordering::Relaxed) + n;
        if (total - n + 1..=total).any(u64::is_power_of_two) {
            let line = format!("transcript withhold: {n} older value(s) are no longer held to make room; {total} since start");
            tracing::warn!(evicted = total, "{line}");
            self.alerts.push(line);
        }
    }

    /// Whether a value of `len` bytes can be taken at all.
    fn takes(&mut self, len: usize) -> bool {
        if len > MAX_VALUE_LEN {
            self.refuse("over the longest value", len);
            return false;
        }
        true
    }

    /// Makes the registry fit its budget after a value was pushed last, and says whether that value is kept. For its
    /// kind (pooled, or over [`MAX_POOLED_LEN`]) the oldest values an owner holds go first. When what cannot make room
    /// (the values kept for the process, and the new one) is already over the budget, nothing is evicted: the new
    /// value is refused and every other value stays.
    fn fit(&mut self) -> bool {
        let Some(newest) = self.entries.last() else { return true };
        let large = newest.value.len() > MAX_POOLED_LEN;
        let budget = if large { MAX_LARGE_BYTES } else { MAX_TOTAL_BYTES };
        let same_kind = |e: &Entry| (e.value.len() > MAX_POOLED_LEN) == large;
        let last = self.entries.len() - 1;
        let fixed: usize = self.entries.iter().enumerate().filter(|(i, e)| same_kind(e) && (e.owner.is_none() || *i == last)).map(|(_, e)| e.value.len()).sum();
        if fixed > budget {
            let len = self.entries.pop().map_or(0, |e| e.value.len());
            self.refuse("the registry is full", len);
            return false;
        }
        let mut evicted = 0;
        while self.entries.iter().filter(|e| same_kind(e)).map(|e| e.value.len()).sum::<usize>() > budget {
            let last = self.entries.len() - 1;
            if let Some(oldest) = self.entries[..last].iter().position(|e| e.owner.is_some() && same_kind(e)) {
                self.entries.remove(oldest);
                evicted += 1;
            } else {
                break;
            }
        }
        if evicted > 0 {
            self.evicted(evicted);
        }
        true
    }

    fn reindex(&mut self) {
        self.next_expiry = self.entries.iter().filter_map(|e| e.expires_at).min();
    }

    /// Keeps `value` for the process (`owner` `None`) or for `owner`, in place of what the owner held. A value
    /// shorter than [`MIN_LEN`] is not kept, so an owner given one holds nothing.
    fn add(&mut self, owner: Option<&str>, value: &str, expires_at: Option<i64>) {
        let value = value.trim();
        let keep = value.len() >= MIN_LEN;
        if keep && !self.takes(value.len()) {
            // A refused value changes nothing: what the owner held is still held.
            return;
        }
        let mine = |e: &Entry| e.owner.as_deref() == owner;
        if let Some(same) = self.entries.iter_mut().find(|e| mine(e) && e.value == value) {
            if keep && owner.is_none() {
                return;
            }
            if keep && owner.is_some() {
                // The same value again: the matcher stays, only the expiry can move.
                same.expires_at = expires_at;
                self.entries.retain(|e| !(mine(e) && e.value != value));
                self.reindex();
                return;
            }
        }
        let was_stale = self.stale;
        let mut old = Vec::new();
        if owner.is_some() {
            let (theirs, rest) = std::mem::take(&mut self.entries).into_iter().partition(|e| mine(e));
            self.entries = rest;
            old = theirs;
            self.stale |= !old.is_empty();
        }
        if keep {
            self.entries.push(Entry { owner: owner.map(str::to_string), value: value.to_string(), expires_at });
            if self.fit() {
                self.stale = true;
                self.note_added(value);
            } else {
                // Not kept for lack of room: what the owner held is still held.
                self.entries.extend(old);
                self.stale = was_stale;
            }
        }
        self.reindex();
    }

    /// [`hold_until`] at `now`: a value held with an expiry that is believed is one of at most [`UNTIL_PER_OWNER`] for
    /// `base`; one with an expiry beyond [`MAX_TRUSTED_LIFE_MS`] is one of those kept with no expiry.
    fn add_until(&mut self, base: &str, value: &str, expires_at: i64, now: i64) {
        if expires_at.saturating_sub(now) > MAX_TRUSTED_LIFE_MS {
            self.add_kept(base, value);
            return;
        }
        let owner = format!("{base}#{expires_at}");
        self.add(Some(&owner), value, Some(expires_at));
        let held = |e: &Entry| e.is_until_of(base);
        let mut dropped = 0u64;
        while self.entries.iter().filter(|e| held(e)).count() > UNTIL_PER_OWNER {
            let soonest = self.entries.iter().enumerate().filter(|(_, e)| held(e) && e.owner.as_deref() != Some(owner.as_str())).min_by_key(|(_, e)| e.expires_at);
            let Some((at, _)) = soonest else { break };
            self.entries.remove(at);
            dropped += 1;
        }
        if dropped > 0 {
            self.stale = true;
            self.reindex();
            self.evicted(dropped);
        }
    }

    /// Keeps `value` for `owner` along with what the owner kept before, up to [`KEPT_PER_OWNER`] (the oldest is dropped).
    fn add_kept(&mut self, owner: &str, value: &str) {
        let value = value.trim();
        let mine = |e: &Entry| e.owner.as_deref() == Some(owner);
        if value.len() < MIN_LEN || self.entries.iter().any(|e| mine(e) && e.value == value) || !self.takes(value.len()) {
            return;
        }
        self.entries.push(Entry { owner: Some(owner.to_string()), value: value.to_string(), expires_at: None });
        if !self.fit() {
            return;
        }
        if self.entries.iter().filter(|e| mine(e)).count() > KEPT_PER_OWNER {
            if let Some(oldest) = self.entries.iter().position(|e| mine(e)) {
                self.entries.remove(oldest);
            }
        }
        self.stale = true;
        self.note_added(value);
        self.reindex();
    }

    /// Drops what `owner` holds, and what it holds with [`hold_until`].
    fn release_all(&mut self, owner: &str) {
        let before = self.entries.len();
        self.entries.retain(|e| e.owner.as_deref().map_or(true, |o| o != owner) && !e.is_until_of(owner));
        if self.entries.len() != before {
            self.stale = true;
            self.reindex();
        }
    }

    /// Drops what every owner whose name starts with `prefix` holds.
    fn release_prefix(&mut self, prefix: &str) {
        let before = self.entries.len();
        self.entries.retain(|e| !e.owner.as_deref().is_some_and(|o| o.starts_with(prefix)));
        if self.entries.len() != before {
            self.stale = true;
            self.reindex();
        }
    }

    fn release(&mut self, owner: &str) {
        let before = self.entries.len();
        self.entries.retain(|e| e.owner.as_deref() != Some(owner));
        if self.entries.len() != before {
            self.stale = true;
            self.reindex();
        }
    }

    /// Drops what has run out by `now`.
    fn expire(&mut self, now: i64) {
        if self.next_expiry.is_some_and(|at| at <= now) {
            self.entries.retain(|e| e.expires_at.map_or(true, |at| at > now));
            self.stale = true;
            self.reindex();
        }
    }

    /// Whether the matcher is right for `now` as it stands.
    fn current(&self, now: i64) -> bool {
        !self.stale && !self.overflow && !self.overflow_pre && self.next_expiry.map_or(true, |at| at > now)
    }

    /// What a reader uses while a build runs: the matcher in use with the values registered since, or closed when more
    /// was registered than those can hold, or when there is no matcher in use to add them to.
    fn interim(&self) -> Option<Built> {
        if self.overflow || self.overflow_pre || (self.matcher.is_none() && self.building) {
            return Some(Built { small: Some(Matcher::Closed), large: Arc::default(), extra: Arc::default() });
        }
        self.matcher.clone()
    }

    /// The matcher for the values that have not run out at `now`, built only when they changed, and here and now.
    fn matcher(&mut self, now: i64) -> Option<Built> {
        if let Some(job) = self.begin_build(now) {
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run())) {
                Ok(built) => self.finish_build(built),
                Err(panic) => {
                    self.lost_build();
                    std::panic::resume_unwind(panic);
                }
            }
        }
        self.matcher.clone()
    }

    /// A build ended without finishing: one is due again, and what it would have covered is not covered.
    fn lost_build(&mut self) {
        self.building = false;
        self.stale = true;
        self.overflow |= self.overflow_pre;
        self.overflow_pre = false;
    }

    /// Notes that the values changed and a matcher is wanted: the values to build it from, when no build is running.
    fn begin_build(&mut self, now: i64) -> Option<BuildJob> {
        self.expire(now);
        if !self.stale || self.building {
            return None;
        }
        self.stale = false;
        self.building = true;
        self.extra_covered = self.extra.len();
        self.overflow_pre = std::mem::take(&mut self.overflow);
        let limits = self.limits.unwrap_or((REGEX_LIMIT, EXACT_LIMIT));
        Some(BuildJob { values: self.entries.iter().map(|e| e.value.clone()).collect(), limits })
    }

    /// Swaps in a finished matcher. What was registered while it was built stays covered by the exact search, and the
    /// matcher is built again when a line next needs it.
    fn finish_build(&mut self, built: Option<Built>) {
        let was = mode_of(self.matcher.as_ref());
        self.extra.drain(..self.extra_covered.min(self.extra.len()));
        self.extra_bytes = self.extra.iter().map(|v| v.len()).sum();
        self.extra_covered = 0;
        self.overflow_pre = false;
        self.matcher = built;
        self.refresh_extra();
        let now_mode = mode_of(self.matcher.as_ref());
        if matches!(now_mode, "exact" | "closed") && now_mode != was {
            let n = FALLBACKS.load(Ordering::Relaxed);
            let line = format!(
                "transcript withhold: matching is degraded to {now_mode} ({} values, {} bytes; {n} builds failed, {} refused since start)",
                self.entries.len(),
                self.bytes(),
                REFUSED.load(Ordering::Relaxed)
            );
            tracing::warn!(mode = now_mode, values = self.entries.len(), "{line}");
            self.alerts.push(line);
        }
        self.rebuilds += 1;
        self.building = false;
    }

    /// [`finish_build`](Self::finish_build), and what the reader that built the matcher reads with: closed when more was
    /// registered during the build than the interim values hold.
    fn finish_and_read(&mut self, built: Option<Built>) -> Option<Built> {
        self.finish_build(built);
        self.interim()
    }

    /// Covers a value just registered in every spelling, in the matcher in use, until the next one is swapped in. With
    /// no matcher yet, the first read builds one under the lock.
    fn note_added(&mut self, value: &str) {
        if self.matcher.is_none() || self.overflow {
            return;
        }
        if self.extra_bytes + value.len() > EXTRA_LIMIT || self.extra.len() >= EXTRA_COUNT {
            let line = format!("transcript withhold: more was registered than a matcher being rebuilt can cover ({} values, {} bytes); matching is closed until it is swapped in", self.extra.len(), self.extra_bytes);
            tracing::warn!("{line}");
            self.alerts.push(line);
            self.overflow = true;
            self.extra.clear();
            self.extra_bytes = 0;
            self.refresh_extra();
            return;
        }
        let value: Arc<str> = Arc::from(value);
        self.extra_bytes += value.len();
        self.extra.push(Arc::clone(&value));
        if let Some(built) = self.matcher.as_mut() {
            match Arc::get_mut(&mut built.extra) {
                Some(interim) => interim.push(value),
                None => built.extra = Arc::new(Interim::new(self.extra.clone())),
            }
        }
    }

    /// Puts `extra` into the matcher in use. Pointers only: the spellings are made by a reader, off the lock.
    fn refresh_extra(&mut self) {
        if self.extra.is_empty() && self.matcher.as_ref().is_some_and(|b| b.small.is_none() && b.large.is_empty()) {
            self.matcher = None;
            return;
        }
        if self.extra.is_empty() {
            if let Some(built) = self.matcher.as_mut() {
                built.extra = Arc::default();
            }
            return;
        }
        let built = self.matcher.get_or_insert_with(|| Built { small: None, large: Arc::default(), extra: Arc::default() });
        built.extra = Arc::new(Interim::new(self.extra.clone()));
    }
}

fn mode_of(built: Option<&Built>) -> &'static str {
    match built.map(|b| (&b.small, !b.large.is_empty())) {
        None => "none",
        Some((Some(Matcher::Pattern(_)), _)) => "pattern",
        Some((Some(Matcher::Exact(_)), _)) => "exact",
        Some((Some(Matcher::Closed), _)) => "closed",
        Some((None, _)) => "large",
    }
}

fn state() -> &'static RwLock<Registry> {
    static STATE: OnceLock<RwLock<Registry>> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

type Alert = Box<dyn Fn(&str) + Send + Sync>;

static ALERT: OnceLock<Alert> = OnceLock::new();

/// Sets what is told when the registry refuses a value or degrades its matching: one line with the counts, never a
/// value. Called outside the registry's lock, so it may read or write the registry. The first call wins.
pub fn set_alert(alert: impl Fn(&str) + Send + Sync + 'static) {
    let _ = ALERT.set(Box::new(alert));
}

/// Runs `f` on the registry under its write lock, then tells the alert hook what it queued.
fn with_write<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    with_write_in(state(), f)
}

fn with_write_in<R>(lock: &RwLock<Registry>, f: impl FnOnce(&mut Registry) -> R) -> R {
    let (result, alerts) = {
        let mut registry = lock.write().unwrap_or_else(|e| e.into_inner());
        let result = f(&mut registry);
        (result, std::mem::take(&mut registry.alerts))
    };
    if let Some(alert) = ALERT.get() {
        alerts.iter().for_each(|line| alert(line));
    }
    result
}

/// The state of the registry now.
pub fn health() -> Health {
    let matcher = matcher();
    let registry = state().read().unwrap_or_else(|e| e.into_inner());
    Health {
        mode: mode_of(matcher.as_ref()),
        values: registry.entries.len(),
        large: registry.entries.iter().filter(|e| e.value.len() > MAX_POOLED_LEN).count(),
        bytes: registry.bytes(),
        refused: REFUSED.load(Ordering::Relaxed),
        evicted: EVICTED.load(Ordering::Relaxed),
        fallbacks: FALLBACKS.load(Ordering::Relaxed),
    }
}

/// Registers `value` to be withheld from now on, for the life of the process. A value shorter than [`MIN_LEN`] and one
/// already registered change nothing.
pub fn register(value: &str) {
    with_write(|r| r.add(None, value, None));
}

/// [`register`] for each of `values`, under one lock: the matcher is built once for the lot, when a line next needs it.
pub fn register_all<'a>(values: impl IntoIterator<Item = &'a str>) {
    with_write(|registry| {
        for value in values {
            registry.add(None, value, None);
        }
    });
}

/// Withholds `value` for `owner`, in place of what the owner held before, until `expires_at` (unix ms; `None` for no
/// expiry) or until the owner is [`release`]d. Holding the value the owner already holds changes nothing.
pub fn hold(owner: &str, value: &str, expires_at: Option<i64>) {
    with_write(|r| r.add(Some(owner), value, expires_at));
}

/// Withholds `value` for `owner` until `expires_at` (unix ms), when it stops working. A renewed value the owner holds
/// next with [`hold_until`] does not take its place: the value that was replaced still works until its own expiry,
/// so it stays withheld until then. Holding the same value and expiry again changes nothing.
pub fn hold_until(owner: &str, value: &str, expires_at: i64) {
    let now = agentmux_common::time::now_ms();
    with_write(|r| r.add_until(owner, value, expires_at, now));
}

/// Withholds `value` for `owner` with no expiry, until the process ends or the owner is [`release`]d. The values the
/// owner kept before it stay withheld too, up to [`KEPT_PER_OWNER`]: past that the oldest is dropped. Keeping the same
/// value again changes nothing.
pub fn hold_kept(owner: &str, value: &str) {
    with_write(|r| r.add_kept(owner, value));
}

/// Stops withholding what `owner` holds: its value no longer works.
pub fn release(owner: &str) {
    with_write(|r| r.release(owner));
}

/// [`release_all`] for every owner whose name starts with `prefix`.
pub fn release_prefix(prefix: &str) {
    with_write(|r| r.release_prefix(prefix));
}

/// [`release`] for what `owner` holds and what it holds with [`hold_until`].
pub fn release_all(owner: &str) {
    with_write(|r| r.release_all(owner));
}

/// What matches `values`. The values up to [`MAX_POOLED_LEN`] go into one matcher for every value in every spelling,
/// longest first so a spelling that contains another is replaced whole; when one pattern cannot be built under
/// `regex_limit` the same spellings are searched one at a time, and when they are over `exact_limit` bytes the matcher
/// is [`Matcher::Closed`]. The larger values are held apart and searched exactly. `None` when nothing is registered.
fn build(values: &[&str], regex_limit: usize, exact_limit: usize) -> Option<Built> {
    let (large, pooled): (Vec<&str>, Vec<&str>) = values.iter().partition(|v| v.len() > MAX_POOLED_LEN);
    let mut large_needles: Vec<String> = large.iter().flat_map(|v| spellings(v)).collect();
    large_needles.sort_by(|a, b| b.len().cmp(&a.len()));
    large_needles.dedup();
    let small = build_pooled(&pooled, regex_limit, exact_limit);
    if small.is_none() && large_needles.is_empty() {
        return None;
    }
    Some(Built { small, large: Arc::new(large_needles), extra: Arc::default() })
}

fn build_pooled(values: &[&str], regex_limit: usize, exact_limit: usize) -> Option<Matcher> {
    let mut needles: Vec<String> = Vec::new();
    for value in values {
        for form in spellings(value) {
            if !needles.contains(&form) {
                needles.push(form);
            }
        }
    }
    if needles.is_empty() {
        return None;
    }
    needles.sort_by(|a, b| b.len().cmp(&a.len()));
    let pattern = needles.iter().map(|n| regex::escape(n)).collect::<Vec<_>>().join("|");
    // A limit of 0 means no one-pattern matcher at all.
    let built = if regex_limit == 0 { Err("no pattern allowed".to_string()) } else { RegexBuilder::new(&pattern).size_limit(regex_limit).build().map_err(|e| e.to_string()) };
    match built {
        Ok(matcher) => Some(Matcher::Pattern(Arc::new(matcher))),
        Err(e) => {
            FALLBACKS.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(error = %e, values = values.len(), "transcript withhold: the matcher could not be built as one pattern");
            let bytes: usize = needles.iter().map(String::len).sum();
            Some(if bytes > exact_limit { Matcher::Closed } else { Matcher::Exact(Arc::new(needles)) })
        }
    }
}

/// Puts the registry back to wanting a build if the one in progress ends without finishing.
struct BuildGuard<'a>(&'a RwLock<Registry>, bool);

impl Drop for BuildGuard<'_> {
    fn drop(&mut self) {
        if !self.1 {
            with_write_in(self.0, Registry::lost_build);
        }
    }
}

/// The matcher to read with. When the values changed it is built from a copy of them with no lock held: readers meanwhile
/// use the matcher they had, plus an exact search for what was registered since, so nothing registered is ever left
/// out. Only the very first matcher is built under the lock, because until then there is nothing to read with.
fn matcher() -> Option<Built> {
    // Tests share the registry and assert that a released value is shown at once, so there a reader waits for the
    // build in progress; a reader outside tests never does. The server's own tests are tests too, though this crate
    // is built without `cfg(test)` for them: its `test-support` feature says so.
    read_from(state(), cfg!(any(test, feature = "test-support")))
}

/// [`matcher`] on `lock`; with `wait`, a reader that finds a build running waits for it.
fn read_from(lock: &RwLock<Registry>, wait: bool) -> Option<Built> {
    let now = agentmux_common::time::now_ms();
    {
        let registry = lock.read().unwrap_or_else(|e| e.into_inner());
        // While a build runs, the matcher in use is still the one it replaces.
        if registry.current(now) && !(wait && registry.building) {
            return registry.matcher.clone();
        }
    }
    let job = with_write_in(lock, |r| {
        if r.matcher.is_none() && !r.building {
            return Err(r.matcher(now));
        }
        Ok(r.begin_build(now))
    });
    let job = match job {
        Err(built) => return built,
        Ok(Some(job)) => job,
        Ok(None) if wait => {
            while lock.read().unwrap_or_else(|e| e.into_inner()).building {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            return read_from(lock, true);
        }
        Ok(None) => return lock.read().unwrap_or_else(|e| e.into_inner()).interim(),
    };
    let mut guard = BuildGuard(lock, false);
    let built = job.run();
    let matcher = with_write_in(lock, |r| r.finish_and_read(built));
    guard.1 = true;
    matcher
}

/// Where each needle of `needles` is in `text`.
fn needle_spans(needles: &[String], text: &str, spans: &mut Vec<(usize, usize)>) {
    for needle in needles.iter().filter(|n| n.len() <= text.len()) {
        spans.extend(text.match_indices(needle.as_str()).map(|(at, found)| (at, at + found.len())));
    }
}

/// `text` with every value `built` knows replaced by [`MARK`]. Every group (the pooled values, the large ones, the ones
/// registered since) is matched against the original text, and matches that overlap are one: a value inside another, or
/// two that overlap, are withheld whole whichever was registered first. Never the text of a line when matching is closed.
fn replaced<'a>(built: &Built, text: &'a str) -> Cow<'a, str> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    match &built.small {
        Some(Matcher::Closed) => return Cow::Owned(MARK.to_string()),
        Some(Matcher::Pattern(regex)) => spans.extend(regex.find_iter(text).map(|m| (m.start(), m.end()))),
        Some(Matcher::Exact(needles)) => needle_spans(needles, text, &mut spans),
        None => {}
    }
    needle_spans(&built.large, text, &mut spans);
    needle_spans(built.extra.spelled(), text, &mut spans);
    if spans.is_empty() {
        return Cow::Borrowed(text);
    }
    spans.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let (mut copied, mut start, mut end) = (0, spans[0].0, spans[0].1);
    for &(from, to) in &spans[1..] {
        if from < end {
            end = end.max(to);
            continue;
        }
        out.push_str(&text[copied..start]);
        out.push_str(MARK);
        (copied, start, end) = (end, from, to);
    }
    out.push_str(&text[copied..start]);
    out.push_str(MARK);
    out.push_str(&text[end..]);
    Cow::Owned(out)
}

/// `text` with every registered value, and every Claude sign-in token by its shape, replaced by [`MARK`]; the text itself
/// when it holds none. Never the text of a line when matching is closed: then every line is the mark.
pub fn text(text: &str) -> Cow<'_, str> {
    let registered = match matcher() {
        Some(built) => replaced(&built, text),
        None => Cow::Borrowed(text),
    };
    match super::withhold_shape::replaced(&registered, MARK) {
        Some(shaped) => Cow::Owned(shaped),
        None => registered,
    }
}

/// [`text`] for a line srv builds from others, or compares: while matching is closed the text is left as it is, not read
/// as the mark, which would make any two lines equal and a built line no JSON. The write path and every read still mask.
pub fn text_while_open(text: &str) -> Cow<'_, str> {
    unless_closed(matcher().as_ref(), text)
}

fn unless_closed<'a>(built: Option<&Built>, text: &'a str) -> Cow<'a, str> {
    match built {
        Some(built) if !built.closed() => replaced(built, text),
        _ => Cow::Borrowed(text),
    }
}

/// Whether matching is closed now, so that every text reads as the mark.
pub fn is_closed() -> bool {
    matcher().is_some_and(|built| built.closed())
}

/// Whether `text` holds a registered value, in any of its spellings: the same matcher [`text`] replaces with. Always
/// true when matching is closed.
pub fn holds(text: &str) -> bool {
    if super::withhold_shape::holds(text) {
        return true;
    }
    let Some(built) = matcher() else { return false };
    let small = match &built.small {
        Some(Matcher::Pattern(regex)) => regex.is_match(text),
        Some(Matcher::Exact(needles)) => needles.iter().any(|n| text.contains(n.as_str())),
        Some(Matcher::Closed) => true,
        None => false,
    };
    small || built.large.iter().chain(built.extra.spelled()).any(|n| text.contains(n.as_str()))
}

/// [`text`] over transcript bytes (NDJSON lines); bytes that are not UTF-8 are left as they are, except when matching is
/// closed: then every line is the mark.
pub fn lines(data: &[u8]) -> Cow<'_, [u8]> {
    if is_closed() {
        return Cow::Owned(MARK.as_bytes().to_vec());
    }
    let Ok(as_text) = std::str::from_utf8(data) else { return Cow::Borrowed(data) };
    match text(as_text) {
        Cow::Borrowed(_) => Cow::Borrowed(data),
        Cow::Owned(replaced) => Cow::Owned(replaced.into_bytes()),
    }
}

/// [`text`] over each line, in place.
pub fn in_place(lines: &mut [String]) {
    for line in lines {
        if let Cow::Owned(replaced) = text(line) {
            *line = replaced;
        }
    }
}

#[cfg(test)]
#[path = "withhold_tests.rs"]
mod tests;
