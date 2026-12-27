// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which Google Cloud project an Antigravity launch bills on Vertex, so its turns are booked under that project's
//! monthly cap and wait for its owner's confirmation, whichever way the agent got onto Vertex.

use std::collections::HashMap;
use std::sync::Arc;

use crate::backend::agy_vertex::Running;
use crate::backend::run_identity::{self, RunIdentity};
use crate::backend::storage::store::Store;

/// Puts a launch on its Google route: the tokens of a Vault service account, else the agent's own account's sign-in,
/// else this computer's Google Cloud sign-in. Returns the token server, when there is one, the project the launch
/// bills on Vertex, when it does, and what the launch signs in with when that is not a linked account.
pub(super) fn at_launch(
    provider: &str,
    cli_path: &str,
    env: &mut HashMap<String, String>,
    block_id: &str,
    mstore: Option<&Store>,
    identity_store: Option<Arc<Store>>,
) -> Result<(Option<Running>, Option<String>, Option<RunIdentity>), String> {
    // An Antigravity CLI agent with a Vertex service account in the Vault is given tokens from it, not the key.
    let server = crate::backend::agy_vertex::at_launch(provider, env, block_id, mstore, identity_store)?;
    // An Antigravity CLI agent whose account folder holds a sign-in runs on it, whatever its own environment says.
    crate::backend::agy_signin::claim_signed_in_account(provider, env);
    // An Antigravity CLI agent with no sign-in of its own is given Google Cloud's, when this computer has one.
    crate::backend::agy_signin::apply_to_launch(provider, cli_path, env);
    let project = billed_project(provider, env, server.as_ref().map(Running::billing_project))?;
    if let Some(project) = &project {
        pin_billed_project(env, project);
    }
    // Published for Settings, where its owner confirms it (the service account route publishes its own).
    if let (None, Some(project)) = (&server, &project) {
        crate::backend::agy_vertex::publish_account_details(project, "");
    }
    let key_email = server.as_ref().map(|s| s.account().client_email.as_str());
    let var = |name: &str| std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let identity = run_identity::of_launch(provider, env, key_email, project.as_deref(), &var);
    Ok((server, project, identity))
}

/// Tells the harness the project it is booked under, so one that srv's own environment holds, which the harness would
/// inherit, is never billed in its place.
fn pin_billed_project(env: &mut HashMap<String, String>, project: &str) {
    env.insert("GOOGLE_CLOUD_QUOTA_PROJECT".to_string(), project.to_string());
    if env.get("GOOGLE_CLOUD_PROJECT").is_none_or(|v| v.trim().is_empty()) {
        env.insert("GOOGLE_CLOUD_PROJECT".to_string(), project.to_string());
    }
}

/// The project an `agy` launch with environment `env` bills: `served` when AgentMux serves it a service account's
/// tokens (`agy_vertex`), else the project its environment names when it asks agy to use Google Cloud's credentials
/// (`acp_auth`). `None` for a Google sign-in, a Gemini API key and every other harness. An error stops the launch: a
/// billed route whose project can't be told has no cap to be under.
fn billed_project(provider: &str, env: &HashMap<String, String>, served: Option<&str>) -> Result<Option<String>, String> {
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

    #[test]
    fn the_harness_is_told_the_booked_project_whatever_srvs_own_environment_holds() {
        std::env::set_var("GOOGLE_CLOUD_QUOTA_PROJECT", "srv-own-proj");
        std::env::set_var("GOOGLE_CLOUD_PROJECT", "srv-own-proj");
        let routes = [
            env(&[("AGY_ADC_AUTH", "true"), ("GOOGLE_CLOUD_PROJECT", "proj-a")]),
            env(&[("AGY_ADC_AUTH", "true"), ("GOOGLE_CLOUD_QUOTA_PROJECT", "proj-a")]),
            env(&[("AGY_ADC_AUTH", "true"), ("GOOGLE_CLOUD_PROJECT", "proj-a"), ("GOOGLE_CLOUD_QUOTA_PROJECT", " ")]),
        ];
        let seen: Vec<_> = routes
            .into_iter()
            .map(|mut launch| {
                let (_, booked, _) = at_launch("agy", "agy", &mut launch, "block-1", None, None).unwrap();
                // What the harness sees: the launch's own value, else srv's, which it inherits.
                let child = |name: &str| launch.get(name).cloned().or_else(|| std::env::var(name).ok());
                (booked, child("GOOGLE_CLOUD_QUOTA_PROJECT"), child("GOOGLE_CLOUD_PROJECT"))
            })
            .collect();
        std::env::remove_var("GOOGLE_CLOUD_QUOTA_PROJECT");
        std::env::remove_var("GOOGLE_CLOUD_PROJECT");
        let a = Some("proj-a".to_string());
        assert_eq!(seen, vec![(a.clone(), a.clone(), a.clone()); 3]);
    }
}
