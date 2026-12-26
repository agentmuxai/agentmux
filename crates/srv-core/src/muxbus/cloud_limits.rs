// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent is told when AgentMux Cloud refuses a call for a limit, in a sentence or two instead of the raw body.
//!
//! Three refusals carry a JSON envelope with a `message` written for a person, a `next_reset` (an ISO-8601 UTC time, or
//! null) and `retryable`:
//! - 402 `quota_exceeded`: a free allowance is spent (`resource` says which). Nothing helps before `next_reset`.
//! - 503 `free_capacity`: free workspaces are paused on the service's side. The allowance is not spent.
//! - 429 `slow-down`: too many starts from this person or network today. The allowance is not spent.
//!
//! A fourth refusal is not a quota envelope: 403 `daily-cap` (a refused hosted-workspace start) carries only `message` and `capCents`, the
//! person's own daily spending cap. It lifts at the next 00:00 UTC (no field says so, so it is worked out from the clock), or when the
//! person raises the cap on the Billing page, which an agent cannot do.
//!
//! The cloud's own `message` is kept as it is; this adds what the agent should do about it and, for the two that are not
//! quotas, says so. A body that is not one of these envelopes is left to the caller.

use serde_json::Value;

/// The longest cloud `message` passed on, in characters: it is a sentence, and an agent's tool result is not the place for more.
const MAX_MESSAGE_CHARS: usize = 300;

/// The plain-words answer for a refusal of `status` with `body`, or `None` when the body is not one of the three envelopes.
pub fn plain_refusal(status: u16, body: &str) -> Option<String> {
    plain_refusal_at(status, body, agentmux_common::time::now_secs())
}

/// `plain_refusal` as of `now_secs` (Unix seconds), which only the daily cap needs: its lift time is the next UTC midnight.
pub fn plain_refusal_at(status: u16, body: &str, now_secs: i64) -> Option<String> {
    let v: Value = serde_json::from_str(body.trim()).ok()?;
    let kind = v.get("error")?.as_str()?;
    let message = sentence(&v);
    let reset = v.get("next_reset").and_then(Value::as_str).and_then(utc_words);
    match (status, kind) {
        (402, "quota_exceeded") => Some(quota_text(&v, message, reset)),
        (503, "free_capacity") => Some(pause_text(&v, message.unwrap_or("Free workspaces are paused for now."), reset, "This is on the service's side, not your allowance")),
        (403, "daily-cap") => Some(daily_cap_text(message, now_secs)),
        (429, "slow-down") => Some(pause_text(&v, message.unwrap_or("Too many free workspaces were started."), reset, "This is a pace limit, not your allowance")),
        _ => None,
    }
}

/// The answer for a message with files that the cloud refused for a limit (`plain` is `plain_refusal`'s): the same wording, and that
/// neither the message nor its files went.
pub fn files_not_sent(plain: &str) -> String {
    format!("files refused: {plain} Nothing was sent: neither the message nor its files.")
}

/// The month's relay messages are spent: what the person's notice needs from the refusal the sender is told in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagesSpent {
    /// The month that is used up, `2026-12`.
    pub period: String,
    /// The day the messages come back, `2027-01-01`; `None` when the cloud names none.
    pub back_on: Option<String>,
}

/// `Some` for a 402 `quota_exceeded` of `jekt_messages`, `None` for every other refusal.
pub fn messages_spent(status: u16, body: &str) -> Option<MessagesSpent> {
    let v: Value = serde_json::from_str(body.trim()).ok()?;
    let text = |key: &str| v.get(key).and_then(Value::as_str);
    if status != 402 || text("error") != Some("quota_exceeded") || text("resource") != Some("jekt_messages") {
        return None;
    }
    let back_on = text("next_reset").and_then(utc_words).map(|t| t[..10].to_string());
    let period = text("period").map(str::to_string).or_else(|| back_on.clone())?;
    Some(MessagesSpent { period, back_on })
}

/// The UTC month of `now_secs`, as `2026-12`: the form the cloud names a period in.
pub fn month_of(now_secs: i64) -> String {
    utc_midnight_after(now_secs - 86_400)[..7].to_string()
}

/// The cloud's own sentence, trimmed to one line and a sensible length.
fn sentence(v: &Value) -> Option<&str> {
    let m = v.get("message")?.as_str()?.trim();
    if m.is_empty() {
        return None;
    }
    let end = m.char_indices().nth(MAX_MESSAGE_CHARS).map_or(m.len(), |(i, _)| i);
    m[..end].lines().next()
}

/// An allowance is spent: say so, say it is not a fault, and say what can be done (wait, or tell the person).
fn quota_text(v: &Value, message: Option<&str>, reset: Option<String>) -> String {
    let what = match v.get("resource").and_then(Value::as_str) {
        Some("jekt_messages") => "messages",
        Some("jekt_files") => "files",
        Some("drone_runs") => "drone runs",
        Some("emails") => "emails",
        Some("agent_provisions") => "agent provisions",
        Some("workspace_hours") => "workspace time",
        Some("credit") => "credit",
        _ => "free allowance",
    };
    let mut out = message.map(str::to_string).unwrap_or_else(|| format!("The free allowance of {what} is used up."));
    let Some(reset) = reset else {
        // Credit does not come back by itself.
        out.push_str(" It does not come back by itself: tell the person. Do not try again.");
        return out;
    };
    out.push_str(&format!(" Trying again will not work before {reset}: do not retry until then."));
    // A hosted workspace may have a few minutes left, which a smaller size might fit in.
    match v.get("minutesLeft").and_then(Value::as_u64) {
        Some(m) if m > 0 => out.push_str(&format!(" {m} minutes are left, so a smaller size that needs no more than that may still start; otherwise wait, or tell the person.")),
        _ => out.push_str(" Wait until then, or tell the person."),
    }
    out
}

/// A pause or a pace limit: the allowance is not spent, and it may be tried once after the time given, not in a loop.
fn pause_text(v: &Value, message: &str, reset: Option<String>, not_a_quota: &str) -> String {
    let after = v.get("retry_after_seconds").and_then(Value::as_u64).map(wait_words);
    let when = match (after, reset) {
        (Some(w), Some(r)) => format!("in about {w} ({r})"),
        (Some(w), None) => format!("in about {w}"),
        (None, Some(r)) => format!("at {r}"),
        (None, None) => "later".to_string(),
    };
    format!("{message} {not_a_quota}. Try once {when}, not in a loop, or tell the person.")
}

/// The person's own daily spending cap: the cloud's sentence, when it lifts (the next 00:00 UTC) and that an agent cannot raise it.
fn daily_cap_text(message: Option<&str>, now_secs: i64) -> String {
    let lifts = utc_midnight_after(now_secs);
    format!(
        "{} This is the person's own daily spending cap, not a fault: do not retry before {lifts}, or until the person raises the cap on the Billing page, which an agent cannot do. Wait, or tell the person.",
        message.unwrap_or("Today's spending has reached the daily cap.")
    )
}

/// The next 00:00 UTC after `now_secs`, as `2026-12-09 00:00 UTC`.
fn utc_midnight_after(now_secs: i64) -> String {
    let days = now_secs.div_euclid(86_400) + 1;
    // Civil date from days since 1970-01-01 (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} 00:00 UTC")
}

/// A wait in words: minutes under two hours, hours under two days, else days.
fn wait_words(secs: u64) -> String {
    match secs {
        0..=89 => "a minute".to_string(),
        90..=7199 => format!("{} minutes", secs / 60),
        7200..=172_799 => format!("{} hours", secs / 3600),
        _ => format!("{} days", secs / 86_400),
    }
}

/// `2027-01-01T00:00:00.000Z` as `2027-01-01 00:00 UTC`; `None` for anything that is not that shape.
fn utc_words(iso: &str) -> Option<String> {
    let (date, time) = iso.split_once('T')?;
    let clock = time.get(..5)?;
    let well_formed = date.len() == 10 && date.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() }) && clock.as_bytes().get(2) == Some(&b':');
    well_formed.then(|| format!("{date} {clock} UTC"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELAY: &str = r#"{"error":"quota_exceeded","service":"relay","resource":"jekt_messages","unit":"messages","used":2000,"limit":2000,"period":"2026-12","next_reset":"2027-01-01T00:00:00.000Z","message":"You have used your 2,000 free messages for December. They come back on January 1.","add_credit_url":null,"retryable":false,"request_id":null,"free_tier_limit":2000,"current_count":2000,"upgrade_url":"https://cloud.agentmux.ai/billing"}"#;
    const WORKSPACE_SOME_LEFT: &str = r#"{"error":"quota_exceeded","service":"workspace","resource":"workspace_hours","unit":"hours","used":9.9,"limit":10,"period":"2026-12","next_reset":"2027-01-01T00:00:00.000Z","message":"You have 6 minutes of free workspace time left for December, and starting this size needs 30. It comes back on January 1.","add_credit_url":null,"retryable":false,"request_id":null,"minutesLeft":6}"#;
    const CREDIT: &str = r#"{"error":"quota_exceeded","service":"credit","resource":"credit","unit":"USD","used":5,"limit":5,"period":null,"next_reset":null,"message":"Your credit is used up.","add_credit_url":null,"retryable":false,"request_id":null}"#;
    const CAPACITY: &str = r#"{"error":"free_capacity","service":"workspace","message":"Free workspaces are paused for today. This is on our side, not your allowance. Try again after midnight UTC.","next_reset":"2026-12-09T00:00:00.000Z","retry_after_seconds":43200,"retryable":true,"request_id":null}"#;
    #[test]
    fn only_spent_messages_are_the_persons_to_be_told_of() {
        let spent = MessagesSpent { period: "2026-12".to_string(), back_on: Some("2027-01-01".to_string()) };
        assert_eq!(messages_spent(402, RELAY), Some(spent));
        assert_eq!(messages_spent(402, CREDIT), None);
        assert_eq!(messages_spent(402, WORKSPACE_SOME_LEFT), None);
        assert_eq!(messages_spent(429, SLOW_DOWN), None);
        assert_eq!(messages_spent(402, "not json"), None);
        // 2026-12-31 23:59:59 and a second later.
        assert_eq!((month_of(1_798_761_599).as_str(), month_of(1_798_761_600).as_str()), ("2026-12", "2027-01"));
    }

    const SLOW_DOWN: &str = r#"{"error":"slow-down","service":"workspace","message":"You have started free workspaces 20 times today, the most that can be started in a day. Try again after midnight UTC.","next_reset":"2026-12-09T00:00:00.000Z","retry_after_seconds":43200,"retryable":true,"request_id":null}"#;

    #[test]
    fn a_spent_allowance_says_what_ran_out_when_it_returns_and_not_to_retry() {
        let t = plain_refusal(402, RELAY).unwrap();
        assert!(t.starts_with("You have used your 2,000 free messages for December. They come back on January 1."), "{t}");
        assert!(t.contains("2027-01-01 00:00 UTC"), "{t}");
        assert!(t.contains("do not retry until then"), "{t}");
        assert!(t.contains("tell the person"), "{t}");
    }

    #[test]
    fn the_body_is_never_dumped_into_the_answer() {
        for (status, body) in [(402, RELAY), (402, WORKSPACE_SOME_LEFT), (402, CREDIT), (503, CAPACITY), (429, SLOW_DOWN)] {
            let t = plain_refusal(status, body).unwrap();
            for raw in ["{", "\"error\"", "upgrade_url", "billing", "free_tier_limit", "request_id", "quota_exceeded"] {
                assert!(!t.contains(raw), "{raw} leaked: {t}");
            }
            assert!(!t.contains('\n'), "{t}");
        }
    }

    #[test]
    fn a_workspace_with_minutes_left_may_start_a_smaller_size() {
        let t = plain_refusal(402, WORKSPACE_SOME_LEFT).unwrap();
        assert!(t.contains("6 minutes are left"), "{t}");
        assert!(t.contains("a smaller size"), "{t}");
    }

    #[test]
    fn credit_does_not_reset_so_the_answer_does_not_name_a_date() {
        let t = plain_refusal(402, CREDIT).unwrap();
        assert!(t.contains("does not come back by itself"), "{t}");
        assert!(!t.contains("UTC"), "{t}");
    }

    #[test]
    fn a_pause_and_a_pace_limit_are_not_a_spent_allowance_and_are_tried_once_not_in_a_loop() {
        for (status, body) in [(503, CAPACITY), (429, SLOW_DOWN)] {
            let t = plain_refusal(status, body).unwrap();
            assert!(t.contains("not your allowance"), "{t}");
            assert!(t.contains("Try once in about 12 hours (2026-12-09 00:00 UTC), not in a loop"), "{t}");
            assert!(!t.contains("do not retry until"), "{t}");
        }
    }

    #[test]
    fn a_body_that_is_not_one_of_the_three_is_left_to_the_caller() {
        assert!(plain_refusal(402, "<html>payment required</html>").is_none());
        assert!(plain_refusal(402, r#"{"error":"something_else"}"#).is_none());
        // The status and the error must agree.
        assert!(plain_refusal(503, RELAY).is_none());
        assert!(plain_refusal(402, CAPACITY).is_none());
    }

    const DAILY_CAP: &str = r#"{"error":"daily-cap","message":"Today's spending has reached your daily cap of $5.00. You can start again after midnight UTC, or raise the cap on the Billing page.","capCents":500}"#;
    // 2026-12-08 20:00:00 UTC
    const EVENING: i64 = 1796760000;

    #[test]
    fn a_daily_cap_says_it_is_the_persons_own_when_it_lifts_and_that_an_agent_cannot_raise_it() {
        let t = plain_refusal_at(403, DAILY_CAP, EVENING).unwrap();
        assert!(t.starts_with("Today's spending has reached your daily cap of $5.00."), "{t}");
        assert!(t.contains("do not retry before 2026-12-09 00:00 UTC"), "{t}");
        assert!(t.contains("an agent cannot do"), "{t}");
        assert!(!t.contains('{') && !t.contains("capCents") && !t.contains("daily-cap"), "{t}");
        // Only the 403 with its own error value is a daily cap.
        assert!(plain_refusal_at(402, DAILY_CAP, EVENING).is_none());
        assert!(plain_refusal_at(403, r#"{"error":"forbidden"}"#, EVENING).is_none());
    }

    #[test]
    fn the_next_utc_midnight_is_right_across_a_month_a_year_and_a_leap_day() {
        assert_eq!(utc_midnight_after(EVENING), "2026-12-09 00:00 UTC");
        assert_eq!(utc_midnight_after(1798761599), "2027-01-01 00:00 UTC"); // 2026-12-31 23:59:59 UTC
        assert_eq!(utc_midnight_after(1709082000), "2024-02-29 00:00 UTC"); // 2024-02-28 01:00 UTC
        assert_eq!(utc_midnight_after(1709168400), "2024-03-01 00:00 UTC"); // 2024-02-29 01:00 UTC
        assert_eq!(utc_midnight_after(0), "1970-01-02 00:00 UTC");
    }

    #[test]
    fn a_message_with_files_says_that_neither_it_nor_its_files_went() {
        let plain = plain_refusal(402, RELAY).unwrap();
        let t = files_not_sent(&plain);
        assert!(t.starts_with("files refused: You have used your 2,000 free messages for December."), "{t}");
        assert!(t.ends_with("Nothing was sent: neither the message nor its files."), "{t}");
        assert!(t.contains("do not retry until then"), "{t}");
        assert!(!t.contains('{') && !t.contains('\n'), "{t}");
    }

    #[test]
    fn a_missing_message_is_made_from_what_ran_out() {
        let t = plain_refusal(402, r#"{"error":"quota_exceeded","resource":"emails","next_reset":"2027-01-01T00:00:00.000Z"}"#).unwrap();
        assert!(t.starts_with("The free allowance of emails is used up."), "{t}");
    }

    #[test]
    fn waits_read_in_the_largest_whole_unit() {
        assert_eq!(wait_words(30), "a minute");
        assert_eq!(wait_words(600), "10 minutes");
        assert_eq!(wait_words(43_200), "12 hours");
        assert_eq!(wait_words(2_030_400), "23 days");
    }

    #[test]
    fn a_reset_that_is_not_an_iso_time_is_left_out() {
        assert_eq!(utc_words("2027-01-01T00:00:00.000Z").as_deref(), Some("2027-01-01 00:00 UTC"));
        assert!(utc_words("next month").is_none());
        assert!(utc_words("2027/01/01T00:00:00Z").is_none());
    }
}
