use super::*;
use crate::backend::jekt_receipts::Kept;
use jekt_core::receipt::State;

const T0: i64 = 1_790_000_000;

fn sent(msg: &str, resend: bool) {
    jekt_receipts::record(msg, "hash-1", "beeb", "parlo", None, T0);
    jekt_receipts::put_in_outbox(msg, T0 + 86_400, resend, 0);
}

fn row(msg: &str) -> Row {
    Row {
        state: jekt_receipts::to_keep(msg).expect("sent"),
        request: "{}".into(),
        caller_uid: "uid".into(),
        pin_expires: Some(T0 + 86_400),
        pin_reply_by: None,
        pin_quote: None,
        pin_seq: None,
        pin_chain: None,
        pin_action: None,
        told: false,
        tell: None,
    }
}

#[test]
fn chance_is_the_same_each_time_it_is_asked_and_within_a_fifth() {
    assert_eq!(jitter("msg-chance-0001", 3), jitter("msg-chance-0001", 3));
    for n in 1..30 {
        assert!((0..=200).contains(&jitter("msg-chance-0001", n)));
    }
    let spread: std::collections::HashSet<_> = (0..40).map(|i| jitter(&format!("msg-chance-{i:04}"), 1)).collect();
    assert!(spread.len() > 10, "senders do not resend in step");
}

#[test]
fn a_message_is_sent_again_when_its_delay_has_passed_and_not_before() {
    sent("msg-step-0001", true);
    let at = reliable::next_attempt_at(&jekt_receipts::schedule_of("msg-step-0001").unwrap(), jitter("msg-step-0001", 1)).unwrap();
    assert!((T0 + 5..=T0 + 6).contains(&at), "the first delay is 5 seconds and up to a fifth more");
    assert_eq!(step("msg-step-0001", T0 + 1), Step::Wait);
    assert_eq!(step("msg-step-0001", at - 1), Step::Wait);
    assert_eq!(step("msg-step-0001", at), Step::Send);
}

#[test]
fn a_message_to_a_peer_that_takes_no_copies_is_not_sent_again_and_ends_at_expires() {
    sent("msg-step-0002", false);
    assert_eq!(step("msg-step-0002", T0 + 3_600), Step::Wait);
    assert_eq!(step("msg-step-0002", T0 + 86_400), Step::End("gave up"));
}

#[test]
fn accepted_stops_the_sending_and_expires_ends_it_as_expired() {
    sent("msg-step-0003", true);
    let mut state = jekt_receipts::to_keep("msg-step-0003").unwrap();
    state.kept = Some(Kept { state: State::Accepted, reason: None, at: T0 + 10, probably: false });
    jekt_receipts::restore(state);
    assert_eq!(step("msg-step-0003", T0 + 600), Step::Wait);
    assert_eq!(step("msg-step-0003", T0 + 86_400), Step::End("expired"));
}

#[test]
fn a_terminal_receipt_ends_it_and_what_never_was_sent_is_done() {
    sent("msg-step-0004", true);
    let mut state = jekt_receipts::to_keep("msg-step-0004").unwrap();
    state.kept = Some(Kept { state: State::Delivered, reason: None, at: T0 + 10, probably: false });
    jekt_receipts::restore(state);
    assert_eq!(step("msg-step-0004", T0 + 600), Step::Done);
    assert_eq!(step("msg-never-sent-1", T0), Step::Done);
}

#[test]
fn twenty_four_attempts_without_an_answer_give_up_after_the_last_delay() {
    sent("msg-step-0005", true);
    let mut state = jekt_receipts::to_keep("msg-step-0005").unwrap();
    (state.attempts, state.last_at) = (24, T0 + 1_000);
    jekt_receipts::restore(state);
    assert_eq!(step("msg-step-0005", T0 + 2_799), Step::Wait);
    assert_eq!(step("msg-step-0005", T0 + 2_800), Step::End("gave up"));
}

#[test]
fn a_message_whose_peer_is_not_found_is_not_due_until_it_is_looked_for_again() {
    let store = Store::open_in_memory().unwrap();
    sent("msg-away-0001", true);
    let row = row("msg-away-0001");
    assert!(keep_in(&store, &row, T0));
    assert_eq!(store.jekt_outbox_due(T0 + 6, 10).unwrap().len(), 1);
    assert!(postponed_in(&store, &row, T0 + 36, T0 + 6));
    assert!(store.jekt_outbox_due(T0 + 35, 10).unwrap().is_empty(), "it no longer fills the pass while it waits");
    assert_eq!(store.jekt_outbox_due(T0 + 36, 10).unwrap().len(), 1);
    assert_eq!(serde_json::from_str::<Row>(&store.jekt_outbox_get("msg-away-0001").unwrap().unwrap()).unwrap().state.attempts, row.state.attempts, "no attempt is counted");
}

#[test]
fn a_row_the_ledger_has_forgotten_is_ended_and_one_it_knows_is_kept_as_it_says() {
    let store = Store::open_in_memory().unwrap();
    sent("msg-forgot-0001", true);
    let forgotten = with_ledger(row("msg-forgot-0001"), None);
    assert!(forgotten.told);
    assert!(keep_in(&store, &forgotten, T0 + 1));
    assert!(store.jekt_outbox_due(T0 + 9_999, 10).unwrap().is_empty(), "it is not looked at again");
    let known = with_ledger(row("msg-forgot-0001"), jekt_receipts::to_keep("msg-forgot-0001"));
    assert!(!known.told);
}

#[test]
fn a_row_is_kept_due_at_its_next_attempt_and_comes_back_as_it_was() {
    let store = Store::open_in_memory().unwrap();
    sent("msg-keep-0001", true);
    let row = row("msg-keep-0001");
    assert!(keep_in(&store, &row, T0));
    let json = store.jekt_outbox_get("msg-keep-0001").unwrap().unwrap();
    assert_eq!(serde_json::from_str::<Row>(&json).unwrap(), row);
    assert!(store.jekt_outbox_due(T0 + 4, 10).unwrap().is_empty());
    assert_eq!(store.jekt_outbox_due(T0 + 6, 10).unwrap().len(), 1);
    let mut told = row;
    told.told = true;
    assert!(keep_in(&store, &told, T0 + 7));
    assert!(store.jekt_outbox_due(T0 + 9_999, 10).unwrap().is_empty(), "a message that was told is ended");
}

#[test]
fn a_full_outbox_still_takes_a_message_that_already_has_its_entry() {
    let store = Store::open_in_memory().unwrap();
    assert!(room_for(Some(&store), "msg-new-0001"), "room to spare");
    for i in 0..MAX_LIVE {
        store.jekt_outbox_put(&format!("msg-fill-{i}"), Some(T0), None, "{}", T0).unwrap();
    }
    assert!(!room_for(Some(&store), "msg-new-0001"), "full, and no entry yet: refused");
    assert!(room_for(Some(&store), "msg-fill-0"), "tried on another candidate: the entry it already has is reused");
    assert!(room_for(None, "msg-new-0001"), "no store attached: nothing is kept, so nothing refuses");
    // The same row ended (kept for asking, no longer live): it no longer counts as an entry the message already has, and
    // ending it frees its slot, which a new message takes. With the outbox full again, the ended row's message is refused
    // while a still-live row's message keeps its entry.
    store.jekt_outbox_put("msg-fill-0", None, Some(T0 + 1), "{}", T0 + 1).unwrap();
    assert!(room_for(Some(&store), "msg-new-0001"), "the ended row's slot is free again");
    store.jekt_outbox_put("msg-new-0001", Some(T0), None, "{}", T0 + 2).unwrap();
    assert!(!room_for(Some(&store), "msg-fill-0"), "an ended row is not a live entry to reuse");
    assert!(room_for(Some(&store), "msg-new-0001"), "the new live entry is reused");
}

#[test]
fn a_row_whose_sender_is_still_to_be_told_stays_due_after_its_verdict() {
    let store = Store::open_in_memory().unwrap();
    sent("msg-owed-0001", true);
    let kept = row("msg-owed-0001");
    assert!(keep_in(&store, &kept, T0));
    assert!(jekt_receipts::refused_here("msg-owed-0001", Some("not_paired"), T0 + 1));
    assert!(owed_in(&store, kept, "refused", T0 + 1));
    assert!(store.jekt_outbox_due(T0 + 1 + TELL_AGAIN_SECS - 1, 10).unwrap().is_empty());
    let due = store.jekt_outbox_due(T0 + 1 + TELL_AGAIN_SECS, 10).unwrap();
    let back: Row = serde_json::from_str(&due[0]).unwrap();
    assert_eq!((back.tell.as_deref(), back.told), (Some("refused"), false));
}

#[test]
fn a_message_still_in_the_outbox_is_sent_again_after_a_restart() {
    sent("msg-before-0001", true);
    let mut row = row("msg-before-0001");
    // As a new process finds it: in the store, and not in the ledger.
    row.state.msg = "msg-after-restart-0001".into();
    let store = Store::open_in_memory().unwrap();
    store.jekt_outbox_put("msg-after-restart-0001", Some(T0 + 6), None, &serde_json::to_string(&row).unwrap(), T0).unwrap();
    assert_eq!(step("msg-after-restart-0001", T0 + 60), Step::Done, "unknown until restored");
    restore_all(&store);
    assert_eq!(step("msg-after-restart-0001", T0 + 60), Step::Send);
}
