// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Chat's cloud tier, the part that needs no relay: who a message may go to, how it is sealed, and what is refused when it arrives.
//! Nothing here sends or receives; the route that carries a sealed message to a teammate's install is added on top of this.
//!
//! - **Who.** A teammate is reachable on the cloud tier only while they are an active pair in People (both accepted, neither
//!   blocked, both accounts enabled). [`PairBook`] pins each pair's sealing key when it first appears and ends the tier with the
//!   person when the pair goes. A key that differs from the pinned one is never taken from the list: it is reported
//!   ([`BookEvent::KeyChanged`]) and changes only through [`PairBook::repin`], which People calls after it has verified a re-pin.
//! - **The seal.** A message is sealed to the teammate's install with the install's sealing key under Chat's own domain
//!   ([`SEAL_DOMAIN`]), so a message sealed for another purpose never opens here. The sealed bytes carry the message id and the body,
//!   padded to a size bucket, so the relay sees a size bucket and nothing else of the content.
//! - **Receiving.** [`receive`] opens a message only from a pair that is active now and whose install is the pinned one, and refuses
//!   a message id it has seen within the window ([`ReplayWindow`]). The store's own idempotent message ids cover what is older.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::backend::lan_seal::{self, SealError};

/// The domain of the keys and associated data of Chat's cloud seal. It is not the LAN's, nor a file key's.
pub const SEAL_DOMAIN: &str = "agentmux-chat-cloud-seal-v1";
/// What sealing adds to the framed bytes: the version, the nonce and the tag.
pub const SEAL_OVERHEAD: usize = 1 + 12 + 16;
/// The smallest size bucket a framed message is padded to, in bytes.
const MIN_BUCKET: usize = 512;
/// A frame's header: the message id's length (2 bytes) and the body's length (4 bytes).
const FRAME_HEADER: usize = 2 + 4;
/// How long a message id is remembered, in milliseconds.
pub const REPLAY_WINDOW_MS: i64 = 10 * 60 * 1000;
/// The most message ids the replay window holds at once.
pub const REPLAY_CAPACITY: usize = 4096;

/// One teammate as People lists them: an active pair, with the sealing key of the install to reach them at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    /// People's `acct:` id of the teammate.
    pub person_id: String,
    /// The teammate's install the key belongs to.
    pub install_id: String,
    /// That install's sealing key (X25519 public key).
    pub seal_key: [u8; 32],
}

/// What changed in the book when it was refreshed from People's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookEvent {
    /// A teammate became reachable on the cloud tier, with this key pinned.
    Added(String),
    /// The pair ended: end the cloud tier with this person, and drop what was held to go to them.
    Ended(String),
    /// People lists another install or key than the one pinned. It was not taken: the conversation says so once.
    KeyChanged(String),
}

/// The pairs Chat may use on the cloud tier, as they were pinned.
#[derive(Debug, Default)]
pub struct PairBook {
    pinned: HashMap<String, Pair>,
    flagged: HashSet<String>,
}

impl PairBook {
    /// Bring the book in line with People's current list of active pairs. A person not on it any more is ended.
    pub fn refresh(&mut self, active: &[Pair]) -> Vec<BookEvent> {
        let mut events = Vec::new();
        let listed: HashSet<&str> = active.iter().map(|p| p.person_id.as_str()).collect();
        let mut gone: Vec<String> = self.pinned.keys().filter(|id| !listed.contains(id.as_str())).cloned().collect();
        gone.sort();
        for id in gone {
            self.pinned.remove(&id);
            self.flagged.remove(&id);
            events.push(BookEvent::Ended(id));
        }
        for pair in active {
            match self.pinned.get(&pair.person_id) {
                None => {
                    self.pinned.insert(pair.person_id.clone(), pair.clone());
                    events.push(BookEvent::Added(pair.person_id.clone()));
                }
                Some(held) if held == pair => {
                    self.flagged.remove(&pair.person_id);
                }
                Some(_) => {
                    // Once, not at every refresh: the person is told in the conversation, and the old key stays pinned.
                    if self.flagged.insert(pair.person_id.clone()) {
                        events.push(BookEvent::KeyChanged(pair.person_id.clone()));
                    }
                }
            }
        }
        events
    }

    /// Replace the pinned install and key of `person_id`. Only People's verified re-pin may call this; a list or a message never does.
    /// False when the person is not pinned.
    pub fn repin(&mut self, person_id: &str, install_id: &str, seal_key: [u8; 32]) -> bool {
        let Some(pair) = self.pinned.get_mut(person_id) else { return false };
        pair.install_id = install_id.to_string();
        pair.seal_key = seal_key;
        self.flagged.remove(person_id);
        true
    }

    /// The pinned pair of `person_id`, while it is active.
    pub fn pair(&self, person_id: &str) -> Option<&Pair> {
        self.pinned.get(person_id)
    }

    /// Whether `person_id` is reachable on the cloud tier at the pinned install `install_id`.
    pub fn may_deliver(&self, person_id: &str, install_id: &str) -> bool {
        self.pinned.get(person_id).is_some_and(|p| p.install_id == install_id)
    }
}

/// Message ids seen within the window, so a sealed message sent again is refused.
#[derive(Debug, Default)]
pub struct ReplayWindow {
    seen: HashMap<String, i64>,
    order: VecDeque<(i64, String)>,
}

impl ReplayWindow {
    /// True when `id` has not been seen within the window (and is now remembered); false when it is a replay.
    pub fn accept(&mut self, id: &str, now_ms: i64) -> bool {
        while let Some((at, old)) = self.order.front().cloned() {
            if now_ms - at > REPLAY_WINDOW_MS || self.order.len() > REPLAY_CAPACITY {
                self.order.pop_front();
                if self.seen.get(&old) == Some(&at) {
                    self.seen.remove(&old);
                }
            } else {
                break;
            }
        }
        if self.seen.contains_key(id) {
            return false;
        }
        self.seen.insert(id.to_string(), now_ms);
        self.order.push_back((now_ms, id.to_string()));
        true
    }
}

/// Why a message was not sealed, or was not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudError {
    /// The person is not an active pair, or the install is not the pinned one.
    NotAPair,
    /// The message is over what the relay carries: the most a body may be, in bytes.
    TooLarge { limit: usize },
    /// The sealed bytes did not open, or the sealing key was no use.
    Seal(SealError),
    /// The bytes opened but are not a message of ours.
    BadFrame,
    /// The message id was seen within the window.
    Replay,
}

impl CloudError {
    /// A sentence the person can read.
    pub fn reason(&self) -> String {
        match self {
            CloudError::NotAPair => "that person is not one of your people on the cloud".to_string(),
            CloudError::TooLarge { limit } => format!("a message over the cloud is at most {limit} bytes; files are not sent over the cloud"),
            CloudError::Seal(why) => why.reason().to_string(),
            CloudError::BadFrame => "the message is not one this version understands".to_string(),
            CloudError::Replay => "that message was already delivered".to_string(),
        }
    }
}

/// The size bucket a framed message of `len` bytes is padded to: 512 bytes, then each power of two.
pub fn bucket(len: usize) -> usize {
    len.max(MIN_BUCKET).next_power_of_two()
}

/// The most message bytes (id and body together) that fit in a relay message of at most `cap` bytes: the largest bucket that, sealed, still
/// fits, less the frame's header. Zero when the cap is too small for any.
pub fn max_framed(cap: usize) -> usize {
    let mut best = 0;
    let mut size = MIN_BUCKET;
    while size + SEAL_OVERHEAD <= cap {
        best = size - FRAME_HEADER;
        size *= 2;
    }
    best
}

fn frame(id: &str, body: &[u8]) -> Result<Vec<u8>, CloudError> {
    let id_len = u16::try_from(id.len()).map_err(|_| CloudError::BadFrame)?;
    let body_len = u32::try_from(body.len()).map_err(|_| CloudError::BadFrame)?;
    let mut out = Vec::with_capacity(bucket(FRAME_HEADER + id.len() + body.len()));
    out.extend_from_slice(&id_len.to_be_bytes());
    out.extend_from_slice(&body_len.to_be_bytes());
    out.extend_from_slice(id.as_bytes());
    out.extend_from_slice(body);
    out.resize(bucket(out.len()), 0);
    Ok(out)
}

fn unframe(bytes: &[u8]) -> Result<(String, Vec<u8>), CloudError> {
    if bytes.len() < FRAME_HEADER {
        return Err(CloudError::BadFrame);
    }
    let id_len = u16::from_be_bytes([bytes[0], bytes[1]]) as usize;
    let body_len = u32::from_be_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]) as usize;
    let end = FRAME_HEADER.checked_add(id_len).and_then(|n| n.checked_add(body_len)).ok_or(CloudError::BadFrame)?;
    if end > bytes.len() || bytes.len() != bucket(end) || bytes[end..].iter().any(|b| *b != 0) {
        return Err(CloudError::BadFrame);
    }
    let id = std::str::from_utf8(&bytes[FRAME_HEADER..FRAME_HEADER + id_len]).map_err(|_| CloudError::BadFrame)?.to_string();
    Ok((id, bytes[FRAME_HEADER + id_len..end].to_vec()))
}

/// Seal message `id` with `body` for the teammate `person_id`, at their pinned install. `cap` is the most the relay carries in one message.
/// Refused when the person is not an active pair, or the message does not fit in `cap`.
pub fn seal_to(book: &PairBook, seed: &[u8; 32], me: &str, person_id: &str, id: &str, body: &[u8], cap: usize) -> Result<Vec<u8>, CloudError> {
    let pair = book.pair(person_id).ok_or(CloudError::NotAPair)?;
    let limit = max_framed(cap);
    if id.len() + body.len() > limit {
        return Err(CloudError::TooLarge { limit: limit.saturating_sub(id.len()) });
    }
    let secret = lan_seal::own_secret(seed).ok_or(CloudError::Seal(SealError::NoKey))?;
    lan_seal::seal_raw(SEAL_DOMAIN, secret, &pair.seal_key, me, &pair.install_id, &frame(id, body)?).map_err(CloudError::Seal)
}

/// Open a sealed message that `person_id` sent from `from_install`, and return its id and body. Refused unless that person is an active pair
/// now and `from_install` is the install pinned for them, and when the message id was seen within the window.
#[allow(clippy::too_many_arguments)]
pub fn receive(
    book: &PairBook,
    replay: &mut ReplayWindow,
    seed: &[u8; 32],
    me: &str,
    person_id: &str,
    from_install: &str,
    sealed: &[u8],
    now_ms: i64,
) -> Result<(String, Vec<u8>), CloudError> {
    if !book.may_deliver(person_id, from_install) {
        return Err(CloudError::NotAPair);
    }
    let pair = book.pair(person_id).ok_or(CloudError::NotAPair)?;
    let secret = lan_seal::own_secret(seed).ok_or(CloudError::Seal(SealError::NoKey))?;
    let framed = lan_seal::open_raw(SEAL_DOMAIN, secret, &pair.seal_key, me, from_install, sealed).map_err(CloudError::Seal)?;
    let (id, body) = unframe(&framed)?;
    if !replay.accept(&id, now_ms) {
        return Err(CloudError::Replay);
    }
    Ok((id, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: [u8; 32] = [7; 32];
    const B: [u8; 32] = [9; 32];
    const CAP: usize = 8192;

    fn pair_of(seed: &[u8; 32], person: &str, install: &str) -> Pair {
        Pair { person_id: person.into(), install_id: install.into(), seal_key: lan_seal::own_public(seed).unwrap() }
    }

    /// A's book with B pinned, and B's book with A pinned.
    fn books() -> (PairBook, PairBook) {
        let (mut a, mut b) = (PairBook::default(), PairBook::default());
        a.refresh(&[pair_of(&B, "acct:b", "inst-b")]);
        b.refresh(&[pair_of(&A, "acct:a", "inst-a")]);
        (a, b)
    }

    #[test]
    fn a_message_sealed_for_a_teammate_opens_only_at_their_install() {
        let (a, b) = books();
        let sealed = seal_to(&a, &A, "inst-a", "acct:b", "m1", b"hello", CAP).unwrap();
        let mut replay = ReplayWindow::default();
        let (id, body) = receive(&b, &mut replay, &B, "inst-b", "acct:a", "inst-a", &sealed, 1000).unwrap();
        assert_eq!((id.as_str(), body.as_slice()), ("m1", b"hello".as_slice()));
        // Not from another install, nor opened by an install that was not the one sealed to.
        let mut other = PairBook::default();
        other.refresh(&[pair_of(&A, "acct:a", "inst-a")]);
        assert_eq!(receive(&other, &mut ReplayWindow::default(), &[3; 32], "inst-c", "acct:a", "inst-a", &sealed, 1000), Err(CloudError::Seal(SealError::Failed)));
    }

    #[test]
    fn a_message_of_another_domain_does_not_open() {
        let (a, b) = books();
        let pair = a.pair("acct:b").unwrap();
        let secret = lan_seal::own_secret(&A).unwrap();
        let foreign = lan_seal::seal_raw("agentmux-lan-seal-v1", secret, &pair.seal_key, "inst-a", "inst-b", &frame("m1", b"x").unwrap()).unwrap();
        assert_eq!(receive(&b, &mut ReplayWindow::default(), &B, "inst-b", "acct:a", "inst-a", &foreign, 1000), Err(CloudError::Seal(SealError::Failed)));
    }

    #[test]
    fn nothing_is_sealed_for_or_taken_from_a_person_who_is_not_an_active_pair() {
        let (a, mut b) = books();
        assert_eq!(seal_to(&a, &A, "inst-a", "acct:stranger", "m1", b"x", CAP), Err(CloudError::NotAPair));
        let sealed = seal_to(&a, &A, "inst-a", "acct:b", "m1", b"x", CAP).unwrap();
        // B's pair with A ends: a message already on its way is not delivered.
        assert_eq!(b.refresh(&[]), vec![BookEvent::Ended("acct:a".into())]);
        assert_eq!(receive(&b, &mut ReplayWindow::default(), &B, "inst-b", "acct:a", "inst-a", &sealed, 1000), Err(CloudError::NotAPair));
        // And the install must be the pinned one.
        let (_, b2) = books();
        assert_eq!(receive(&b2, &mut ReplayWindow::default(), &B, "inst-b", "acct:a", "inst-elsewhere", &sealed, 1000), Err(CloudError::NotAPair));
    }

    #[test]
    fn a_message_id_seen_in_the_window_is_refused_and_is_accepted_again_after_it() {
        let (a, b) = books();
        let sealed = seal_to(&a, &A, "inst-a", "acct:b", "m1", b"x", CAP).unwrap();
        let mut replay = ReplayWindow::default();
        assert!(receive(&b, &mut replay, &B, "inst-b", "acct:a", "inst-a", &sealed, 1000).is_ok());
        assert_eq!(receive(&b, &mut replay, &B, "inst-b", "acct:a", "inst-a", &sealed, 2000), Err(CloudError::Replay));
        assert!(receive(&b, &mut replay, &B, "inst-b", "acct:a", "inst-a", &sealed, 1000 + REPLAY_WINDOW_MS + 1).is_ok());
    }

    #[test]
    fn the_replay_window_holds_a_bounded_number_of_ids() {
        let mut replay = ReplayWindow::default();
        for n in 0..(REPLAY_CAPACITY + 10) {
            assert!(replay.accept(&format!("id{n}"), 1000));
        }
        assert!(replay.seen.len() <= REPLAY_CAPACITY + 1);
    }

    #[test]
    fn a_changed_or_changed_back_key_is_reported_once_and_never_taken_from_the_list() {
        let mut book = PairBook::default();
        let first = pair_of(&B, "acct:b", "inst-b");
        assert_eq!(book.refresh(&[first.clone()]), vec![BookEvent::Added("acct:b".into())]);
        let changed = pair_of(&A, "acct:b", "inst-b");
        assert_eq!(book.refresh(&[changed.clone()]), vec![BookEvent::KeyChanged("acct:b".into())]);
        assert_eq!(book.refresh(&[changed.clone()]), vec![], "said once");
        assert_eq!(book.pair("acct:b"), Some(&first), "the old key stays pinned");
        // Only a re-pin People verified changes it.
        assert!(book.repin("acct:b", "inst-b", changed.seal_key));
        assert_eq!(book.pair("acct:b").unwrap().seal_key, changed.seal_key);
        assert_eq!(book.refresh(&[changed]), vec![]);
        assert!(!book.repin("acct:nobody", "inst-x", [1; 32]));
    }

    #[test]
    fn a_pair_that_goes_is_ended_once_and_can_come_back_with_a_new_pin() {
        let mut book = PairBook::default();
        book.refresh(&[pair_of(&B, "acct:b", "inst-b")]);
        assert_eq!(book.refresh(&[]), vec![BookEvent::Ended("acct:b".into())]);
        assert_eq!(book.refresh(&[]), vec![]);
        assert!(book.pair("acct:b").is_none() && !book.may_deliver("acct:b", "inst-b"));
        assert_eq!(book.refresh(&[pair_of(&A, "acct:b", "inst-b2")]), vec![BookEvent::Added("acct:b".into())]);
    }

    #[test]
    fn a_sealed_message_has_the_size_of_its_bucket_and_not_of_its_content() {
        let (a, _) = books();
        let small = seal_to(&a, &A, "inst-a", "acct:b", "m1", b"hi", CAP).unwrap();
        let some = seal_to(&a, &A, "inst-a", "acct:b", "m2", &[b'x'; 300], CAP).unwrap();
        let big = seal_to(&a, &A, "inst-a", "acct:b", "m3", &[b'x'; 600], CAP).unwrap();
        assert_eq!((small.len(), some.len()), (MIN_BUCKET + SEAL_OVERHEAD, MIN_BUCKET + SEAL_OVERHEAD));
        assert_eq!(big.len(), 1024 + SEAL_OVERHEAD);
    }

    #[test]
    fn a_message_over_what_the_relay_carries_is_refused_with_the_limit() {
        let (a, b) = books();
        assert_eq!(max_framed(MIN_BUCKET + SEAL_OVERHEAD - 1), 0);
        assert_eq!(max_framed(CAP), 4096 - FRAME_HEADER);
        let limit = max_framed(CAP);
        let fits = vec![b'x'; limit - FRAME_HEADER - 2];
        let sealed = seal_to(&a, &A, "inst-a", "acct:b", "m1", &fits, CAP).unwrap();
        assert_eq!(receive(&b, &mut ReplayWindow::default(), &B, "inst-b", "acct:a", "inst-a", &sealed, 1).unwrap().1, fits);
        let over = vec![b'x'; limit];
        assert!(matches!(seal_to(&a, &A, "inst-a", "acct:b", "m2", &over, CAP), Err(CloudError::TooLarge { .. })));
        assert!(CloudError::TooLarge { limit }.reason().contains("files are not sent over the cloud"));
    }

    #[test]
    fn a_frame_that_is_not_ours_is_refused() {
        assert_eq!(unframe(&[0, 1]), Err(CloudError::BadFrame));
        let mut framed = frame("m1", b"body").unwrap();
        assert!(unframe(&framed).is_ok());
        *framed.last_mut().unwrap() = 1;
        assert_eq!(unframe(&framed), Err(CloudError::BadFrame), "padding is zeros");
        let mut short = frame("m1", b"body").unwrap();
        short.truncate(100);
        assert_eq!(unframe(&short), Err(CloudError::BadFrame));
    }
}
