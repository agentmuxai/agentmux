// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which Google Cloud project an Antigravity launch bills on Vertex, so its turns are booked under that project's
//! monthly cap and wait for its owner's confirmation, whichever way the agent got onto Vertex.

use std::collections::HashMap;

/// The project an `agy` launch with environment `env` bills: `served` when AgentMux serves it a service account's
/// tokens (`agy_vertex`), else the project its environment names when it asks agy to use Google Cloud's credentials
/// (`acp_auth`). `None` for a Google sign-in, a Gemini API key and every other harness. An error stops the launch: a
/// billed route whose project can't be told has no cap to be under.
pub(super) fn billed_project(provider: &str, env: &HashMap<String, String>, served: Option<&str>) -> Result<Option<String>, String> {
    if let Some(project) = served {
        return Ok(Some(project.to_string()));
    }
    if provider != "agy" || super::super::acp_auth::authenticate_method(env).is_none() {
        return Ok(None);
    }
    crate::backend::agy_vertex::named_project(env).map(Some).ok_or_else(|| {
        "This agent is set to use Google Cloud (AGY_ADC_AUTH) but names no project, so its spend can't be capped and it \
         was not started. Set GOOGLE_CLOUD_PROJECT in the agent's Environment."
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn the_project_picked_from_this_computers_google_cloud_sign_in_is_billed() {
        let picked: HashMap<String, String> =
            crate::backend::agy_signin::cloud_env("p-found").into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        assert_eq!(billed_project("agy", &picked, None), Ok(Some("p-found".to_string())));
    }

    #[test]
    fn a_hand_set_project_is_billed_and_a_quota_project_is_where() {
        let hand = env(&[("AGY_ADC_AUTH", "true"), ("GOOGLE_CLOUD_PROJECT", "proj-x")]);
        assert_eq!(billed_project("agy", &hand, None), Ok(Some("proj-x".to_string())));
        let quota = env(&[("AGY_ADC_AUTH", "1"), ("GOOGLE_CLOUD_PROJECT", "proj-x"), ("GOOGLE_CLOUD_QUOTA_PROJECT", "quota-proj")]);
        assert_eq!(billed_project("agy", &quota, None), Ok(Some("quota-proj".to_string())));
    }

    #[test]
    fn a_service_account_route_keeps_the_project_it_resolved() {
        let pointed = env(&[("AGY_ADC_AUTH", "true"), ("GOOGLE_CLOUD_PROJECT", "other")]);
        assert_eq!(billed_project("agy", &pointed, Some("acct-proj")), Ok(Some("acct-proj".to_string())));
    }

    #[test]
    fn a_google_sign_in_a_key_and_another_harness_bill_no_project() {
        for untouched in [
            env(&[]),
            env(&[("GEMINI_API_KEY", "k")]),
            env(&[("GOOGLE_CLOUD_PROJECT", "workspace-proj")]),
            env(&[("AGY_ADC_AUTH", "false"), ("GOOGLE_CLOUD_PROJECT", "proj-x")]),
        ] {
            assert_eq!(billed_project("agy", &untouched, None), Ok(None), "{untouched:?}");
        }
        let adc = env(&[("AGY_ADC_AUTH", "true"), ("GOOGLE_CLOUD_PROJECT", "proj-x")]);
        assert_eq!(billed_project("grok", &adc, None), Ok(None));
    }

    #[test]
    fn a_billed_route_with_no_project_is_not_started_and_says_what_to_set() {
        let why = billed_project("agy", &env(&[("AGY_ADC_AUTH", "true"), ("GOOGLE_CLOUD_PROJECT", " ")]), None).unwrap_err();
        assert!(why.contains("GOOGLE_CLOUD_PROJECT") && why.contains("not started"), "{why}");
    }
}
