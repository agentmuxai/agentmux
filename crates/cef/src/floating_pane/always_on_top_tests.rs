// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The always-on-top (keep-above) floaters' tests, moved out of floating_pane.rs, which had reached the 1500-line limit.

use super::{
    keep_above_hwnds, keep_above_should_be_topmost, modal_change, restack_order, unregister_keep_above_floaters,
    z_action, ModalChange, ZAction, ZEvent, KEEP_ABOVE_FLOATERS,
};
use std::collections::HashSet;

#[test]
fn tacking_while_active_goes_topmost() {
    assert_eq!(z_action(ZEvent::TackToggled, true, true, false), ZAction::MakeTopmost);
}

#[test]
fn untacking_always_leaves_the_topmost_band() {
    for active in [true, false] {
        for dialog in [true, false] {
            assert_eq!(z_action(ZEvent::TackToggled, false, active, dialog), ZAction::DropToNormal);
        }
    }
}

#[test]
fn tacking_while_inactive_or_under_a_dialog_waits() {
    assert_eq!(z_action(ZEvent::TackToggled, true, false, false), ZAction::None);
    assert_eq!(z_action(ZEvent::TackToggled, true, true, true), ZAction::None);
}

#[test]
fn app_switches_move_only_tacked_floaters() {
    assert_eq!(z_action(ZEvent::AppActivated, true, true, false), ZAction::MakeTopmost);
    assert_eq!(z_action(ZEvent::AppDeactivated, true, false, false), ZAction::DropBelowForeground);
    assert_eq!(z_action(ZEvent::AppActivated, false, true, false), ZAction::None);
    assert_eq!(z_action(ZEvent::AppDeactivated, false, false, false), ZAction::None);
}

#[test]
fn reactivating_during_a_dialog_stays_down() {
    assert_eq!(z_action(ZEvent::AppActivated, true, true, true), ZAction::None);
}

#[test]
fn dialogs_step_tacked_floaters_down_and_back() {
    assert_eq!(z_action(ZEvent::DialogOpened, true, true, true), ZAction::DropToNormal);
    assert_eq!(z_action(ZEvent::DialogClosed, true, true, false), ZAction::MakeTopmost);
    // Dialog closed while another app is active: stay down until we're active.
    assert_eq!(z_action(ZEvent::DialogClosed, true, false, false), ZAction::None);
    assert_eq!(z_action(ZEvent::DialogOpened, false, true, true), ZAction::None);
}

#[test]
fn a_modal_steps_tacked_floaters_down_under_its_window_and_back() {
    let window = 77;
    assert_eq!(z_action(ZEvent::ModalOpened(window), true, true, true), ZAction::DropBelow(window));
    // An untacked floater is never moved, and a modal opened while another app is active waits (they are down).
    assert_eq!(z_action(ZEvent::ModalOpened(window), false, true, true), ZAction::None);
    assert_eq!(z_action(ZEvent::ModalOpened(window), true, false, true), ZAction::None);
    assert_eq!(z_action(ZEvent::ModalClosed, true, true, false), ZAction::MakeTopmost);
    // A file dialog still open when the modal closes keeps them down.
    assert_eq!(z_action(ZEvent::ModalClosed, true, true, true), ZAction::None);
    // Reactivating the app, or tacking one more, while a modal is open stays down.
    assert_eq!(z_action(ZEvent::AppActivated, true, true, true), ZAction::None);
    assert_eq!(z_action(ZEvent::TackToggled, true, true, true), ZAction::None);
}

#[test]
fn a_modal_counts_as_a_dialog_for_the_approval_pages_too() {
    assert!(!keep_above_should_be_topmost(true, true, true));
}

#[test]
fn modal_reports_change_the_instance_only_at_the_first_and_the_last() {
    let mut windows = HashSet::new();
    assert_eq!(modal_change(&mut windows, "main", true), ModalChange::Opened);
    // The same window reporting again changes nothing, a second window is its own first.
    assert_eq!(modal_change(&mut windows, "main", true), ModalChange::None);
    assert_eq!(modal_change(&mut windows, "window-2", true), ModalChange::Opened);
    assert_eq!(modal_change(&mut windows, "main", false), ModalChange::None);
    assert_eq!(modal_change(&mut windows, "window-2", false), ModalChange::AllClosed);
    // Closing what was never open is nothing.
    assert_eq!(modal_change(&mut windows, "window-2", false), ModalChange::None);
}

#[test]
fn a_page_that_reloads_clears_the_modal_its_old_page_left() {
    let mut windows = HashSet::new();
    assert_eq!(modal_change(&mut windows, "main", true), ModalChange::Opened);
    assert_eq!(modal_change(&mut windows, "main", false), ModalChange::AllClosed); // the new page: no modal
    assert_eq!(modal_change(&mut windows, "main", false), ModalChange::None); // a first load: nothing to clear
}

#[test]
fn restack_goes_bottom_first_so_the_order_survives() {
    // z-order, topmost first: A(tacked) main B(tacked) other C(tacked)
    let (a, main, b, other, c) = (1, 2, 3, 4, 5);
    let tacked: HashSet<isize> = [a, b, c].into_iter().collect();
    // Bottom-first: C, then B, then A — each insert lands above the last,
    // so A ends up on top again, then B, then C.
    assert_eq!(restack_order(&[a, main, b, other, c], &tacked), vec![c, b, a]);
}

#[test]
fn restack_is_the_same_whichever_floater_runs_it() {
    // Every tacked floater's WM_ACTIVATEAPP runs the pass; it must depend
    // only on the z-order, not on who runs it. After one pass the order
    // is unchanged, so a second pass computes the same sequence.
    let tacked: HashSet<isize> = [10, 20].into_iter().collect();
    let first = restack_order(&[20, 7, 10], &tacked);
    let second = restack_order(&[20, 7, 10], &tacked);
    assert_eq!(first, vec![10, 20]);
    assert_eq!(first, second);
}

#[test]
fn approval_pages_are_topmost_only_while_tacked_floaters_are() {
    assert!(keep_above_should_be_topmost(true, true, false));
    assert!(!keep_above_should_be_topmost(false, true, false), "no tacked floaters → ordinary window");
    assert!(!keep_above_should_be_topmost(true, false, false), "another app active → not over it");
    assert!(!keep_above_should_be_topmost(true, true, true), "floaters stepped down for a dialog");
}

#[test]
fn keep_above_registry_tracks_open_approval_windows() {
    // Process-global registry shared with parallel tests: unique labels,
    // containment checks. Insert directly (registration's Win32 sync is
    // not what's under test).
    KEEP_ABOVE_FLOATERS.lock().unwrap().insert("approval-test-a".into(), 0x7a01);
    KEEP_ABOVE_FLOATERS.lock().unwrap().insert("approval-test-b".into(), 0x7a02);
    let hs = keep_above_hwnds();
    assert!(hs.contains(&0x7a01) && hs.contains(&0x7a02));

    unregister_keep_above_floaters("approval-test-a");
    let hs = keep_above_hwnds();
    assert!(!hs.contains(&0x7a01), "a closed approval window is no longer re-raised");
    assert!(hs.contains(&0x7a02));
    unregister_keep_above_floaters("approval-test-b");
    unregister_keep_above_floaters("approval-test-b"); // idempotent
}
