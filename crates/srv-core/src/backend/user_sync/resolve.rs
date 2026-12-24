// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Which of a member list's entries count, and what a person is asked. A function of the entries held and of which
//! machine this one is, never of the order they arrived in.
//!
//! - Two entries are concurrent when neither is the other's ancestor.
//! - A removal strikes the concurrent entries of each machine it puts out. A machine that only such entries of that one
//!   had let in, on the way to an entry of its own, counts as it there. A removal never strikes an entry its own signer
//!   signed.
//! - A removal strikes only while it stands or is disputed. Those that nothing outside them strikes are settled first,
//!   they strike what they reach, and the rest are looked at again. One that is struck and cannot strike back is void.
//! - Removals that strike each other are disputed: neither side is preferred.
//! - This machine's own answer (`Change::Settle` signed by it) strikes first. Another machine's answer is that
//!   machine's ordinary removal.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::members::{Change, Entry, Kind, State};

/// The most membership entries one collection keeps. Past it the collection waits for a person.
pub const MAX_HELD: usize = 256;

/// One thing a person has to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// The machines whose removals raised it.
    pub asked: BTreeSet<String>,
    /// The machines those removals put out.
    pub about: BTreeSet<String>,
    /// Whether the machines removed each other; otherwise a removed one had removed a member.
    pub mutual: bool,
}

/// What the entries held come to on this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    /// The entries that make the member list, the founding one first. None when more is held than is kept: whoever
    /// holds a chain keeps it as it is.
    pub chain: Option<Vec<Entry>>,
    /// The hashes of the held entries that do not count.
    pub void: BTreeSet<String>,
    pub questions: Vec<Question>,
    /// Machines a standing removal, or this machine's answer, put out that the chain still lists, each with the
    /// machines whose removals those are. One of them signs it again, or any member removes it in the ordinary way.
    pub owed: BTreeMap<String, BTreeSet<String>>,
    /// Machines this machine removed that are listed again: another removal had taken them out, and they were let in
    /// after that on entries that do not hold this machine's removal. Each with who let it in. The person is told.
    pub passed: BTreeMap<String, String>,
    /// Machines that a removal which holds names, with no letting-in on top of it since. They are served nothing on the
    /// strength of being waited for.
    pub named: BTreeSet<String>,
    /// Other machines' answers that differ from this machine's on the same question.
    pub differing: Vec<Entry>,
    /// The hashes of entries that need not be kept: struck by this machine's answer, with nothing else built on them.
    pub refused: BTreeSet<String>,
    /// More entries are held than a collection keeps.
    pub too_many: bool,
}

impl Verdict {
    /// Whether only a person can go on: a question is open, or more is held than is kept. An owed removal is not one:
    /// its signer signs it again without being asked.
    pub fn asks(&self) -> bool {
        self.too_many || !self.questions.is_empty()
    }

    /// Whether nothing is to be sent or applied yet.
    pub fn paused(&self) -> bool {
        self.asks() || !self.owed.is_empty()
    }
}

/// The machine an entry lets in, if it lets one in.
fn admitted(entry: &Entry) -> Option<&str> {
    match &entry.change {
        Change::Found { member, .. } | Change::Add { member } if member.kind == Kind::Machine => Some(member.id.as_str()),
        _ => None,
    }
}

/// Whether an entry lets `id` in, whatever kind of member it is.
fn lets_in(entry: &Entry, id: &str) -> bool {
    matches!(&entry.change, Change::Found { member, .. } | Change::Add { member } if member.id == id)
}

/// What the arrows among the live removals reach from `from`.
fn reached(arrows: &BTreeMap<usize, Vec<usize>>, live: &BTreeSet<usize>, from: usize) -> BTreeSet<usize> {
    let (mut seen, mut todo) = (BTreeSet::new(), vec![from]);
    while let Some(at) = todo.pop() {
        for &next in &arrows[&at] {
            if live.contains(&next) && seen.insert(next) {
                todo.push(next);
            }
        }
    }
    seen
}

/// Adds a question, as one with any already there that the same machine raised.
fn add_question(questions: &mut Vec<Question>, mut one: Question) {
    let mut rest = Vec::new();
    for q in questions.drain(..) {
        if !q.asked.is_disjoint(&one.asked) {
            one.asked.extend(q.asked);
            one.about.extend(q.about);
            one.mutual |= q.mutual;
        } else {
            rest.push(q);
        }
    }
    rest.push(one);
    *questions = rest;
}

/// What the removals that hold have come to on a chain.
#[derive(Default)]
struct Outcome {
    owed: BTreeMap<String, BTreeSet<String>>,
    passed: BTreeMap<String, String>,
    named: BTreeSet<String>,
}

/// The entries held, each after its parent, with the ancestors of each. The founding entry is at 0.
struct Graph<'a> {
    entries: Vec<&'a Entry>,
    hashes: Vec<String>,
    parent: Vec<Option<usize>>,
    above: Vec<BTreeSet<usize>>,
    memo: HashMap<(usize, usize, String), bool>,
}

impl<'a> Graph<'a> {
    /// The first of `entries` is the founding entry, which nothing replaces. An entry whose parent is not held is left out.
    fn new(collection: &str, entries: &'a [Entry]) -> Graph<'a> {
        let mut graph = Graph { entries: Vec::new(), hashes: Vec::new(), parent: Vec::new(), above: Vec::new(), memo: HashMap::new() };
        let Some(founding) = entries.first().map(Entry::hash) else { return graph };
        let mut sorted: Vec<(&'a Entry, String)> = entries.iter().filter(|e| e.collection == collection).map(|e| (e, e.hash())).collect();
        sorted.sort_by(|a, b| (a.0.n, &a.1).cmp(&(b.0.n, &b.1)));
        sorted.dedup_by(|a, b| a.1 == b.1);
        let mut at: BTreeMap<String, usize> = BTreeMap::new();
        for (entry, hash) in sorted {
            let parent = match &entry.prev {
                None if graph.entries.is_empty() && hash == founding => None,
                Some(prev) => match at.get(prev).copied().filter(|p| graph.entries[*p].n + 1 == entry.n) {
                    Some(p) => Some(p),
                    None => continue,
                },
                None => continue,
            };
            let above = parent.map_or_else(BTreeSet::new, |p| {
                let mut above = graph.above[p].clone();
                above.insert(p);
                above
            });
            at.insert(hash.clone(), graph.entries.len());
            graph.entries.push(entry);
            graph.hashes.push(hash);
            graph.parent.push(parent);
            graph.above.push(above);
        }
        graph
    }

    fn concurrent(&self, a: usize, b: usize) -> bool {
        a != b && !self.above[a].contains(&b) && !self.above[b].contains(&a)
    }

    /// Whether the signature of entry `e` counts, on `e`'s own path, as `x`'s against the removal `r`.
    fn counts_as(&mut self, e: usize, x: &str, r: usize) -> bool {
        let entry: &'a Entry = self.entries[e];
        let signer = entry.signer.as_str();
        if signer == x {
            return true;
        }
        if let Some(known) = self.memo.get(&(e, r, x.to_string())) {
            return *known;
        }
        let admissions: Vec<usize> = self.above[e].iter().copied().filter(|a| admitted(self.entries[*a]) == Some(signer)).collect();
        let counts = !admissions.is_empty() && admissions.into_iter().all(|a| self.concurrent(a, r) && self.counts_as(a, x, r));
        self.memo.insert((e, r, x.to_string()), counts);
        counts
    }

    fn strikes(&mut self, r: usize, e: usize) -> bool {
        let removal: &'a Entry = self.entries[r];
        removal.signer != self.entries[e].signer && self.concurrent(r, e) && removal.change.puts_out().into_iter().any(|x| self.counts_as(e, x, r))
    }

    fn struck_by(&mut self, strikers: &BTreeSet<usize>) -> BTreeSet<usize> {
        (0..self.entries.len()).filter(|&e| strikers.iter().any(|&r| self.strikes(r, e))).collect()
    }

    /// This machine's own answers that no later answer of its names.
    fn own_answers(&self, me: &str) -> BTreeSet<usize> {
        let mine: Vec<usize> = (0..self.entries.len()).filter(|&i| self.entries[i].signer == me && matches!(self.entries[i].change, Change::Settle { .. })).collect();
        let mut replaced: BTreeSet<&str> = BTreeSet::new();
        for &i in &mine {
            if let Change::Settle { over, .. } = &self.entries[i].change {
                replaced.extend(over.iter().map(String::as_str));
            }
        }
        mine.into_iter().filter(|&i| !replaced.contains(self.hashes[i].as_str())).collect()
    }

    /// The entries that are a removal on this machine's word of nobody: every `Remove`, and another machine's answer
    /// that puts someone out.
    fn removals(&self, me: &str) -> BTreeSet<usize> {
        let removes = |e: &Entry| match &e.change {
            Change::Remove { .. } => true,
            Change::Settle { out, .. } => !out.is_empty() && e.signer != me,
            _ => false,
        };
        (0..self.entries.len()).filter(|&i| removes(self.entries[i])).collect()
    }

    /// The removals that stand, and the groups that strike each other and so are disputed. The rest are void.
    fn judge(&mut self, removals: &BTreeSet<usize>) -> (BTreeSet<usize>, Vec<BTreeSet<usize>>) {
        let mut arrows: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &r in removals {
            let hit: Vec<usize> = removals.iter().copied().filter(|&o| self.strikes(r, o)).collect();
            arrows.insert(r, hit);
        }
        let mut live = removals.clone();
        let mut standing = BTreeSet::new();
        let mut disputed: Vec<BTreeSet<usize>> = Vec::new();
        while !live.is_empty() {
            let reach: BTreeMap<usize, BTreeSet<usize>> = live.iter().map(|&r| (r, reached(&arrows, &live, r))).collect();
            let together = |a: usize, b: usize| a == b || (reach.get(&a).is_some_and(|s| s.contains(&b)) && reach.get(&b).is_some_and(|s| s.contains(&a)));
            // Those nothing outside them strikes.
            let first: Vec<usize> = live.iter().copied().filter(|&r| !live.iter().any(|&o| !together(o, r) && arrows[&o].iter().any(|&t| together(t, r)))).collect();
            let mut done = BTreeSet::new();
            for &r in &first {
                let group: BTreeSet<usize> = live.iter().copied().filter(|&o| together(o, r)).collect();
                if group.len() == 1 {
                    standing.insert(r);
                } else if !disputed.contains(&group) {
                    disputed.push(group);
                }
                done.insert(r);
                done.extend(arrows[&r].iter().copied().filter(|&t| live.contains(&t) && !together(t, r)));
            }
            live.retain(|r| !done.contains(r));
        }
        (standing, disputed)
    }

    /// The chain: from the founding entry, at each place the entry that counts and leads to this machine's answer, then
    /// the one of the earliest member, then the lower hash. And the members it leaves. `unsigned` is an answer being tried
    /// ([`tried`]), the one entry taken without a signature.
    fn walk(&self, collection: &str, void: &BTreeSet<usize>, answers: &BTreeSet<usize>, unsigned: Option<&Entry>) -> (Vec<usize>, State) {
        let n = self.entries.len();
        let mut children = vec![Vec::new(); n];
        for i in 0..n {
            if let Some(p) = self.parent[i] {
                children[p].push(i);
            }
        }
        // A child comes after its parent, so going backwards every child is known first.
        let mut leads_to_answer = vec![false; n];
        for i in (0..n).rev() {
            leads_to_answer[i] = answers.contains(&i) || children[i].iter().any(|&c| !void.contains(&c) && leads_to_answer[c]);
        }
        let mut state = State::empty(collection);
        let mut chain = Vec::new();
        if n == 0 || state.apply(self.entries[0]).is_err() {
            return (chain, state);
        }
        chain.push(0);
        let mut head = 0;
        loop {
            let next = children[head]
                .iter()
                .copied()
                .filter(|c| !void.contains(c))
                .filter_map(|c| {
                    let mut after = state.clone();
                    let entry = self.entries[c];
                    let took = if unsigned == Some(entry) { after.apply_unsigned(entry) } else { after.apply(entry) };
                    took.ok().map(|()| (c, after))
                })
                .min_by_key(|(c, _)| (!leads_to_answer[*c], state.joined.get(&self.entries[*c].signer).copied().unwrap_or(u64::MAX), &self.hashes[*c]));
            let Some((c, after)) = next else { return (chain, state) };
            chain.push(c);
            head = c;
            state = after;
        }
    }

    /// Whether `x`, which `chain` lists, left it by an entry that `r` does not stand on, and so was let in again later.
    fn came_back(&self, chain: &[usize], x: &str, r: usize) -> bool {
        let mut inside = false;
        for &i in chain {
            if lets_in(self.entries[i], x) {
                inside = true;
            } else if inside && self.entries[i].change.puts_out().contains(&x) {
                if i != r && !self.above[r].contains(&i) {
                    return true;
                }
                inside = false;
            }
        }
        false
    }

    /// What the removals of `by` have come to on `chain`. A removal that a later letting-in stands on is done with.
    /// Otherwise the machine is named, and if the chain still lists it, it is owed; unless it left by another entry and
    /// was let in again since, which is said where the removal is `me`'s own.
    fn outcome(&self, by: &BTreeSet<usize>, chain: &[usize], state: &State, me: &str) -> Outcome {
        let mut out = Outcome::default();
        for &r in by {
            let signer = &self.entries[r].signer;
            for x in self.entries[r].change.puts_out() {
                let let_in = chain.iter().rev().copied().find(|&i| lets_in(self.entries[i], x));
                if let_in.is_some_and(|i| self.above[i].contains(&r)) {
                    continue;
                }
                out.named.insert(x.to_string());
                let Some(i) = let_in.filter(|_| state.members.contains_key(x)) else { continue };
                if !self.came_back(chain, x, r) {
                    out.owed.entry(x.to_string()).or_default().insert(signer.clone());
                } else if signer == me {
                    out.passed.insert(x.to_string(), self.entries[i].signer.clone());
                }
            }
        }
        out
    }

    /// Each disputed group is asked about. So is a void removal of a machine that is still a member, once for the one
    /// that signed it. What this machine's answer struck is not among `removals`.
    fn questions(&self, removals: &BTreeSet<usize>, void: &BTreeSet<usize>, disputed: &[BTreeSet<usize>], state: &State) -> Vec<Question> {
        let put_out = |r: usize| self.entries[r].change.puts_out().into_iter().map(str::to_string);
        let mut questions = Vec::new();
        for group in disputed {
            let asked = group.iter().map(|&r| self.entries[r].signer.clone()).collect();
            let about = group.iter().flat_map(|&r| put_out(r)).collect();
            add_question(&mut questions, Question { asked, about, mutual: true });
        }
        for &r in removals {
            let signer = &self.entries[r].signer;
            if !void.contains(&r) || disputed.iter().any(|g| g.contains(&r)) {
                continue;
            }
            let about: BTreeSet<String> = put_out(r).filter(|x| state.members.contains_key(x)).collect();
            if !about.is_empty() {
                add_question(&mut questions, Question { asked: BTreeSet::from([signer.clone()]), about, mutual: false });
            }
        }
        questions.sort_by(|a, b| a.asked.cmp(&b.asked));
        questions
    }

    fn differing(&self, me: &str, answers: &BTreeSet<usize>) -> Vec<Entry> {
        let said = |i: usize| match &self.entries[i].change {
            Change::Settle { asked, out, .. } => Some((asked.iter().collect::<BTreeSet<_>>(), out.iter().collect::<BTreeSet<_>>())),
            _ => None,
        };
        let mine: Vec<_> = answers.iter().filter_map(|&i| said(i)).collect();
        (0..self.entries.len())
            .filter(|&i| self.entries[i].signer != me)
            .filter(|&i| said(i).is_some_and(|(asked, out)| mine.iter().any(|(a, o)| !a.is_disjoint(&asked) && *o != out)))
            .map(|i| self.entries[i].clone())
            .collect()
    }
}

/// What `entries` come to on the machine `me`. The first of them is the founding entry; the order of the rest does not
/// matter. Each is one the chain store has checked.
pub fn resolve(collection: &str, entries: &[Entry], me: &str) -> Verdict {
    worked_out(collection, entries, me, None).0
}

/// What `entries` would come to with `answer` too, an answer of `me`'s that is being tried and is not signed: the members
/// left and what is still asked. `None` when the answer would not be in the chain. Nothing of this is stored.
pub(super) fn tried(collection: &str, entries: &[Entry], me: &str, answer: &Entry) -> Option<(State, Vec<Question>)> {
    let held: Vec<Entry> = entries.iter().chain([answer]).cloned().collect();
    let (verdict, state) = worked_out(collection, &held, me, Some(answer));
    verdict.chain.filter(|chain| chain.contains(answer)).map(|_| (state, verdict.questions))
}

/// [`resolve`], with the members its chain leaves.
fn worked_out(collection: &str, entries: &[Entry], me: &str, unsigned: Option<&Entry>) -> (Verdict, State) {
    if entries.len() > MAX_HELD {
        return (Verdict { too_many: true, ..Verdict::default() }, State::empty(collection));
    }
    let mut graph = Graph::new(collection, entries);
    let answers = graph.own_answers(me);
    let ruled = graph.struck_by(&answers);
    let removals: BTreeSet<usize> = graph.removals(me).into_iter().filter(|r| !ruled.contains(r)).collect();
    let (standing, disputed) = graph.judge(&removals);
    let strikers: BTreeSet<usize> = standing.iter().chain(disputed.iter().flatten()).copied().collect();
    let mut void = graph.struck_by(&strikers);
    void.extend(&ruled);
    let (chain, state) = graph.walk(collection, &void, &answers, unsigned);
    let questions = graph.questions(&removals, &void, &disputed, &state);
    let outcome = graph.outcome(&standing.union(&answers).copied().collect(), &chain, &state, me);
    // What the answer struck is not needed, unless something that is kept is built on it. An answer is always kept.
    let unwanted: BTreeSet<usize> = ruled.iter().copied().filter(|&i| !matches!(graph.entries[i].change, Change::Settle { .. })).collect();
    let needed: BTreeSet<usize> = (0..graph.entries.len()).filter(|i| !unwanted.contains(i)).flat_map(|i| graph.above[i].iter().copied()).collect();
    let refused: BTreeSet<String> = unwanted.difference(&needed).map(|&i| graph.hashes[i].clone()).collect();
    let verdict = Verdict {
        refused,
        owed: outcome.owed,
        passed: outcome.passed,
        named: outcome.named,
        differing: graph.differing(me, &answers),
        chain: Some(chain.into_iter().map(|i| graph.entries[i].clone()).collect()),
        void: void.into_iter().map(|i| graph.hashes[i].clone()).collect(),
        questions,
        too_many: false,
    };
    (verdict, state)
}

/// The chain as it would be with the machines of `out` put out, which is where an answer that puts them out is signed:
/// what a removal of them strikes is left out, and their own removals do not count.
pub fn chain_without(collection: &str, entries: &[Entry], me: &str, out: &BTreeSet<String>) -> Vec<Entry> {
    let mut graph = Graph::new(collection, entries);
    let answers = graph.own_answers(me);
    let mut void = graph.struck_by(&answers);
    let removals: BTreeSet<usize> = graph.removals(me).into_iter().filter(|r| !void.contains(r)).collect();
    let by_others: BTreeSet<usize> = removals.iter().copied().filter(|&r| !out.contains(&graph.entries[r].signer)).collect();
    let against: BTreeSet<usize> = by_others.iter().copied().filter(|&r| graph.entries[r].change.puts_out().into_iter().any(|x| out.contains(x))).collect();
    void.extend(graph.struck_by(&against));
    let rest: BTreeSet<usize> = by_others.into_iter().filter(|r| !void.contains(r)).collect();
    let (standing, disputed) = graph.judge(&rest);
    let strikers: BTreeSet<usize> = standing.iter().chain(disputed.iter().flatten()).copied().collect();
    void.extend(graph.struck_by(&strikers));
    let (chain, _) = graph.walk(collection, &void, &answers, None);
    chain.into_iter().map(|i| graph.entries[i].clone()).collect()
}
