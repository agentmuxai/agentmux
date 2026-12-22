use super::*;

fn conversation(thread: Option<&str>) -> Conversation {
    Conversation { from_agent: "beeb".into(), from_instance: "inst-a".into(), to_agent: "parlo".into(), thread: thread.map(str::to_string) }
}

const T0: i64 = 1_790_000_000;

#[test]
fn messages_in_order_each_go_at_once_with_in_order() {
    let (mut book, c) = (Book::default(), conversation(None));
    for seq in 1..=3 {
        assert!(book.arrive(&c, seq, T0, 10));
        assert_eq!(book.poll(&c, seq, T0), Poll::Go(Order::InOrder));
        book.finish(&c, seq);
    }
}

#[test]
fn a_message_that_came_early_waits_for_the_one_before_it_and_goes_after_it() {
    let (mut book, c) = (Book::default(), conversation(None));
    assert!(book.arrive(&c, 1, T0, 10));
    assert_eq!(book.poll(&c, 1, T0), Poll::Go(Order::InOrder));
    book.finish(&c, 1);
    assert!(book.arrive(&c, 3, T0 + 1, 10));
    assert_eq!(book.poll(&c, 3, T0 + 1), Poll::Waiting);
    assert!(book.arrive(&c, 2, T0 + 2, 10));
    assert_eq!(book.poll(&c, 2, T0 + 2), Poll::Go(Order::InOrder));
    assert_eq!(book.poll(&c, 3, T0 + 2), Poll::Queued, "3 is released with 2 but goes after it is delivered");
    book.finish(&c, 2);
    assert_eq!(book.poll(&c, 3, T0 + 2), Poll::Go(Order::InOrder));
}

#[test]
fn a_gap_that_does_not_close_ends_with_the_wait_and_the_missing_message_is_late() {
    let (mut book, c) = (Book::default(), conversation(None));
    assert!(book.arrive(&c, 1, T0, 10));
    book.finish(&c, 1);
    assert!(book.arrive(&c, 3, T0 + 1, 10));
    assert_eq!(book.poll(&c, 3, T0 + 10), Poll::Waiting, "the wait is not over");
    assert_eq!(book.poll(&c, 3, T0 + 11), Poll::Go(Order::AfterGap(1)));
    book.finish(&c, 3);
    assert!(book.arrive(&c, 2, T0 + 12, 10));
    assert_eq!(book.poll(&c, 2, T0 + 12), Poll::Go(Order::Late));
    book.finish(&c, 2);
    assert!(book.arrive(&c, 4, T0 + 13, 10));
    assert_eq!(book.poll(&c, 4, T0 + 13), Poll::Go(Order::InOrder), "the late one did not move the number expected");
}

#[test]
fn a_message_dropped_while_it_waits_leaves_its_place_and_blocks_nobody() {
    let (mut book, c) = (Book::default(), conversation(None));
    assert!(book.arrive(&c, 1, T0, 10));
    book.finish(&c, 1);
    assert!(book.arrive(&c, 3, T0 + 1, 10));
    assert!(book.arrive(&c, 4, T0 + 1, 10));
    book.finish(&c, 3); // its connection went away
    assert_eq!(book.poll(&c, 4, T0 + 12), Poll::Go(Order::AfterGap(2)), "4 goes when its wait ends, with 2 and 3 missing as far as this machine knows");
    assert_eq!(book.poll(&c, 3, T0 + 12), Poll::Waiting, "3 holds no place");
}

#[test]
fn a_full_book_takes_no_new_conversation_and_drops_one_only_when_it_has_been_idle() {
    let mut book = Book::with_limit(2);
    let (a, b, c) = (conversation(Some("one")), conversation(Some("two")), conversation(Some("three")));
    assert!(book.arrive(&a, 1, T0, 10));
    assert!(book.arrive(&b, 1, T0, 10));
    assert!(!book.arrive(&c, 1, T0 + 10, 10), "both are recent: a third has no room");
    assert!(book.arrive(&a, 2, T0 + 10, 10), "one it has is still taken");
    book.finish(&a, 1);
    book.finish(&a, 2);
    book.finish(&b, 1);
    assert!(book.arrive(&c, 1, T0 + IDLE_DROP_SECS + 11, 10), "an idle one makes room");
}

#[test]
fn a_message_is_past_its_signed_expiry_from_the_second_it_names() {
    assert!(!expired(None, T0));
    assert!(!expired(Some(T0 + 1), T0));
    assert!(expired(Some(T0), T0));
    assert!(expired(Some(T0 - 5), T0));
}

#[test]
fn conversations_do_not_wait_for_each_other_and_a_full_one_takes_no_more() {
    let mut book = Book::default();
    let (a, b) = (conversation(Some("one")), conversation(Some("two")));
    assert!(book.arrive(&a, 1, T0, 10));
    assert!(book.arrive(&b, 5, T0, 10));
    assert_eq!(book.poll(&b, 5, T0), Poll::Go(Order::InOrder), "the first number seen is the first");
    let full = conversation(Some("full"));
    assert!(book.arrive(&full, 1, T0, 10));
    book.finish(&full, 1);
    for seq in 3..3 + MAX_WAITING as u64 {
        assert!(book.arrive(&full, seq, T0, 10));
    }
    assert!(!book.arrive(&full, 900, T0, 10), "no more than the most may wait");
}
