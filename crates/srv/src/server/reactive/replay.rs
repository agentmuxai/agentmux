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
//!
//! A message that came over the network (`lan` or `wan`) is kept longer, signed or not: [`DELIVERED_MEMORY_SECS`], past the
//! longest a sender holds or resends one. A copy of it that arrives later, with no signature that holds (the sender's own
//! hold or outbox sent it again after a restart, a relay copy's late twin), is dropped and answered as delivered, so the
//! sender stops. These records live under the sender's name with a `~` before it, a space no signed message reads: a copy
//! nobody could prove never decides what a proven message is.
//!
//! The record of a delivery that was proven also keeps what was said (a digest of the words). A later message under the same id
//! with other words is not a copy of it: the id is the sender's to choose, so it is delivered as the message it is, and whoever reads
//! messages by their id (the lead's record of a message that waits on the person) sees two messages under one id and passes both to
//! the person, rather than the second being dropped as the first.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::backend::storage::store::Store;

use super::InjectionRequest;

use agentmux_common::jekt_windows::{DELIVERED_MEMORY_SECS, REPLAY_MEMORY_SECS as WINDOW_SECS};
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
    /// Where a delivered copy is also kept for [`DELIVERED_MEMORY_SECS`] (a signed network message); `key` itself is that
    /// record's for a network message with no proof that holds.
    long: Option<Key>,
    /// A copy of this message was delivered here before: this one is dropped, not delivered.
    redelivery: bool,
    /// Where a delivered copy is kept as a proven delivery (a signed network message), under the words it carried.
    proven: Option<Key>,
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

    /// The record of a delivery that lasts [`DELIVERED_MEMORY_SECS`]: the same message, under a name no signed message reads.
    fn long_key(key: &Key) -> Key {
        (format!("~{}", key.0), key.1.clone(), key.2.clone())
    }

    /// The record of a delivery whose sender proved who it was, for as long as a sender holds a message: a copy signed afresh after the
    /// signature's window is that message. Apart from [`Self::long_key`], which an unproven delivery makes too: a copy nobody could prove
    /// never decides what a proven message is. It names the words (`words`, their digest): the same id with other words is another message.
    fn proven_key(key: &Key, words: &str) -> Key {
        (format!("^{}", key.0), key.1.clone(), format!("{}^{words}", key.2))
    }

    /// The record a delivery made before the words were kept: it cannot say what was said, so it stays what it was (the id alone) until it ends.
    fn proven_key_without_words(key: &Key) -> Key {
        (format!("^{}", key.0), key.1.clone(), key.2.clone())
    }

    /// A proven delivery of this message, with these words, is on record: in this process's memory, or in the store.
    fn proven_before(&self, key: &Key, words: &str, now: i64) -> bool {
        [Self::proven_key(key, words), Self::proven_key_without_words(key)]
            .iter()
            .any(|k| self.entries.get(k).is_some_and(|e| e.taken && e.until > now) || self.delivered_before_restart(k, now))
    }

    /// Came over the network, where a sender's own hold or resend can bring a message again long after it was delivered.
    fn networked(req: &InjectionRequest) -> bool {
        matches!(req.delivery_tier.as_deref(), Some("lan" | "wan"))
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
            return self.reserve_unproven(req, now);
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
            return Some(Claim { key, first: false, long: None, redelivery: false, proven: None });
        }
        // A sender that never heard how the first copy ended sends it again, signed afresh, for as long as it holds it: past the
        // signature's window that copy is no replay of a signature, but it is still the message delivered here before.
        let words = Self::networked(req).then(|| crate::backend::storage::jekt_drone_sent::words_digest(&req.message));
        if let Some(words) = &words {
            if self.proven_before(&key, words, now) {
                tracing::info!(source = %key.0, target = %key.1, msgid = %key.2, "a signed copy of a message delivered here before: not delivered again");
                return Some(Claim { key, first: false, long: None, redelivery: true, proven: None });
            }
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
        let long = Self::networked(req).then(|| Self::long_key(&key));
        let proven = words.map(|words| Self::proven_key(&key, &words));
        Some(Claim { key, first: true, long, redelivery: false, proven })
    }

    /// A network message no signature proves: nothing about it fails, but a copy of one delivered here before is dropped. Only a
    /// delivered message counts (a copy still on its way, or one that failed, does not make another a duplicate), and a full
    /// memory claims nothing: the message is delivered as it was.
    fn reserve_unproven(&mut self, req: &InjectionRequest, now: i64) -> Option<Claim> {
        if !Self::networked(req) {
            return None;
        }
        let key = Self::long_key(&Self::key(req)?);
        let before = self.entries.get(&key).is_some_and(|e| e.taken && e.until > now) || self.delivered_before_restart(&key, now);
        if before {
            tracing::info!(source = %key.0, target = %key.1, msgid = %key.2, "a copy of a message delivered here before: not delivered again");
            return Some(Claim { key, first: false, long: None, redelivery: true, proven: None });
        }
        if self.entries.get(&key).is_some_and(|e| e.until > now) {
            return Some(Claim { key, first: false, long: None, redelivery: false, proven: None });
        }
        if self.entries.len() >= MAX_ENTRIES {
            self.entries.retain(|_, e| e.until > now);
            if self.entries.len() >= MAX_ENTRIES {
                return None;
            }
        }
        self.entries.insert(key.clone(), Entry { until: now + WINDOW_SECS, taken: false });
        Some(Claim { key, first: true, long: None, redelivery: false, proven: None })
    }

    /// A copy of the message was delivered or held here: keep its entry, and its key in the store.
    pub(super) fn taken(&mut self, claim: &Claim) {
        self.taken_at(claim, agentmux_common::time::now_secs());
    }

    fn taken_at(&mut self, claim: &Claim, now: i64) {
        let Some(entry) = self.entries.get_mut(&claim.key) else { return };
        entry.taken = true;
        let until = if claim.key.0.starts_with('~') { now + DELIVERED_MEMORY_SECS } else { entry.until };
        // A signed network message is also kept as a proven delivery, in this process's memory too, so a copy that comes after the
        // signature's window is known as that message.
        let proven = claim.proven.clone();
        if let Some(proven) = &proven {
            if self.entries.len() < MAX_ENTRIES {
                self.entries.insert(proven.clone(), Entry { until: now + DELIVERED_MEMORY_SECS, taken: true });
            }
        }
        if let Some(store) = &self.store {
            let kept = [Some((&claim.key, until)), claim.long.as_ref().map(|long| (long, now + DELIVERED_MEMORY_SECS)), proven.as_ref().map(|p| (p, now + DELIVERED_MEMORY_SECS))];
            for (key, until) in kept.into_iter().flatten() {
                if let Err(e) = store.jekt_seen_record(&key.0, &key.1, &key.2, until, now) {
                    tracing::warn!(error = %e, "could not keep the delivered jekt in the store");
                }
            }
        }
    }

    /// A message the cloud relay delivered here, or held here for its agent, made no reservation (it does not pass `reserve`): its
    /// delivered record is made now, the one a late copy over the network (the sender's own hold or outbox) is dropped by. A message with
    /// no sender or id has no record. A memory full of live entries keeps the record in the store only.
    fn taken_over_relay(&mut self, source: &str, target: &str, msg: &str, now: i64) {
        if source.is_empty() || msg.is_empty() {
            return;
        }
        let key = Self::long_key(&(source.to_ascii_lowercase(), target.to_ascii_lowercase(), msg.to_string()));
        let until = now + DELIVERED_MEMORY_SECS;
        if self.entries.len() >= MAX_ENTRIES {
            self.entries.retain(|_, e| e.until > now);
        }
        if self.entries.len() < MAX_ENTRIES {
            self.entries.insert(key.clone(), Entry { until, taken: true });
        }
        if let Some(store) = &self.store {
            if let Err(e) = store.jekt_seen_record(&key.0, &key.1, &key.2, until, now) {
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

/// The cloud relay delivered, or held for its agent, the message `msg` from `source` to `target`: kept as a delivered one, so a copy of
/// it that comes over the network later is not delivered again.
pub(crate) fn note_relay_taken(source: &str, target: &str, msg: &str) {
    if let Ok(mut seen) = seen().lock() {
        seen.taken_over_relay(source, target, msg, agentmux_common::time::now_secs());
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

    /// A copy of this message was delivered or held here before, and this one has no proof that holds: it is not delivered again.
    pub(in crate::server) fn is_redelivery(&self) -> bool {
        self.0.as_ref().is_some_and(|claim| claim.redelivery)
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
#[cfg(test)]
#[path = "../tests/reactive/replay_order_tests.rs"]
mod order_tests;
