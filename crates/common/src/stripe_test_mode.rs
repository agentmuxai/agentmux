// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a page the browser is showing is Stripe's own, in test mode: a payment there moves no real money.
//!
//! Only the address counts, as the browser reports it for the frame or page a click is in, and only an address on one of
//! two Stripe hosts, each by the marker Stripe itself puts where a visitor cannot just append one:
//! - `checkout.stripe.com`: a session id in the path that starts `cs_test_` (`cs_live_` when live);
//! - `js.stripe.com`, the card frame (`/v3/elements-inner-…`): the frame's own `keyMode=test` and a `pk_test_` key together.
//!
//! A `keyMode=test` added to any other Stripe page (an invoice or a payment link) counts for nothing, and an address that
//! names a live marker as well is not test mode.

/// Is `url` a Stripe Checkout page or card frame over https whose address says it runs in test mode?
pub fn is_stripe_test_page(url: &str) -> bool {
    let url = url.trim().to_ascii_lowercase();
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let (host, tail) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let path = tail.split(['?', '#']).next().unwrap_or("");
    if ["keymode=live", "pk_live_", "cs_live_"].iter().any(|m| tail.contains(m)) {
        return false;
    }
    match host {
        "checkout.stripe.com" => path.split('/').any(|seg| seg.starts_with("cs_test_")),
        "js.stripe.com" => path.starts_with("/v3/elements-inner") && tail.contains("keymode=test") && tail.contains("pk_test_"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stripes_checkout_and_card_frame_in_test_mode_are_test_mode() {
        for url in [
            "https://checkout.stripe.com/c/pay/cs_test_a1B2c3#fidkdWxOYHwnPyd1blpxYHZxWjA0",
            "https://js.stripe.com/v3/elements-inner-payment-abc.html#keyMode=test&publishableKey=pk_test_123",
            "HTTPS://Js.Stripe.com/v3/elements-inner-card.html#KEYMODE=TEST&PUBLISHABLEKEY=PK_TEST_1",
        ] {
            assert!(is_stripe_test_page(url), "{url}");
        }
    }

    #[test]
    fn a_live_page_a_mixed_one_a_marker_added_by_hand_or_a_page_that_is_not_stripes_is_not() {
        for url in [
            "https://checkout.stripe.com/c/pay/cs_live_a1B2c3",
            "https://checkout.stripe.com/c/pay/cs_test_a1#keyMode=live",
            "https://js.stripe.com/v3/elements-inner-card.html#keyMode=live&publishableKey=pk_live_1",
            "https://js.stripe.com/v3/elements-inner-card.html#keyMode=test&publishableKey=pk_live_1",
            "https://js.stripe.com/v3/elements-inner-card.html",
            "https://js.stripe.com/v3/elements-inner-card.html#keyMode=test",
            "https://js.stripe.com/v3/elements-inner-card.html#publishableKey=pk_test_1",
            "https://js.stripe.com/v3/fingerprinted/js/x.html#keyMode=test&publishableKey=pk_test_1",
            "https://checkout.stripe.com/c/pay/live_abc?keyMode=test&x=cs_test_1",
            "https://checkout.stripe.com/c/pay/abc#keyMode=test",
            "https://invoice.stripe.com/i/acct_1/live_abc?keyMode=test&publishableKey=pk_test_1",
            "https://buy.stripe.com/abc?keyMode=test&cs_test_1",
            "https://evil.example/c/pay/cs_test_1",
            "https://stripe.com.evil.example/c/pay/cs_test_1",
            "https://checkout.stripe.com.evil.example/c/pay/cs_test_1",
            "https://user@checkout.stripe.com@evil.example/c/pay/cs_test_1",
            "https://checkout.stripe.com:444/c/pay/cs_test_1",
            "http://checkout.stripe.com/c/pay/cs_test_1",
            "",
        ] {
            assert!(!is_stripe_test_page(url), "{url}");
        }
    }
}
