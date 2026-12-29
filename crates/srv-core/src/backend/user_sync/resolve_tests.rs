// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a member list's entries come to: a removal that stands, two that wait for a person, what a machine let in by a
// removed one may do, a person's answer, and the same result in any order of arrival. The random lists check that a
// removed machine's entries never change who is in without asking, and that an answer stays answered.

use std::collections::{BTreeMap, BTreeSet};

use super::members::{Chain, Change, Entry, Policy, State, Subject};
use super::resolve::{chain_without, resolve, Verdict, MAX_HELD};

const C: &str = "c1";
const MACHINES: usize = 14;

/// Signed entries on top of one another, and the members each leaves.
#[derive(Clone)]
struct Tree {
    machines: Vec<([u8; 32], Subject)>,
    entries: Vec<Entry>,
    states: Vec<State>,
    /// For each entry, the entries on the way to it from the founding one.
    paths: Vec<BTreeSet<usize>>,
}

fn set(of: &[usize]) -> BTreeSet<usize> {
    of.iter().copied().collect()
}

impl Tree {
    /// A list founded by machine 0, as the entry 0.
    fn new() -> Tree {
        let machines: Vec<([u8; 32], Subject)> = (0..MACHINES)
            .map(|i| {
                let private = [i as u8 + 1; 32];
                (private, Subject::machine(&private, &[i as u8 + 101; 32], "sealed-label").unwrap())
            })
            .collect();
        let (private, founder) = &machines[0];
        let found = Entry::sign(private, C, 1, None, Change::Found { member: founder.clone(), policy: Policy::Approve }, &founder.id).unwrap();
        let mut state = State::empty(C);
        state.apply(&found).unwrap();
        Tree { machines, entries: vec![found], states: vec![state], paths: vec![BTreeSet::new()] }
    }

    fn id(&self, m: usize) -> String {
        self.machines[m].1.id.clone()
    }

    fn ids(&self, of: &BTreeSet<usize>) -> BTreeSet<String> {
        of.iter().map(|&m| self.id(m)).collect()
    }

    /// An entry signed by `by` on top of the entry `at`, if the members there allow it.
    fn sign(&mut self, at: usize, by: usize, change: Change) -> Option<usize> {
        let (private, signer) = &self.machines[by];
        let entry = Entry::sign(private, C, self.entries[at].n + 1, Some(self.entries[at].hash()), change, &signer.id)?;
        let mut state = self.states[at].clone();
        state.apply(&entry).ok()?;
        let mut path = self.paths[at].clone();
        path.insert(at);
        self.entries.push(entry);
        self.states.push(state);
        self.paths.push(path);
        Some(self.entries.len() - 1)
    }

    fn is_member(&self, at: usize, m: usize) -> bool {
        self.states[at].members.contains_key(&self.machines[m].1.id)
    }

    fn members_at(&self, at: usize) -> BTreeSet<usize> {
        (0..MACHINES).filter(|&m| self.is_member(at, m)).collect()
    }

    fn add(&mut self, at: usize, by: usize, who: usize) -> usize {
        let member = self.machines[who].1.clone();
        self.sign(at, by, Change::Add { member }).expect("an add")
    }

    /// What a change putting `out` out at `at` names: every member that stays.
    fn staying(&self, at: usize, out: &[usize]) -> BTreeMap<String, u64> {
        self.members_at(at).into_iter().filter(|m| !out.contains(m)).map(|m| (self.id(m), 0)).collect()
    }

    fn remove(&mut self, at: usize, by: usize, who: usize) -> usize {
        let change = Change::Remove { id: self.id(who), ended: self.staying(at, &[who]) };
        self.sign(at, by, change).expect("a removal")
    }

    fn settle(&mut self, at: usize, by: usize, asked: &[usize], out: &[usize]) -> Option<usize> {
        let leaving = out.iter().any(|&m| self.is_member(at, m));
        let ended = if leaving { self.staying(at, out) } else { BTreeMap::new() };
        let asked = asked.iter().map(|&m| self.id(m)).collect();
        let out = out.iter().map(|&m| self.id(m)).collect();
        self.sign(at, by, Change::Settle { asked, out, over: Vec::new(), ended })
    }

    fn index(&self, entry: &Entry) -> usize {
        self.entries.iter().position(|e| e == entry).expect("an entry of this tree")
    }

    /// Where `by` signs an answer that puts `out` out.
    fn tip(&self, by: usize, out: &[usize]) -> usize {
        let chain = chain_without(C, &self.entries, &self.id(by), &self.ids(&set(out)));
        self.index(chain.last().expect("a founding entry"))
    }

    /// The answer `by`'s person gives.
    fn answer(&mut self, by: usize, asked: &[usize], out: &[usize]) -> usize {
        let at = self.tip(by, out);
        self.settle(at, by, asked, out).expect("an answer")
    }

    fn verdict(&self, me: usize) -> Verdict {
        resolve(C, &self.entries, &self.id(me))
    }

    /// The members the verdict's chain leaves.
    fn listed(&self, verdict: &Verdict) -> BTreeSet<usize> {
        verdict.chain.as_ref().and_then(|c| c.last()).map(|e| self.members_at(self.index(e))).unwrap_or_default()
    }

    /// The machines the verdict's chain lets in, members still or not.
    fn let_in(&self, verdict: &Verdict) -> BTreeSet<usize> {
        let lets_in = |m: usize| {
            let id = self.id(m);
            verdict.chain.iter().flatten().any(|e| matches!(&e.change, Change::Found { member, .. } | Change::Add { member } if member.id == id))
        };
        (0..MACHINES).filter(|&m| lets_in(m)).collect()
    }

    /// What a verdict owes: each machine with the signers of the removals it is owed by.
    fn owes(&self, of: &[(usize, &[usize])]) -> BTreeMap<String, BTreeSet<String>> {
        of.iter().map(|(m, by)| (self.id(*m), self.ids(&set(by)))).collect()
    }

    /// The chain as `me` holds it, with everything else beside it.
    fn chain(&self, me: usize) -> Chain {
        let on = self.verdict(me).chain.expect("within the total");
        // The same change signed twice on one entry is one entry.
        let mut beside: Vec<Entry> = Vec::new();
        for e in self.entries.iter().filter(|e| !on.contains(e)) {
            if !beside.contains(e) {
                beside.push(e.clone());
            }
        }
        Chain::restore(C, on, beside).expect("a sound chain")
    }

    /// Who a verdict asks about: the ones whose removals raised a question, and both sides of a mutual one.
    fn asked_of(&self, verdict: &Verdict) -> BTreeSet<usize> {
        let named = |m: usize| {
            let id = self.id(m);
            verdict.questions.iter().any(|q| q.asked.contains(&id) || (q.mutual && q.about.contains(&id)))
        };
        (0..MACHINES).filter(|&m| named(m)).collect()
    }
}

/// Machines 0, 1 and 2, and the entry that completes them.
fn three() -> (Tree, usize) {
    let mut t = Tree::new();
    let a = t.add(0, 0, 1);
    let b = t.add(a, 0, 2);
    (t, b)
}

#[test]
fn a_removal_stands_and_asks_nothing() {
    let (mut t, b) = three();
    t.remove(b, 0, 2);
    let v = t.verdict(0);
    assert!(!v.paused());
    assert_eq!(t.listed(&v), set(&[0, 1]));
}

#[test]
fn two_that_remove_each_other_wait_for_a_person_on_each_computer() {
    let (mut t, b) = three();
    t.remove(b, 1, 2);
    t.remove(b, 2, 1);
    let v = t.verdict(0);
    assert!(v.paused());
    assert_eq!(v.questions.len(), 1);
    assert!(v.questions[0].mutual);
    assert_eq!(v.questions[0].asked, t.ids(&set(&[1, 2])));

    t.answer(0, &[1, 2], &[2]);
    let v = t.verdict(0);
    assert!(!v.paused());
    assert_eq!(t.listed(&v), set(&[0, 1]));

    // On machine 1 the other's answer is its removal of machine 2, and machine 1's person says the same in turn.
    let v = t.verdict(1);
    assert!(v.paused());
    assert_eq!(v.questions[0].asked, t.ids(&set(&[2])));
    t.answer(1, &[2], &[2]);
    let v = t.verdict(1);
    assert!(!v.paused());
    assert_eq!(t.listed(&v), set(&[0, 1]));
}

#[test]
fn two_different_answers_are_shown() {
    let (mut t, b) = three();
    t.remove(b, 1, 2);
    t.remove(b, 2, 1);
    t.answer(1, &[1, 2], &[2]);
    let theirs = t.answer(2, &[1, 2], &[1]);
    let v = t.verdict(1);
    assert_eq!(v.differing, vec![t.entries[theirs].clone()]);
    assert_eq!(t.listed(&v), set(&[0, 1]));
}

#[test]
fn a_removal_never_strikes_its_own_signers_entries() {
    let mut t = Tree::new();
    let a = t.add(0, 0, 1);
    let b = t.add(0, 0, 2);
    let c = t.add(b, 0, 1);
    t.remove(a, 1, 0);
    t.remove(c, 1, 0);
    assert!(t.verdict(2).questions.is_empty());
}

#[test]
fn a_machine_let_in_only_by_a_removed_one_counts_as_it() {
    let mut t = Tree::new();
    let base = t.add(0, 0, 1);
    let gone = t.remove(base, 0, 1);
    let let_in = t.add(base, 1, 2);
    t.remove(let_in, 2, 0);
    let v = t.verdict(0);
    assert!(v.paused());
    assert!(v.questions[0].mutual);
    assert_eq!(v.questions[0].asked, t.ids(&set(&[0, 2])));

    // Letting machine 2 in honestly afterwards does not change what its earlier entry was.
    t.add(gone, 0, 2);
    let v = t.verdict(0);
    assert_eq!(v.questions[0].asked, t.ids(&set(&[0, 2])));

    t.answer(0, &[0, 2], &[1]);
    let v = t.verdict(0);
    assert!(!v.paused());
    assert_eq!(t.listed(&v), set(&[0, 2]));
}

#[test]
fn the_founder_never_counts_as_another_machine() {
    let mut t = Tree::new();
    let base = t.add(0, 0, 1);
    let out = t.remove(base, 1, 0);
    let back = t.add(out, 1, 0);
    t.remove(base, 0, 1);
    let written = t.sign(back, 0, Change::SetPolicy { policy: Policy::AutoProven }).unwrap();
    let v = t.verdict(0);
    assert!(v.paused());
    assert!(!v.void.contains(&t.entries[written].hash()));
}

#[test]
fn a_removed_machines_removal_asks_once_and_keeping_is_final() {
    let (mut t, b) = three();
    t.remove(b, 0, 1);
    t.remove(b, 1, 2);
    let v = t.verdict(0);
    assert_eq!(v.questions.len(), 1);
    assert!(!v.questions[0].mutual);
    assert_eq!(v.questions[0].asked, t.ids(&set(&[1])));
    assert_eq!(v.questions[0].about, t.ids(&set(&[2])));

    // Keep machine 2: the answer names the removed machine, which is out already.
    t.answer(0, &[1], &[1]);
    let v = t.verdict(0);
    assert!(!v.paused());
    assert_eq!(t.listed(&v), set(&[0, 2]));

    let more = t.add(b, 1, 3);
    t.remove(more, 3, 2);
    let v = t.verdict(0);
    assert!(!v.paused());
    assert_eq!(t.listed(&v), set(&[0, 2]));
    assert!(!v.refused.is_empty());
}

#[test]
fn a_removed_machines_removal_can_be_carried_out_too() {
    let (mut t, b) = three();
    t.remove(b, 0, 1);
    t.remove(b, 1, 2);
    t.answer(0, &[1], &[1, 2]);
    let v = t.verdict(0);
    assert!(!v.paused());
    assert_eq!(t.listed(&v), set(&[0]));
}

/// Machine 0 removes machine 1; machine 2, not having heard, removes machine 0.
fn a_remover_removed_in_turn() -> Tree {
    let (mut t, b) = three();
    t.remove(b, 0, 1);
    t.remove(b, 2, 0);
    t
}

#[test]
fn removing_the_remover_asks_before_the_machine_it_removed_is_back() {
    let mut t = a_remover_removed_in_turn();
    let v = t.verdict(2);
    assert!(v.paused());
    assert!(!v.questions[0].mutual);
    assert_eq!((&v.questions[0].asked, &v.questions[0].about), (&t.ids(&set(&[0])), &t.ids(&set(&[1]))));

    t.answer(2, &[0], &[0, 1]);
    let v = t.verdict(2);
    assert!(!v.paused());
    assert_eq!(t.listed(&v), set(&[2]));
}

#[test]
fn a_machine_let_in_again_after_an_answer_stays_in() {
    let mut t = a_remover_removed_in_turn();
    let answer = t.answer(2, &[0], &[0]);
    let v = t.verdict(2);
    assert_eq!(t.listed(&v), set(&[1, 2]));

    let back = t.add(answer, 2, 0);
    let written = t.sign(back, 0, Change::SetPolicy { policy: Policy::AutoProven }).unwrap();
    let v = t.verdict(2);
    assert!(!v.paused());
    assert_eq!(t.listed(&v), set(&[0, 1, 2]));
    assert!(!v.void.contains(&t.entries[written].hash()));
}

/// Machine 0 and the four it lets in, and the entry that completes them.
fn five() -> (Tree, usize) {
    let (mut t, b) = three();
    let c = t.add(b, 0, 3);
    let d = t.add(c, 0, 4);
    (t, d)
}

/// Machines 1 and 2 remove each other and the person on 0 keeps 1: the tree, and the answer.
fn kept_one_of_two() -> (Tree, usize) {
    let (mut t, b) = five();
    t.remove(b, 1, 2);
    t.remove(b, 2, 1);
    let answer = t.answer(0, &[1, 2], &[2]);
    (t, answer)
}

#[test]
fn a_kept_machines_later_removal_is_asked_about_when_it_is_void() {
    let (mut t, answer) = kept_one_of_two();
    t.remove(answer, 1, 4);
    t.remove(answer, 3, 1);
    let v = t.verdict(0);
    assert_eq!(v.questions.len(), 1);
    assert_eq!((&v.questions[0].asked, &v.questions[0].about), (&t.ids(&set(&[1])), &t.ids(&set(&[4]))));
}

#[test]
fn so_is_one_from_a_machine_let_in_again_after_the_answer() {
    let (mut t, answer) = kept_one_of_two();
    let back = t.add(answer, 0, 2);
    t.remove(back, 2, 4);
    t.remove(back, 3, 2);
    let v = t.verdict(0);
    assert_eq!(v.questions.len(), 1);
    assert_eq!((&v.questions[0].asked, &v.questions[0].about), (&t.ids(&set(&[2])), &t.ids(&set(&[4]))));
}

#[test]
fn an_answer_that_leaves_the_chain_is_owed_until_a_removal_is_signed_again() {
    let (mut t, b) = five();
    let under = t.sign(b, 1, Change::SetPolicy { policy: Policy::Approve }).unwrap();
    t.remove(under, 2, 0);
    t.remove(under, 0, 2);
    t.answer(0, &[0, 2], &[2]);
    assert!(!t.verdict(0).paused());

    // Machine 3, not having heard, removes the one whose entry the answer stands on.
    t.remove(b, 3, 1);
    let v = t.verdict(0);
    assert!(v.questions.is_empty());
    assert_eq!(v.owed, t.owes(&[(2, &[0])]));
    assert!(v.paused() && !v.asks());
    assert!(t.verdict(4).paused());

    let at = t.index(v.chain.as_ref().and_then(|c| c.last()).unwrap());
    t.remove(at, 0, 2);
    let v = t.verdict(0);
    assert!(v.owed.is_empty());
    assert_eq!(t.listed(&v), set(&[0, 3, 4]));
}

/// Machines 0 and 3 each remove machine 2, neither having heard. The tree and machine 0's removal.
fn two_remove_the_same_one() -> (Tree, usize) {
    let (mut t, b) = five();
    let removal = t.remove(b, 0, 2);
    t.remove(b, 3, 2);
    (t, removal)
}

#[test]
fn a_machine_two_removed_can_be_let_in_again() {
    let (mut t, removal) = two_remove_the_same_one();
    assert!(!t.verdict(0).paused());
    assert_eq!(t.listed(&t.verdict(0)), set(&[0, 1, 3, 4]));

    t.add(removal, 0, 2);
    for me in [0, 3, 4] {
        let v = t.verdict(me);
        assert!(!v.paused(), "{me}: {:?}", v.owed);
        assert_eq!(t.listed(&v), set(&[0, 1, 2, 3, 4]));
        assert_eq!(v.named, t.ids(&set(&[2])), "a removal of it still holds");
        // Only the person whose removal was passed over is told.
        let told = if me == 3 { BTreeMap::from([(t.id(2), t.id(0))]) } else { BTreeMap::new() };
        assert_eq!(v.passed, told, "{me}");
    }
    assert!(t.chain(3).displaced_removals(C, &t.id(3)).is_empty());

    // The person told removes it again from there.
    let at = t.index(t.verdict(3).chain.as_ref().and_then(|c| c.last()).unwrap());
    t.remove(at, 3, 2);
    let v = t.verdict(3);
    assert!(!v.paused() && v.passed.is_empty(), "{:?}", v.passed);
    assert_eq!(t.listed(&v), set(&[0, 1, 3, 4]));
}

/// Machine 3 put 2 out and 0 with it, so it waits for nothing; the others still list 2 and wait for 3, which will not
/// sign what its own list already has.
#[test]
fn a_press_from_another_ends_the_wait_for_a_signer_that_no_longer_lists_it() {
    let (mut t, b) = three();
    let c = t.add(b, 0, 3);
    t.remove(c, 2, 0);
    t.remove(c, 3, 2);
    t.answer(3, &[0, 2], &[0]);
    t.remove(c, 1, 0);

    let theirs = t.verdict(3);
    assert!(!theirs.paused(), "{:?}", theirs.owed);
    assert_eq!(t.listed(&theirs), set(&[1, 3]));
    assert!(t.chain(3).displaced_removals(C, &t.id(3)).is_empty());

    let v = t.verdict(1);
    assert!(!v.asks());
    assert_eq!(v.owed, t.owes(&[(2, &[3])]));
    assert_eq!(t.listed(&v), set(&[1, 2, 3]));

    let at = t.index(v.chain.as_ref().and_then(|c| c.last()).unwrap());
    t.remove(at, 1, 2);
    let v = t.verdict(1);
    assert!(!v.paused(), "{:?}", v.owed);
    assert_eq!(t.listed(&v), set(&[1, 3]));
}

#[test]
fn a_machine_removed_again_after_an_answer_left_the_chain_can_be_let_in_again() {
    let (mut t, b) = five();
    let under = t.sign(b, 1, Change::SetPolicy { policy: Policy::Approve }).unwrap();
    t.remove(under, 2, 0);
    t.remove(under, 0, 2);
    t.answer(0, &[0, 2], &[2]);
    let other = t.remove(b, 3, 1);
    assert_eq!(t.verdict(0).owed, t.owes(&[(2, &[0])]));
    assert_eq!(t.chain(0).displaced_removals(C, &t.id(0)), vec![t.id(2)]);

    let again = t.remove(other, 0, 2);
    assert!(!t.verdict(0).paused());

    t.add(again, 0, 2);
    let v = t.verdict(0);
    assert!(!v.paused(), "{:?}", v.owed);
    assert_eq!(t.listed(&v), set(&[0, 2, 3, 4]));
    assert!(t.chain(0).displaced_removals(C, &t.id(0)).is_empty());
}

/// What is owed by a member that is asked nothing is what that member would sign, and any member's own removal of it
/// ends the debt: it clears it, or raises a question.
#[test]
fn what_is_owed_can_always_be_signed() {
    let mut owing = 0;
    for seed in 0..300 {
        let mut rng = Rng::new(seed);
        let (mut t, removal) = honest_list(&mut rng);
        let honest: Vec<usize> = (0..t.entries.len()).collect();
        let mut theirs = set(&[1]);
        attack(&mut t, &mut rng, removal, &mut theirs, 4, None);
        side(&mut t, &mut rng, honest);
        for me in [0, 2, 3, 4] {
            let v = t.verdict(me);
            if v.asks() || !t.listed(&v).contains(&me) {
                continue;
            }
            for (x, by) in &v.owed {
                owing += 1;
                let x_at = (0..MACHINES).find(|&m| t.id(m) == *x).unwrap();
                if by.contains(&t.id(me)) {
                    assert!(t.chain(me).displaced_removals(C, &t.id(me)).contains(x), "seed {seed}: {me} will not sign {x_at}");
                }
                if x_at == me {
                    continue;
                }
                let tip = t.index(v.chain.as_ref().and_then(|c| c.last()).unwrap());
                let mut pressed = t.clone();
                pressed.remove(tip, me, x_at);
                let after = pressed.verdict(me);
                assert!(after.asks() || !pressed.listed(&after).contains(&x_at), "seed {seed}: {me}'s removal of {x_at} changes nothing");
            }
        }
    }
    assert!(owing > 0, "no list owed anything");
}

#[test]
fn an_answer_to_another_question_leaves_the_first_standing() {
    let (mut t, b) = five();
    let one = t.remove(b, 0, 1);
    t.remove(one, 0, 3);
    t.remove(b, 1, 2);
    t.answer(0, &[1], &[1]);
    t.remove(b, 3, 4);
    let v = t.verdict(0);
    assert_eq!(v.questions.len(), 1);
    assert_eq!(v.questions[0].asked, t.ids(&set(&[3])));
    t.answer(0, &[3], &[3]);
    let v = t.verdict(0);
    assert!(!v.paused());
    assert_eq!(t.listed(&v), set(&[0, 2, 4]));
}

#[test]
fn past_the_total_it_waits_for_a_person() {
    let mut t = Tree::new();
    let mut head = 0;
    for _ in 0..MAX_HELD {
        head = t.sign(head, 0, Change::SetPolicy { policy: Policy::Approve }).unwrap();
    }
    let v = t.verdict(0);
    assert!(v.too_many);
    assert!(v.paused());
    assert!(v.chain.is_none());
}

/// A seeded xorshift, so a failing list is found again by its seed.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn pick(&mut self, of: &BTreeSet<usize>) -> usize {
        let at = self.below(of.len());
        of.iter().copied().nth(at).expect("within the set")
    }

    /// Up to `most` of `of`, each once.
    fn some(&mut self, of: &BTreeSet<usize>, most: usize) -> Vec<usize> {
        let mut left = of.clone();
        let mut out = Vec::new();
        for _ in 0..self.below(most + 1) {
            if left.is_empty() {
                break;
            }
            let m = self.pick(&left);
            left.remove(&m);
            out.push(m);
        }
        out
    }
}

/// The machines that are never removed one's.
const HONEST: [usize; 4] = [0, 2, 3, 4];

/// Machine 0 lets in 1, 2 and 3, and one of 0, 2 and 3 removes machine 1. The tree and that removal.
fn honest_list(rng: &mut Rng) -> (Tree, usize) {
    let mut t = Tree::new();
    let mut head = 0;
    let mut waiting = set(&[1, 2, 3]);
    while !waiting.is_empty() {
        let m = rng.pick(&waiting);
        waiting.remove(&m);
        head = t.add(head, 0, m);
        if rng.below(3) == 0 {
            head = t.sign(head, 0, Change::SetPolicy { policy: Policy::Approve }).unwrap();
        }
    }
    let by = rng.pick(&set(&[0, 2, 3]));
    let removal = t.remove(head, by, 1);
    if rng.below(2) == 0 {
        let by = rng.pick(&set(&[0, 2, 3]));
        t.add(removal, by, 4);
    }
    (t, removal)
}

/// The removed machine, and what it lets in (`theirs`), adds `n` entries of any kind wherever it is still a member:
/// never on top of its removal, nor of the entry `after`.
fn attack(t: &mut Tree, rng: &mut Rng, removal: usize, theirs: &mut BTreeSet<usize>, n: usize, after: Option<usize>) {
    for _ in 0..n {
        let open = |t: &Tree, at: usize| {
            let past = |x: usize| at == x || t.paths[at].contains(&x);
            !past(removal) && !after.is_some_and(past) && theirs.iter().any(|&m| t.is_member(at, m))
        };
        let parents: BTreeSet<usize> = (0..t.entries.len()).filter(|&at| open(t, at)).collect();
        if parents.is_empty() {
            return;
        }
        let at = rng.pick(&parents);
        let members = t.members_at(at);
        let signer = rng.pick(&members.intersection(theirs).copied().collect());
        match rng.below(12) {
            0..=2 => {
                let out: BTreeSet<usize> = set(&HONEST).difference(&members).copied().collect();
                if !out.is_empty() && rng.below(2) == 0 {
                    let who = rng.pick(&out);
                    t.add(at, signer, who);
                } else if let Some(who) = (5..MACHINES).find(|m| !theirs.contains(m)) {
                    theirs.insert(who);
                    t.add(at, signer, who);
                }
            }
            3..=6 => {
                let others: BTreeSet<usize> = members.iter().copied().filter(|&m| m != signer).collect();
                if !others.is_empty() {
                    let who = rng.pick(&others);
                    t.remove(at, signer, who);
                }
            }
            7 => {
                t.sign(at, signer, Change::SetPolicy { policy: Policy::Approve });
            }
            _ => {
                let seen: BTreeSet<usize> = theirs.union(&set(&HONEST)).copied().collect();
                let asked = rng.some(&seen, 2);
                let others: BTreeSet<usize> = seen.iter().copied().filter(|&m| m != signer).collect();
                let out = rng.some(&others, 2);
                t.settle(at, signer, &asked, &out);
            }
        }
    }
}

/// Fails when the list differs from `clean` in who is in, and nothing is asked.
fn never_silently(t: &Tree, v: &Verdict, clean: &BTreeSet<usize>, theirs: &BTreeSet<usize>, seed: u64) {
    let listed = t.listed(v);
    let changed = listed.intersection(theirs).next().is_some() || !clean.is_subset(&listed);
    assert!(!changed || !v.questions.is_empty(), "seed {seed}: {listed:?} instead of {clean:?}, and nothing asked");
}

#[test]
fn a_removed_machines_entries_never_change_who_is_in_without_asking() {
    for seed in 0..300 {
        let mut rng = Rng::new(seed);
        let (mut t, removal) = honest_list(&mut rng);
        let clean = t.listed(&t.verdict(2));
        let mut theirs = set(&[1]);
        let entries = 1 + rng.below(7);
        attack(&mut t, &mut rng, removal, &mut theirs, entries, None);
        never_silently(&t, &t.verdict(2), &clean, &theirs, seed);
    }
}

#[test]
fn a_persons_answer_stays_answered_whatever_is_added_after_it() {
    let mut answered = 0;
    for seed in 0..300 {
        let mut rng = Rng::new(seed);
        let (mut t, removal) = honest_list(&mut rng);
        let clean = t.listed(&t.verdict(2));
        let mut theirs = set(&[1]);
        attack(&mut t, &mut rng, removal, &mut theirs, 4, None);
        let asked = t.asked_of(&t.verdict(2));
        if asked.is_empty() {
            continue;
        }
        let mut out: BTreeSet<usize> = asked.intersection(&theirs).copied().collect();
        out.insert(1);
        let out: Vec<usize> = out.into_iter().collect();
        let named: Vec<usize> = asked.union(&set(&[1])).copied().collect();
        let at = t.tip(2, &out);
        let kept: BTreeSet<usize> = t.members_at(at).into_iter().filter(|m| HONEST.contains(m) && !out.contains(m)).collect();
        if kept.is_empty() {
            continue;
        }
        let me = rng.pick(&kept);
        let at = t.tip(me, &out);
        let answer = t.settle(at, me, &named, &out).expect("an answer");
        answered += 1;
        for round in 0..2 {
            let v = t.verdict(me);
            assert!(t.asked_of(&v).intersection(&theirs).next().is_none(), "seed {seed}, round {round}: asked again");
            assert!(t.listed(&v).intersection(&theirs).next().is_none(), "seed {seed}, round {round}: back in");
            assert!(clean.is_subset(&t.listed(&v)), "seed {seed}, round {round}: a member put out");
            attack(&mut t, &mut rng, removal, &mut theirs, 4, Some(answer));
        }

        // Without what need not be kept, the result is the same.
        let v = t.verdict(me);
        let held: Vec<Entry> = t.entries.iter().filter(|e| !v.refused.contains(&e.hash())).cloned().collect();
        let fewer = resolve(C, &held, &t.id(me));
        assert_eq!((&fewer.chain, &fewer.questions), (&v.chain, &v.questions), "seed {seed}");
    }
    assert!(answered > 50, "the lists asked too little to test an answer: {answered}");
}

/// One to three entries by computers that have not heard: on the entries of `places` and on one another. The machines
/// they remove, which are removed honestly.
fn side(t: &mut Tree, rng: &mut Rng, mut places: Vec<usize>) -> BTreeSet<usize> {
    let mut removed = BTreeSet::new();
    for _ in 0..1 + rng.below(3) {
        let at = places[rng.below(places.len())];
        let members = t.members_at(at);
        let writers: BTreeSet<usize> = members.intersection(&set(&HONEST)).copied().collect();
        if writers.is_empty() {
            continue;
        }
        let by = rng.pick(&writers);
        let out: BTreeSet<usize> = set(&HONEST).difference(&members).copied().collect();
        let others: BTreeSet<usize> = writers.iter().copied().filter(|&m| m != by).collect();
        let made = match rng.below(4) {
            0 if !out.is_empty() => {
                let who = rng.pick(&out);
                Some(t.add(at, by, who))
            }
            2 | 3 if !others.is_empty() => {
                let who = rng.pick(&others);
                removed.insert(who);
                Some(t.remove(at, by, who))
            }
            _ => t.sign(at, by, Change::SetPolicy { policy: Policy::Approve }),
        };
        places.extend(made);
    }
    removed
}

/// Fails when a removed machine is in, or a member whose admission still stands is out, and nothing says so.
fn never_unnoticed(t: &Tree, v: &Verdict, stay: &BTreeSet<usize>, theirs: &BTreeSet<usize>, seed: u64) {
    let listed = t.listed(v);
    let back = listed.intersection(theirs).next().is_some();
    let dropped = stay.difference(&listed).any(|m| t.let_in(v).contains(m));
    let noticed = v.paused();
    assert!(noticed || !(back || dropped), "seed {seed}: {listed:?}, kept {stay:?}, and nothing asked or owed");
}

#[test]
fn computers_writing_side_by_side_never_change_who_is_in_unnoticed() {
    let mut answered = 0;
    for seed in 0..300 {
        let mut rng = Rng::new(seed);
        let (mut t, removal) = honest_list(&mut rng);
        let honest: Vec<usize> = (0..t.entries.len()).collect();
        let clean = t.listed(&t.verdict(2));
        let mut theirs = set(&[1]);
        attack(&mut t, &mut rng, removal, &mut theirs, 4, None);
        let mut removed = side(&mut t, &mut rng, honest.clone());
        let v = t.verdict(2);
        let stay: BTreeSet<usize> = clean.difference(&removed).copied().collect();
        never_unnoticed(&t, &v, &stay, &theirs, seed);

        let asked = t.asked_of(&v);
        if asked.is_empty() {
            continue;
        }
        let mut out: BTreeSet<usize> = asked.intersection(&theirs).copied().collect();
        out.insert(1);
        let out: Vec<usize> = out.into_iter().collect();
        let named: Vec<usize> = asked.union(&set(&[1])).copied().collect();
        let at = t.tip(2, &out);
        let kept: BTreeSet<usize> = t.members_at(at).into_iter().filter(|m| HONEST.contains(m) && !out.contains(m)).collect();
        if kept.is_empty() {
            continue;
        }
        let me = rng.pick(&kept);
        let at = t.tip(me, &out);
        let answer = t.settle(at, me, &named, &out).expect("an answer");
        answered += 1;
        never_unnoticed(&t, &t.verdict(me), &BTreeSet::new(), &theirs, seed);
        attack(&mut t, &mut rng, removal, &mut theirs, 4, Some(answer));
        removed.extend(side(&mut t, &mut rng, honest.iter().copied().chain([answer]).collect()));
        let stay: BTreeSet<usize> = clean.difference(&removed).copied().collect();
        never_unnoticed(&t, &t.verdict(me), &stay, &theirs, seed);
    }
    assert!(answered > 50, "the lists asked too little to test an answer: {answered}");
}

#[test]
fn the_order_of_arrival_does_not_matter() {
    for seed in 0..100 {
        let mut rng = Rng::new(seed);
        let (mut t, removal) = honest_list(&mut rng);
        let mut theirs = set(&[1]);
        attack(&mut t, &mut rng, removal, &mut theirs, 7, None);
        let v = t.verdict(2);
        let mut entries = t.entries.clone();
        for i in (2..entries.len()).rev() {
            let j = 1 + rng.below(i);
            entries.swap(i, j);
        }
        assert_eq!(resolve(C, &entries, &t.id(2)), v, "seed {seed}");
    }
}
