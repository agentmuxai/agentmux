use super::*;

const MARK: u32 = 11;
const PROBE: u32 = 22;

fn key(vk: u16, down: bool) -> Input {
    Input::Key { vk, down, extra: 0 }
}

fn agent_key(vk: u16, down: bool) -> Input {
    Input::Key { vk, down, extra: MARK as usize }
}

/// A takeover past its countdown, blocking from 3000.
fn active() -> Blocker {
    let mut b = Blocker::new(MARK, PROBE, 60_000, 0);
    assert_eq!(b.tick(3_000, false), Some(Step::Block));
    b
}

#[test]
fn the_persons_input_is_dropped_and_the_agents_passes() {
    let mut b = active();
    for input in [
        key(0x41, true),
        key(0x41, false),
        key(0x11, true),
        key(0x58, true), // Ctrl+X is an ordinary key
        Input::Button { button: 0, down: true, extra: 0 },
        Input::Motion { extra: 0 },
        Input::Motion { extra: 999 }, // another program's injected input
    ] {
        assert_eq!(b.on(input, 3_100), (Verdict::Swallow, None), "{input:?}");
    }
    assert_eq!(b.on(agent_key(0x41, true), 3_100), (Verdict::Pass, None));
    assert_eq!(b.on(Input::Motion { extra: MARK as usize }, 3_100), (Verdict::Pass, None));
}

#[test]
fn esc_stops_the_agent_at_the_press_and_hands_back_at_the_release() {
    let mut b = active();
    assert_eq!(b.on(key(VK_ESCAPE, true), 4_000), (Verdict::Swallow, Some(Step::Ending(EndReason::Esc))));
    assert!(b.blocking(), "input stays blocked until the key is up");
    assert_eq!(b.on(agent_key(0x41, true), 4_010), (Verdict::Swallow, None));
    assert_eq!(b.on(key(VK_ESCAPE, true), 4_020), (Verdict::Swallow, None), "auto-repeat");
    assert_eq!(b.on(key(VK_ESCAPE, false), 4_100), (Verdict::Swallow, Some(Step::Finished(EndReason::Esc))));
    assert!(b.done() && !b.blocking());
    assert_eq!(b.on(key(0x41, true), 4_200), (Verdict::Pass, None));
    assert_eq!(b.on(agent_key(0x41, true), 4_200), (Verdict::Swallow, None), "the agent's leftovers reach nothing");
}

#[test]
fn esc_held_down_hands_back_after_two_seconds() {
    let mut b = active();
    b.on(key(VK_ESCAPE, true), 4_000);
    assert_eq!(b.tick(5_999, true), None);
    assert_eq!(b.tick(6_000, true), Some(Step::Finished(EndReason::Esc)));
}

#[test]
fn the_agents_own_esc_goes_to_the_app_and_ends_nothing() {
    let mut b = active();
    assert_eq!(b.on(agent_key(VK_ESCAPE, true), 3_100), (Verdict::Pass, None));
    assert_eq!(b.on(agent_key(VK_ESCAPE, false), 3_100), (Verdict::Pass, None));
    assert!(b.blocking() && !b.done());
}

#[test]
fn esc_during_the_countdown_cancels_and_other_keys_pass() {
    let mut b = Blocker::new(MARK, PROBE, 60_000, 0);
    assert_eq!(b.countdown(100), Some(3));
    assert_eq!(b.on(key(0x41, true), 100), (Verdict::Pass, None));
    assert_eq!(b.on(agent_key(0x41, true), 100), (Verdict::Swallow, None), "the agent may not act yet");
    assert_eq!(b.on(key(VK_ESCAPE, true), 500), (Verdict::Swallow, Some(Step::Ending(EndReason::Esc))));
    assert_eq!(b.on(key(VK_ESCAPE, false), 600), (Verdict::Swallow, Some(Step::Finished(EndReason::Esc))));
    assert_eq!(b.tick(3_000, false), None, "it never blocks after a cancel");
}

#[test]
fn control_starts_only_once_nothing_is_held() {
    let mut b = Blocker::new(MARK, PROBE, 60_000, 0);
    assert_eq!(b.tick(3_000, true), None);
    assert!(!b.blocking());
    assert_eq!(b.tick(3_500, false), Some(Step::Block));

    let mut held = Blocker::new(MARK, PROBE, 60_000, 0);
    assert_eq!(held.tick(3_000, true), None);
    assert_eq!(held.tick(5_000, true), Some(Step::Finished(EndReason::KeysHeld)));
}

#[test]
fn a_key_pressed_before_the_block_can_be_released() {
    let mut b = Blocker::new(MARK, PROBE, 60_000, 0);
    b.on(key(0x10, true), 100);
    assert_eq!(b.tick(3_000, false), Some(Step::Block));
    assert_eq!(b.on(key(0x10, false), 3_100), (Verdict::Pass, None), "or it would stick");
    assert_eq!(b.on(key(0x10, false), 3_200), (Verdict::Swallow, None), "only once");
}

#[test]
fn the_time_limit_ends_it() {
    let mut b = active();
    assert_eq!(b.tick(62_999, false), None);
    assert_eq!(b.tick(63_000, false), Some(Step::Finished(EndReason::TimeUp)));
}

#[test]
fn every_outside_end_reports_once_and_names_the_keys_the_agent_holds() {
    let mut b = active();
    b.on(agent_key(0x10, true), 3_100);
    b.on(Input::Button { button: 0, down: true, extra: MARK as usize }, 3_100);
    b.on(agent_key(0x41, true), 3_100);
    b.on(agent_key(0x41, false), 3_100);
    assert_eq!(b.end(EndReason::Locked), Some(Step::Finished(EndReason::Locked)));
    assert_eq!(b.agent_held(), vec![Held::Key(0x10), Held::Button(0)]);
    assert_eq!(b.end(EndReason::Sleep), None);

    let mut esc_first = active();
    esc_first.on(key(VK_ESCAPE, true), 4_000);
    assert_eq!(esc_first.end(EndReason::TurnEnded), Some(Step::Finished(EndReason::Esc)));
}

#[test]
fn a_self_check_event_is_counted_and_never_reaches_an_app() {
    let mut b = active();
    let probe = Input::Key { vk: 0xE8, down: false, extra: PROBE as usize };
    assert_eq!(b.on(probe, 3_100), (Verdict::Swallow, None));
    assert_eq!(b.probes_seen(), 1);
    b.end(EndReason::GivenBack);
    assert_eq!(b.on(probe, 3_200), (Verdict::Swallow, None));
}
