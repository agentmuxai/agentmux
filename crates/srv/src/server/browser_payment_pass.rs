// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One approval for one test payment. A checkout is two clicks: the site's own "Pay" button, then Pay in Stripe's card
//! frame on that same page. Both ask, because a payment always asks, and the person answered the same question twice.
//!
//! When the person approves a click that pays, the pane keeps that, bound to that page, for a few minutes. The next click that pays *inside
//! Stripe's own frame in test mode* (the host judged it from the address the browser reports, `common::stripe_test_mode`)
//! on that same page goes through on that approval, once: no real money moves there, and the person has just said yes to this payment.
//! A click on a different page, including Stripe's own hosted checkout page, asks again, and that attempt uses the approval up. A click
//! that pays anywhere else, on a live Stripe page, or with no approval before it, asks as ever; one in test mode with no approval
//! before it asks once and its card says "Test payment, no real money" (the banner reads `test_payment`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

/// How long an approved payment click covers the test-mode click it leads to.
const WINDOW: Duration = Duration::from_secs(5 * 60);

fn approved() -> std::sync::MutexGuard<'static, HashMap<String, (Instant, String)>> {
    static AT: OnceLock<Mutex<HashMap<String, (Instant, String)>>> = OnceLock::new();
    AT.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|e| e.into_inner())
}

/// Did the host judge the click `ask` describes to be in Stripe's own page or frame, in test mode?
pub(crate) fn is_test_payment(ask: &Value) -> bool {
    ask.get("test_payment").and_then(|v| v.as_str()) == Some("stripe")
}

/// The person approved the click `ask` describes in the pane `block_id`: if it pays, the next test-mode payment click
/// on the same page is covered. Approving the test-mode Pay itself mints nothing: it was the click the pass existed
/// for, and a fresh pass would silently cover the next test checkout opened in this pane.
pub(crate) fn note_approved(block_id: &str, ask: &Value) {
    if is_test_payment(ask) || !super::browser_bypass_routes::ask_is_payment(ask) {
        return;
    }
    let page = ask.get("page").and_then(|v| v.as_str()).unwrap_or("");
    if !page.is_empty() {
        approved().insert(block_id.to_string(), (Instant::now(), page.to_string()));
    }
}

/// Is the click `ask` describes a test-mode payment that the person's approval of a payment click just now covers? Uses it up.
pub(crate) fn take(block_id: &str, ask: &Value) -> bool {
    if !is_test_payment(ask) || !super::browser_bypass_routes::ask_is_payment(ask) {
        return false;
    }
    let page = ask.get("page").and_then(|v| v.as_str()).unwrap_or("");
    let mut at = approved();
    match at.remove(block_id) {
        Some((when, approved_page)) => when.elapsed() < WINDOW && !page.is_empty() && approved_page == page,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pay(test: bool) -> Value {
        let mut ask = json!({ "what": "Click \"Pay $62.11\"", "description": "", "why": "its name says \"Pay\"", "page": "https://c.example/billing" });
        if test {
            ask["test_payment"] = json!("stripe");
        }
        ask
    }

    #[test]
    fn an_approved_payment_covers_the_next_test_payment_once() {
        let pane = "pass-once";
        assert!(!take(pane, &pay(true)), "nothing approved yet: it asks");
        note_approved(pane, &pay(false));
        assert!(take(pane, &pay(true)));
        assert!(!take(pane, &pay(true)), "used up: a second one asks");
    }

    #[test]
    fn a_live_payment_or_another_pane_or_a_click_that_does_not_pay_is_never_covered() {
        let pane = "pass-live";
        note_approved(pane, &pay(false));
        assert!(!take(pane, &pay(false)), "not in test mode");
        assert!(!take("pass-other", &pay(true)), "another pane");
        let not_pay = json!({ "what": "Click \"Continue\"", "description": "", "why": "it submits a form", "action": "", "test_payment": "stripe" });
        assert!(!take(pane, &not_pay), "a click that does not pay");
        assert!(take(pane, &pay(true)), "the approval was still there for the one that does");
    }

    #[test]
    fn an_approval_of_a_click_that_does_not_pay_covers_nothing() {
        let pane = "pass-nopay";
        note_approved(pane, &json!({ "what": "Click \"Save\"", "description": "", "why": "it submits a form", "action": "https://c.example/save" }));
        assert!(!take(pane, &pay(true)));
    }

    #[test]
    fn an_old_approval_has_run_out() {
        let pane = "pass-old";
        approved().insert(pane.to_string(), (Instant::now() - WINDOW - Duration::from_secs(1), "https://c.example/billing".to_string()));
        assert!(!take(pane, &pay(true)));
    }

    #[test]
    fn approving_the_final_test_pay_mints_no_pass_for_the_next_checkout() {
        let pane = "pass-final";
        // The person was asked on the Stripe test Pay itself (no pass covered it) and approved: that approval
        // must not store a fresh pass covering a second test checkout in this pane.
        note_approved(pane, &pay(true));
        assert!(!take(pane, &pay(true)), "the final Pay's own approval covers nothing further");
    }

    #[test]
    fn a_pass_covers_only_the_page_it_was_approved_on() {
        let pane = "pass-page";
        note_approved(pane, &pay(false));
        let mut other_page = pay(true);
        other_page["page"] = json!("https://c.example/other-checkout");
        assert!(!take(pane, &other_page), "a test checkout on another page asks");
        assert!(!take(pane, &pay(true)), "the mismatched attempt used the pass up");
    }
}
