// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const CHUNK: u64 = CHUNK_BYTES;
const MIN: i64 = 60 * 1000;

fn who(source: &str, requester: &str) -> Counterpart {
    Counterpart { source_install: source.to_string(), requester: requester.to_string() }
}

fn mine() -> Counterpart {
    who("install-a", "agent-x")
}

/// An offer of an archive of `bytes` plaintext bytes.
fn offer(id: &str, by: &Counterpart, bytes: u64) -> Offer {
    Offer { move_id: id.to_string(), attempt: 1, counterpart: by.clone(), manifest_hash: "ab".repeat(32), total_chunks: bytes.div_ceil(CHUNK), total_bytes: bytes, summary: "{}".to_string(), route_shown: String::new() }
}

/// The sealed bytes of chunk `index` of an archive of `bytes` plaintext bytes (content is not looked at here).
fn sealed(index: u64, bytes: u64, fill: u8) -> Vec<u8> {
    let total = bytes.div_ceil(CHUNK);
    let plain = if index + 1 == total { bytes - (total - 1) * CHUNK } else { CHUNK };
    vec![fill; (plain + 16) as usize]
}

fn area() -> (Staging, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (Staging::open(dir.path().join("staging"), Quotas::default()).unwrap(), dir)
}

#[test]
fn an_offer_whose_numbers_are_not_possible_is_refused() {
    let (st, _keep) = area();
    let mut o = offer("m1", &mine(), CHUNK * 2 + 5);
    o.total_chunks = 2; // the size needs three
    assert!(matches!(st.offer(&o, 0), Err(StageError::BadOffer(_))));
    let mut o = offer("m1", &mine(), CHUNK);
    o.total_chunks = 0;
    assert!(matches!(st.offer(&o, 0), Err(StageError::BadOffer(_))));
    assert!(matches!(st.offer(&offer("m1", &mine(), 0), 0), Err(StageError::BadOffer(_))));
    for bad in ["", "../escape", "a/b", "a\\b", "a b", &"x".repeat(65)] {
        assert!(matches!(st.offer(&offer(bad, &mine(), 10), 0), Err(StageError::BadOffer(_))), "{bad:?}");
    }
    assert!(matches!(st.offer(&offer("m1", &who("", "agent-x"), 10), 0), Err(StageError::BadOffer(_))));
}

#[test]
fn at_most_two_moves_at_once_one_per_source_and_a_disk_quota_per_source() {
    let dir = tempfile::tempdir().unwrap();
    let st = Staging::open(dir.path().join("s"), Quotas { max_bytes_per_source: CHUNK * 3, ..Quotas::default() }).unwrap();
    st.offer(&offer("m1", &who("install-a", "r"), 10), 0).unwrap();
    // One per source.
    assert!(matches!(st.offer(&offer("m2", &who("install-a", "r2"), 10), 0), Err(StageError::Busy(_))));
    st.offer(&offer("m3", &who("install-b", "r"), 10), 0).unwrap();
    // Two at once on this computer.
    assert!(matches!(st.offer(&offer("m4", &who("install-c", "r"), 10), 0), Err(StageError::Busy(_))));
    // A finished move frees its place.
    st.abort("m1", &who("install-a", "r")).unwrap();
    st.offer(&offer("m5", &who("install-c", "r"), 10), 0).unwrap();

    // The quota counts what the offer declares.
    let dir = tempfile::tempdir().unwrap();
    let st = Staging::open(dir.path().join("s"), Quotas { max_bytes_per_source: CHUNK * 3, ..Quotas::default() }).unwrap();
    assert!(matches!(st.offer(&offer("big", &mine(), CHUNK * 3 + 1), 0), Err(StageError::Busy(_))));
    st.offer(&offer("fits", &mine(), CHUNK * 3), 0).unwrap();
    let _ = st.decide("fits", &mine(), 1, true);
}

#[test]
fn an_offer_sent_again_is_accepted_and_a_different_one_for_the_same_id_is_not() {
    let (st, _keep) = area();
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    st.offer(&offer("m1", &mine(), 100), 1).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    assert!(matches!(st.offer(&offer("m1", &mine(), 200), 1), Err(StageError::BadOffer(_))));
    // Another computer cannot take a move id that is filed.
    assert_eq!(st.offer(&offer("m1", &who("install-b", "agent-x"), 100), 1), Err(StageError::NotYours));
}

#[test]
fn a_chunk_outside_the_declared_archive_or_of_the_wrong_size_is_refused_before_it_is_written() {
    let (st, _keep) = area();
    let bytes = CHUNK * 2 + 50;
    st.offer(&offer("m1", &mine(), bytes), 0).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    assert!(matches!(st.put_chunk("m1", &mine(), 1, 3, &sealed(2, bytes, 1), 0), Err(StageError::BadChunk(_))), "index beyond the count");
    assert!(matches!(st.put_chunk("m1", &mine(), 1, 0, &sealed(2, bytes, 1), 0), Err(StageError::BadChunk(_))), "a last-chunk size at an inner place");
    assert!(matches!(st.put_chunk("m1", &mine(), 1, 2, &sealed(0, bytes, 1), 0), Err(StageError::BadChunk(_))), "a full size at the last place");
    assert!(matches!(st.put_chunk("m1", &mine(), 1, 0, &[], 0), Err(StageError::BadChunk(_))));
    assert_eq!(st.status("m1", &mine()).unwrap().received, 0, "nothing was kept");
    assert_eq!(st.status("m1", &mine()).unwrap().state, MoveState::Offered);
}

#[test]
fn only_the_source_and_requester_that_offered_may_send_ask_or_abort() {
    let (st, _keep) = area();
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    for stranger in [who("install-b", "agent-x"), who("install-a", "agent-y"), who("install-b", "agent-y")] {
        assert_eq!(st.put_chunk("m1", &stranger, 1, 0, &sealed(0, 100, 1), 0), Err(StageError::NotYours));
        assert_eq!(st.status("m1", &stranger), Err(StageError::NotYours));
        assert_eq!(st.read_chunk("m1", &stranger, 0), Err(StageError::NotYours));
        assert_eq!(st.mark_staged("m1", &stranger, 1), Err(StageError::NotYours));
        assert_eq!(st.begin_commit("m1", &stranger, 1), Err(StageError::NotYours));
        assert_eq!(st.abort("m1", &stranger), Err(StageError::NotYours));
    }
    assert_eq!(st.status("m1", &mine()).unwrap().state, MoveState::Offered, "nothing a stranger asked changed it");
    assert_eq!(st.status("nope", &mine()), Err(StageError::Unknown));
    assert_eq!(st.status("../x", &mine()), Err(StageError::Unknown));
}

#[test]
fn a_chunk_sent_twice_changes_nothing_and_a_different_chunk_at_the_same_index_is_refused() {
    let (st, _keep) = area();
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    let first = st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 7), 0).unwrap();
    assert_eq!(first.state, MoveState::Receiving);
    let again = st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 7), 5).unwrap();
    assert_eq!((again.received, again.state), (1, MoveState::Receiving));
    assert_eq!(st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 8), 6), Err(StageError::ChunkConflict(0)));
    assert_eq!(st.read_chunk("m1", &mine(), 0).unwrap(), sealed(0, 100, 7), "the first bytes stand");
    assert_eq!(st.put_chunk("m1", &mine(), 2, 0, &sealed(0, 100, 7), 6), Err(StageError::WrongAttempt { staged: 1 }));
}

#[test]
fn the_bitmap_survives_a_restart_and_says_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("staging");
    let bytes = CHUNK * 3;
    {
        let st = Staging::open(&root, Quotas::default()).unwrap();
        st.offer(&offer("m1", &mine(), bytes), 0).unwrap();
        let _ = st.decide("m1", &mine(), 1, true);
        st.put_chunk("m1", &mine(), 1, 2, &sealed(2, bytes, 3), 1).unwrap();
        st.put_chunk("m1", &mine(), 1, 0, &sealed(0, bytes, 1), 1).unwrap();
    }
    let st = Staging::open(&root, Quotas::default()).unwrap();
    let status = st.status("m1", &mine()).unwrap();
    assert_eq!((status.state, status.received, status.missing.clone()), (MoveState::Receiving, 2, vec![1]));
    st.put_chunk("m1", &mine(), 1, 1, &sealed(1, bytes, 2), 2).unwrap();
    assert!(st.status("m1", &mine()).unwrap().missing.is_empty());
}

#[test]
fn staged_needs_every_chunk_and_commit_starts_only_from_staged() {
    let (st, _keep) = area();
    let bytes = CHUNK + 10;
    st.offer(&offer("m1", &mine(), bytes), 0).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    assert_eq!(st.begin_commit("m1", &mine(), 1), Err(StageError::WrongState(MoveState::Offered)));
    assert_eq!(st.mark_staged("m1", &mine(), 1), Err(StageError::WrongState(MoveState::Offered)));
    st.put_chunk("m1", &mine(), 1, 0, &sealed(0, bytes, 1), 1).unwrap();
    assert_eq!(st.mark_staged("m1", &mine(), 1), Err(StageError::Incomplete { missing: 1 }));
    assert_eq!(st.begin_commit("m1", &mine(), 1), Err(StageError::WrongState(MoveState::Receiving)));
    st.put_chunk("m1", &mine(), 1, 1, &sealed(1, bytes, 2), 1).unwrap();
    st.mark_staged("m1", &mine(), 1).unwrap();
    st.begin_commit("m1", &mine(), 1).unwrap();
    // After staged, no chunk may change what was verified.
    assert_eq!(st.put_chunk("m1", &mine(), 1, 0, &sealed(0, bytes, 1), 2), Err(StageError::WrongState(MoveState::Committing)));
    st.mark_committed("m1", &mine()).unwrap();
    assert_eq!(st.status("m1", &mine()).unwrap().state, MoveState::Committed);
    assert_eq!(st.abort("m1", &mine()), Err(StageError::WrongState(MoveState::Committed)), "a registered agent is not un-staged");
}

#[test]
fn an_aborted_move_cannot_be_committed_and_its_chunks_are_gone() {
    let (st, keep) = area();
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 1), 1).unwrap();
    st.mark_staged("m1", &mine(), 1).unwrap();
    st.abort("m1", &mine()).unwrap();
    assert_eq!(st.begin_commit("m1", &mine(), 1), Err(StageError::WrongState(MoveState::Aborted)));
    assert_eq!(st.mark_committed("m1", &mine()), Err(StageError::WrongState(MoveState::Aborted)));
    assert!(!keep.path().join("staging").join("m1").join("chunks").exists());
    st.abort("m1", &mine()).unwrap();
}

#[test]
fn an_offer_with_no_chunk_expires_and_old_staging_is_removed() {
    let (st, keep) = area();
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    assert_eq!(st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 1), 11 * MIN), Err(StageError::Expired));
    assert_eq!(st.status("m1", &mine()), Err(StageError::Unknown));

    // A move that has begun is not dropped for waiting: only the 24 hours apply.
    st.offer(&offer("m2", &mine(), CHUNK * 2), 0).unwrap();
    let _ = st.decide("m2", &mine(), 1, true);
    st.put_chunk("m2", &mine(), 1, 0, &sealed(0, CHUNK * 2, 1), 1 * MIN).unwrap();
    st.sweep(2 * 60 * MIN);
    assert!(st.status("m2", &mine()).is_ok());
    st.sweep(25 * 60 * MIN);
    assert_eq!(st.status("m2", &mine()), Err(StageError::Unknown));
    assert!(!keep.path().join("staging").join("m2").exists());
}

#[test]
fn a_higher_attempt_replaces_the_earlier_one_and_an_aborted_attempt_can_be_followed() {
    let (st, keep) = area();
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 1), 1).unwrap();

    // The same or a lower attempt with other numbers is refused; so is another computer's.
    let mut changed = offer("m1", &mine(), 200);
    assert!(matches!(st.offer(&changed, 2), Err(StageError::BadOffer(_))));
    changed.attempt = 2;
    assert_eq!(st.offer(&Offer { counterpart: who("install-b", "agent-x"), ..changed.clone() }, 2), Err(StageError::NotYours));

    // Attempt 2: the earlier attempt's chunks are gone and the bitmap starts empty.
    st.offer(&changed, 2).unwrap();
    let _ = st.decide("m1", &mine(), 2, true);
    let status = st.status("m1", &mine()).unwrap();
    assert_eq!((status.attempt, status.state, status.received, status.missing.len()), (2, MoveState::Offered, 0, 1));
    assert_eq!(st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 200, 1), 3), Err(StageError::WrongAttempt { staged: 2 }));
    st.put_chunk("m1", &mine(), 2, 0, &sealed(0, 200, 9), 3).unwrap();

    // An aborted attempt does not burn the move id.
    st.abort("m1", &mine()).unwrap();
    let third = Offer { attempt: 3, ..changed };
    st.offer(&third, 4).unwrap();
    let _ = st.decide("m1", &mine(), 3, true);
    assert_eq!(st.status("m1", &mine()).unwrap().attempt, 3);
    assert!(keep.path().join("staging").join("m1").join("chunks").is_dir());

    // A registered move is final.
    st.put_chunk("m1", &mine(), 3, 0, &sealed(0, 200, 1), 5).unwrap();
    st.mark_staged("m1", &mine(), 3).unwrap();
    st.begin_commit("m1", &mine(), 3).unwrap();
    st.mark_committed("m1", &mine()).unwrap();
    assert!(matches!(st.offer(&Offer { attempt: 4, ..third }, 6), Err(StageError::BadOffer(_))));
}

#[test]
fn an_ended_move_reports_nothing_missing() {
    let (st, _keep) = area();
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 1), 1).unwrap();
    st.mark_staged("m1", &mine(), 1).unwrap();
    st.begin_commit("m1", &mine(), 1).unwrap();
    st.mark_committed("m1", &mine()).unwrap();
    let done = st.status("m1", &mine()).unwrap();
    assert_eq!((done.state, done.received, done.missing.len()), (MoveState::Committed, 1, 0));

    st.offer(&offer("m2", &mine(), 100), 2).unwrap();
    let _ = st.decide("m2", &mine(), 1, true);
    st.abort("m2", &mine()).unwrap();
    let ended = st.status("m2", &mine()).unwrap();
    assert_eq!((ended.state, ended.received, ended.missing.len()), (MoveState::Aborted, 0, 0), "an aborted move is not asking for its chunks");
}

#[test]
fn a_move_being_committed_is_reserved_until_the_commit_ends() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("staging");
    let st = Staging::open(&root, Quotas::default()).unwrap();
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 1), 1).unwrap();
    st.mark_staged("m1", &mine(), 1).unwrap();
    st.begin_commit("m1", &mine(), 1).unwrap();

    // While the agent is being registered, nothing aborts or replaces the move.
    assert_eq!(st.abort("m1", &mine()), Err(StageError::WrongState(MoveState::Committing)));
    assert!(matches!(st.offer(&Offer { attempt: 2, ..offer("m1", &mine(), 100) }, 2), Err(StageError::BadOffer(_))));
    assert_eq!(st.mark_staged("m1", &mine(), 1), Err(StageError::WrongState(MoveState::Committing)));

    // A restart in between leaves it reserved, and the commit can be begun again.
    drop(st);
    let st = Staging::open(&root, Quotas::default()).unwrap();
    assert_eq!(st.status("m1", &mine()).unwrap().state, MoveState::Committing);
    st.begin_commit("m1", &mine(), 1).unwrap();

    // A registration that failed puts it back to staged, where it may be committed again or aborted.
    st.end_commit_failed("m1", &mine()).unwrap();
    assert_eq!(st.status("m1", &mine()).unwrap().state, MoveState::Staged);
    st.begin_commit("m1", &mine(), 1).unwrap();
    st.mark_committed("m1", &mine()).unwrap();
    drop(st);
    let st = Staging::open(&root, Quotas::default()).unwrap();
    assert_eq!(st.status("m1", &mine()).unwrap().state, MoveState::Committed, "the record says so after a restart");
}

#[test]
fn a_verifier_that_read_one_attempt_cannot_vouch_for_the_next() {
    let (st, _keep) = area();
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    let _ = st.decide("m1", &mine(), 1, true);
    st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 1), 1).unwrap();
    // The verifier read attempt 1; meanwhile attempt 2 replaced it and received all of its chunks.
    st.offer(&Offer { attempt: 2, ..offer("m1", &mine(), 100) }, 2).unwrap();
    let _ = st.decide("m1", &mine(), 2, true);
    st.put_chunk("m1", &mine(), 2, 0, &sealed(0, 100, 9), 3).unwrap();
    assert_eq!(st.mark_staged("m1", &mine(), 1), Err(StageError::WrongAttempt { staged: 2 }));
    assert_eq!(st.status("m1", &mine()).unwrap().state, MoveState::Receiving, "attempt 2 is not marked verified");
    st.mark_staged("m1", &mine(), 2).unwrap();
    assert_eq!(st.begin_commit("m1", &mine(), 1), Err(StageError::WrongAttempt { staged: 2 }));
}

#[test]
fn no_chunk_is_taken_until_the_person_has_allowed_the_move_and_a_refusal_ends_it() {
    let (st, _keep) = area();
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    assert_eq!(st.status("m1", &mine()).unwrap().consent, Consent::Pending);
    assert_eq!(st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 1), 1), Err(StageError::NotAllowed(Consent::Pending)));
    assert_eq!(st.status("m1", &mine()).unwrap().received, 0, "nothing was kept");
    // Nobody but the offering pair decides for it.
    assert_eq!(st.decide("m1", &who("install-b", "agent-x"), 1, true), Err(StageError::NotYours));
    st.decide("m1", &mine(), 1, true).unwrap();
    st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 1), 1).unwrap();
    // A decision is made once.
    assert!(st.decide("m1", &mine(), 1, false).is_err());

    st.offer(&offer("m2", &who("install-b", "r"), 100), 2).unwrap();
    st.decide("m2", &who("install-b", "r"), 1, false).unwrap();
    let refused = st.status("m2", &who("install-b", "r")).unwrap();
    assert_eq!((refused.consent, refused.state), (Consent::Refused, MoveState::Aborted));
    assert_eq!(st.put_chunk("m2", &who("install-b", "r"), 1, 0, &sealed(0, 100, 1), 3), Err(StageError::WrongState(MoveState::Aborted)), "a refused move is over");
    // A higher attempt is a new offer and is asked about again.
    st.offer(&Offer { attempt: 2, ..offer("m1", &mine(), 100) }, 4).unwrap();
    assert_eq!(st.status("m1", &mine()).unwrap().consent, Consent::Pending);
}

#[test]
fn an_answer_to_an_earlier_attempt_does_not_decide_the_one_that_replaced_it() {
    let (st, _keep) = area();
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    // The person is shown attempt 1; before they answer, attempt 2 (another summary) replaces it.
    st.offer(&Offer { attempt: 2, ..offer("m1", &mine(), 100) }, 1).unwrap();
    assert_eq!(st.decide("m1", &mine(), 1, true), Err(StageError::WrongAttempt { staged: 2 }));
    assert_eq!(st.decide("m1", &mine(), 1, false), Err(StageError::WrongAttempt { staged: 2 }), "a refusal of the old one does not end the new one either");
    assert_eq!(st.status("m1", &mine()).unwrap().consent, Consent::Pending);
    st.decide("m1", &mine(), 2, true).unwrap();
}

#[test]
fn the_summary_the_offer_came_with_is_kept_for_the_move_and_a_move_being_committed_is_not_swept() {
    let (st, _keep) = area();
    let mut o = offer("m1", &mine(), 100);
    o.summary = "{\"agent\":\"Worker\"}".to_string();
    st.offer(&o, 0).unwrap();
    assert_eq!(st.summary_of("m1", &mine()).unwrap(), "{\"agent\":\"Worker\"}");
    assert_eq!(st.summary_of("m1", &who("install-b", "x")), Err(StageError::NotYours));

    st.decide("m1", &mine(), 1, true).unwrap();
    st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 1), 1).unwrap();
    st.mark_staged("m1", &mine(), 1).unwrap();
    st.begin_commit("m1", &mine(), 1).unwrap();
    // Past the 24 hours, an offer's sweep leaves a move whose agent is being registered where it is.
    st.offer(&offer("m9", &who("install-z", "r"), 10), 30 * 60 * MIN).unwrap();
    assert_eq!(st.status("m1", &mine()).unwrap().state, MoveState::Committing);
    st.mark_committed("m1", &mine()).unwrap();
}

#[test]
fn what_the_person_was_shown_about_the_route_is_kept_with_the_move() {
    let (st, _keep) = area();
    let mut shown = offer("m-shown", &mine(), 100);
    shown.route_shown = "It runs claude on a model through a route, billed to a key.".to_string();
    st.offer(&shown, 1).unwrap();
    assert_eq!(st.route_shown_of("m-shown", &mine()).unwrap(), shown.route_shown);
    let other = who("install-b", "agent-y");
    st.offer(&offer("m-none", &other, 100), 1).unwrap();
    assert_eq!(st.route_shown_of("m-none", &other).unwrap(), "");
}

/// The source may not have heard that the agent was registered, and may ask again only days later: a computer was off, or
/// nobody looked. The answer is still here then.
#[test]
fn a_move_that_was_registered_is_still_known_when_the_source_asks_weeks_later() {
    let (st, keep) = area();
    let day = 24 * 60 * MIN;
    st.offer(&offer("m1", &mine(), 100), 0).unwrap();
    st.decide("m1", &mine(), 1, true).unwrap();
    st.put_chunk("m1", &mine(), 1, 0, &sealed(0, 100, 1), 1).unwrap();
    st.mark_staged("m1", &mine(), 1).unwrap();
    st.begin_commit("m1", &mine(), 1).unwrap();
    st.mark_committed("m1", &mine()).unwrap();
    // One that ended without the agent arriving has nothing to answer later.
    st.offer(&offer("m2", &mine(), 100), 0).unwrap();
    st.abort("m2", &mine()).unwrap();

    st.sweep(30 * day);
    assert_eq!(st.status("m1", &mine()).map(|s| s.state), Ok(MoveState::Committed));
    assert!(!keep.path().join("staging").join("m1").join("chunks").exists(), "only its record is kept");
    assert_eq!(st.status("m2", &mine()), Err(StageError::Unknown));
    // It holds no place: another move from the same computer is taken.
    st.offer(&offer("m3", &mine(), 100), 30 * day).unwrap();

    st.sweep(91 * day);
    assert_eq!(st.status("m1", &mine()), Err(StageError::Unknown), "not for ever");
}

/// The source stops the agent before it knows how large its archive is, so every archive it can write is one that may be
/// offered here; whether the disk has room for it is asked apart from this.
#[test]
fn the_largest_archive_a_computer_can_write_may_be_offered() {
    let largest = crate::backend::agent_archive::Limits::default().max_total_bytes;
    let (st, _keep) = area();
    assert_eq!(st.offer(&offer("m1", &mine(), largest), 0), Ok(()));
    assert!(matches!(st.offer(&offer("m2", &who("install-b", "r"), largest * 2), 0), Err(StageError::Busy(_))));
}
