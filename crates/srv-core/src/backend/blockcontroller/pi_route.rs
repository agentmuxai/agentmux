// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The files of a Pi agent on a model route (SPEC_MODEL_ROUTES_ON_EVERY_HARNESS_2026_12_09.md).
//!
//! Pi takes a custom endpoint from `models.json` in `PI_CODING_AGENT_DIR`, which is the account's. So an agent on a route
//! gets a folder of its own (`route_home`) with that file and a `settings.json`: the account's settings, with the route's
//! model as the default and the only enabled one. Sessions stay where the account keeps them, so a conversation carries
//! over to the route and back. The folder holds no sign-in. Checked on pi 1.8.0 through pi-acp 0.0.36 against a local
//! stand-in for the gateway.

use crate::backend::model_gateway::launch::{PI_PROVIDER, ROUTE_FILE_VAR, ROUTE_MODEL_VAR};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;

/// Run on the spawn env before `pi-acp` starts. An agent with no route is left as it is. For one on a route, an error
/// stops the launch: started without these files Pi would use the account's own sign-in while the pane named the route.
pub(super) fn prepare_home(env: &mut HashMap<String, String>) -> Result<(), String> {
    let named = |key: &str| env.get(key).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let Some(models) = named(ROUTE_FILE_VAR) else { return Ok(()) };
    let failed = |why: &str| format!("This agent runs on a model route, and Pi's setup for it could not be written: {why}.");
    let model = named(ROUTE_MODEL_VAR).ok_or_else(|| failed("no model is named"))?;
    let shared = named("PI_CODING_AGENT_DIR").ok_or_else(|| failed("PI_CODING_AGENT_DIR is not set"))?;
    let home = super::route_home::of_agent(&shared, &named("AGENTMUX_AGENT_UID").unwrap_or_default())
        .ok_or_else(|| failed("the agent has no id to keep it under"))?;
    let own = std::fs::read_to_string(Path::new(&shared).join("settings.json")).ok();
    let settings = settings(own.as_deref(), &model, Path::new(&shared));
    let write = |name: &str, text: &str| agentmux_common::settings_file::write_atomic(&home.join(name), text.as_bytes());
    std::fs::create_dir_all(&home)
        .and_then(|()| write("models.json", &models))
        .and_then(|()| write("settings.json", &settings))
        .map_err(|e| failed(&e.to_string()))?;
    env.insert("PI_CODING_AGENT_DIR".to_string(), home.to_string_lossy().into_owned());
    Ok(())
}

/// The account's `settings.json` (`own`) with the route's model picked and the account's session folder named.
pub(super) fn settings(own: Option<&str>, model: &str, shared: &Path) -> String {
    let mut settings = own.and_then(|text| serde_json::from_str::<Value>(text).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    // A session folder the person set is kept; Pi reads a relative one from the settings' own folder, which moves here.
    let sessions = match settings["sessionDir"].as_str().map(str::trim).filter(|d| !d.is_empty()) {
        Some(own) if own.starts_with('~') => own.to_string(),
        Some(own) => shared.join(own).to_string_lossy().into_owned(),
        None => shared.join("sessions").to_string_lossy().into_owned(),
    };
    settings["sessionDir"] = json!(sessions);
    settings["defaultProvider"] = json!(PI_PROVIDER);
    settings["defaultModel"] = json!(model);
    settings["enabledModels"] = json!([format!("{PI_PROVIDER}/{model}")]);
    settings.to_string()
}

/// Pi checks `pi.dev` for a newer version at start and says so in the pane's first message. The harness is pinned, so the line
/// is noise; an agent that set the variable itself keeps its value.
pub(super) fn skip_version_check(env: &mut HashMap<String, String>) {
    env.entry("PI_SKIP_VERSION_CHECK".to_string()).or_insert_with(|| "1".to_string());
}

/// The line that gives a tool command the AWS profile (a brokered grant's name) without Pi's own environment holding it: Pi
/// offers Amazon Bedrock, and makes it its default model, whenever `AWS_PROFILE` is set, so the profile is set per command
/// (`shellCommandPrefix`) and not for the process.
const PROFILE_LINE: &str = "export AWS_PROFILE=";

/// `settings` (Pi's `settings.json`, if there is one) with `profile` set for every tool command Pi runs. A line this put in an
/// earlier launch is replaced; a prefix the person set is kept after it.
pub(super) fn with_aws_profile(settings: Option<&str>, profile: &str) -> String {
    let mut settings = settings.and_then(|text| serde_json::from_str::<Value>(text).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let kept = settings["shellCommandPrefix"].as_str().unwrap_or("").lines().filter(|l| !l.starts_with(PROFILE_LINE)).collect::<Vec<_>>().join("\n");
    let quoted = format!("'{}'", profile.replace('\'', "'\\''"));
    let line = format!("{PROFILE_LINE}{quoted}");
    settings["shellCommandPrefix"] = json!(if kept.trim().is_empty() { line } else { format!("{line}\n{kept}") });
    settings.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route_env(shared: &Path) -> HashMap<String, String> {
        [
            (ROUTE_FILE_VAR, r#"{"providers":{}}"#),
            (ROUTE_MODEL_VAR, "a/model"),
            ("AGENTMUX_AGENT_UID", "uid-1"),
            ("PI_CODING_AGENT_DIR", shared.to_str().unwrap()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    #[test]
    fn an_agent_on_a_route_gets_a_folder_of_its_own_and_keeps_the_accounts_sessions() {
        let shared = tempfile::tempdir().unwrap();
        let account_settings = r#"{"theme":"mine","defaultProvider":"anthropic"}"#;
        std::fs::write(shared.path().join("settings.json"), account_settings).unwrap();
        let mut env = route_env(shared.path());
        prepare_home(&mut env).unwrap();
        let home = shared.path().join("agents").join("uid-1");
        assert_eq!(env["PI_CODING_AGENT_DIR"], home.to_string_lossy());
        assert_eq!(std::fs::read_to_string(home.join("models.json")).unwrap(), r#"{"providers":{}}"#);
        let written: Value = serde_json::from_str(&std::fs::read_to_string(home.join("settings.json")).unwrap()).unwrap();
        assert_eq!(written["theme"], "mine");
        assert_eq!((written["defaultProvider"].as_str(), written["defaultModel"].as_str()), (Some("agentmux"), Some("a/model")));
        assert_eq!(written["enabledModels"], json!(["agentmux/a/model"]));
        assert_eq!(written["sessionDir"], shared.path().join("sessions").to_string_lossy().as_ref());
        assert_eq!(std::fs::read_to_string(shared.path().join("settings.json")).unwrap(), account_settings, "the account's own is not written");
    }

    #[test]
    fn the_aws_profile_goes_to_tool_commands_and_is_replaced_not_stacked() {
        let first = with_aws_profile(Some(r#"{"theme":"mine","shellCommandPrefix":"export CI=1"}"#), "reader");
        let v: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(v["theme"], "mine");
        assert_eq!(v["shellCommandPrefix"], "export AWS_PROFILE='reader'\nexport CI=1");
        let again: Value = serde_json::from_str(&with_aws_profile(Some(&first), "other")).unwrap();
        assert_eq!(again["shellCommandPrefix"], "export AWS_PROFILE='other'\nexport CI=1");
        let bare: Value = serde_json::from_str(&with_aws_profile(None, "a'b")).unwrap();
        assert_eq!(bare["shellCommandPrefix"], "export AWS_PROFILE='a'\\''b'");
    }

    #[test]
    fn the_version_check_is_off_unless_the_agent_said_otherwise() {
        let mut env = HashMap::new();
        skip_version_check(&mut env);
        assert_eq!(env["PI_SKIP_VERSION_CHECK"], "1");
        let mut own = HashMap::from([("PI_SKIP_VERSION_CHECK".to_string(), "0".to_string())]);
        skip_version_check(&mut own);
        assert_eq!(own["PI_SKIP_VERSION_CHECK"], "0");
    }

    #[test]
    fn a_session_folder_the_person_set_is_still_theirs() {
        let shared = Path::new("/account");
        let said = |own: &str| serde_json::from_str::<Value>(&settings(Some(own), "m", shared)).unwrap()["sessionDir"].as_str().unwrap().to_string();
        assert_eq!(said(r#"{"sessionDir":"~/mine"}"#), "~/mine");
        assert_eq!(said(r#"{"sessionDir":"kept"}"#), shared.join("kept").to_string_lossy());
        assert_eq!(said("not json"), shared.join("sessions").to_string_lossy());
    }

    #[test]
    fn no_route_changes_nothing_and_a_route_that_cannot_be_set_up_stops_the_launch() {
        let shared = tempfile::tempdir().unwrap();
        let mut env = route_env(shared.path());
        env.remove(ROUTE_FILE_VAR);
        let before = env.clone();
        prepare_home(&mut env).unwrap();
        assert_eq!(env, before);
        assert!(!shared.path().join("agents").exists());
        for missing in [ROUTE_MODEL_VAR, "PI_CODING_AGENT_DIR", "AGENTMUX_AGENT_UID"] {
            let mut env = route_env(shared.path());
            env.remove(missing);
            assert!(prepare_home(&mut env).unwrap_err().starts_with("This agent runs on a model route"), "{missing}");
        }
    }
}
