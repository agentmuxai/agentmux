// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::vault::cloud::part::TooLarge;

const VAULT: &str = "vault-made-up";
const NOW: i64 = 1_800_000_000_000;

fn line(conn: &Connection) -> Asked {
    get(conn, VAULT).unwrap().unwrap()
}

#[test]
fn an_install_that_asked_for_nothing_has_no_table_made() {
    let conn = Connection::open_in_memory().unwrap();
    assert_eq!(list(&conn).unwrap(), Vec::new());
    assert_eq!(get(&conn, VAULT).unwrap(), None);
    stop(&conn, VAULT).unwrap();
    remove(&conn, VAULT).unwrap();
    assert!(!any_table(&conn).unwrap());
}

#[test]
fn a_run_asked_for_once_is_owed_until_it_is_made() {
    let conn = Connection::open_in_memory().unwrap();
    ask(&conn, VAULT, false).unwrap();
    assert!(line(&conn).due(NOW));
    ran(&conn, VAULT, &Outcome::Held, NOW).unwrap();
    assert!(line(&conn).once);
    assert!(!line(&conn).due(NOW + AGAIN_MS - 1));
    assert!(line(&conn).due(NOW + AGAIN_MS));
    ran(&conn, VAULT, &Outcome::Saved { sent: true, left_out: 2 }, NOW + AGAIN_MS).unwrap();
    let saved = line(&conn);
    assert_eq!((saved.once, saved.outcome.as_str(), saved.left_out, saved.saved_at), (false, "saved", 2, NOW + AGAIN_MS));
    assert!(!saved.due(NOW + KEPT_MS * 10));
}

#[test]
fn a_kept_copy_is_looked_at_again_until_it_is_stopped() {
    let conn = Connection::open_in_memory().unwrap();
    ask(&conn, VAULT, true).unwrap();
    ran(&conn, VAULT, &Outcome::Saved { sent: true, left_out: 0 }, NOW).unwrap();
    assert!(!line(&conn).due(NOW + KEPT_MS - 1));
    assert!(line(&conn).due(NOW + KEPT_MS));
    assert!(line(&conn).due(NOW - 1), "a clock put back");
    // Asking once more runs it at once and leaves it kept.
    ask(&conn, VAULT, false).unwrap();
    assert!(line(&conn).keep && line(&conn).due(NOW));
    stop(&conn, VAULT).unwrap();
    assert!(!line(&conn).due(NOW + KEPT_MS * 10));
}

#[test]
fn a_copy_that_does_not_fit_never_reads_as_saved() {
    let conn = Connection::open_in_memory().unwrap();
    ask(&conn, VAULT, true).unwrap();
    ran(&conn, VAULT, &Outcome::Saved { sent: true, left_out: 0 }, NOW).unwrap();
    ran(&conn, VAULT, &Outcome::TooLarge(TooLarge::Records), NOW + KEPT_MS).unwrap();
    let after = line(&conn);
    assert_eq!((after.outcome.as_str(), after.detail.as_str(), after.saved_at), ("too_large", "records", NOW));
}

#[test]
fn a_run_that_was_not_made_says_why_and_is_not_owed() {
    let conn = Connection::open_in_memory().unwrap();
    ask(&conn, VAULT, false).unwrap();
    not_run(&conn, VAULT, "signed_out", NOW).unwrap();
    let after = line(&conn);
    assert_eq!((after.once, after.outcome.as_str(), after.saved_at), (false, "signed_out", 0));
    remove(&conn, VAULT).unwrap();
    assert_eq!(get(&conn, VAULT).unwrap(), None);
}
