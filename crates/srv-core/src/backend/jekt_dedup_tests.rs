use super::*;

fn owed(env: &str) -> Owed {
    Owed { msg: "msg-dedup-001".into(), env: env.into(), from: "beeb".into(), to: "agenty".into(), digest: "digest-1".into(), expires: Some(9_000), install: String::new() }
}

fn answer(store: &Store, digest: &str, env: &str, now: i64) -> Answer {
    answer_in(store, "agenty", "beeb", "msg-dedup-001", digest, env, now).unwrap()
}

#[test]
fn a_message_nobody_took_is_a_first_copy() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(answer(&store, "digest-1", "env-1", 1_000), Answer::First);
}

#[test]
fn a_copy_of_a_delivered_message_is_answered_for_its_own_attempt_once() {
    let store = Store::open_in_memory().unwrap();
    note_in(&store, &owed("env-1"), State::Delivered, None, 1_000);
    assert_eq!(answer(&store, "digest-1", "env-2", 1_040), Answer::Receipt { state: State::Delivered, reason: None });
    assert_eq!(answer(&store, "digest-1", "env-2", 1_041), Answer::Silent, "an attempt is answered once");
    assert_eq!(answer(&store, "digest-1", "env-1", 1_042), Answer::Silent, "the first attempt was answered when it was delivered");
    let record = store.jekt_dedup_get("agenty", "beeb", "msg-dedup-001", 1_042).unwrap().unwrap();
    assert_eq!((record.answers, record.answered), (2, vec!["env-1".to_string(), "env-2".to_string()]));
}

#[test]
fn a_different_message_under_a_used_id_is_refused_as_replayed_and_not_counted() {
    let store = Store::open_in_memory().unwrap();
    note_in(&store, &owed("env-1"), State::Delivered, None, 1_000);
    assert_eq!(answer(&store, "another-digest", "env-2", 1_040), Answer::Refuse(Refusal::Replayed));
    assert_eq!(store.jekt_dedup_get("agenty", "beeb", "msg-dedup-001", 1_040).unwrap().unwrap().answers, 1);
}

#[test]
fn a_held_message_is_accepted_then_delivered_and_a_copy_hears_each() {
    let store = Store::open_in_memory().unwrap();
    note_in(&store, &owed("env-1"), State::Accepted, None, 1_000);
    assert_eq!(answer(&store, "digest-1", "env-2", 1_040), Answer::Receipt { state: State::Accepted, reason: None });
    note_in(&store, &owed("env-1"), State::Delivered, None, 1_050);
    assert_eq!(answer(&store, "digest-1", "env-3", 1_060), Answer::Receipt { state: State::Delivered, reason: None });
}

#[test]
fn an_end_is_not_undone_and_the_copy_after_expires_is_refused_as_expired() {
    let store = Store::open_in_memory().unwrap();
    note_in(&store, &owed("env-1"), State::Delivered, None, 1_000);
    note_in(&store, &owed("env-1"), State::Accepted, None, 1_001);
    let state = |now| store.jekt_dedup_get("agenty", "beeb", "msg-dedup-001", now).unwrap().unwrap().state;
    assert_eq!(state(1_002), State::Delivered);
    assert_eq!(answer(&store, "digest-1", "env-9", 9_000), Answer::Refuse(Refusal::Expired), "never delivered after `expires`");
}

#[test]
fn a_copy_that_comes_late_by_the_other_way_is_told_what_became_of_the_first() {
    let store = Store::open_in_memory().unwrap();
    // Another envelope around the same message: its own `expires`, so its own digest.
    let relayed = Owed { digest: "digest-relay".into(), expires: Some(9_002), ..owed("env-relay") };
    note_in(&store, &owed("env-lan"), State::Delivered, None, 1_000);
    assert_eq!(came_late_in(&store, &relayed, 9_003).unwrap(), (State::Delivered, None));
    assert_eq!(store.jekt_dedup_get("agenty", "beeb", "msg-dedup-001", 9_003).unwrap().unwrap().state, State::Delivered, "and it stays delivered");
    let only = Owed { msg: "msg-dedup-002".into(), ..relayed };
    assert_eq!(came_late_in(&store, &only, 9_003).unwrap(), (State::Expired, None), "nothing else came of this one");
    let unreadable = Store::open_in_memory().unwrap();
    unreadable.conn().lock().unwrap().execute_batch("CREATE TABLE db_jekt_dedup (other TEXT)").unwrap();
    assert!(came_late_in(&unreadable, &only, 9_003).is_err(), "not known: nothing is said");
}

#[test]
fn a_row_from_before_the_digest_was_kept_makes_no_record() {
    let store = Store::open_in_memory().unwrap();
    let mut old = owed("env-1");
    old.digest.clear();
    note_in(&store, &old, State::Delivered, None, 1_000);
    assert_eq!(answer(&store, "digest-1", "env-2", 1_040), Answer::First);
}

#[test]
fn a_refusal_with_no_reason_is_recorded_so_a_copy_is_not_answered_accepted() {
    let store = Store::open_in_memory().unwrap();
    note_in(&store, &owed("env-1"), State::Accepted, None, 1_000);
    note_in(&store, &owed("env-1"), State::Refused, None, 1_001);
    assert_eq!(
        answer(&store, "digest-1", "env-2", 1_040),
        Answer::Receipt { state: State::Refused, reason: None },
        "the copy hears the refusal, not the earlier acceptance"
    );
}

#[test]
fn a_record_keeps_a_refusal_and_its_reason() {
    let store = Store::open_in_memory().unwrap();
    note_in(&store, &owed("env-1"), State::Refused, Some(Refusal::NotPermitted), 1_000);
    assert_eq!(answer(&store, "digest-1", "env-2", 1_040), Answer::Receipt { state: State::Refused, reason: Some(Refusal::NotPermitted) });
}

/// A record that can't be read is not a message nobody took: the caller hears it, and decides nothing.
#[test]
fn a_record_that_cannot_be_read_is_an_error_and_not_a_first_copy() {
    let store = Store::open_in_memory().unwrap();
    store.vault_run_sql_for_tests("CREATE TABLE db_jekt_dedup (unrelated TEXT);");
    assert!(answer_in(&store, "agenty", "beeb", "msg-dedup-001", "digest-1", "env-1", 1_000).is_err());
}
