// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether Gemini CLI has a sign-in, answered without running it: it has no status command, and takes `auth status`
//! as a prompt for the model.
//!
//! The routes are the CLI's own (0.74.1): an environment variable that picks one, a stored credential under
//! `<home>/.gemini` (`gemini-credentials.json`, or the older `oauth_creds.json`), or a `security.auth.selectedType`
//! in its `settings.json` whose credential lives outside that folder. Only that something is there is looked at:
//! its expiry is left to the CLI.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A non-empty value of one of these is a route on its own.
const KEY_VARS: [&str; 3] = ["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GEMINI_BASE_URL"];
/// One of these set to `true` is.
const SWITCH_VARS: [&str; 4] = ["GOOGLE_GENAI_USE_GCA", "GOOGLE_GENAI_USE_VERTEXAI", "CLOUD_SHELL", "GEMINI_CLI_USE_COMPUTE_ADC"];
const CREDENTIAL_FILES: [&str; 2] = ["gemini-credentials.json", "oauth_creds.json"];
/// The chosen types whose credential is not one of [`CREDENTIAL_FILES`].
const OUTSIDE_TYPES: [&str; 4] = ["vertex-ai", "compute-default-credentials", "cloud-shell", "gateway"];

fn is_gemini(cli_path: &str) -> bool {
    Path::new(cli_path).file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("gemini"))
}

fn chosen_outside(folder: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(folder.join("settings.json")) else { return false };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else { return false };
    let chosen = json.pointer("/security/auth/selectedType").and_then(|v| v.as_str());
    chosen.is_some_and(|c| OUTSIDE_TYPES.contains(&c))
}

fn answer(env: impl Fn(&str) -> Option<String>, home: Option<PathBuf>) -> bool {
    let set = |k: &str| env(k).is_some_and(|v| !v.trim().is_empty());
    if KEY_VARS.iter().any(|k| set(k)) || SWITCH_VARS.iter().any(|k| env(k).as_deref() == Some("true")) {
        return true;
    }
    let Some(home) = env("GEMINI_CLI_HOME").filter(|d| !d.is_empty()).map(PathBuf::from).or(home) else { return false };
    let folder = home.join(".gemini");
    CREDENTIAL_FILES.iter().any(|f| std::fs::metadata(folder.join(f)).is_ok_and(|m| m.is_file() && m.len() > 0))
        || chosen_outside(&folder)
}

/// Whether the Gemini CLI at `cli_path` is signed in, as it would be run with `auth_env` over this process's
/// environment; `None` for any other program.
pub fn signed_in(cli_path: &str, auth_env: &HashMap<String, String>) -> Option<bool> {
    if !is_gemini(cli_path) {
        return None;
    }
    let env = |k: &str| auth_env.get(k).cloned().or_else(|| std::env::var(k).ok());
    Some(answer(env, dirs::home_dir()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(home: &Path, vars: &[(&str, &str)]) -> bool {
        let vars: HashMap<&str, String> = vars.iter().map(|(k, v)| (*k, v.to_string())).collect();
        answer(|k| vars.get(k).cloned(), Some(home.to_path_buf()))
    }

    fn put(home: &Path, file: &str, body: &str) {
        std::fs::create_dir_all(home.join(".gemini")).unwrap();
        std::fs::write(home.join(".gemini").join(file), body).unwrap();
    }

    #[test]
    fn a_new_home_is_signed_out_and_a_stored_credential_signs_it_in() {
        for file in CREDENTIAL_FILES {
            let home = tempfile::tempdir().unwrap();
            assert!(!with(home.path(), &[]));
            put(home.path(), file, "");
            assert!(!with(home.path(), &[]), "an empty {file} is not a sign-in");
            put(home.path(), file, "opaque");
            assert!(with(home.path(), &[]), "{file}");
        }
    }

    #[test]
    fn the_environment_picks_a_route_on_its_own() {
        let home = tempfile::tempdir().unwrap();
        assert!(with(home.path(), &[("GEMINI_API_KEY", "k")]));
        assert!(with(home.path(), &[("GOOGLE_GENAI_USE_VERTEXAI", "true")]));
        assert!(!with(home.path(), &[("GOOGLE_GENAI_USE_VERTEXAI", "false"), ("GEMINI_API_KEY", " ")]));
    }

    #[test]
    fn a_chosen_type_counts_only_when_its_credential_lives_elsewhere() {
        let home = tempfile::tempdir().unwrap();
        put(home.path(), "settings.json", r#"{"security":{"auth":{"selectedType":"oauth-personal"}}}"#);
        assert!(!with(home.path(), &[]), "its credential would be in the folder");
        put(home.path(), "settings.json", r#"{"security":{"auth":{"selectedType":"vertex-ai"}}}"#);
        assert!(with(home.path(), &[]));
    }

    #[test]
    fn the_agents_own_home_is_the_one_looked_in() {
        let (own, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        put(own.path(), "oauth_creds.json", "x");
        assert!(with(other.path(), &[("GEMINI_CLI_HOME", own.path().to_str().unwrap())]));
    }

    #[test]
    fn only_gemini_is_answered_here() {
        assert!(is_gemini("/usr/bin/gemini") && is_gemini("C:/x/gemini.cmd"));
        assert!(!is_gemini("/opt/gemini/claude"));
        assert_eq!(signed_in("claude", &HashMap::new()), None);
    }
}
