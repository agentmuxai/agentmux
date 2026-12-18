// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Marks the approval of a click in Stripe's own page or frame, in test mode, so its card can say no real money moves.
//! Judged from the address the browser reports for the page and for the click's own document (`COMMIT_INFO` reads it
//! through the prototype), never from words a page wrote (`agentmux_common::stripe_test_mode`).

use serde_json::{json, Value};

/// Sets `test_payment: "stripe"` on `ask` when the click's own document or the page is a Stripe test-mode address.
pub(super) fn mark(ask: &mut Value, own_url: Option<&Value>, page: &str) {
    let own = own_url.and_then(|v| v.as_str()).unwrap_or("");
    if [own, page].iter().any(|u| agentmux_common::stripe_test_mode::is_stripe_test_page(u)) {
        ask["test_payment"] = json!("stripe");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_in_a_stripe_test_frame_or_page_is_marked_and_nothing_else_is() {
        let frame = json!("https://js.stripe.com/v3/elements-inner-card.html#keyMode=test&publishableKey=pk_test_1");
        let mut ask = json!({ "what": "Click \"Pay\"" });
        mark(&mut ask, Some(&frame), "https://console.example/billing");
        assert_eq!(ask["test_payment"], "stripe", "the frame says test");

        let mut ask = json!({});
        mark(&mut ask, None, "https://checkout.stripe.com/c/pay/cs_test_a1");
        assert_eq!(ask["test_payment"], "stripe", "the page says test");

        for (own, page) in [
            (Some(json!("https://js.stripe.com/v3/x#keyMode=live")), "https://console.example/billing"),
            (Some(json!("https://console.example/pay?keyMode=test")), "https://console.example/pay?keyMode=test"),
            (None, "https://console.example/billing"),
        ] {
            let mut ask = json!({});
            mark(&mut ask, own.as_ref(), page);
            assert!(ask.get("test_payment").is_none(), "{own:?} {page}");
        }
    }
}
