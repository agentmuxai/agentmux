// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a Dreams pass may spend (SPEC_DREAMS_V2 §7.2). The caps are in millionths of a dollar and count only calls whose price is
//! known (the private route's); a call on a person's plan has no price and is limited by tokens instead (`Caps`). A cap is
//! never shown to a person as a figure: they see what held a pass, in words (`dream_schedule::hold`).
//!
//! The windows are the last 24 hours, so a cap does not reset at a clock time a person has to know about.

/// The most one pass may spend across the proposer and the checker. Checked after the proposer's call, from what it cost:
/// the checker's call is not made past it.
pub const PASS_MICRO_USD: u64 = 250_000;
/// The most one agent's passes may spend in a day, memory and history together.
pub const AGENT_DAY_MICRO_USD: u64 = 500_000;
/// The most all agents' passes may spend in a day on the private route.
pub const FLEET_DAY_MICRO_USD: u64 = 5_000_000;
/// The window a day's spend is counted over.
pub const WINDOW_MS: i64 = 24 * 60 * 60 * 1000;

/// A price in dollars as millionths of a dollar, rounded; never below zero.
pub fn micro_usd(usd: f64) -> u64 {
    if usd.is_finite() && usd > 0.0 { (usd * 1_000_000.0).round() as u64 } else { 0 }
}

/// What a call of `input_tokens` in and at most `output_tokens` out costs, in dollars, at prices per million tokens.
pub fn call_usd(input_tokens: u64, output_tokens: u64, input_per_million: f64, output_per_million: f64) -> f64 {
    (input_tokens as f64 * input_per_million + output_tokens as f64 * output_per_million) / 1_000_000.0
}

/// Whether a call that cost `cost_usd` (`None`: no price known) has used up a pass's `cap_micro_usd`.
pub fn pass_cap_reached(cost_usd: Option<f64>, cap_micro_usd: u64) -> bool {
    cost_usd.is_some_and(|c| micro_usd(c) >= cap_micro_usd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_price_is_counted_in_millionths_and_never_negative() {
        assert_eq!(micro_usd(0.13), 130_000);
        assert_eq!(micro_usd(0.000_001_4), 1);
        assert_eq!((micro_usd(-1.0), micro_usd(f64::NAN), micro_usd(f64::INFINITY)), (0, 0, 0));
    }

    #[test]
    fn a_pass_cap_is_reached_only_by_a_known_price_at_or_over_it() {
        assert!(!pass_cap_reached(Some(0.249_999), PASS_MICRO_USD));
        assert!(pass_cap_reached(Some(0.25), PASS_MICRO_USD));
        assert!(pass_cap_reached(Some(3.0), PASS_MICRO_USD));
        assert!(!pass_cap_reached(None, PASS_MICRO_USD), "a call on a plan has no price and is limited by tokens");
    }
}
