use super::flow::{Flow, FlowAction};
use super::ids::PaneId;

const P: PaneId = PaneId(0);
const Q: PaneId = PaneId(1);

fn flow() -> Flow {
    Flow::new(100, 25)
}

#[test]
fn output_below_the_high_mark_never_pauses() {
    let mut f = flow();
    assert_eq!(f.delivered(P, 60), None);
    assert_eq!(
        f.delivered(P, 40),
        None,
        "exactly at the mark is not above it"
    );
    assert!(!f.is_paused(P));
}

#[test]
fn a_pane_is_paused_once_above_the_high_mark_and_only_once() {
    let mut f = flow();
    assert_eq!(f.delivered(P, 101), Some(FlowAction::Pause(P)));
    assert_eq!(f.delivered(P, 500), None, "already paused");
    assert!(f.is_paused(P));
}

#[test]
fn a_paused_pane_continues_at_the_low_mark_not_before() {
    let mut f = flow();
    f.delivered(P, 200);
    assert_eq!(f.taken(P, 100), None, "100 still waiting");
    assert_eq!(f.taken(P, 74), None, "26 still waiting, above the low mark");
    assert_eq!(
        f.taken(P, 1),
        Some(FlowAction::Continue(P)),
        "25 waiting: at the low mark"
    );
    assert!(!f.is_paused(P));
    assert_eq!(
        f.taken(P, 25),
        None,
        "a pane that flows is not continued again"
    );
}

#[test]
fn between_the_marks_a_pane_does_not_flap() {
    let mut f = flow();
    f.delivered(P, 101);
    f.taken(P, 90); // 11 waiting: continued
    assert_eq!(
        f.delivered(P, 80),
        None,
        "91 waiting is under the high mark"
    );
    assert_eq!(f.delivered(P, 10), Some(FlowAction::Pause(P)));
}

#[test]
fn panes_are_counted_apart() {
    let mut f = flow();
    assert_eq!(f.delivered(P, 150), Some(FlowAction::Pause(P)));
    assert_eq!(f.delivered(Q, 50), None);
    assert!(!f.is_paused(Q));
    assert_eq!(f.waiting(Q), 50);
}

#[test]
fn taking_more_than_was_delivered_does_not_underflow() {
    let mut f = flow();
    f.delivered(P, 10);
    assert_eq!(f.taken(P, 1_000), None);
    assert_eq!(f.waiting(P), 0);
    assert_eq!(f.taken(Q, 5), None, "a pane never seen");
}

#[test]
fn a_pause_from_tmux_is_continued_at_once_when_little_waits() {
    let mut f = flow();
    f.delivered(P, 10);
    assert_eq!(f.held_by_tmux(P), Some(FlowAction::Continue(P)));
    assert!(!f.is_paused(P));
}

#[test]
fn a_pause_from_tmux_waits_for_the_consumer_to_catch_up() {
    let mut f = flow();
    f.delivered(P, 90);
    assert_eq!(f.held_by_tmux(P), None);
    assert!(f.is_paused(P));
    assert_eq!(f.taken(P, 64), None, "26 waiting");
    assert_eq!(f.taken(P, 1), Some(FlowAction::Continue(P)));
}

#[test]
fn a_pause_for_a_pane_not_seen_before_is_continued() {
    let mut f = flow();
    assert_eq!(f.held_by_tmux(Q), Some(FlowAction::Continue(Q)));
}

#[test]
fn tmux_saying_continue_clears_the_hold() {
    let mut f = flow();
    f.delivered(P, 200);
    f.released_by_tmux(P);
    assert!(!f.is_paused(P));
    assert_eq!(
        f.taken(P, 190),
        None,
        "nothing is held, so nothing to continue"
    );
}

#[test]
fn forgetting_and_resetting_drop_the_counts() {
    let mut f = flow();
    f.delivered(P, 200);
    f.delivered(Q, 200);
    f.forget(P);
    assert_eq!(f.waiting(P), 0);
    assert!(!f.is_paused(P));
    assert!(f.is_paused(Q));
    f.reset();
    assert_eq!(f.waiting(Q), 0);
    assert!(!f.is_paused(Q));
}

#[test]
fn the_low_mark_never_exceeds_the_high_mark() {
    let mut f = Flow::new(10, 50);
    assert_eq!(f.delivered(P, 11), Some(FlowAction::Pause(P)));
    assert_eq!(
        f.taken(P, 1),
        Some(FlowAction::Continue(P)),
        "low is clamped to 10"
    );
}
