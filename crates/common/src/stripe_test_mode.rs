// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a page the browser is showing is Stripe's own, in test mode: a payment there moves no real money.
//!
//! Only the address counts, and only an address on Stripe's own domain, as the browser reports it for the frame or
//! page a click is in (never text a page wrote about itself, which anyone can write). Stripe puts its mode in the
//! address: Checkout's session id starts `cs_test_` (`cs_live_` when live), and the card frame carries
//! `keyMode=test` or a `pk_test_` key. An address that names a live marker as well is not test mode.

/// Is `url` a page or frame on stripe.com (or a subdomain, over https) whose address says it runs in test mode?
pub fn is_stripe_test_page(url: &str) -> bool {
    let Some(rest) = url.trim().strip_prefix("https://") else { return false };
    let (host, tail) = rest.split_once(['/', '?', '#']).unwrap_or((rest, ""));
    // A user name or a port is not Stripe's: the host is exactly stripe.com or ends in .stripe.com.
    let host = host.to_ascii_lowercase();
    if !(host == "stripe.com" || host.ends_with(".stripe.com")) || host.contains(['@', ':']) {
        return false;
    }
    let tail = tail.to_ascii_lowercase();
    let live = ["keymode=live", "pk_live_", "cs_live_"].iter().any(|m| tail.contains(m));
    let test = ["keymode=test", "pk_test_", "cs_test_"].iter().any(|m| tail.contains(m));
    test && !live
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stripes_own_test_pages_and_frames_are_test_mode() {
        for url in [
            "https://checkout.stripe.com/c/pay/cs_test_a1B2c3#fidkdWxOYHwnPyd1blpxYHZxWjA0",
            "https://js.stripe.com/v3/elements-inner-payment-abc.html#keyMode=test&publishableKey=pk_test_123",
            "https://js.stripe.com/v3/elements-inner-card.html?publicKey=pk_test_123",
            "HTTPS://Js.Stripe.com/v3/x#KEYMODE=TEST",
        ] {
            assert!(is_stripe_test_page(url), "{url}");
        }
    }

    #[test]
    fn a_live_page_a_mixed_one_or_a_page_that_is_not_stripes_is_not() {
        for url in [
            "https://checkout.stripe.com/c/pay/cs_live_a1B2c3",
            "https://js.stripe.com/v3/x#keyMode=live&publishableKey=pk_live_1",
            "https://js.stripe.com/v3/x#keyMode=test&publishableKey=pk_live_1",
            "https://js.stripe.com/v3/elements-inner-card.html",
            "https://evil.example/pay?keyMode=test&pk_test_1",
            "https://stripe.com.evil.example/c/pay/cs_test_1",
            "https://notstripe.com/cs_test_1",
            "https://user@stripe.com@evil.example/cs_test_1",
            "https://stripe.com:444/cs_test_1",
            "http://checkout.stripe.com/c/pay/cs_test_1",
            "",
        ] {
            assert!(!is_stripe_test_page(url), "{url}");
        }
    }
}
