// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A request AgentMux Cloud turned down for the free allowance, as the sender is told.
//!
//! The cloud writes the words: `message` is passed on as it comes, and nothing here words the allowance itself. A
//! refusal is one of four kinds, told apart by the status and the body's `error`:
//! - 402 `quota_exceeded`: what the person's free allowance covered has run out;
//! - 503 `free_capacity`: free service is paused on the cloud's side, the allowance is not spent;
//! - 429 `slow-down`: too many free starts for the person or the network today;
//! - 403 `daily-cap`: the person's own daily cap.
//! Any other answer is not one of these and keeps the handling it had.

use serde_json::{json, Value};

/// One refusal, parsed from the status and the JSON body of a cloud answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudRefusal {
    /// `used-up`, `paused`, `slow-down` or `daily-cap`.
    pub kind: &'static str,
    /// What to tell the sender, as the cloud wrote it.
    pub message: String,
    /// The service that ran out or refused (`workspace`, `relay`, `files`, ...), when the body names one.
    pub service: Option<String>,
    /// When the allowance comes back or the pause ends (ISO-8601 UTC), when the body says.
    pub next_reset: Option<String>,
    /// A page to add credit at: only an https address, and none today everywhere.
    pub add_credit_url: Option<String>,
    /// Whether trying again later can work.
    pub retryable: bool,
}

fn kind_of(status: u16, error: &str) -> Option<&'static str> {
    match (status, error) {
        (402, "quota_exceeded") => Some("used-up"),
        (503, "free_capacity") => Some("paused"),
        (429, "slow-down") => Some("slow-down"),
        (403, "daily-cap") => Some("daily-cap"),
        _ => None,
    }
}

fn text(body: &Value, field: &str) -> Option<String> {
    body.get(field).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn https_only(url: Option<String>) -> Option<String> {
    url.filter(|u| u.starts_with("https://") && !u.contains(char::is_whitespace))
}

impl CloudRefusal {
    /// The refusal in a cloud answer, or `None` when the status and body are anything else (a body of a known
    /// kind under another status is not trusted as that kind, and a refusal with no message has nothing to show).
    pub fn parse(status: u16, body: &str) -> Option<CloudRefusal> {
        let body: Value = serde_json::from_str(body).ok()?;
        let kind = kind_of(status, body.get("error")?.as_str()?)?;
        Some(CloudRefusal {
            kind,
            message: text(&body, "message")?,
            service: text(&body, "service"),
            next_reset: text(&body, "next_reset"),
            add_credit_url: https_only(text(&body, "add_credit_url")),
            retryable: body.get("retryable").and_then(Value::as_bool) == Some(true),
        })
    }

    /// The answer a send gives its caller: refused, with the cloud's words as the reason. The `Message` tool turns
    /// it into "NOT SENT to X — <message>", and the structured part stays for anything that wants to show more.
    pub fn answer(&self, request_id: &str, timestamp_ms: u64) -> Value {
        json!({
            "success": false,
            "refused": true,
            "request_id": request_id,
            "error": self.message,
            "timestamp": timestamp_ms,
            "cloud_allowance": {
                "kind": self.kind,
                "service": self.service,
                "next_reset": self.next_reset,
                "add_credit_url": self.add_credit_url,
                "retryable": self.retryable,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE_LEFT: &str = r#"{"error":"quota_exceeded","service":"workspace","resource":"workspace_hours","unit":"hours","used":10,"limit":10,"period":"2026-12","next_reset":"2027-01-01T00:00:00.000Z","message":"You have used your free workspace time for December. It comes back on January 1.","add_credit_url":null,"retryable":false,"request_id":null,"minutesLeft":0}"#;
    const PAUSED: &str = r#"{"error":"free_capacity","service":"workspace","message":"Free workspaces are paused for today. This is on our side, not your allowance. Try again after midnight UTC.","next_reset":"2026-12-09T00:00:00.000Z","retry_after_seconds":43200,"retryable":true,"request_id":null}"#;
    const SLOW_DOWN: &str = r#"{"error":"slow-down","service":"workspace","message":"Too many free workspaces were started from your network today. Try again after midnight UTC.","next_reset":"2026-12-09T00:00:00.000Z","retry_after_seconds":43200,"retryable":true,"request_id":null}"#;

    #[test]
    fn an_allowance_that_ran_out_keeps_the_clouds_words_and_offers_no_credit_link() {
        let r = CloudRefusal::parse(402, NONE_LEFT).expect("a refusal");
        assert_eq!(r.kind, "used-up");
        assert_eq!(r.message, "You have used your free workspace time for December. It comes back on January 1.");
        assert_eq!(r.service.as_deref(), Some("workspace"));
        assert_eq!(r.next_reset.as_deref(), Some("2027-01-01T00:00:00.000Z"));
        assert_eq!(r.add_credit_url, None);
        assert!(!r.retryable);
    }

    #[test]
    fn a_pause_on_the_clouds_side_and_a_slow_down_are_not_a_spent_allowance() {
        assert_eq!(CloudRefusal::parse(503, PAUSED).map(|r| (r.kind, r.retryable)), Some(("paused", true)));
        assert_eq!(CloudRefusal::parse(429, SLOW_DOWN).map(|r| (r.kind, r.retryable)), Some(("slow-down", true)));
        let cap = r#"{"error":"daily-cap","message":"Your daily cap is reached."}"#;
        assert_eq!(CloudRefusal::parse(403, cap).map(|r| r.kind), Some("daily-cap"));
    }

    #[test]
    fn a_credit_address_is_kept_only_when_it_is_https() {
        let with = NONE_LEFT.replace(r#""add_credit_url":null"#, r#""add_credit_url":"https://cloud.example/credit""#);
        assert_eq!(CloudRefusal::parse(402, &with).and_then(|r| r.add_credit_url).as_deref(), Some("https://cloud.example/credit"));
        let script = NONE_LEFT.replace(r#""add_credit_url":null"#, r#""add_credit_url":"javascript:alert(1)""#);
        assert_eq!(CloudRefusal::parse(402, &script).and_then(|r| r.add_credit_url), None);
    }

    #[test]
    fn anything_else_is_not_a_refusal() {
        assert!(CloudRefusal::parse(402, r#"{"error":"quota_exceeded","upgrade_url":"https://x/billing"}"#).is_none(), "no message");
        assert!(CloudRefusal::parse(500, NONE_LEFT).is_none(), "another status");
        assert!(CloudRefusal::parse(402, PAUSED).is_none(), "a kind under another status");
        assert!(CloudRefusal::parse(402, "not json").is_none());
        assert!(CloudRefusal::parse(402, r#"{"error":"other","message":"x"}"#).is_none());
    }

    #[test]
    fn the_sender_is_told_it_was_refused_with_the_clouds_message() {
        let answer = CloudRefusal::parse(402, NONE_LEFT).unwrap().answer("req-1", 5);
        assert_eq!(answer["refused"], true);
        assert_eq!(answer["success"], false);
        assert_eq!(answer["error"], "You have used your free workspace time for December. It comes back on January 1.");
        assert_eq!(answer["cloud_allowance"]["kind"], "used-up");
        assert_eq!(answer["cloud_allowance"]["add_credit_url"], Value::Null);
    }
}
