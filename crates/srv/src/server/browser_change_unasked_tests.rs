// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A password change is asked about, or Activity says that it wasn't. Never neither.

use super::super::super::browser_change;
use super::super::super::browser_signin_offer::{self as offers, Answer};
use super::*;

const SAID: &str = "a password change was not asked about";

fn said(s: &Setup) -> usize {
    activity(s).matches(SAID).count()
}

/// Waits until Activity has `n` such lines, and a moment longer for one too many.
async fn said_times(s: &Setup, n: usize) {
    for _ in 0..100 {
        if said(s) >= n {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(said(s), n, "{}", activity(s));
    for password in ["the unclear one", "the newer one", "the one the site took"] {
        assert!(!activity(s).contains(password), "a password is in Activity");
    }
}

/// The person signs in, and the page doesn't move on.
fn tries(s: &Setup, pane: &str, username: &str, password: &str) {
    let text = |v: &str| zeroize::Zeroizing::new(v.to_string());
    offers::offer(&s.state, pane, &s.site, text(username), Some(text(password)));
}

#[tokio::test]
async fn a_sign_in_with_a_held_changes_password_that_goes_unseen_is_said() {
    // Another sign-in follows in the tab before the page moved on.
    let s = setup(None).await;
    taken_then_unclear(&s);
    let pane = another_pane(&s);
    tries(&s, &pane, "alex@example.com", "the unclear one");
    assert_eq!(said(&s), 0, "the sign-in is to be offered: {}", activity(&s));
    signs_in(&s, &pane, &site(), "kim", "kim's");
    said_times(&s, 1).await;

    // It waits behind another account's question, and its tab closes.
    let s = setup(None).await;
    taken_then_unclear(&s);
    let pane = another_pane(&s);
    unclear_change_in(&s, &pane, "sam@example.com", "sam's new one");
    signs_in(&s, &pane, &s.site, "alex@example.com", "the unclear one");
    assert_eq!(said(&s), 0, "{}", activity(&s));
    s.state.mstore.delete::<Block>(&pane).unwrap();
    said_times(&s, 1).await;
}

#[tokio::test]
async fn a_sign_in_with_a_held_changes_password_is_offered_on_a_site_that_just_showed_a_strip() {
    let s = setup(None).await;
    taken_then_unclear(&s);
    let (first, second) = (another_pane(&s), another_pane(&s));
    signs_in(&s, &first, &s.site, "sam@example.com", "sam's");
    signs_in(&s, &second, &s.site, "alex@example.com", "the unclear one");
    let strip = strip_in(&s, &second);
    assert_eq!((strip["user"].as_str(), strip["saved"].as_bool()), (Some("al***"), Some(true)), "{strip}");
    said_times(&s, 0).await;
}

#[tokio::test]
async fn a_sign_in_that_has_nothing_to_offer_stands_for_no_change() {
    // The person said never for the site: nothing is offered there.
    let s = setup(None).await;
    taken_then_unclear(&s);
    s.state.identity_store.browser_signin_never_add("personal", &s.site, 1).unwrap();
    signs_in(&s, &another_pane(&s), &s.site, "alex@example.com", "the unclear one");
    said_times(&s, 1).await;

    // The Vault has this very password by now: nothing is lost, so there is nothing to say.
    let s = setup(None).await;
    taken_then_unclear(&s);
    crate::backend::vault::signins::save(&s.state.identity_store, &space_of(&s.site), "alex@example.com", "the unclear one").unwrap();
    signs_in(&s, &another_pane(&s), &s.site, "alex@example.com", "the unclear one");
    said_times(&s, 0).await;
}

#[tokio::test]
async fn a_held_change_a_newer_one_replaces_is_said() {
    // The newer one is held back too.
    let s = setup(None).await;
    taken_then_unclear(&s);
    let pane = another_pane(&s);
    unclear_change_in(&s, &pane, "alex@example.com", "the newer one");
    said_times(&s, 1).await;
    // Sent again with the same password it is the same change.
    unclear_change_in(&s, &another_pane(&s), "alex@example.com", "the newer one");
    said_times(&s, 1).await;

    // The site took the newer one.
    let s = setup(None).await;
    taken_then_unclear(&s);
    takes_in(&s, &another_pane(&s), &s.site, "alex@example.com", "the newer one");
    said_times(&s, 1).await;
}

#[tokio::test]
async fn a_question_that_waits_and_a_newer_change_replaces_is_said() {
    for (newer, lines) in [("the newer one", 1), ("the unclear one", 0)] {
        let s = setup(None).await;
        change_form(&s, "alex@example.com", "the saved one");
        change_form(&s, "sam@example.com", "sam's");
        unclear_change_in(&s, &s.block, "sam@example.com", "sam's new one");
        unclear_change_in(&s, &s.block, "alex@example.com", "the unclear one");
        unclear_change_in(&s, &another_pane(&s), "alex@example.com", newer);
        said_times(&s, lines).await;
    }
}

#[tokio::test]
async fn a_question_that_was_up_is_not_said_when_a_newer_change_replaces_it() {
    let s = setup(None).await;
    change_form(&s, "alex@example.com", "the saved one");
    unclear_change_in(&s, &s.block, "alex@example.com", "the unclear one");
    assert!(!strip_of(&s).is_null());
    unclear_change_in(&s, &s.block, "alex@example.com", "the newer one");
    said_times(&s, 0).await;
}

#[tokio::test]
async fn a_change_whose_tab_closed_before_the_site_answered_is_said() {
    // Also where the Vault has no sign-in of the account to say it of.
    for saved in [true, false] {
        let s = setup(None).await;
        if saved {
            change_form(&s, "alex@example.com", "the saved one");
        }
        sends_in(&s, &s.block, &s.site, "alex@example.com", "the unclear one");
        s.state.mstore.delete::<Block>(&s.block).unwrap();
        browser_change::give_up(&s.state, &s.block);
        said_times(&s, 1).await;
        assert!(activity(&s).contains(&s.site), "{}", activity(&s));
    }
}

#[tokio::test]
async fn a_change_on_a_site_the_person_said_never_for_is_said() {
    // Before the change, whatever came of it.
    for form in [false, true] {
        let s = setup(None).await;
        change_form(&s, "alex@example.com", "the saved one");
        s.state.identity_store.browser_signin_never_add("personal", &s.site, 1).unwrap();
        sends_in(&s, &s.block, &s.site, "alex@example.com", "the unclear one");
        browser_change::posted(&s.block);
        browser_change::landed(&s.state, &s.block, form, true);
        assert!(strip_of(&s).is_null(), "{}", strip_of(&s));
        said_times(&s, 1).await;
    }
    // While its question waits, or it is held back.
    let s = setup(None).await;
    taken_then_unclear(&s);
    answer_in(&s, &s.block, &strip_of(&s), Answer::Never);
    said_times(&s, 1).await;
}
