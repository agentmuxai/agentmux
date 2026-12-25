// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Joining and asking to join again keep nothing unless all of it is taken, and the answer to an ask is taken only if it goes on from what
//! this machine already holds.

use super::*;
use crate::backend::user_sync::keys::{KeyStore, SqlKeys};
use crate::backend::user_sync::members::Entry;

#[test]
fn an_answer_that_stops_short_of_what_is_held_here_is_not_taken() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    a.pass(NOW);
    let on_b = b_joins(&a, &b, "maple-laptop").vault_id;
    assert!(matches!(round(&b, &a, &collection).ended, Ended::Synced));
    let subject = b.step(false, |ctx| me(ctx, "b-host")).unwrap();
    let join = JoinReq { collection: collection.clone(), subject };
    // What a machine that never hears of the removal would answer with.
    let Joined::Added { entries, keys, sigs } = a.step(true, |ctx| ops::join(ctx, &b.id, &join)).unwrap() else { panic!("a member already") };

    sharing_remove::remove_machine(&a.store, &identity(&a), &seal::test_key(), WORK, &b.id, NOW + 5).unwrap();
    tell_removed(&mut Mine(&a), &mut Link { asker: a.id.clone(), host: &b }, &collection);
    sharing_rejoin::ask(&b.store, &identity(&b), &on_b, NOW + 6).unwrap();

    assert!(b.step(false, |ctx| sharing_rejoin::rejoined(ctx, &a.id, &collection, entries, keys, sigs)).is_err());
    let after = vaults::list_for(&b.store, Some(&b.id)).unwrap().into_iter().find(|v| v.id == on_b).unwrap().sharing.unwrap();
    assert!(after.removed && after.rejoining, "nothing was changed");
    assert_eq!(after.sync.map(|s| s.state).as_deref(), Some("rejoin_short"), "and the person is told");
}

#[test]
fn a_join_that_fails_after_its_keys_keeps_none() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    let offer = a.step(true, |ctx| offers(ctx, &b.id)).unwrap().remove(0);
    assert!(b.step(false, |ctx| wants(ctx, &offer)));
    let subject = b.step(false, |ctx| me(ctx, "b-host")).unwrap();
    let join = JoinReq { collection: collection.clone(), subject };
    let Joined::Added { entries, keys, sigs } = a.step(true, |ctx| ops::join(ctx, &b.id, &join)).unwrap() else { panic!("a proven machine joins at once") };
    b.store.conn().lock().unwrap().execute_batch("CREATE TRIGGER no_vault BEFORE INSERT ON db_vaults BEGIN SELECT RAISE(ABORT, 'full'); END").unwrap();

    assert!(b.step(false, |ctx| arrive(ctx, &a.id, "maple-laptop", &offer, entries, keys, sigs)).is_err());
    assert!(SqlKeys(&b.store.conn().lock().unwrap()).epochs(&collection).is_empty());
}

/// `b` was removed by `a`, asked to join again and was allowed: the collection, the Vault on `b`, and what `a` answers
/// the ask with.
fn allowed_again(a: &Machine, b: &Machine) -> (String, String, Vec<Entry>, Vec<(u32, String)>, Vec<String>) {
    let collection = shared_work_on_a(a);
    a.pass(NOW);
    let on_b = b_joins(a, b, "maple-laptop").vault_id;
    assert!(matches!(round(b, a, &collection).ended, Ended::Synced));
    sharing_remove::remove_machine(&a.store, &identity(a), &seal::test_key(), WORK, &b.id, NOW + 5).unwrap();
    tell_removed(&mut Mine(a), &mut Link { asker: a.id.clone(), host: b }, &collection);
    sharing_rejoin::ask(&b.store, &identity(b), &on_b, NOW + 6).unwrap();
    let subject = b.step(false, |ctx| me(ctx, "b-host")).unwrap();
    let join = JoinReq { collection: collection.clone(), subject };
    assert_eq!(a.step(true, |ctx| ops::join(ctx, &b.id, &join)).unwrap(), Joined::Pending);
    a.step(true, |ctx| ops::approve(ctx, &collection, &b.id)).unwrap();
    let Joined::Added { entries, keys, sigs } = a.step(true, |ctx| ops::join(ctx, &b.id, &join)).unwrap() else { panic!("allowed") };
    (collection, on_b, entries, keys, sigs)
}

/// What the pane says of the Vault `on_b`: removed, asking, and the state of the sync line.
fn pane(b: &Machine, on_b: &str) -> (bool, bool, Option<String>) {
    let s = vaults::list_for(&b.store, Some(&b.id)).unwrap().into_iter().find(|v| v.id == on_b).unwrap().sharing.unwrap();
    (s.removed, s.rejoining, s.sync.map(|l| l.state))
}

#[test]
fn an_ask_is_over_when_a_members_round_has_let_the_machine_in() {
    let (a, b) = (machine(1), machine(2));
    let (collection, on_b, ..) = allowed_again(&a, &b);
    round(&a, &b, &collection);

    assert!(b.step(false, |ctx| sharing_rejoin::still_asking(ctx)).is_empty());
    let (removed, rejoining, state) = pane(&b, &on_b);
    assert!(!removed && !rejoining);
    assert_ne!(state.as_deref(), Some("rejoin_short"));
}

#[test]
fn an_answer_that_comes_after_a_members_round_ends_the_ask_and_is_not_called_short() {
    let (a, b) = (machine(1), machine(2));
    let (collection, on_b, entries, keys, sigs) = allowed_again(&a, &b);
    round(&a, &b, &collection);

    b.step(false, |ctx| sharing_rejoin::rejoined(ctx, &a.id, &collection, entries, keys, sigs)).unwrap();
    assert!(!sharing_rejoin::is_asking(&b.store.conn().lock().unwrap(), &collection));
    let (removed, rejoining, state) = pane(&b, &on_b);
    assert!(!removed && !rejoining);
    assert_ne!(state.as_deref(), Some("rejoin_short"));
}

/// The answers `m` has signed itself: who each puts out.
fn own_answers(m: &Machine, collection: &str) -> Vec<Vec<String>> {
    m.step(false, |ctx| {
        let mine = ctx.chains[collection].entries.iter().filter(|e| e.signer == ctx.me.id);
        mine.filter_map(|e| match &e.change {
            Change::Settle { out, .. } => Some(out.clone()),
            _ => None,
        })
        .collect()
    })
}

#[test]
fn a_computer_joining_for_the_first_time_takes_the_answers_of_the_one_it_joins_through() {
    let (a, b, c, collection, _, on_c) = two_removed_each_other();
    say(&c, &on_c, &[&b], NOW + 4).unwrap();
    let d = machine(4);
    let on_d = b_joins(&c, &d, "cedar-laptop").vault_id;
    assert_eq!(own_answers(&d, &collection), [vec![b.id.clone()]]);
    assert!(shown(&d, &on_d).answered.is_none(), "its person was asked nothing");

    // d hears what b had done to a, which c's person answered: it is not asked again.
    let removal = b.step(false, |ctx| {
        let mine = ctx.chains[&collection].entries.iter().find(|e| e.signer == ctx.me.id && matches!(&e.change, Change::Remove { id, .. } if *id == a.id));
        mine.cloned()
    });
    let removal = removal.expect("b's removal of a");
    let asked = d.step(false, |ctx| {
        let me = ctx.me.id;
        let chain = ctx.chains.get_mut(&collection).unwrap();
        chain.take(&collection, me, removal);
        chain.verdict(&collection, me).asks()
    });
    assert!(!asked);
}

#[test]
fn an_answer_about_a_computer_let_in_again_is_not_taken_on_joining() {
    let (_a, b, c, collection, _, on_c) = two_removed_each_other();
    say(&c, &on_c, &[&b], NOW + 4).unwrap();
    let subject = b.step(false, |ctx| me(ctx, "b-host")).unwrap();
    let join = JoinReq { collection: collection.clone(), subject };
    assert_eq!(c.step(true, |ctx| ops::join(ctx, &b.id, &join)).unwrap(), Joined::Pending);
    c.step(true, |ctx| ops::approve(ctx, &collection, &b.id)).unwrap();

    let d = machine(4);
    b_joins(&c, &d, "cedar-laptop");
    assert!(own_answers(&d, &collection).is_empty());
}
