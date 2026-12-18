//! One delivery per signed jekt (https://docs.agentmux.ai/internals/jekt-protocol/
//! §5): a host, cross-channel or LAN signature that this instance has already
//! delivered fails on a second delivery, the same rule the WAN path applies
//! with `wan_seen_sigs` (`muxbus/wan_verify.rs`). A signature stays fresh for
//! minutes; within that time it proves its sender for one delivery.
//!
//! Used by `deliver()` and by the files path (`jekt_files::receive`). The
//! check and the reservation are one step under one lock, so two copies
//! arriving together can't both pass. A message counts once it is delivered
//! to a local agent or held here for one, by whichever copy; when no copy is
//! taken (it is forwarded, or delivery fails), the reservation is dropped, so
//! a forward that comes back here is still delivered once. Entries live
//! longer than any signature's freshness window.
//!
//! A delivered message is also kept in the store (`db_jekt_seen`) for the same window, so a signed message delivered here
//! is not delivered again after a restart.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::backend::storage::store::Store;

use super::InjectionRequest;

use agentmux_common::jekt_windows::REPLAY_MEMORY_SECS as WINDOW_SECS;
/// Entries kept at most. Past this, with every entry still live, a new
/// signed message fails rather than evict one a copy could then pass as.
const MAX_ENTRIES: usize = 20_000;

type Key = (String, String, String);

struct Entry {
    until: i64,
    /// A copy of the message was delivered or held here: the entry stays.
    taken: bool,
}

/// What [`Seen::reserve`] hands out for a signed message: its key, and whether
/// this copy made the reservation (the first) or found it (a later copy).
pub(super) struct Claim {
    key: Key,
    first: bool,
}

#[derive(Default)]
pub(super) struct Seen {
    entries: HashMap<Key, Entry>,
    /// Where a delivered message's key is kept across a restart. `None` where there is no store.
    store: Option<Arc<Store>>,
}

impl Seen {
    fn key(req: &InjectionRequest) -> Option<Key> {
        let msgid = req.request_id.as_deref().filter(|m| !m.is_empty())?;
        let source = req.source_agent.as_deref().filter(|s| !s.is_empty())?;
        Some((source.to_ascii_lowercase(), req.target_agent.to_ascii_lowercase(), msgid.to_string()))
    }

    fn signed(req: &InjectionRequest) -> bool {
        [req.sig_verified, req.lan_verified, req.channel_verified].contains(&Some(true))
    }

    /// Carries a signature someone could capture and send again. A caller
    /// proven by its token alone (`muxsh agent send`) carries none.
    fn carries_signature(req: &InjectionRequest) -> bool {
        [&req.jekt_sig, &req.lan_sig, &req.lan_sig_v2, &req.channel_sig, &req.channel_sig_v2]
            .iter()
            .any(|sig| sig.as_deref().is_some_and(|s| !s.is_empty()))
    }

    /// Delivered here before, by a copy this process has since forgotten: its key is in the store and still live.
    fn delivered_before_restart(&self, key: &Key, now: i64) -> bool {
        let Some(store) = &self.store else { return false };
        store.jekt_seen_contains(&key.0, &key.1, &key.2, now).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "could not read the delivered-jekt memory");
            false
        })
    }

    fn fail_verdicts(req: &mut InjectionRequest) {
        for verdict in [&mut req.sig_verified, &mut req.lan_verified, &mut req.channel_verified] {
            if *verdict == Some(true) {
                *verdict = Some(false);
            }
        }
    }

    /// Check and reserve in one step. A signed message already seen here has
    /// every verified verdict turned into a failure; a signed message not seen
    /// yet is reserved. Either way the claim lets a delivered copy keep the
    /// entry, so the first copy failing later can't free it for a third. A
    /// signed message with no message id or sender can't be counted, so it
    /// fails too (every signer sends both); one proven by its token alone
    /// has nothing to replay and is left as it is.
    pub(super) fn reserve(&mut self, req: &mut InjectionRequest, now: i64) -> Option<Claim> {
        if !Self::signed(req) {
            return None;
        }
        let Some(key) = Self::key(req) else {
            if !Self::carries_signature(req) {
                return None;
            }
            Self::fail_verdicts(req);
            tracing::warn!(target = %req.target_agent, "signed jekt without a message id or sender; counted as failed");
            return None;
        };
        if self.entries.get(&key).is_some_and(|e| e.until > now) || self.delivered_before_restart(&key, now) {
            Self::fail_verdicts(req);
            tracing::warn!(source = %key.0, target = %key.1, msgid = %key.2, "signed jekt already delivered here; counted as failed");
            return Some(Claim { key, first: false });
        }
        if self.entries.len() >= MAX_ENTRIES {
            self.entries.retain(|_, e| e.until > now);
            if self.entries.len() >= MAX_ENTRIES {
                Self::fail_verdicts(req);
                tracing::warn!(source = %key.0, target = %key.1, msgid = %key.2, "one-delivery memory full; signed jekt counted as failed");
                return None;
            }
        }
        self.entries.insert(key.clone(), Entry { until: now + WINDOW_SECS, taken: false });
        Some(Claim { key, first: true })
    }

    /// A copy of the message was delivered or held here: keep its entry, and its key in the store.
    pub(super) fn taken(&mut self, claim: &Claim) {
        self.taken_at(claim, agentmux_common::time::now_secs());
    }

    fn taken_at(&mut self, claim: &Claim, now: i64) {
        let Some(entry) = self.entries.get_mut(&claim.key) else { return };
        entry.taken = true;
        let until = entry.until;
        if let Some(store) = &self.store {
            if let Err(e) = store.jekt_seen_record(&claim.key.0, &claim.key.1, &claim.key.2, until, now) {
                tracing::warn!(error = %e, "could not keep the delivered jekt in the store");
            }
        }
    }

    /// The copy that made the reservation wasn't taken here: drop the entry,
    /// unless another copy was.
    pub(super) fn release(&mut self, claim: &Claim) {
        if claim.first && self.entries.get(&claim.key).is_some_and(|e| !e.taken) {
            self.entries.remove(&claim.key);
        }
    }
}

fn seen() -> &'static Mutex<Seen> {
    static SEEN: OnceLock<Mutex<Seen>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
}

/// Keep the delivered signed messages in `store`, so one delivered before a restart is not delivered again after it.
pub(crate) fn attach_store(store: Arc<Store>) {
    if let Ok(mut seen) = seen().lock() {
        seen.store = Some(store);
    }
}

/// A claim in this process's memory, released on drop unless
/// [`Reservation::delivered`] is called.
pub(in crate::server) struct Reservation(Option<Claim>, Option<Box<dyn std::any::Any + Send>>);

impl Reservation {
    /// Keep `held` as long as the claim lives: the place a message has in its conversation, given up when it has been delivered.
    pub(in crate::server) fn keep(&mut self, held: Box<dyn std::any::Any + Send>) {
        self.1 = Some(held);
    }

    /// The message reached a local agent, or is held here for one: keep it
    /// counted.
    pub(in crate::server) fn delivered(&mut self) {
        if let Some(claim) = self.0.take() {
            if let Ok(mut seen) = seen().lock() {
                seen.taken(&claim);
            }
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(claim) = self.0.take() {
            if let Ok(mut seen) = seen().lock() {
                seen.release(&claim);
            }
        }
    }
}

/// Whether another copy of this signed message is being delivered here or was: its reservation is live in this process's memory,
/// or its key is in the store. A copy that finds no record of the message (`backend::jekt_dedup`) but is claimed is one that is on its
/// way to being taken: it is not answered, and not delivered.
pub(super) fn claimed(req: &InjectionRequest, now: i64) -> bool {
    let Some(key) = Seen::key(req) else { return false };
    seen().lock().map(|seen| seen.entries.get(&key).is_some_and(|e| e.until > now) || seen.delivered_before_restart(&key, now)).unwrap_or(false)
}

/// [`Seen::reserve`] against this process's memory.
pub(in crate::server) fn reserve(req: &mut InjectionRequest, now: i64) -> Reservation {
    Reservation(seen().lock().ok().and_then(|mut seen| seen.reserve(req, now)), None)
}

#[cfg(test)]
#[path = "../tests/reactive/replay_tests.rs"]
mod tests;
