// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_trust::{Bar, Event};

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (dir, store)
}

const KEY: (&str, &str, &str) = ("route", "openrouter", "some-model");

#[test]
fn a_model_with_no_row_has_none_and_the_first_update_starts_from_what_the_caller_gives() {
    let (_dir, s) = store();
    assert_eq!(s.dream_trust_get(KEY.0, KEY.1, KEY.2).unwrap(), None);
    let row = s.dream_trust_update(KEY, Trust::new(), 100, |t| t.apply(Event::Pass { ops: 4, agreed: 4, refused: 0 }, true, &Bar::default())).unwrap();
    assert_eq!((row.trust.state, row.trust.passes, row.trust.ops, row.since_ms), (State::Review, 1, 4, 100), "new became review: the state moved");
    assert_eq!(s.dream_trust_get(KEY.0, KEY.1, KEY.2).unwrap(), Some(row));
}

#[test]
fn the_since_time_moves_only_when_the_state_does() {
    let (_dir, s) = store();
    let bar = Bar::default();
    s.dream_trust_update(KEY, Trust::new(), 100, |t| t.apply(Event::Pass { ops: 1, agreed: 1, refused: 0 }, true, &bar)).unwrap();
    let again = s.dream_trust_update(KEY, Trust::new(), 200, |t| t.apply(Event::Pass { ops: 1, agreed: 1, refused: 0 }, true, &bar)).unwrap();
    assert_eq!((again.trust.passes, again.since_ms), (2, 100), "still review");
    let demoted = s.dream_trust_update(KEY, Trust::new(), 300, |t| t.apply(Event::Reverted, true, &bar)).unwrap();
    assert_eq!((demoted.trust.state, demoted.trust.demoted_for, demoted.since_ms), (State::Demoted, Some(Demotion::Reverted), 300));
}

#[test]
fn the_recent_passes_and_a_demotions_reason_survive_a_reopen_of_the_row() {
    let (_dir, s) = store();
    let bar = Bar::default();
    for _ in 0..3 {
        s.dream_trust_update(KEY, Trust::trusted(), 1, |t| t.apply(Event::Pass { ops: 10, agreed: 9, refused: 0 }, true, &bar)).unwrap();
    }
    let row = s.dream_trust_get(KEY.0, KEY.1, KEY.2).unwrap().unwrap();
    assert_eq!(row.trust.recent.iter().copied().collect::<Vec<_>>(), vec![(10, 9); 3]);
    s.dream_trust_update(KEY, Trust::new(), 2, |t| t.apply(Event::Pass { ops: 1, agreed: 1, refused: 1 }, true, &bar)).unwrap();
    let row = s.dream_trust_get(KEY.0, KEY.1, KEY.2).unwrap().unwrap();
    assert_eq!((row.trust.state, row.trust.demoted_for), (State::Demoted, Some(Demotion::InvariantRefused)));
}

#[test]
fn a_state_word_this_build_does_not_know_reads_as_review_and_the_list_names_every_model() {
    let (_dir, s) = store();
    s.dream_trust_update(KEY, Trust::new(), 1, |_| {}).unwrap();
    s.dream_trust_update(("harness", "muse", "m"), Trust::new(), 1, |_| {}).unwrap();
    s.conn.lock().unwrap().execute("UPDATE db_dream_trust SET state = 'from-the-future' WHERE kind = 'route'", []).unwrap();
    let all = s.dream_trust_list().unwrap();
    assert_eq!(all.iter().map(|r| (r.kind.as_str(), r.trust.state)).collect::<Vec<_>>(), vec![("harness", State::New), ("route", State::Review)]);
}

#[test]
fn a_checkers_lab_result_is_none_until_measured_and_a_later_result_replaces_it() {
    let (_dir, s) = store();
    assert_eq!(s.dream_checker_lab_get("bedrock", "m").unwrap(), None);
    s.dream_checker_lab_set("bedrock", "m", true, 10).unwrap();
    assert_eq!(s.dream_checker_lab_get("bedrock", "m").unwrap(), Some(true));
    s.dream_checker_lab_set("bedrock", "m", false, 20).unwrap();
    assert_eq!(s.dream_checker_lab_get("bedrock", "m").unwrap(), Some(false));
}
