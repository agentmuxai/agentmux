// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The ACP `authenticate` step for an agent that signs in with the machine's Application Default Credentials.
//!
//! Antigravity CLI (`agy acp`) opens a session with no step of its own when it holds a sign-in (`agy login`) or a Gemini API
//! key. With `AGY_ADC_AUTH=true` it uses Google's Application Default Credentials instead (a Google Cloud project's Vertex
//! billing), and only after the client asks it to: `authenticate` with method `agent-platform`, before `session/new`. Without
//! the call `session/new` answers "Authentication required".

use std::collections::HashMap;

/// agy's ACP method for Application Default Credentials (named `agent-platform`, Vertex AI's new name, in its answer to `initialize`).
const AGENT_PLATFORM: &str = "agent-platform";

/// The method an agent's environment asks to sign in with before its first session, if any: `agent-platform` when
/// `AGY_ADC_AUTH` is on. An agent with no such variable (the API key, or agy's own login) gets no extra step.
pub(super) fn authenticate_method(env: &HashMap<String, String>) -> Option<&'static str> {
    let on = env.get("AGY_ADC_AUTH").is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"));
    on.then_some(AGENT_PLATFORM)
}

/// The `authenticate` request's method and parameters.
pub(super) fn authenticate_request(method: &str) -> (&'static str, serde_json::Value) {
    ("authenticate", serde_json::json!({ "methodId": method }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(v: Option<&str>) -> HashMap<String, String> {
        v.map(|v| HashMap::from([("AGY_ADC_AUTH".to_string(), v.to_string())])).unwrap_or_default()
    }

    #[test]
    fn only_an_agent_that_asks_for_adc_authenticates() {
        assert_eq!(authenticate_method(&env(Some("true"))), Some("agent-platform"));
        assert_eq!(authenticate_method(&env(Some(" TRUE "))), Some("agent-platform"));
        assert_eq!(authenticate_method(&env(Some("1"))), Some("agent-platform"));
        assert_eq!(authenticate_method(&env(Some("false"))), None);
        assert_eq!(authenticate_method(&env(Some(""))), None);
        assert_eq!(authenticate_method(&env(None)), None, "the API-key route and agy's own sign-in need no step");
    }

    #[test]
    fn the_request_names_the_method() {
        let (method, params) = authenticate_request("agent-platform");
        assert_eq!(method, "authenticate");
        assert_eq!(params, serde_json::json!({ "methodId": "agent-platform" }));
    }
}
