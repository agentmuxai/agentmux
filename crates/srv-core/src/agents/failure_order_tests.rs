// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `classify`'s order and fallbacks: which cause wins when a failure's text names more than one,
//! what each class says, and what the stderr tail keeps.

use super::*;
use serde_json::json;

fn class_of(stderr: &str) -> FailureClass {
    classify(Some(1), None, stderr, None).code
}

#[test]
fn a_turn_cap_named_in_the_text_is_the_turn_limit() {
    for stderr in ["Reached max turns (10)", "error: --max-turns exceeded", "exceeded the maximum number of turns"] {
        let f = classify(Some(1), None, stderr, None);
        assert_eq!(f.code, FailureClass::MaxTurns, "{stderr}");
        assert_eq!(f.title, "Hit the turn limit");
        assert!(!f.retryable);
    }
}

#[test]
fn the_plain_billing_words_are_a_usage_limit_that_a_retry_cannot_fix() {
    for stderr in ["quota exceeded for this key", "there is a billing problem", "insufficient funds", "you are out of credits"] {
        let f = classify(Some(1), None, stderr, None);
        assert_eq!(f.code, FailureClass::UsageLimit, "{stderr}");
        assert_eq!(f.title, "Usage limit reached");
        assert!(!f.retryable, "{stderr}");
    }
}

#[test]
fn a_gemini_key_with_no_ai_studio_prepayment_says_cloud_credit_applies_through_vertex() {
    let f = classify(Some(1), None, "HTTP 402: Your prepayment credits are depleted. Please go to AI Studio to manage your project and billing.", None);
    assert_eq!((f.code, f.title.as_str(), f.retryable), (FailureClass::UsageLimit, ROUTE_CREDITS_TITLE, false));
    assert!(f.is_route_credits(), "held and retried as any 402 is");
    assert!(f.detail.contains("AI Studio") && f.detail.contains("Google Cloud credit") && f.detail.contains("Vertex"), "{}", f.detail);
    // Another route's 402 keeps its own words.
    let other = classify(Some(1), None, "HTTP 402 payment required: insufficient credits", None);
    assert!(other.detail.contains("route's key") && !other.detail.contains("Vertex"), "{}", other.detail);
}

#[test]
fn a_quota_refusal_with_an_auth_word_beside_it_is_still_a_usage_limit() {
    for stderr in [
        "403 Forbidden: Individual quota reached. Please upgrade your subscription to increase your limits.",
        "unauthorized (401): quota reached for this account",
    ] {
        let f = classify(Some(1), None, stderr, None);
        assert_eq!(f.code, FailureClass::UsageLimit, "{stderr}");
        assert_ne!(f.code, FailureClass::Auth, "{stderr}");
    }
    // A plain sign-in error keeps its class.
    assert_eq!(class_of("401 Unauthorized"), FailureClass::Auth);
}

#[test]
fn a_container_turn_with_no_docker_says_so_and_is_not_a_network_error() {
    // The words the runtime check gives, with the socket's "connection refused" inside them.
    let stderr = "Container agents need Docker or Podman, and none answered. Found but not working: Docker at unix:///var/run/docker.sock \
                  (connection refused: nothing is listening, so start the service). For Podman, start its socket, or run this agent on this computer instead.";
    let f = classify(Some(1), None, stderr, None);
    assert_eq!(f.code, FailureClass::SpawnFailure);
    assert_eq!(f.title, "Docker or Podman isn't running");
    assert!(!f.retryable, "nothing to wait for: it needs the service started");
    assert!(f.detail.contains("Docker or Podman"), "{}", f.detail);
    // A real connection failure to the API keeps its class.
    assert_eq!(class_of("API Error: Connection refused (ECONNREFUSED)"), FailureClass::Network);
}

#[test]
fn an_account_the_provider_refuses_is_named_and_never_a_sign_out() {
    let none = "You do not have a valid license of this product. Please contact your administrator to request a license.";
    for stderr in [none.to_string(), format!("401 unauthorized: {none}")] {
        let f = classify(Some(1), None, &stderr, None);
        assert_eq!((f.code, f.title.as_str()), (FailureClass::AccountRefused, ACCOUNT_NO_LICENSE_TITLE), "{stderr}");
        assert!(!f.retryable && f.detail.contains("admin"), "{stderr}");
    }
    for stderr in ["Eligibility check failed: your current account is not eligible for Antigravity", "Sorry, this account is ineligible"] {
        let f = classify(Some(1), None, stderr, None);
        assert_eq!((f.code, f.title.as_str()), (FailureClass::AccountRefused, ACCOUNT_NOT_ELIGIBLE_TITLE), "{stderr}");
    }
    // A plain rejected sign-in keeps its class.
    assert_eq!(class_of("401 Unauthorized"), FailureClass::Auth);
}

#[test]
fn a_signal_or_a_turn_cap_frame_wins_over_whatever_the_text_says() {
    let killed = classify(Some(1), Some(9), "Rate limited · overloaded · 401", None);
    assert_eq!(killed.code, FailureClass::Killed);
    assert_eq!((killed.signal, killed.title.as_str()), (Some(9), "Agent process was killed"));
    assert!(killed.detail.contains("out-of-memory killer"));

    let frame = json!({ "type": "result", "is_error": true, "subtype": "error_max_turns" });
    let capped = classify(Some(137), Some(9), "overloaded", Some(&frame));
    assert_eq!(capped.code, FailureClass::MaxTurns, "the frame's subtype is checked first");
}

#[test]
fn an_overload_is_not_taken_for_a_rate_limit_and_both_are_retryable() {
    let overloaded = classify(Some(1), None, "HTTP 529 overloaded_error", None);
    assert_eq!((overloaded.code, overloaded.retryable), (FailureClass::Overloaded, true));
    assert_eq!(overloaded.title, "API temporarily overloaded");
    let limited = classify(Some(1), None, "error 429 · overloaded", None);
    assert_eq!(limited.code, FailureClass::RateLimited, "the rate limit is checked before the overload");
    assert_eq!(limited.title, "Rate-limited by the API");
}

#[test]
fn a_rejected_login_wins_over_a_context_message_and_a_plan_limit_wins_over_both() {
    assert_eq!(class_of("401 Unauthorized · prompt is too long"), FailureClass::Auth);
    assert_eq!(class_of("prompt is too long · You've hit your weekly limit"), FailureClass::UsageLimit);
    assert_eq!(class_of("context window exceeded"), FailureClass::ContextExceeded);
    assert_eq!(class_of("the context is too long and the network dropped"), FailureClass::ContextExceeded);
}

#[test]
fn what_the_cli_said_outranks_what_stderr_happened_to_print() {
    let turn = |stderr, inband| classify_turn(Some(1), None, stderr, inband, None);
    let noise = "mcp server: 401 Unauthorized";
    assert_eq!(turn(noise, "You've hit your usage limit").code, FailureClass::UsageLimit);
    assert_eq!(turn(noise, "API Error: 429 too many requests").code, FailureClass::RateLimited);
    assert!(turn(noise, "You've hit your usage limit").stderr_tail.contains(noise));
    // Words that name nothing leave stderr to say what happened.
    assert_eq!(turn(noise, "something went wrong").code, FailureClass::Auth);
}

#[test]
fn a_plan_limit_beside_a_401_is_the_limit_and_a_timeout_is_not_the_context_window() {
    assert_eq!(class_of("401 Unauthorized\nYou've hit your usage limit"), FailureClass::UsageLimit);
    assert_ne!(class_of("rpc error: context deadline exceeded"), FailureClass::ContextExceeded);
}

/// A 429 whose text names the plan's own window is the account quota on every path, not a throttle to retry.
#[test]
fn a_429_that_names_a_plan_window_is_a_usage_limit_and_a_plain_429_is_a_rate_limit() {
    for text in [
        "HTTP 429 You've hit your 5-hour limit · resets 3:10am (UTC)",
        "API Error: 429 You've hit your weekly limit · resets Nov 24, 7pm (UTC)",
        "429 You've hit your Opus limit · resets 3pm",
        "error: rate_limit · You've hit your limit",
        "status 429: five-hour limit reached",
    ] {
        let f = classify(Some(1), None, text, None);
        assert_eq!((f.code, f.retryable), (FailureClass::UsageLimit, false), "{text}");
    }
    for text in [
        "HTTP 429 Too Many Requests",
        "API Error: Server is temporarily limiting requests (not your usage limit) · Rate limited",
        "429 rate limit exceeded, retry after 20 seconds",
        "HTTP 429 You've hit your rate limit, try again in a few seconds",
        "HTTP 429 you have hit your requests-per-minute limit",
    ] {
        let f = classify(Some(1), None, text, None);
        assert_eq!((f.code, f.retryable), (FailureClass::RateLimited, true), "{text}");
    }
}

#[test]
fn a_usage_limit_is_checked_before_the_network_words() {
    assert_eq!(class_of("quota exceeded after a network timeout"), FailureClass::UsageLimit);
    assert_eq!(class_of("timeout waiting for the response"), FailureClass::Network);
}

#[test]
fn the_spawn_gate_refusals_are_not_retryable_and_say_how_to_get_out() {
    let account = classify(Some(1), None, "no credentials for claude: Bind an account for this provider in Connectors → Accounts.", None);
    assert_eq!((account.code, account.title.as_str(), account.retryable), (FailureClass::Auth, "No account linked", false));
    assert!(account.detail.contains("Sign in to link one"), "{}", account.detail);
    let deleted = classify(Some(1), None, "this agent was deleted, so this pane cannot start", None);
    assert_eq!((deleted.code, deleted.title.as_str(), deleted.retryable), (FailureClass::AgentDeleted, "Agent was deleted", false));
}

#[test]
fn the_fallbacks_say_what_is_known() {
    let frame = json!({ "type": "result", "is_error": true, "subtype": "error_during_execution", "result": "something odd happened" });
    let reported = classify(Some(0), None, "", Some(&frame));
    assert_eq!((reported.code, reported.title.as_str(), reported.retryable), (FailureClass::UnknownNonZero, "Agent reported an error", false));
    assert!(reported.stderr_tail.contains("something odd happened"), "the frame's text is part of the evidence");

    let silent = classify(Some(0), None, "", None);
    assert_eq!((silent.code, silent.title.as_str()), (FailureClass::NoOutput, "Agent produced no output"));
    let failed = classify(Some(2), None, "boom", None);
    assert_eq!((failed.code, failed.title.as_str(), failed.exit_code), (FailureClass::UnknownNonZero, "Agent failed", Some(2)));
    assert_eq!(failed.stderr_tail, "boom");
    // No exit code and no signal: nothing to go on, so it is not a clean exit.
    assert_eq!(classify(None, None, "", None).code, FailureClass::UnknownNonZero);
}

#[test]
fn the_tail_keeps_the_last_lines_of_stderr_and_the_frames_text_after_them() {
    let stderr = (0..40).map(|i| format!("line{i}")).collect::<Vec<_>>().join("\n");
    let f = classify(Some(2), None, &stderr, None);
    let lines: Vec<&str> = f.stderr_tail.lines().collect();
    assert_eq!((lines.len(), lines[0], lines[23]), (24, "line16", "line39"));

    let frame = json!({ "type": "result", "is_error": true, "result": "the frame said this" });
    let with_frame = classify(Some(2), None, "stderr said that", Some(&frame));
    assert_eq!(with_frame.stderr_tail, "stderr said that\nthe frame said this");
}

#[test]
fn a_failure_explains_itself_with_its_evidence_and_tail() {
    let f = classify(Some(2), None, "boom", None);
    assert_eq!(f.explain(), "Agent failed — The agent exited with a non-zero status and no recognized error. The raw stderr tail is included below. [exit 2]\n--- claude stderr (tail) ---\nboom");
}

#[test]
fn a_limit_sentence_in_the_result_field_is_not_hidden_behind_an_earlier_error_field() {
    let frame = json!({
        "type": "result", "is_error": true, "subtype": "success", "error": "rate_limit",
        "result": "You've hit your 5-hour limit · resets 8:10pm (America/Los_Angeles)"
    });
    let f = classify(None, None, "", Some(&frame));
    assert_eq!(f.code, FailureClass::UsageLimit);
    assert!(f.stderr_tail.contains("8:10pm"), "{}", f.stderr_tail);
}

#[test]
fn the_synthetic_message_text_is_the_evidence_when_the_result_frame_names_no_cause() {
    let frame = json!({ "type": "result", "is_error": true, "subtype": "success" });
    let said = "rate_limit You've hit your 5-hour limit · resets 8:10pm (America/Los_Angeles)";
    assert_eq!(classify(None, None, said, Some(&frame)).code, FailureClass::UsageLimit);
    // Without that text the same frame has no recognized cause, as before.
    assert_eq!(classify(None, None, "", Some(&frame)).code, FailureClass::UnknownNonZero);
    // The server's own throttle in the same place is still the transient class, not the plan's limit.
    let throttle = "rate_limit API Error: Request rejected (429) · temporarily limiting requests (not your usage limit)";
    assert_eq!(classify(None, None, throttle, Some(&frame)).code, FailureClass::RateLimited);
}

#[test]
fn every_error_field_of_a_result_frame_is_read_once() {
    let frame = json!({
        "type": "result", "is_error": true, "subtype": "error_during_execution",
        "error": "boom", "result": "boom", "errors": ["No conversation found with session ID: x"]
    });
    let text = super::frame_error_text(&frame);
    assert_eq!(text, "boom\nNo conversation found with session ID: x");
    // The subtype is the text only when nothing else says anything.
    assert_eq!(super::frame_error_text(&json!({ "subtype": "success", "result": "" })), "success");
}

/// What a route agent's harness prints when the gateway relays Bedrock's refusal: it files every 403 under
/// "authentication_failed", though no sign-in is in question.
const BEDROCK_NO_ACCESS: &str = "authentication_failed Failed to authenticate. API Error: 403 {\"type\":\"error\",\"error\":{\"type\":\"permission_error\",\"message\":\"Bedrock refused Claude Haiku 5.5 for this key: turn on access to it in the Bedrock console, and let the key's IAM user invoke global.anthropic.claude-haiku-5-5.\"}}";

#[test]
fn a_model_access_refusal_on_a_route_is_the_routes_not_a_sign_in() {
    let f = classify(Some(0), None, BEDROCK_NO_ACCESS, None);
    assert_eq!((f.code, f.title.as_str()), (FailureClass::RouteRefused, ROUTE_REFUSED_TITLE));
    assert!(f.detail.starts_with("Bedrock refused Claude Haiku 5.5 for this key: turn on access to it in the Bedrock console"), "{}", f.detail);
    assert!(f.detail.contains("no sign-in to fix"), "{}", f.detail);
    assert!(!f.detail.contains("permission_error"), "only the provider's sentence: {}", f.detail);
    assert!(f.retryable, "a model change or a retry clears it");
}

#[test]
fn an_expired_route_key_is_the_routes_too_and_a_login_the_agents_own() {
    let expired = "authentication_failed API Error: 401 {\"error\":{\"message\":\"Bedrock refused the key; it may have expired. Replace the Bedrock API key entry in the Vault.\"}}";
    assert_eq!(class_of(expired), FailureClass::RouteRefused);
    for own_login in ["authentication_failed Failed to authenticate. API Error: 401 Invalid authentication credentials", "Please run /login"] {
        assert_eq!(class_of(own_login), FailureClass::Auth, "{own_login}: a 401 or 403 that is not the gateway's stays a sign-in");
    }
}

/// The gateway's expired-key sentence quotes the Vault entry to replace; inside the JSON error body the quotes are escaped.
#[test]
fn a_route_refusal_keeps_the_quoted_name_in_the_provider_sentence() {
    let expired = "authentication_failed API Error: 401 {\"error\":{\"message\":\"Bedrock refused the key; it may have expired. Replace the \\\"Bedrock API key\\\" entry in the Vault.\"}}";
    let f = classify(Some(0), None, expired, None);
    assert_eq!(f.code, FailureClass::RouteRefused);
    assert!(f.detail.starts_with("Bedrock refused the key; it may have expired. Replace the \"Bedrock API key\" entry in the Vault."), "{}", f.detail);
    assert!(!f.detail.contains('\\') && !f.detail.contains("}}"), "{}", f.detail);
    // The same words in a plain line, with the quotes as they are written, are not cut at the first one either.
    let plain = "API Error: 401 Bedrock refused the key; it may have expired. Replace the \"Bedrock API key\" entry in the Vault.\nnext line";
    let f = classify(Some(0), None, plain, None);
    assert!(f.detail.starts_with("Bedrock refused the key; it may have expired. Replace the \"Bedrock API key\" entry in the Vault."), "{}", f.detail);
    assert!(!f.detail.contains("next line"), "{}", f.detail);
}

#[test]
fn a_route_refusal_does_not_put_the_agent_in_a_state_that_holds_its_messages() {
    use crate::backend::agent_state::{decide, StateInputs};
    let f = classify(Some(0), None, BEDROCK_NO_ACCESS, None);
    let inputs = StateInputs { controller_type: "persistent", process_status: "running", failure: Some((f.code, None)), now_ms: 1, ..Default::default() };
    assert_eq!(decide(&inputs), Some(crate::backend::agent_state::AgentState::Idle), "idle, so a message is delivered and is the retry");
    let signed_out = StateInputs { failure: Some((FailureClass::Auth, None)), ..inputs };
    assert_eq!(decide(&signed_out), Some(crate::backend::agent_state::AgentState::SignedOut));
}

/// Hermes put the gateway's 401 into an ordinary reply: no sign-in is in question, the token the harness sent was not the agent's.
#[test]
fn the_gateways_refusal_of_a_token_is_the_routes_not_a_sign_in() {
    for said in [
        "HTTP 401: the model gateway needs the agent's gateway token, not another credential",
        "API call failed after 3 retries: HTTP 401: the model gateway needs the agent's gateway token: the request carried no credential",
        "HTTP 401: this gateway token is not current: AgentMux started again, or the agent was moved to another account or relaunched, since it was made; relaunch the agent to give it a new one",
    ] {
        let f = classify(None, None, said, None);
        assert_eq!((f.code, f.title.as_str()), (FailureClass::RouteRefused, ROUTE_REFUSED_TITLE), "{said}");
        assert!(f.detail.contains("no sign-in to fix"), "{}", f.detail);
    }
}

/// Copilot's 403 for a feature its plan lacks (Connected Connectors): the sign-in is whole, so it is no sign-in failure.
#[test]
fn a_copilot_feature_refusal_is_not_a_sign_in_failure() {
    for said in [
        "403 \"unauthorized: not authorized to use this Copilot feature\n\"",
        "Warning: Connected Connectors could not be loaded; existing local and self-hosted MCP servers remain available. Error: 403 \"unauthorized: not authorized to use this Copilot feature\"",
        "{\"code\":-32603,\"message\":\"403 \\\"unauthorized: not authorized to use this Copilot feature\n\\\"\"}",
    ] {
        for exit in [None, Some(1)] {
            let f = classify(exit, None, said, None);
            assert_ne!(f.code, FailureClass::Auth, "{said}");
        }
    }
}

/// The same words beside a real rejection do not hide it.
#[test]
fn a_real_rejection_beside_a_copilot_feature_refusal_is_still_a_sign_in_failure() {
    let said = "Error: 403 \"unauthorized: not authorized to use this Copilot feature\"\n401 Unauthorized";
    assert_eq!(class_of(said), FailureClass::Auth);
}

/// Vertex's 429 comes as a warning reply from agy or as an error: busy, and the same call goes through a little later.
#[test]
fn vertexs_resource_exhausted_is_a_rate_limit_a_retry_can_clear() {
    for text in ["\u{26a0} Resource exhausted. Please try again later", "429 RESOURCE_EXHAUSTED: Resource exhausted. Please try again later"] {
        let f = classify(None, None, text, None);
        assert_eq!((f.code, f.retryable), (FailureClass::RateLimited, true), "{text}");
    }
}

#[test]
fn a_subscription_quota_that_says_429_and_rate_limit_error_is_the_plans_limit_not_a_throttle() {
    // Muse Code's refusal of an account past its plan's window: the status and the error type read like a throttle.
    let text = "API error 429 [request_id=r1]: Subscription quota exhausted. Your usage window resets at 2026-12-21T00:00:00Z. (rate_limit_error)";
    let f = classify(None, None, text, None);
    assert_eq!(f.code, FailureClass::UsageLimit);
    assert!(!f.retryable);
    // A real throttle on the same status is still transient.
    assert_eq!(class_of("API error 429: Too Many Requests (rate_limit_error)"), FailureClass::RateLimited);
}
