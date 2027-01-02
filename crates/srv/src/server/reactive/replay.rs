//! One delivery per signed jekt (https://docs.agentmux.ai/internals/jekt-protocol/
//! §5): a host, cross-channel or LAN signature that this instance has already
//! delivered fails on a second delivery, the same rule the WAN path applies
//! with `wan_seen_sigs` (`muxbus/wan_verify.rs`). A signature stays fresh for
//! minutes; within that time it proves its sender for one delivery.
//!
//! A proven message from the network that says what a proven one with its id said is that message, sent again by a sender that did
//! not hear how the first ended: it is dropped once that one is delivered, and waits while it is on its way. It is not shown to the
//! agent a second time, as proven or as failed. One whose files did not all arrive is not the whole message: a copy of it is let in,
//! once ([`Seen::may_come_again`]).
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
//!
//! Two copies with no proof that holds can arrive together too. The first claims the message before it is delivered, and the second
//! waits to see how that ends ([`reserve_in_turn`]): delivered, it is a copy and is dropped; not delivered, the claim is given back
//! and the second takes it, so nothing is delivered twice and nothing is lost. Only a copy the first may itself be waiting for is let
//! past: one that has been passed on further than the first, while the first is out looking for the agent elsewhere.
//!
//! A record that can't be read is not a message nobody delivered: the message waits and the record is read again. Past the longest
//! wait the sender is told `busy`, which says nothing about the message, so it is kept there and sent again.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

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
    /// The copies on their way to being delivered here (kept for the records of a network message, [`Seen::long_key`]).
    under_way: Vec<Way>,
    /// What the proven network message that made this entry says (the digest of its words).
    words: Option<String>,
}

impl Entry {
    fn new(until: i64, taken: bool) -> Self {
        Self { until, taken, under_way: Vec::new(), words: None }
    }

    /// Still counted: a copy that is on its way counts for as long as it takes.
    fn live(&self, now: i64) -> bool {
        self.until > now || !self.under_way.is_empty()
    }
}

/// One copy on its way to being delivered.
struct Way {
    id: u64,
    /// How often it had been passed on when it came.
    hops: u8,
    /// Its agent is not here and it is being passed on, so it may come back here while it waits for the answer.
    passed_on: bool,
}

/// Why it can't be said yet whether a message was delivered here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Wait {
    /// Another copy of it is on its way to being delivered: how that ends decides.
    Copy,
    /// The record of what was delivered here can't be read, and why.
    Store(String),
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
    /// This copy's place among the ones under way, for a network message.
    way: Option<(Key, u64)>,
    /// Nothing is claimed: the copy is neither delivered nor dropped, and is looked at again.
    wait: Option<Wait>,
    /// Some of its files did not arrive.
    in_part: bool,
}

impl Claim {
    /// A copy that made no reservation.
    fn found(key: Key, redelivery: bool) -> Self {
        Self { key, first: false, long: None, redelivery, proven: None, way: None, wait: None, in_part: false }
    }

    fn waits(key: Key, why: Wait) -> Self {
        Self { wait: Some(why), ..Self::found(key, false) }
    }
}

#[derive(Default)]
pub(super) struct Seen {
    entries: HashMap<Key, Entry>,
    last_way: u64,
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
    fn proven_before(&self, key: &Key, words: &str, now: i64) -> Result<bool, Wait> {
        for k in [Self::proven_key(key, words), Self::proven_key_without_words(key)] {
            if self.entries.get(&k).is_some_and(|e| e.taken && e.until > now) || self.delivered_before_restart(&k, now)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether a proven network message that says `words` is the one delivered here under `key`, whose signature may still be fresh.
    /// `Err` while that one is on its way, or when the store can't be read.
    fn sent_again(&self, key: &Key, words: &str, hops: u8, now: i64) -> Result<bool, Wait> {
        let proven = Self::proven_key(key, words);
        if self.entries.get(&proven).is_some_and(|e| e.taken && e.until > now) || self.delivered_before_restart(&proven, now)? {
            return Ok(true);
        }
        let same = self.entries.get(key).is_some_and(|e| e.words.as_deref() == Some(words));
        if same && self.waits_for_another(&Self::long_key(key), hops) {
            return Err(Wait::Copy);
        }
        Ok(false)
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
    /// `Err` when the store can't be read.
    fn delivered_before_restart(&self, key: &Key, now: i64) -> Result<bool, Wait> {
        let Some(store) = &self.store else { return Ok(false) };
        store.jekt_seen_contains(&key.0, &key.1, &key.2, now).map_err(|e| Wait::Store(e.to_string()))
    }

    /// Whether a copy passed on `hops` times waits for one that is under way under `key`. Not when every one of those is being passed
    /// on and came with fewer hops: this copy may be that one come back, which waits for this one's answer.
    fn waits_for_another(&self, key: &Key, hops: u8) -> bool {
        self.entries.get(key).is_some_and(|e| e.under_way.iter().any(|w| !(w.passed_on && w.hops < hops)))
    }

    /// Notes a copy on its way under `key`. `None` when the memory is full.
    fn on_its_way(&mut self, key: &Key, hops: u8, now: i64) -> Option<(Key, u64)> {
        if !self.entries.get(key).is_some_and(|e| e.live(now)) {
            if self.entries.len() >= MAX_ENTRIES && !self.entries.contains_key(key) {
                return None;
            }
            self.entries.insert(key.clone(), Entry::new(now + WINDOW_SECS, false));
        }
        self.last_way += 1;
        let id = self.last_way;
        self.entries.get_mut(key)?.under_way.push(Way { id, hops, passed_on: false });
        Some((key.clone(), id))
    }

    /// The copy of `claim` is being passed on: its agent is not here.
    fn passed_on(&mut self, claim: &Claim) {
        let Some((key, id)) = &claim.way else { return };
        if let Some(way) = self.entries.get_mut(key).and_then(|e| e.under_way.iter_mut().find(|w| w.id == *id)) {
            way.passed_on = true;
        }
    }

    fn fail_verdicts(req: &mut InjectionRequest) {
        for verdict in [&mut req.sig_verified, &mut req.lan_verified, &mut req.channel_verified] {
            if *verdict == Some(true) {
                *verdict = Some(false);
            }
        }
    }

    /// Check and reserve in one step. A signed message already seen here has
    /// every verified verdict turned into a failure, unless it is the same
    /// network message sent again ([`Self::sent_again`]); one not seen
    /// yet is reserved. Either way the claim lets a delivered copy keep the
    /// entry, so the first copy failing later can't free it for a third. A
    /// signed message with no message id or sender can't be counted, so it
    /// fails too (every signer sends both); one proven by its token alone
    /// has nothing to replay and is left as it is.
    ///
    /// A claim that waits ([`Claim::wait`]) decided nothing and left `req` as it was.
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
        let live = self.entries.get(&key).is_some_and(|e| e.until > now);
        let known = match if live { Ok(true) } else { self.delivered_before_restart(&key, now) } {
            Ok(known) => known,
            Err(why) => return Some(Claim::waits(key, why)),
        };
        let words = Self::networked(req).then(|| crate::backend::storage::jekt_drone_sent::words_digest(&req.message));
        if known {
            if let Some(words) = &words {
                match self.sent_again(&key, words, req.forward_hops, now) {
                    Err(why) => return Some(Claim::waits(key, why)),
                    Ok(true) => {
                        tracing::info!(source = %key.0, target = %key.1, msgid = %key.2, "a message delivered here was sent again: not delivered again");
                        return Some(Claim::found(key, true));
                    }
                    Ok(false) => {}
                }
            }
            // TRUST-15: A signature proves its sender for one delivery only.
            Self::fail_verdicts(req);
            tracing::warn!(source = %key.0, target = %key.1, msgid = %key.2, "signed jekt already delivered here; counted as failed");
            return Some(Claim::found(key, false));
        }
        // A sender that never heard how the first copy ended sends it again, signed afresh, for as long as it holds it: past the
        // signature's window that copy is no replay of a signature, but it is still the message delivered here before.
        if let Some(words) = &words {
            match self.proven_before(&key, words, now) {
                Err(why) => return Some(Claim::waits(key, why)),
                Ok(true) => {
                    tracing::info!(source = %key.0, target = %key.1, msgid = %key.2, "a signed copy of a message delivered here before: not delivered again");
                    return Some(Claim::found(key, true));
                }
                Ok(false) => {}
            }
        }
        if self.entries.len() >= MAX_ENTRIES {
            self.entries.retain(|_, e| e.live(now));
            if self.entries.len() >= MAX_ENTRIES {
                Self::fail_verdicts(req);
                tracing::warn!(source = %key.0, target = %key.1, msgid = %key.2, "one-delivery memory full; signed jekt counted as failed");
                return None;
            }
        }
        self.entries.insert(key.clone(), Entry { words: words.clone(), ..Entry::new(now + WINDOW_SECS, false) });
        let long = Self::networked(req).then(|| Self::long_key(&key));
        // A copy of it that nobody can prove waits for this one. It never holds this one up.
        let way = long.as_ref().and_then(|long| self.on_its_way(long, req.forward_hops, now));
        let proven = words.map(|words| Self::proven_key(&key, &words));
        Some(Claim { key, first: true, long, redelivery: false, proven, way, wait: None, in_part: false })
    }

    /// A network message no signature proves: nothing about it fails, but a copy of one delivered here before is dropped, and a copy
    /// of one still on its way waits for how that ends. One that failed does not make another a duplicate, and a full memory claims
    /// nothing: the message is delivered as it was.
    fn reserve_unproven(&mut self, req: &InjectionRequest, now: i64) -> Option<Claim> {
        if !Self::networked(req) {
            return None;
        }
        let key = Self::long_key(&Self::key(req)?);
        let taken = self.entries.get(&key).is_some_and(|e| e.taken && e.until > now);
        if !taken && self.waits_for_another(&key, req.forward_hops) {
            return Some(Claim::waits(key, Wait::Copy));
        }
        let before = match if taken { Ok(true) } else { self.delivered_before_restart(&key, now) } {
            Ok(before) => before,
            Err(why) => return Some(Claim::waits(key, why)),
        };
        if before {
            tracing::info!(source = %key.0, target = %key.1, msgid = %key.2, "a copy of a message delivered here before: not delivered again");
            return Some(Claim::found(key, true));
        }
        if self.entries.len() >= MAX_ENTRIES {
            self.entries.retain(|_, e| e.live(now));
        }
        let way = self.on_its_way(&key, req.forward_hops, now)?;
        Some(Claim { first: true, way: Some(way), ..Claim::found(key, false) })
    }

    /// A copy of the message was delivered or held here: keep its entry, and its key in the store.
    pub(super) fn taken(&mut self, claim: &Claim) {
        self.taken_at(claim, agentmux_common::time::now_secs());
    }

    fn taken_at(&mut self, claim: &Claim, now: i64) {
        if claim.wait.is_some() {
            return;
        }
        if claim.in_part && self.may_come_again(claim, now) {
            return self.release(claim);
        }
        if let Some((key, id)) = &claim.way {
            if let Some(entry) = self.entries.get_mut(key) {
                entry.under_way.retain(|w| w.id != *id);
                entry.taken = true;
                entry.until = entry.until.max(now + WINDOW_SECS);
            }
        }
        let Some(entry) = self.entries.get_mut(&claim.key) else { return };
        entry.taken = true;
        let until = if claim.key.0.starts_with('~') { now + DELIVERED_MEMORY_SECS } else { entry.until };
        // A signed network message is also kept as a proven delivery, in this process's memory too, so a copy that comes after the
        // signature's window is known as that message.
        let proven = claim.proven.clone();
        if let Some(proven) = &proven {
            if self.entries.len() < MAX_ENTRIES {
                self.entries.insert(proven.clone(), Entry::new(now + DELIVERED_MEMORY_SECS, true));
            }
        }
        if let Some(store) = &self.store {
            let kept = [Some((&claim.key, until)), claim.long.as_ref().map(|long| (long, now + DELIVERED_MEMORY_SECS)), proven.as_ref().map(|p| (p, now + DELIVERED_MEMORY_SECS))];
            for (key, until) in kept.into_iter().flatten() {
                keep_in(store, key, until, now);
            }
        }
    }

    /// The proven message of `claim` was delivered without some of its files: whether the next copy of it is let in as the message. Once,
    /// so that a signature someone caught does not deliver it again and again.
    fn may_come_again(&mut self, claim: &Claim, now: i64) -> bool {
        let Some((source, target, said)) = claim.proven.clone() else { return false };
        let key = (format!("%{source}"), target, said);
        if self.entries.contains_key(&key) || self.entries.len() >= MAX_ENTRIES {
            return false;
        }
        self.entries.insert(key, Entry::new(now + DELIVERED_MEMORY_SECS, true));
        true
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
            self.entries.retain(|_, e| e.live(now));
        }
        if self.entries.len() < MAX_ENTRIES {
            self.entries.insert(key.clone(), Entry::new(until, true));
        }
        if let Some(store) = &self.store {
            keep_in(store, &key, until, now);
        }
    }

    /// The copy that made the reservation wasn't taken here: drop the entry,
    /// unless another copy was, or is on its way.
    pub(super) fn release(&mut self, claim: &Claim) {
        if let Some((key, id)) = &claim.way {
            let ended = self.entries.get_mut(key).is_some_and(|e| {
                e.under_way.retain(|w| w.id != *id);
                e.under_way.is_empty() && !e.taken
            });
            if ended {
                self.entries.remove(key);
            }
            if *key == claim.key {
                return;
            }
        }
        if claim.first && self.entries.get(&claim.key).is_some_and(|e| !e.taken) {
            self.entries.remove(&claim.key);
        }
    }
}

/// Keeps the delivered message `key` in `store` until `until`. One that can't be kept is counted for `App health`.
fn keep_in(store: &Store, key: &Key, until: i64, now: i64) {
    if let Err(e) = store.jekt_seen_record(&key.0, &key.1, &key.2, until, now) {
        crate::backend::delivered_record::write_failed();
        tracing::warn!(error = %e, "could not keep the delivered jekt in the store");
    }
}

/// This process's memory. A panic in another delivery leaves it as it was, and it is still what was delivered.
fn seen() -> MutexGuard<'static, Seen> {
    static SEEN: OnceLock<Mutex<Seen>> = OnceLock::new();
    SEEN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Keep the delivered signed messages in `store`, so one delivered before a restart is not delivered again after it. The person hears
/// over `broker` when it stays unreadable.
pub(crate) fn attach_store(store: Arc<Store>, broker: &Arc<crate::backend::mps::Broker>) {
    seen().store = Some(store);
    super::record_watch::attach_broker(broker);
}

/// The cloud relay delivered, or held for its agent, the message `msg` from `source` to `target`: kept as a delivered one, so a copy of
/// it that comes over the network later is not delivered again.
pub(crate) fn note_relay_taken(source: &str, target: &str, msg: &str) {
    seen().taken_over_relay(source, target, msg, agentmux_common::time::now_secs());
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

    /// The agent is not here and the message is being passed on: a copy that comes back here meanwhile is not held up by this one,
    /// which may be waiting for its answer.
    pub(in crate::server) fn passed_on(&self) {
        if let Some(claim) = &self.0 {
            seen().passed_on(claim);
        }
    }

    /// Some of the message's files did not arrive: once delivered, it does not stand for the whole message.
    pub(in crate::server) fn came_in_part(&mut self) {
        if let Some(claim) = &mut self.0 {
            claim.in_part = true;
        }
    }

    fn waits(&self) -> Option<Wait> {
        self.0.as_ref().and_then(|claim| claim.wait.clone())
    }

    /// The message reached a local agent, or is held here for one: keep it
    /// counted.
    pub(in crate::server) fn delivered(&mut self) {
        if let Some(claim) = self.0.take() {
            seen().taken(&claim);
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(claim) = self.0.take() {
            seen().release(&claim);
        }
    }
}

/// Whether another copy of this signed message is being delivered here or was: its reservation is live in this process's memory,
/// or its key is in the store. A copy that finds no record of the message (`backend::jekt_dedup`) but is claimed is one that is on its
/// way to being taken: it is not answered, and not delivered. `Err` when the store can't be read.
pub(super) fn claimed(req: &InjectionRequest, now: i64) -> Result<bool, Wait> {
    let Some(key) = Seen::key(req) else { return Ok(false) };
    let seen = seen();
    if seen.entries.get(&key).is_some_and(|e| e.until > now) {
        return Ok(true);
    }
    seen.delivered_before_restart(&key, now)
}

/// [`Seen::reserve`] against this process's memory, once: a claim that has to wait is not waited for. A message that is to be
/// delivered goes through [`reserve_in_turn`].
pub(in crate::server) fn reserve(req: &mut InjectionRequest, now: i64) -> Reservation {
    Reservation(seen().reserve(req, now), None)
}

/// The longest a message waits here for another copy of it, or for the record of what was delivered to be readable. Longer than a
/// sender on the network waits for the answer to a message, so by then it has given up on the answer and keeps the message.
const LONGEST_WAIT: Duration = Duration::from_secs(super::LAN_ENVELOPE_TIMEOUT.as_secs() + 5);
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// A store that can't be read is asked less often.
const READ_AGAIN: Duration = Duration::from_millis(500);

/// How long one message has waited to be decided.
pub(super) struct Patience {
    since: tokio::time::Instant,
    said: bool,
}

impl Patience {
    pub(super) fn new() -> Self {
        Self { since: tokio::time::Instant::now(), said: false }
    }

    /// Waits a little before the message is looked at again, and says why once. `Err` is the answer for its sender when it has waited
    /// as long as it may.
    pub(super) async fn again(&mut self, req: &InjectionRequest, why: &Wait) -> Result<(), serde_json::Value> {
        let msgid = req.request_id.as_deref().unwrap_or_default();
        if matches!(why, Wait::Store(_)) {
            let store = seen().store.clone();
            super::record_watch::unreadable(store, req);
        }
        let over = self.since.elapsed() >= LONGEST_WAIT;
        if over || !self.said {
            self.said = true;
            match why {
                Wait::Store(error) => tracing::warn!(target_agent = %req.target_agent, msgid, %error, over, "the record of delivered jekts can't be read; the message waits"),
                Wait::Copy if over => tracing::warn!(target_agent = %req.target_agent, msgid, "another copy of this jekt is still on its way; its sender is told to send it again"),
                Wait::Copy => tracing::info!(target_agent = %req.target_agent, msgid, "another copy of this jekt is on its way; this one waits for how it ends"),
            }
        }
        if over {
            return Err(not_now(req, why));
        }
        tokio::time::sleep(if *why == Wait::Copy { LOOK_AGAIN } else { READ_AGAIN }).await;
        Ok(())
    }
}

/// The answer for a message that was neither delivered nor dropped. `busy` says nothing about the message itself: its sender keeps it.
fn not_now(req: &InjectionRequest, why: &Wait) -> serde_json::Value {
    let why = match why {
        Wait::Copy => "another copy of this message is still being delivered",
        Wait::Store(_) => "this machine can't read its record of delivered messages",
    };
    serde_json::json!({
        "success": false,
        "refused": true,
        "refused_reason": "busy",
        "request_id": req.request_id.clone().unwrap_or_default(),
        "error": format!("not delivered yet: {why}; try again shortly"),
        "timestamp": agentmux_common::time::now_ms_u64(),
    })
}

/// The claim on a message that is to be delivered, waited for while another copy of it is on its way here or the record of what was
/// delivered can't be read. `Err` is the answer for its sender when that did not end in time.
pub(in crate::server) async fn reserve_in_turn(req: &mut InjectionRequest) -> Result<Reservation, serde_json::Value> {
    let mut patience = Patience::new();
    loop {
        let claim = reserve(req, agentmux_common::time::now_secs());
        let Some(why) = claim.waits() else { return Ok(claim) };
        patience.again(req, &why).await?;
    }
}

#[cfg(test)]
#[path = "../tests/reactive/replay_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "../tests/reactive/replay_order_tests.rs"]
mod order_tests;
