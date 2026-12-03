// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The account's other installs, read back from the relay for the Swarm's cloud tier
//! (`docs/specs/SPEC_SWARM_CLOUD_TIER_2026_11_14.md`): the presence records `wan_presence` publishes, listed by
//! the relay for the signed-in account.
//!
//! A record is display data. Each one is verified before it is used (the install's own signature, its id against
//! its key, the bounds), so the relay's list is trusted for availability and not for correctness; nothing acts on
//! one. The read is on demand, behind a 30-second cache: nothing runs while nobody asks. Signed out, a relay
//! without the route, a refusal or a network error each leave no cloud tier and no error in an answer; after a
//! network error the last good list is kept for ten minutes, ageing as time goes.

use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tokio::sync::watch;

use super::install_presence::{text_in_bounds, InstallPresence, MAX_PRESENCE_NAME_CHARS, MAX_PRESENCE_VERSION_CHARS, PRESENCE_VERSION_LINES};

/// A read this old is read again on the next ask.
const FRESH_MS: u64 = 30_000;
/// How long the last good list is kept while the relay cannot be read.
const KEEP_LAST_GOOD_MS: u64 = 10 * 60_000;
/// How long an ask waits for a read before it answers from the cache.
const READ_BUDGET: Duration = Duration::from_millis(1_500);
/// The relay answers at most this many records, and a body past this size is not read.
const MAX_RECORDS: usize = 500;
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// One verified record of another install, with when the relay heard from it on this machine's clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudInstall {
    pub record: InstallPresence,
    pub seen_at_ms: u64,
}

/// A record of a version this build cannot read (a newer AgentMux published it), as far as it can be told: only the fields a
/// plain reading of it gives, none of them verified, since its signature covers material this build cannot rebuild. It is
/// shown as a computer that needs a newer AgentMux, never as one with agents, and never used for anything else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewerInstall {
    pub instance_id: String,
    pub hostname: String,
    pub channel: String,
    pub os: String,
    /// The AgentMux version the record says it was made by; empty when it does not say, or says something that is not a version.
    pub app_version: String,
    /// The record's own format version.
    pub record_version: u64,
    pub seen_at_ms: u64,
}

/// How the last read went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudState {
    /// Signed out, or the relay has no such list.
    Off,
    Ok,
    /// The last read failed: the list is the one kept, or empty.
    Unavailable,
}

impl CloudState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Ok => "ok",
            Self::Unavailable => "unavailable",
        }
    }
}

/// What the Swarm reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudView {
    pub installs: Vec<CloudInstall>,
    /// Computers whose records this build cannot read because they are newer: shown as needing a newer AgentMux.
    pub newer: Vec<NewerInstall>,
    pub state: CloudState,
}

/// What one read of the relay came to.
#[derive(Debug)]
pub enum Fetched {
    /// No sign-in, or the relay refused it.
    SignedOut,
    /// The relay does not have the list (an older relay).
    NoRoute,
    /// Unreachable, a server error or an answer that is not the list.
    Failed,
    /// The records as the relay sent them, and the relay's clock.
    Records { raw: Vec<serde_json::Value>, relay_now_ms: Option<u64> },
}

/// Where the list is read from.
pub trait Source: Send + Sync + 'static {
    fn fetch(&self) -> impl Future<Output = Fetched> + Send;
}

/// The records that verify, with their ages moved onto this machine's clock. A record the relay heard from
/// `age` ago was seen `age` before `local_now_ms`, whatever this clock says about the relay's: so a wrong local
/// clock does not make a live machine stale. A goodbye is left out.
pub fn verified(raw: Vec<serde_json::Value>, relay_now_ms: Option<u64>, local_now_ms: u64) -> Vec<CloudInstall> {
    split(raw, relay_now_ms, local_now_ms).0
}

/// A plain-text field of a record this build cannot verify: kept only when it is the bounded, control-free text a verified
/// record's field must be.
fn plain(value: &serde_json::Value, key: &str, max_chars: usize) -> Option<String> {
    value.get(key).and_then(serde_json::Value::as_str).filter(|s| text_in_bounds(s, max_chars)).map(str::to_string)
}

/// A record of a format newer than this build reads, seen as far as can be told, or `None` when it is not one (a record of a
/// known version that did not verify is damaged or forged and is left out). The line it logs names the format and the computer.
fn newer_install(value: &serde_json::Value, received_at_ms: u64, seen_at_ms: u64) -> Option<NewerInstall> {
    let record_version = value.get("v").and_then(serde_json::Value::as_u64).filter(|v| *v > u64::from(PRESENCE_VERSION_LINES))?;
    let instance_id = plain(value, "instance_id", 64).filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))?;
    let hostname = plain(value, "hostname", MAX_PRESENCE_NAME_CHARS)?;
    let channel = plain(value, "channel", MAX_PRESENCE_NAME_CHARS).unwrap_or_default();
    let os = plain(value, "os", 16).filter(|os| os.chars().all(|c| c.is_ascii_lowercase())).unwrap_or_default();
    let app_version = plain(value, "version", MAX_PRESENCE_VERSION_CHARS)
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()) && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')))
        .unwrap_or_default();
    let _ = received_at_ms;
    static TOLD: OnceLock<Mutex<std::collections::HashSet<(String, u64)>>> = OnceLock::new();
    let mut told = TOLD.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if told.len() >= 64 {
        told.clear();
    }
    if told.insert((instance_id.clone(), record_version)) {
        tracing::warn!(computer = %hostname, channel = %channel, record_version, agentmux = %app_version, "cloud installs: a record of a format this AgentMux does not read (made by a newer one): shown as needing a newer AgentMux, not used");
    }
    Some(NewerInstall { instance_id, hostname, channel, os, app_version, record_version, seen_at_ms })
}

/// [`verified`], and the records that are of a newer format than this build reads, each as far as can be told.
pub fn split(raw: Vec<serde_json::Value>, relay_now_ms: Option<u64>, local_now_ms: u64) -> (Vec<CloudInstall>, Vec<NewerInstall>) {
    let mut dropped = 0usize;
    let mut out: Vec<CloudInstall> = Vec::new();
    let mut newer: Vec<NewerInstall> = Vec::new();
    for value in raw.into_iter().take(MAX_RECORDS) {
        let received = value.get("received_at_ms").and_then(serde_json::Value::as_u64);
        let seen = |received: u64| match relay_now_ms {
            Some(relay_now) => local_now_ms.saturating_sub(relay_now.saturating_sub(received)),
            None => received,
        };
        let record = serde_json::from_value::<InstallPresence>(value.clone()).ok().filter(InstallPresence::verify);
        let (Some(record), Some(received)) = (record, received) else {
            match received.and_then(|r| newer_install(&value, r, seen(r))) {
                Some(n) if !newer.iter().any(|k| k.instance_id == n.instance_id && k.seen_at_ms >= n.seen_at_ms) => {
                    newer.retain(|k| k.instance_id != n.instance_id);
                    newer.push(n);
                }
                Some(_) => {}
                None => dropped += 1,
            }
            continue;
        };
        if record.gone {
            continue;
        }
        let seen_at_ms = match relay_now_ms {
            Some(relay_now) => local_now_ms.saturating_sub(relay_now.saturating_sub(received)),
            None => received,
        };
        match out.iter_mut().find(|c| c.record.instance_id == record.instance_id) {
            Some(known) if known.seen_at_ms >= seen_at_ms => {}
            Some(known) => *known = CloudInstall { record, seen_at_ms },
            None => out.push(CloudInstall { record, seen_at_ms }),
        }
    }
    if dropped > 0 {
        tracing::warn!(dropped, "cloud installs: records that did not verify were left out");
    }
    (out, newer)
}

struct Cache {
    view: CloudView,
    /// When the cache was last filled, on this machine's clock; `None` before the first read and after
    /// [`Reader::invalidate`].
    read_at_ms: Option<u64>,
    /// When the list last came from a read that worked.
    good_at_ms: Option<u64>,
    /// Counts [`Reader::invalidate`]s: a read that began before one is not let into the cache.
    generation: u64,
    /// The read in flight, if any: dropped (so a waiter wakes) when it ends.
    reading: Option<watch::Receiver<()>>,
}

fn off() -> CloudView {
    CloudView { installs: Vec::new(), newer: Vec::new(), state: CloudState::Off }
}

/// Ends a read's claim on the cache when the read ends, however it ends.
struct Claim<S: Source> {
    reader: Arc<Reader<S>>,
    generation: u64,
}

impl<S: Source> Drop for Claim<S> {
    fn drop(&mut self) {
        let mut cache = self.reader.cache();
        if cache.generation == self.generation {
            cache.reading = None;
        }
    }
}

/// The cache and the one read at a time.
pub struct Reader<S: Source> {
    source: S,
    cache: Mutex<Cache>,
}

impl<S: Source> Reader<S> {
    pub fn new(source: S) -> Arc<Self> {
        let cache = Cache { view: off(), read_at_ms: None, good_at_ms: None, generation: 0, reading: None };
        Arc::new(Self { source, cache: Mutex::new(cache) })
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The list as of `now_ms`: the cache when it is fresh; else one read is started (never a second while
    /// one runs), which goes on in the background however long it takes, and this ask waits for it at most
    /// [`READ_BUDGET`] before it answers from the cache as it is.
    pub async fn view(self: &Arc<Self>, now_ms: u64) -> CloudView {
        let mut reading = {
            let mut cache = self.cache();
            if Self::is_fresh(&cache, now_ms) {
                return cache.view.clone();
            }
            self.reading_of(&mut cache, now_ms)
        };
        // Ends when the read does (its sender is dropped); a timeout leaves the read running.
        let _ = tokio::time::timeout(READ_BUDGET, reading.changed()).await;
        self.cache().view.clone()
    }

    /// The cache as it is, without waiting: when it is not fresh a read is started to fill it for the next ask.
    pub fn cached(self: &Arc<Self>, now_ms: u64) -> CloudView {
        let mut cache = self.cache();
        if !Self::is_fresh(&cache, now_ms) {
            let _ = self.reading_of(&mut cache, now_ms);
        }
        cache.view.clone()
    }

    fn is_fresh(cache: &Cache, now_ms: u64) -> bool {
        cache.read_at_ms.is_some_and(|at| now_ms.saturating_sub(at) < FRESH_MS)
    }

    /// The read in flight, or a new one.
    fn reading_of(self: &Arc<Self>, cache: &mut Cache, now_ms: u64) -> watch::Receiver<()> {
        if let Some(reading) = &cache.reading {
            return reading.clone();
        }
        let (done, reading) = watch::channel(());
        cache.reading = Some(reading.clone());
        let generation = cache.generation;
        let reader = Arc::clone(self);
        tokio::spawn(async move {
            // Dropped last: the claim goes first, then the waiters wake.
            let _done = done;
            let _claim = Claim { reader: Arc::clone(&reader), generation };
            let fetched = reader.source.fetch().await;
            reader.absorb(fetched, now_ms, generation);
        });
        reading
    }

    /// A sign-in changed: what was read for the old one is dropped, a read still out for it is not let in, and
    /// the next ask reads again.
    pub fn invalidate(&self) {
        let mut cache = self.cache();
        cache.generation += 1;
        cache.view = off();
        cache.read_at_ms = None;
        cache.good_at_ms = None;
        cache.reading = None;
    }

    fn absorb(&self, fetched: Fetched, now_ms: u64, generation: u64) {
        let mut cache = self.cache();
        if cache.generation != generation {
            return;
        }
        cache.read_at_ms = Some(now_ms);
        cache.view = match fetched {
            Fetched::SignedOut | Fetched::NoRoute => off(),
            Fetched::Records { raw, relay_now_ms } => {
                cache.good_at_ms = Some(now_ms);
                let (installs, newer) = split(raw, relay_now_ms, now_ms);
                CloudView { installs, newer, state: CloudState::Ok }
            }
            Fetched::Failed => {
                let kept = cache.good_at_ms.is_some_and(|at| now_ms.saturating_sub(at) < KEEP_LAST_GOOD_MS);
                let installs = if kept { std::mem::take(&mut cache.view.installs) } else { Vec::new() };
                let newer = if kept { std::mem::take(&mut cache.view.newer) } else { Vec::new() };
                CloudView { installs, newer, state: CloudState::Unavailable }
            }
        };
    }
}

/// The relay's list, with the MuxBus sign-in's token.
pub struct RelaySource {
    id_store: Arc<crate::backend::storage::store::Store>,
    http: reqwest::Client,
}

impl Source for RelaySource {
    async fn fetch(&self) -> Fetched {
        let Some(scheduler) = crate::broker::get_global() else { return Fetched::SignedOut };
        if scheduler.state(crate::muxbus::CREDENTIAL_ID).is_none() {
            return Fetched::SignedOut;
        }
        let Some(token) = crate::muxbus::cloud_subscriber::load_valid_token(&self.id_store, &scheduler).await else {
            return Fetched::SignedOut;
        };
        let url = format!("{}/wan-instances", crate::muxbus::relay::rest_base_url().trim_end_matches('/'));
        let Ok(reply) = self.http.get(url).header("Authorization", format!("Bearer {token}")).timeout(Duration::from_secs(5)).send().await else {
            return Fetched::Failed;
        };
        match reply.status().as_u16() {
            404 => return Fetched::NoRoute,
            401 | 403 => return Fetched::SignedOut,
            200..=299 => {}
            _ => return Fetched::Failed,
        }
        let relay_now_ms = reply.headers().get(reqwest::header::DATE).and_then(|v| v.to_str().ok()).and_then(super::wan_presence::parse_http_date);
        if reply.content_length().is_some_and(|n| n > MAX_BODY_BYTES as u64) {
            return Fetched::Failed;
        }
        let Ok(body) = reply.bytes().await else { return Fetched::Failed };
        if body.len() > MAX_BODY_BYTES {
            return Fetched::Failed;
        }
        match serde_json::from_slice::<serde_json::Value>(&body).ok().and_then(|v| match v.get("instances") {
            Some(serde_json::Value::Array(list)) => Some(list.clone()),
            _ => None,
        }) {
            Some(raw) => Fetched::Records { raw, relay_now_ms },
            None => Fetched::Failed,
        }
    }
}

static READER: OnceLock<Arc<Reader<RelaySource>>> = OnceLock::new();

/// Start reading with this srv's sign-in. The first call wins.
pub fn install(id_store: Arc<crate::backend::storage::store::Store>, http: reqwest::Client) {
    let _ = READER.set(Reader::new(RelaySource { id_store, http }));
}

/// The account's other installs now, or `None` before [`install`] (a build with no sign-in to read with).
pub async fn view() -> Option<CloudView> {
    Some(READER.get()?.view(agentmux_common::time::now_ms_u64()).await)
}

/// The account's other installs as they are cached, at once; a read to fill the cache is started when it is old.
/// `None` before [`install`].
pub fn cached() -> Option<CloudView> {
    Some(READER.get()?.cached(agentmux_common::time::now_ms_u64()))
}

/// A sign-in or sign-out happened: the old list is dropped and the next ask reads again.
pub fn invalidate() {
    if let Some(reader) = READER.get() {
        reader.invalidate();
    }
}

#[cfg(test)]
mod tests;
