// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Marks the approval of a click in Stripe's own page or frame, in test mode, so its card can say no real money moves.
//! Judged from the addresses the host's own CDP connection reports for the page and for the click's frame (never anything
//! the page's script says about itself: it could be made to say anything), `agentmux_common::stripe_test_mode`.

use serde_json::{json, Value};

/// Sets `test_payment: "stripe"` on `ask` when the click's frame (`own_url`: its whole address with the fragment, which CDP
/// reports apart; empty for the page itself) or the page is a Stripe test-mode address.
pub(super) fn mark(ask: &mut Value, own_url: &str, page: &str) {
    if [own_url, page].iter().any(|u| agentmux_common::stripe_test_mode::is_stripe_test_page(u)) {
        ask["test_payment"] = json!("stripe");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_in_a_stripe_test_frame_or_page_is_marked_and_nothing_else_is() {
        let frame = "https://js.stripe.com/v3/elements-inner-card.html#keyMode=test&publishableKey=pk_test_1";
        let mut ask = json!({ "what": "Click \"Pay\"" });
        mark(&mut ask, frame, "https://console.example/billing");
        assert_eq!(ask["test_payment"], "stripe", "the frame says test");

        let mut ask = json!({});
        mark(&mut ask, "", "https://checkout.stripe.com/c/pay/cs_test_a1");
        assert_eq!(ask["test_payment"], "stripe", "the page says test");

        for (own, page) in [
            ("https://js.stripe.com/v3/x#keyMode=live", "https://console.example/billing"),
            ("https://console.example/pay?keyMode=test", "https://console.example/pay?keyMode=test"),
            ("", "https://console.example/billing"),
        ] {
            let mut ask = json!({});
            mark(&mut ask, own, page);
            assert!(ask.get("test_payment").is_none(), "{own:?} {page}");
        }
    }
}
