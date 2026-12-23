// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A collection's members (SPEC_USER_DATA_SYNC_LAYER §3.1): one signed, hash-chained log of membership changes.
//! The first entry founds the collection and is signed by the founder; every later entry is signed by a machine that
//! is a member at the point it extends. A client takes an entry only if it verifies against the signer's key as the
//! chain lists it and it extends the chain it holds, so a change that no member signed is refused, wherever it came
//! from.
//!
//! A member is a machine (named by the id its signing key makes, with a box key that key signed, for sealing the
//! collection key to it) or a recovery subject (a box key only: it never signs, never writes a record and is never
//! pinned, but a new epoch's key is sealed to it too). A member's label is inside the seal: this module only carries
//! the sealed bytes.

use std::collections::{BTreeMap, BTreeSet};

use agentmux_common::jekt_sign::{ed25519_sign_b64, ed25519_verify_b64, wan_instance_id};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::log::Pins;

const DOMAIN: &str = "agentmux-sync-member-v1";
const BOX_DOMAIN: &str = "agentmux-sync-member-box-v1";
const SEP: char = '\u{1f}';

/// The number of the rules by which the member list is settled. Machines with different numbers do not sync: they could
/// end with different members.
pub const RULES: u32 = 1;

/// What kind of subject a member is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Machine,
    Recovery,
}

/// How a machine joins: a machine proven by the LAN trust and the account joins at once (`auto_proven`), or a
/// person confirms on an existing member (`approve`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Policy {
    AutoProven,
    Approve,
}

/// A member of a collection. Keys are lower-case hex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    pub kind: Kind,
    /// A machine's origin id (made from its signing key); a recovery subject's fingerprint.
    pub id: String,
    /// A machine's Ed25519 signing key; none for a recovery subject.
    pub signing_key: Option<String>,
    /// The X25519 key the collection key is sealed to.
    pub box_key: String,
    /// A machine's signing key over its box key; none for a recovery subject.
    pub box_sig: Option<String>,
    /// The member's label (a host name), sealed with the collection key: opaque here.
    pub sealed_label: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn unhex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// A recovery subject's id: made from its box key, so it cannot take another member's id.
fn recovery_id(box_key: &[u8; 32]) -> String {
    format!("recovery-{}", hex(&Sha256::digest(box_key)[..8]))
}

fn box_material(id: &str, box_key: &str) -> String {
    [BOX_DOMAIN, id, box_key].join(&SEP.to_string())
}

impl Subject {
    /// A machine subject for the signing key whose seed is `private`, offering `box_key` (32 bytes) to seal to.
    pub fn machine(private: &[u8; 32], box_key: &[u8; 32], sealed_label: &str) -> Option<Subject> {
        let public = ed25519_dalek::SigningKey::from_bytes(private).verifying_key().to_bytes();
        let id = wan_instance_id(&public);
        let box_key = hex(box_key);
        let box_sig = ed25519_sign_b64(private, &box_material(&id, &box_key))?;
        Some(Subject { kind: Kind::Machine, id, signing_key: Some(hex(&public)), box_key, box_sig: Some(box_sig), sealed_label: sealed_label.to_string() })
    }

    /// A recovery subject: a box key and nothing else.
    pub fn recovery(box_key: &[u8; 32], sealed_label: &str) -> Subject {
        Subject { kind: Kind::Recovery, id: recovery_id(box_key), signing_key: None, box_key: hex(box_key), box_sig: None, sealed_label: sealed_label.to_string() }
    }

    /// A machine's signing key, if this is a machine whose fields are well formed.
    pub fn public(&self) -> Option<[u8; 32]> {
        (self.kind == Kind::Machine).then_some(())?;
        unhex32(self.signing_key.as_deref()?)
    }

    /// Whether the subject is what it says: a machine's id is made from its signing key and its box key is signed by
    /// that key; a recovery subject has neither.
    pub fn valid(&self) -> bool {
        if unhex32(&self.box_key).is_none() || self.id.is_empty() || self.id.contains(SEP) || self.sealed_label.contains(SEP) {
            return false;
        }
        match self.kind {
            Kind::Machine => match (self.public(), &self.box_sig) {
                (Some(public), Some(sig)) => wan_instance_id(&public) == self.id && ed25519_verify_b64(&public, &box_material(&self.id, &self.box_key), sig),
                _ => false,
            },
            Kind::Recovery => {
                let own = unhex32(&self.box_key).map(|k| recovery_id(&k));
                self.signing_key.is_none() && self.box_sig.is_none() && own.as_deref() == Some(self.id.as_str())
            }
        }
    }

    fn text(&self) -> String {
        let kind = if self.kind == Kind::Machine { "machine" } else { "recovery" };
        [kind, &self.id, self.signing_key.as_deref().unwrap_or("-"), &self.box_key, self.box_sig.as_deref().unwrap_or("-"), &self.sealed_label]
            .join(&SEP.to_string())
    }
}

/// One change to the member list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    /// The first entry: the founder, and how machines join.
    Found { member: Subject, policy: Policy },
    Add { member: Subject },
    /// A member leaves or is removed: the collection moves to the next key epoch. `ended` is, for each member that
    /// remains, the last sequence it wrote at the epoch being left (the `ended` of `log::set_epoch`), and for a machine
    /// removed the last record of its own that the remover held: what it wrote up to there stays, and what it wrote after
    /// is kept apart, as a record that changes nothing, if it is let in again.
    Remove { id: String, ended: BTreeMap<String, u64> },
    /// Changes how machines join; signed like any change, so no peer can quietly relax `approve`.
    SetPolicy { policy: Policy },
    /// A person's answer where members put each other out, or where one that is out had put another out: `asked` are the
    /// machines whose changes raised the question, `out` the ones the answer puts out (none: everyone stays) and `over` the
    /// hashes of the entries it answers. Those of `out` that are still members leave, and `ended` is then as in `Remove`;
    /// with none of them a member it is empty and the key epoch stays.
    Settle { asked: Vec<String>, out: Vec<String>, over: Vec<String>, ended: BTreeMap<String, u64> },
}

impl Change {
    /// For a change that starts a new key epoch, what each machine had written at the one it ends.
    pub fn ends_epoch(&self) -> Option<&BTreeMap<String, u64>> {
        match self {
            Change::Remove { ended, .. } => Some(ended),
            Change::Settle { ended, .. } if !ended.is_empty() => Some(ended),
            _ => None,
        }
    }

    /// The machines the change puts out.
    pub fn puts_out(&self) -> Vec<&str> {
        match self {
            Change::Remove { id, .. } => vec![id.as_str()],
            Change::Settle { out, .. } => out.iter().map(String::as_str).collect(),
            _ => Vec::new(),
        }
    }

    fn text(&self) -> String {
        let policy = |p: &Policy| if *p == Policy::AutoProven { "auto_proven" } else { "approve" };
        let counts = |ended: &BTreeMap<String, u64>| ended.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(",");
        match self {
            Change::Found { member, policy: p } => ["found".to_string(), member.text(), policy(p).to_string()].join(&SEP.to_string()),
            Change::Add { member } => ["add".to_string(), member.text()].join(&SEP.to_string()),
            Change::Remove { id, ended } => ["remove", id, &counts(ended)].join(&SEP.to_string()),
            Change::SetPolicy { policy: p } => ["policy", policy(p)].join(&SEP.to_string()),
            Change::Settle { asked, out, over, ended } => {
                ["settle".to_string(), asked.join(","), out.join(","), over.join(","), counts(ended)].join(&SEP.to_string())
            }
        }
    }
}

/// A signed entry of the chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub collection: String,
    /// 1 for the founding entry, then each entry one more.
    pub n: u64,
    /// The hash of the entry before it; none for the first.
    pub prev: Option<String>,
    pub change: Change,
    /// The id of the machine that signed.
    pub signer: String,
    pub sig: String,
}

impl Entry {
    fn material(&self) -> String {
        [DOMAIN, &self.collection, &self.n.to_string(), self.prev.as_deref().unwrap_or("-"), &self.change.text(), &self.signer]
            .join(&SEP.to_string())
    }

    /// The hash the next entry names: over everything, signature included.
    pub fn hash(&self) -> String {
        hex(&Sha256::digest(format!("{}{SEP}{}", self.material(), self.sig).as_bytes()))
    }

    /// An entry signed with the seed of the signing machine's key.
    pub fn sign(private: &[u8; 32], collection: &str, n: u64, prev: Option<String>, change: Change, signer: &str) -> Option<Entry> {
        let mut entry = Entry { collection: collection.to_string(), n, prev, change, signer: signer.to_string(), sig: String::new() };
        entry.sig = ed25519_sign_b64(private, &entry.material())?;
        Some(entry)
    }
}

/// Why an entry was refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemberError {
    /// Not for this collection, or not the next entry, or it does not name the head it extends.
    DoesNotExtend,
    /// The first entry must found the collection, and only the first.
    Founding,
    /// The signer is not a machine that is a member at this point.
    NotAMember,
    /// The signature does not verify against the signer's key as the chain lists it.
    BadSignature,
    /// A subject whose id, keys or signature are not what they say.
    BadSubject,
    AlreadyMember,
    /// A removal of someone who is not a member, or of the last machine, or an `ended` naming a non-member; an answer
    /// that lists a name twice or badly, or puts its own signer out.
    BadRemoval,
    /// An entry on a branch that settled against the chain (beside the head, or beside an earlier entry the chain has gone
    /// on from), or a second founding entry.
    ForkLost,
}

/// The members, the epoch and the policy as a chain leaves them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub collection: String,
    pub members: BTreeMap<String, Subject>,
    pub epoch: u32,
    pub policy: Policy,
    pub n: u64,
    pub head: Option<String>,
    /// For each member, the position of the entry that made it one: the founder is 1, so an earlier member ranks
    /// before a later one (this is what settles two members removing each other at once).
    pub joined: BTreeMap<String, u64>,
}

impl State {
    pub(super) fn empty(collection: &str) -> State {
        State { collection: collection.to_string(), members: BTreeMap::new(), epoch: 0, policy: Policy::Approve, n: 0, head: None, joined: BTreeMap::new() }
    }

    /// The signing keys of the machines, for `log::apply_remote`: a recovery subject is never in it.
    pub fn pins(&self) -> Pins {
        self.members.values().filter_map(|m| Some((m.id.clone(), m.public()?))).collect()
    }

    /// Whether a machine that is a member here is one the caller itself trusts (its own LAN pin and account check):
    /// the anchor of a join. A recovery subject never is.
    pub fn anchored(&self, trusted: &dyn Fn(&str) -> bool) -> bool {
        self.members.values().any(|m| m.kind == Kind::Machine && trusted(&m.id))
    }

    fn machines(&self) -> usize {
        self.members.values().filter(|m| m.kind == Kind::Machine).count()
    }

    /// Takes the members `gone` out and moves to the next key epoch. `ended` names every machine that remains, and may
    /// name a machine that leaves too (the last record of its own that the remover held, which stays): a machine left out
    /// would have its old-epoch records refused for good.
    fn end_epoch(&mut self, gone: &[&str], ended: &BTreeMap<String, u64>) -> Result<(), MemberError> {
        let stays = |m: &&Subject| m.kind == Kind::Machine && !gone.contains(&m.id.as_str());
        let remaining: Vec<&String> = self.members.values().filter(stays).map(|m| &m.id).collect();
        let named_leaving = gone.iter().filter(|id| ended.contains_key(**id) && self.members.get(**id).is_some_and(|m| m.kind == Kind::Machine)).count();
        if ended.len() != remaining.len() + named_leaving || remaining.iter().any(|m| !ended.contains_key(*m)) {
            return Err(MemberError::BadRemoval);
        }
        for id in gone {
            self.members.remove(*id);
            self.joined.remove(*id);
        }
        self.epoch += 1;
        Ok(())
    }

    /// Checks `entry` against this state and, if it holds, takes it in.
    pub(super) fn apply(&mut self, entry: &Entry) -> Result<(), MemberError> {
        if entry.collection != self.collection || entry.n != self.n + 1 || entry.prev != self.head {
            return Err(MemberError::DoesNotExtend);
        }
        if (entry.n == 1) != matches!(entry.change, Change::Found { .. }) {
            return Err(MemberError::Founding);
        }
        let signer_key = match &entry.change {
            Change::Found { member, .. } => {
                if !member.valid() || member.kind != Kind::Machine || member.id != entry.signer {
                    return Err(MemberError::BadSubject);
                }
                member.public()
            }
            _ => self.members.get(&entry.signer).filter(|m| m.kind == Kind::Machine).and_then(Subject::public),
        };
        let key = signer_key.ok_or(MemberError::NotAMember)?;
        if !ed25519_verify_b64(&key, &entry.material(), &entry.sig) {
            return Err(MemberError::BadSignature);
        }
        match &entry.change {
            Change::Found { member, policy } => {
                self.members.insert(member.id.clone(), member.clone());
                self.joined.insert(member.id.clone(), entry.n);
                self.policy = *policy;
            }
            Change::Add { member } => {
                if !member.valid() {
                    return Err(MemberError::BadSubject);
                }
                if self.members.contains_key(&member.id) {
                    return Err(MemberError::AlreadyMember);
                }
                self.members.insert(member.id.clone(), member.clone());
                self.joined.insert(member.id.clone(), entry.n);
            }
            Change::Remove { id, ended } => {
                let removed = self.members.get(id).ok_or(MemberError::BadRemoval)?;
                if removed.kind == Kind::Machine && self.machines() == 1 {
                    return Err(MemberError::BadRemoval);
                }
                self.end_epoch(&[id.as_str()], ended)?;
            }
            Change::SetPolicy { policy } => self.policy = *policy,
            Change::Settle { asked, out, over, ended } => {
                // Each list is signed as one line of names, so a name is plain and listed once.
                let plain = |list: &Vec<String>| {
                    list.iter().all(|x| !x.is_empty() && !x.contains(',') && !x.contains(SEP)) && list.iter().collect::<BTreeSet<_>>().len() == list.len()
                };
                if !plain(asked) || !plain(out) || !plain(over) || out.contains(&entry.signer) {
                    return Err(MemberError::BadRemoval);
                }
                let gone: Vec<&str> = out.iter().map(String::as_str).filter(|id| self.members.contains_key(*id)).collect();
                if !gone.is_empty() {
                    self.end_epoch(&gone, ended)?;
                } else if !ended.is_empty() {
                    return Err(MemberError::BadRemoval);
                }
            }
        }
        self.n = entry.n;
        self.head = Some(entry.hash());
        Ok(())
    }
}

/// What taking an entry did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Taken {
    /// It extended the chain.
    Extended,
    /// Already held.
    Duplicate,
    /// It was on a branch that settled in its favour, at the head or at an earlier place the chain had gone on from: the
    /// entries it displaced, from the first of them to the old head, are returned. The chain may now be shorter or longer.
    Replaced(Vec<Entry>),
}

/// The most entries kept that are not in the chain (branches that lost), so a member's flood of them has a limit. The oldest
/// positions are dropped first.
pub const MAX_SIDE: usize = 64;

/// The entries a machine holds for one collection: the chain, and the other entries it has seen that are valid on their own
/// branch (a fork, at the head or further back, and what was signed on top of the branch that lost), so the winner at every
/// position is a function of everything seen and not of the order it arrived in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Chain {
    pub entries: Vec<Entry>,
    /// The entries beside the head: at its position, naming the head's predecessor.
    contested: Vec<Entry>,
    /// The other entries off the chain, by position then hash.
    older: Vec<Entry>,
}

/// Which of the entries at one position wins. An entry signed by a member another entry removes loses to it, so a
/// member cannot undo its own removal by racing it; if every entry is removed by another, they all stand. Among
/// those that stand the earliest member wins (a member cannot change when it joined), then the lower hash.
fn settle(base: &State, set: &[Entry]) -> Entry {
    let removed_by_other = |e: &Entry| set.iter().any(|o| o != e && o.change.puts_out().contains(&e.signer.as_str()));
    let standing: Vec<&Entry> = set.iter().filter(|e| !removed_by_other(e)).collect();
    let pool: Vec<&Entry> = if standing.is_empty() { set.iter().collect() } else { standing };
    let rank = |e: &&Entry| (base.joined.get(&e.signer).copied().unwrap_or(u64::MAX), e.hash());
    pool.into_iter().min_by_key(rank).cloned().unwrap_or_else(|| set[0].clone())
}

/// Where `entries` put `id` out after letting it in. An answer may name a machine that is not a member yet, which is
/// not its removal.
pub(super) fn put_out_at(entries: &[Entry], id: &str) -> Option<usize> {
    let lets_in = |e: &Entry| matches!(&e.change, Change::Found { member, .. } | Change::Add { member } if member.id == id);
    let from = entries.iter().position(lets_in)?;
    entries.iter().skip(from).position(|e| e.change.puts_out().contains(&id)).map(|at| from + at)
}

impl Chain {
    /// The state after all of `entries`, or why the chain is not sound.
    fn replay(collection: &str, entries: &[Entry]) -> Result<State, MemberError> {
        let mut state = State::empty(collection);
        for e in entries {
            state.apply(e)?;
        }
        Ok(state)
    }

    /// The entries beside the head that this machine has seen and not outgrown.
    pub fn forks(&self) -> &[Entry] {
        &self.contested
    }

    /// Every entry held that is not in the chain: those beside the head, then the older ones.
    pub fn side(&self) -> impl Iterator<Item = &Entry> {
        self.contested.iter().chain(self.older.iter())
    }

    /// A chain read back from the store: the entries are checked in order, and each other entry must be valid on its own
    /// branch, every entry it follows being held.
    pub fn restore(collection: &str, entries: Vec<Entry>, side: Vec<Entry>) -> Result<Chain, MemberError> {
        Chain::replay(collection, &entries)?;
        if !side.is_empty() && entries.len() < 2 {
            // Something beside the founding entry, which is never replaced.
            return Err(MemberError::ForkLost);
        }
        let held: Vec<&Entry> = entries.iter().chain(side.iter()).collect();
        for (i, f) in side.iter().enumerate() {
            if entries.contains(f) || side[..i].contains(f) {
                return Err(MemberError::ForkLost);
            }
            Chain::before(collection, &held, f)?.apply(f)?;
        }
        let mut chain = Chain { entries, contested: Vec::new(), older: Vec::new() };
        chain.keep(side);
        Ok(chain)
    }

    /// A chain from entries received whole: every one is checked in order.
    pub fn from_entries(collection: &str, entries: Vec<Entry>) -> Result<Chain, MemberError> {
        Chain::replay(collection, &entries)?;
        Ok(Chain { entries, contested: Vec::new(), older: Vec::new() })
    }

    /// The members, epoch and policy the chain leaves, or why the chain is not sound (a chain that was altered
    /// after it was taken in is an error, not an empty collection).
    pub fn state(&self, collection: &str) -> Result<State, MemberError> {
        Chain::replay(collection, &self.entries)
    }

    /// Whether a removal is in doubt: entries beside the head are held that this machine has not outgrown, and one of
    /// them, or the head, removes a member. The key epoch that removal makes is not settled, so nothing is sealed at it.
    pub fn epoch_contested(&self) -> bool {
        let removes = |e: &Entry| e.change.ends_epoch().is_some();
        !self.contested.is_empty() && (self.contested.iter().any(removes) || self.entries.last().is_some_and(removes))
    }

    /// The machines `signer` removed by an entry that is no longer in the chain (another, made apart, took its place), that are
    /// members still and were not added again from that place on.
    pub fn displaced_removals(&self, collection: &str, signer: &str) -> Vec<String> {
        let Ok(state) = self.state(collection) else { return Vec::new() };
        if !state.members.contains_key(signer) {
            return Vec::new();
        }
        let added_since = |id: &str, n: u64| self.entries.iter().any(|e| e.n >= n && matches!(&e.change, Change::Add { member } if member.id == id));
        let mut out: Vec<String> = Vec::new();
        for e in self.side().filter(|e| e.signer == signer) {
            let put_out = e.change.puts_out().into_iter().filter(|id| state.members.contains_key(*id) && !added_since(id, e.n));
            out.extend(put_out.map(str::to_string));
        }
        out.sort();
        out.dedup();
        out
    }

    /// The names `e`, an entry held, took out where it stands: a name that was no member there was out already. Every
    /// name counts when the entries `e` follows are not all held.
    pub(super) fn took_out<'e>(&self, collection: &str, e: &'e Entry) -> Vec<&'e str> {
        let held: Vec<&Entry> = self.entries.iter().chain(self.side()).collect();
        let before = Chain::before(collection, &held, e).ok();
        e.change.puts_out().into_iter().filter(|id| before.as_ref().is_none_or(|s| s.members.contains_key(*id))).collect()
    }

    /// The removals held beside the chain that count for a machine that never had them in it: signed by a member, of a
    /// machine that has been neither added nor shut out since its branch left the chain. Each as (machine taken out,
    /// signer, the position where the branch left).
    pub fn removals_beside(&self, collection: &str) -> Vec<(String, String, u64)> {
        let Ok(state) = self.state(collection) else { return Vec::new() };
        let beside: BTreeMap<String, &Entry> = self.side().map(|e| (e.hash(), e)).collect();
        let mut out = Vec::new();
        for e in self.side() {
            let targets = self.took_out(collection, e);
            if targets.is_empty() || !state.members.contains_key(&e.signer) {
                continue;
            }
            let mut first = e;
            while let Some(parent) = first.prev.as_ref().and_then(|p| beside.get(p).copied()) {
                first = parent;
            }
            for id in targets {
                let is_member = state.members.contains_key(id);
                // One that is no member holds no key made since, whichever removal made it.
                let settled = self.entries.iter().filter(|x| x.n >= first.n).any(|x| match &x.change {
                    Change::Add { member } => member.id == id,
                    other => other.ends_epoch().is_some() && (!is_member || other.puts_out().contains(&id)),
                });
                if !settled {
                    out.push((id.to_string(), e.signer.clone(), first.n));
                }
            }
        }
        out
    }

    /// The machines let in by an entry that is no longer in the chain (another, made apart, took its place) that are not
    /// members and that no removal has named since, each as it was let in, with whether the machine that let it in is a
    /// member still.
    pub fn left_out(&self, collection: &str) -> Vec<(Subject, bool)> {
        let Ok(state) = self.state(collection) else { return Vec::new() };
        let removed = |id: &str, n: u64| self.entries.iter().chain(self.side()).any(|e| e.n >= n && e.change.puts_out().contains(&id));
        let mut out: Vec<(Subject, bool)> = Vec::new();
        for e in self.side() {
            let Change::Add { member } = &e.change else { continue };
            if member.kind != Kind::Machine || state.members.contains_key(&member.id) || removed(&member.id, e.n) {
                continue;
            }
            let by_a_member = state.members.contains_key(&e.signer);
            match out.iter_mut().find(|(m, _)| m.id == member.id) {
                // The name a member wrote is the one shown.
                Some(found) if by_a_member && !found.1 => *found = (member.clone(), true),
                Some(_) => {}
                None => out.push((member.clone(), by_a_member)),
            }
        }
        out
    }

    /// The subject `id` was let in as, by an entry of the chain or one off it.
    pub fn subject_of(&self, id: &str) -> Option<&Subject> {
        self.entries.iter().chain(self.side()).find_map(|e| match &e.change {
            Change::Found { member, .. } | Change::Add { member } if member.id == id => Some(member),
            _ => None,
        })
    }

    /// Whether a removal of `id` is held that is not in the chain: a person or a member took it out, though that change lost.
    pub fn removed_beside(&self, id: &str) -> bool {
        self.side().any(|e| e.change.puts_out().contains(&id))
    }

    /// The next entry, signed by `signer` (a machine of this chain) with its key's seed.
    pub fn next(&self, private: &[u8; 32], collection: &str, signer: &str, change: Change) -> Option<Entry> {
        let prev = self.entries.last().map(Entry::hash);
        Entry::sign(private, collection, self.entries.len() as u64 + 1, prev, change, signer)
    }

    /// The state the entry applies on: the state after the entries it follows, found by the hashes each names among `held`.
    /// It does not extend anything held when a link is missing.
    fn before(collection: &str, held: &[&Entry], entry: &Entry) -> Result<State, MemberError> {
        let by_hash: BTreeMap<String, &Entry> = held.iter().map(|h| (h.hash(), *h)).collect();
        let mut path: Vec<&Entry> = Vec::new();
        let mut at = entry;
        while at.n > 1 {
            let parent = at.prev.as_ref().and_then(|p| by_hash.get(p)).copied().filter(|h| h.n + 1 == at.n && h.collection == collection);
            let parent = parent.ok_or(MemberError::DoesNotExtend)?;
            path.push(parent);
            at = parent;
        }
        if at.prev.is_some() || entry.collection != collection {
            return Err(MemberError::DoesNotExtend);
        }
        let mut state = State::empty(collection);
        for e in path.iter().rev() {
            state.apply(e)?;
        }
        Ok(state)
    }

    /// The chain every machine that holds all of `seen` agrees on: from the founding entry, at each position the entries
    /// that name the head and are valid on it are [`settle`]d. The founding entry already held is never replaced.
    fn walk(collection: &str, seen: &[Entry], founder: Option<&Entry>) -> Vec<Entry> {
        let mut state = State::empty(collection);
        let mut chain: Vec<Entry> = Vec::new();
        loop {
            let at = state.clone();
            // The entries that name the head and are valid on it, each with the state it leaves.
            let next: Vec<(Entry, State)> = seen
                .iter()
                .filter(|e| e.n == at.n + 1 && e.prev == at.head)
                .filter_map(|e| {
                    let mut after = at.clone();
                    after.apply(e).ok().map(|_| (e.clone(), after))
                })
                .collect();
            let entries: Vec<Entry> = next.iter().map(|(e, _)| e.clone()).collect();
            let winner = match founder {
                Some(f) if at.n == 0 && entries.contains(f) => f.clone(),
                _ if entries.is_empty() => return chain,
                _ => settle(&at, &entries),
            };
            let Some((_, after)) = next.into_iter().find(|(e, _)| *e == winner) else { return chain };
            state = after;
            chain.push(winner);
        }
    }

    /// Keeps the entries that are not in the chain: those beside the head apart, the older ones by position, no more than
    /// [`MAX_SIDE`] and only those still joined to the chain through entries kept.
    fn keep(&mut self, mut rest: Vec<Entry>) {
        rest.sort_by_key(|e| (e.n, e.hash()));
        rest.dedup();
        let joined = |chain: &[Entry], rest: Vec<Entry>| -> Vec<Entry> {
            let mut linked: Vec<String> = chain.iter().map(Entry::hash).collect();
            let mut kept = Vec::new();
            for e in rest {
                if e.prev.as_ref().is_some_and(|p| linked.contains(p)) {
                    linked.push(e.hash());
                    kept.push(e);
                }
            }
            kept
        };
        let mut kept = joined(&self.entries, rest);
        if kept.len() > MAX_SIDE {
            kept.drain(..kept.len() - MAX_SIDE);
            // What followed an entry dropped no longer joins the chain.
            kept = joined(&self.entries, kept);
        }
        let place = self.entries.len() as u64;
        let before = self.entries.len().checked_sub(2).and_then(|i| self.entries.get(i)).map(Entry::hash);
        let (mut beside, older): (Vec<Entry>, Vec<Entry>) = kept.into_iter().partition(|e| place > 1 && e.n == place && e.prev == before);
        beside.sort_by_key(Entry::hash);
        self.contested = beside;
        self.older = older;
    }

    /// Takes in an entry from anywhere. It must verify on the entries it follows, which must be held. One that extends the
    /// head extends the chain. One that follows an earlier entry (a fork at the head, or further back where the chain has
    /// gone on) is held beside it, and the chain is settled again over everything held: the same on every machine that
    /// sees it all. When the entry's branch wins, the entries of the branch it displaces are returned; what was signed on
    /// top of the branch that lost stays off the chain, hash-linked to an entry no longer in it, until its branch wins.
    /// The founding entry is never replaced: a second one is a different collection, and who founded this one is anchored
    /// by the joiner's own trust (`State::anchored`).
    pub fn take(&mut self, collection: &str, entry: Entry) -> Result<Taken, MemberError> {
        if self.entries.contains(&entry) || self.contested.contains(&entry) || self.older.contains(&entry) {
            return Ok(Taken::Duplicate);
        }
        if entry.collection != collection {
            return Err(MemberError::DoesNotExtend);
        }
        if entry.n <= 1 {
            if !self.entries.is_empty() {
                return Err(MemberError::ForkLost);
            }
            State::empty(collection).apply(&entry)?;
            self.entries.push(entry);
            return Ok(Taken::Extended);
        }
        let mut seen: Vec<Entry> = self.entries.iter().chain(self.side()).cloned().collect();
        {
            let held: Vec<&Entry> = seen.iter().collect();
            Chain::before(collection, &held, &entry)?.apply(&entry)?;
        }
        if self.entries.last().map(Entry::hash) == entry.prev && entry.n == self.entries.len() as u64 + 1 {
            // The usual case: it goes on from the head, and nothing held can change what stands before it.
            let rest: Vec<Entry> = self.side().cloned().collect();
            self.entries.push(entry);
            self.keep(rest);
            return Ok(Taken::Extended);
        }
        seen.push(entry);
        let now = Chain::walk(collection, &seen, self.entries.first());
        let common = self.entries.iter().zip(&now).take_while(|(a, b)| a == b).count();
        let displaced: Vec<Entry> = self.entries[common..].to_vec();
        let extended = displaced.is_empty() && now.len() > self.entries.len();
        let rest: Vec<Entry> = seen.into_iter().filter(|e| !now.contains(e)).collect();
        self.entries = now;
        self.keep(rest);
        if extended {
            Ok(Taken::Extended)
        } else if displaced.is_empty() {
            Err(MemberError::ForkLost)
        } else {
            Ok(Taken::Replaced(displaced))
        }
    }
}
