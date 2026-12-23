// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Joining and asking to join again keep nothing unless all of it is taken, and the answer to an ask is taken only if it goes on from what
//! this machine already holds.

use super::*;
use crate::backend::user_sync::keys::{KeyStore, SqlKeys};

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
fn a_join_that_cannot_store_its_chain_keeps_no_key() {
    let (a, b) = (machine(1), machine(2));
    let collection = shared_work_on_a(&a);
    let offer = a.step(true, |ctx| offers(ctx, &b.id)).unwrap().remove(0);
    assert!(b.step(false, |ctx| wants(ctx, &offer)));
    let subject = b.step(false, |ctx| me(ctx, "b-host")).unwrap();
    let join = JoinReq { collection: collection.clone(), subject };
    let Joined::Added { entries, keys, sigs } = a.step(true, |ctx| ops::join(ctx, &b.id, &join)).unwrap() else { panic!("a proven machine joins at once") };
    b.store.conn().lock().unwrap().execute_batch("CREATE TRIGGER no_chain BEFORE INSERT ON db_sync_chain BEGIN SELECT RAISE(ABORT, 'full'); END").unwrap();

    assert!(b.step(false, |ctx| arrive(ctx, &a.id, "maple-laptop", &offer, entries, keys, sigs)).is_err());
    assert!(SqlKeys(&b.store.conn().lock().unwrap()).epochs(&collection).is_empty());
}
