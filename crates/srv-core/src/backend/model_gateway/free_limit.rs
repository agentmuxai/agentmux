// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a free model's refusal says. OpenRouter caps its `:free` models by requests, not by money: 20 a minute, and a day's
//! worth that depends on the credits ever bought on the key (50 under 10 credits, 1000 from 10 up; read from its limits page on
//! 2026-12-09). The provider's own 429 says "rate limit exceeded" and the harness retries it as if it were a short wait, so
//! the gateway answers a free model's 429 in one sentence that says which limit it is, when it lifts, and what changes it.

/// The answer for the harness, in the shape it already parses.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub status: u16,
    pub kind: &'static str,
    pub message: String,
}

/// A reset this near is the per-minute window; a later one is the day's.
const MINUTE_WINDOW_MS: i64 = 120_000;

/// What a 429 with no reset time says. OpenRouter's own free-model limits send one (its errors page); a limit at the
/// model's provider does not, so it is that provider being busy, which a short wait fixes. `body` is the refusal's JSON:
/// the provider's reason is passed on, one line of it.
pub fn provider_busy(model_label: &str, body: &str) -> Refusal {
    let parsed: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let error = &parsed["error"];
    let reason: String = error["metadata"]["raw"]
        .as_str()
        .or_else(|| error["message"].as_str())
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_REASON)
        .collect();
    let said = if reason.is_empty() { String::new() } else { format!(" It said: {reason}") };
    Refusal {
        status: 429,
        kind: "rate_limit_error",
        message: format!("The provider of {model_label} is busy. Wait a little and try again, or pick another model.{said}"),
    }
}

/// How much of the provider's reason is passed on.
const MAX_REASON: usize = 200;

/// The sentence for a free model's 429. `reset_ms` is the provider's `X-RateLimit-Reset` (milliseconds since the Unix epoch),
/// when it sent one; `now_ms` is now. Nothing the person sent and no key is repeated.
pub fn refusal(model_label: &str, reset_ms: Option<i64>, now_ms: i64) -> Refusal {
    let message = match reset_ms.map(|r| r - now_ms) {
        Some(wait) if (0..=MINUTE_WINDOW_MS).contains(&wait) => format!(
            "OpenRouter's free-model limit is reached (20 requests a minute). {model_label} can be asked again in {} s.",
            ((wait + 999) / 1000).max(1)
        ),
        Some(wait) if wait > MINUTE_WINDOW_MS => format!(
            "OpenRouter's free-model limit for today is reached ({model_label}). It lifts at {} UTC; buying 10 credits on the OpenRouter key raises it from 50 requests a day to 1000, or pick a paid model.",
            clock_utc(reset_ms.unwrap_or(0))
        ),
        _ => format!(
            "OpenRouter's free-model limit is reached ({model_label}): 20 requests a minute, and 50 a day (1000 once 10 credits have been bought on the key). Wait for it to lift or pick a paid model."
        ),
    };
    Refusal { status: 429, kind: "rate_limit_error", message }
}

/// `HH:MM` of a Unix time in milliseconds, UTC.
fn clock_utc(ms: i64) -> String {
    let secs = ms.div_euclid(1000).rem_euclid(86_400);
    format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_near_reset_is_the_minute_window_and_says_how_many_seconds() {
        let r = refusal("Gemma 4 31B", Some(1_000_000 + 12_300), 1_000_000);
        assert_eq!((r.status, r.kind), (429, "rate_limit_error"));
        assert!(r.message.contains("20 requests a minute") && r.message.contains("13 s"), "{}", r.message);
    }

    #[test]
    fn a_far_reset_is_the_days_limit_and_names_the_hour_and_what_raises_it() {
        let midnight = 20_000 * 86_400_000_i64;
        let r = refusal("Muse Ember 1.1", Some(midnight), midnight - 5 * 3_600_000);
        assert!(r.message.contains("for today") && r.message.contains("00:00 UTC") && r.message.contains("1000"), "{}", r.message);
    }

    #[test]
    fn a_429_with_no_reset_is_the_provider_being_busy_not_the_free_limit() {
        let body = r#"{"error":{"message":"Provider returned error","metadata":{"raw":"temporarily rate-limited\nupstream"}}}"#;
        let r = provider_busy("Flint 1.1", body);
        assert_eq!((r.status, r.kind), (429, "rate_limit_error"));
        assert!(r.message.contains("busy") && r.message.contains("temporarily rate-limited upstream"), "{}", r.message);
        assert!(!r.message.contains("50 a day") && !r.message.contains("credits"), "{}", r.message);
        assert!(!provider_busy("Flint 1.1", "not json").message.contains("It said"));
    }

    #[test]
    fn an_unreadable_reset_still_says_both_limits_and_is_never_a_sign_in() {
        for reset in [None, Some(5)] {
            let r = refusal("Flint 1.1", reset, 1_000_000);
            assert!(r.message.contains("20 requests a minute") && r.message.contains("50 a day"), "{}", r.message);
            assert_eq!(r.kind, "rate_limit_error");
            assert!(!r.message.to_ascii_lowercase().contains("sign in"));
        }
    }
}
