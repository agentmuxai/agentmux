// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The folder of its own an Antigravity CLI (`agy`) agent runs in when it is given a Gemini API key.
//!
//! agy reads a Gemini API key only with `"modelProvider": "gemini"` in `antigravity-cli/settings.json` of its home, and the key
//! itself only from `GEMINI_API_KEY` in its environment (the person writes it in My Agents as `GEMINI_API_KEY=vault:<entry id>`;
//! the launch puts the Vault entry's value in, and it is written to no file). agy's home is `~/.gemini` and moves only by a flag,
//! `--gemini-dir`. So an agent with a key gets a folder of its own (under its account's agy folder, or, with no account, under
//! AgentMux's data folder), and the flag naming it; the setting is written there and the person's own `~/.gemini` (their
//! sign-in, their settings) is never touched. A key that cannot be used stops the launch with the reason: the agent never
//! quietly runs on the machine's own Google sign-in instead.
//!
//! An agent with no key keeps `~/.gemini`: its sign-in is the one `agy login` made, as before.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

/// The name of the account's folder in the launch environment (`providers/agy.rs`).
const ACCOUNT_VAR: &str = "AGENTMUX_AGY_HOME";
/// agy's settings file, inside its home.
const SETTINGS: [&str; 2] = ["antigravity-cli", "settings.json"];

/// The arguments of an `agy acp` launch: `args` as they are, and for an agent that holds a Gemini API key, the folder of its own
/// (`--gemini-dir`), made with the setting that makes agy use the key. Any other harness, and an agent with no key, keep `args`.
/// An error stops the launch: started on `~/.gemini` with a key it would not use, or on a half-made folder, the agent would
/// answer from the person's own sign-in.
/// `env` is the launch environment (a Vault reference already put in), `own` the agent's own: a key that is in `own` and not in
/// `env` is one the launch could not read.
pub(super) fn launch_args(provider: &str, env: &HashMap<String, String>, own: &HashMap<String, String>, args: Vec<String>) -> Result<Vec<String>, String> {
    launch_args_in(provider, env, own, args, &crate::backend::base::get_mux_data_dir().join("agy-keys"))
}

/// [`launch_args`] with `keys_dir` as the place of an agent's folder when it has a key and no account.
fn launch_args_in(provider: &str, env: &HashMap<String, String>, own: &HashMap<String, String>, args: Vec<String>, keys_dir: &std::path::Path) -> Result<Vec<String>, String> {
    if provider != "agy" {
        return Ok(args);
    }
    let named = |key: &str| env.get(key).map(|v| v.trim()).filter(|v| !v.is_empty());
    let Some(_key) = named("GEMINI_API_KEY") else {
        if own.get("GEMINI_API_KEY").is_some_and(|v| !v.trim().is_empty()) {
            return Err("This agent's Gemini API key could not be read (its Vault entry is missing, or is not shared with this agent), so it was not started: it would have run on this computer's own Google sign-in instead. Fix the key in the agent's Environment, or remove it.".to_string());
        }
        // An agent bound to an account of its own (no key): that account's folder is agy's whole home.
        return Ok(match named(ACCOUNT_VAR).filter(|_| crate::backend::agy_signin::has_own_account(env)) {
            Some(folder) => account_args(args, folder),
            None => args,
        });
    };
    let uid = named("AGENTMUX_AGENT_UID").ok_or("This agent has a Gemini API key but no id to name its Antigravity folder by, so the key cannot be used.")?;
    let account = named(ACCOUNT_VAR).map(str::to_string).unwrap_or_else(|| keys_dir.to_string_lossy().into_owned());
    let folder = agent_folder(&account, uid).ok_or("This agent has no id to name its Antigravity folder by.")?;
    prepare(&folder).map_err(|e| format!("This agent's own Antigravity folder could not be prepared: {e}."))?;
    let mut args = args;
    args.push(format!("--gemini-dir={}", folder.display()));
    Ok(args)
}

/// `args` with the account's folder as agy's home. The folder is made first: agy fails on a home that is not there.
fn account_args(mut args: Vec<String>, folder: &str) -> Vec<String> {
    let _ = std::fs::create_dir_all(folder);
    args.push(format!("--gemini-dir={folder}"));
    args
}

/// `<account folder>/agents/<the agent's uid, as file name characters>`.
fn agent_folder(account: &str, uid: &str) -> Option<PathBuf> {
    let name: String = uid.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(64).collect();
    (!name.is_empty()).then(|| PathBuf::from(account).join("agents").join(name))
}

/// The folder, with `modelProvider: gemini` in its settings. The other keys of a settings file already there are kept; a file
/// that is not a JSON object is an error, never overwritten.
fn prepare(folder: &std::path::Path) -> std::io::Result<()> {
    let file = SETTINGS.iter().fold(folder.to_path_buf(), |p, part| p.join(part));
    std::fs::create_dir_all(file.parent().unwrap_or(folder))?;
    let mut settings = match std::fs::read_to_string(&file) {
        Ok(text) if text.trim().is_empty() => json!({}),
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "its settings.json is not a JSON object"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e),
    };
    if settings["modelProvider"] == "gemini" {
        return Ok(());
    }
    settings["modelProvider"] = json!("gemini");
    std::fs::write(&file, serde_json::to_string_pretty(&settings).unwrap_or_default() + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn base() -> Vec<String> {
        vec!["acp".to_string(), "--disable-telemetry".to_string()]
    }

    #[test]
    fn an_agent_with_a_key_gets_a_folder_of_its_own_with_the_setting() {
        let dir = tempfile::tempdir().unwrap();
        let account = dir.path().join("agy");
        let env = env_of(&[("GEMINI_API_KEY", "secret-key-value"), ("AGENTMUX_AGY_HOME", account.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "u-1")]);
        let args = launch_args_in("agy", &env, &env, base(), std::path::Path::new("unused")).unwrap();
        let folder = account.join("agents").join("u-1");
        assert_eq!(args, vec!["acp".to_string(), "--disable-telemetry".to_string(), format!("--gemini-dir={}", folder.display())]);
        let settings: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("antigravity-cli").join("settings.json")).unwrap()).unwrap();
        assert_eq!(settings, json!({ "modelProvider": "gemini" }));
        // The key is in the environment only: no file of the folder holds it.
        assert!(!std::fs::read_to_string(folder.join("antigravity-cli").join("settings.json")).unwrap().contains("secret-key-value"));
    }

    #[test]
    fn the_keys_a_settings_file_already_has_are_kept_and_a_file_that_is_not_an_object_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let account = dir.path().join("agy");
        let env = env_of(&[("GEMINI_API_KEY", "k"), ("AGENTMUX_AGY_HOME", account.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "u")]);
        let file = account.join("agents").join("u").join("antigravity-cli").join("settings.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{\"theme\":\"dark\"}").unwrap();
        launch_args_in("agy", &env, &env, base(), std::path::Path::new("unused")).unwrap();
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(kept, json!({ "theme": "dark", "modelProvider": "gemini" }));
        std::fs::write(&file, "[1,2]").unwrap();
        assert!(launch_args_in("agy", &env, &env, base(), std::path::Path::new("unused")).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[1,2]");
    }

    /// The agent's own environment names only the account's folder (no switch for file storage): once the account has signed in
    /// the launch still names that folder as agy's home, so agy finds the token the sign-in wrote.
    #[test]
    fn an_agent_whose_account_has_signed_in_launches_on_the_account_folder_though_its_environment_lacks_the_switch() {
        let dir = tempfile::tempdir().unwrap();
        let account = dir.path().join("acct").join("agy");
        std::fs::create_dir_all(account.join("antigravity-cli")).unwrap();
        std::fs::write(account.join("antigravity-cli").join("antigravity-oauth-token"), "{}").unwrap();
        let mut env = env_of(&[("AGENTMUX_AGY_HOME", account.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "u")]);
        crate::backend::agy_signin::claim_signed_in_account("agy", &mut env);
        let args = launch_args_in("agy", &env, &env, base(), std::path::Path::new("unused")).unwrap();
        assert_eq!(args, vec!["acp".to_string(), "--disable-telemetry".to_string(), format!("--gemini-dir={}", account.display())]);
        assert_eq!(env.get("AGY_CLI_FORCE_FILE_TOKEN_STORAGE").map(String::as_str), Some("1"), "agy reads the token file only with it");

        // Before any sign-in the folder holds nothing: the launch is as it was.
        let fresh = dir.path().join("other").join("agy");
        let mut env = env_of(&[("AGENTMUX_AGY_HOME", fresh.to_str().unwrap()), ("AGENTMUX_AGENT_UID", "u")]);
        crate::backend::agy_signin::claim_signed_in_account("agy", &mut env);
        assert_eq!(launch_args_in("agy", &env, &env, base(), std::path::Path::new("unused")).unwrap(), base());
    }

    #[test]
    fn an_agent_on_an_account_of_its_own_runs_in_that_accounts_folder() {
        let dir = tempfile::tempdir().unwrap();
        let account = dir.path().join("acct").join("agy");
        let env = env_of(&[("AGENTMUX_AGY_HOME", account.to_str().unwrap()), ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1"), ("AGENTMUX_AGENT_UID", "u")]);
        let args = launch_args_in("agy", &env, &env, base(), std::path::Path::new("unused")).unwrap();
        assert_eq!(args, vec!["acp".to_string(), "--disable-telemetry".to_string(), format!("--gemini-dir={}", account.display())]);
        assert!(account.is_dir(), "the folder is made");
        assert!(!account.join("agents").exists(), "no per-agent folder: the account is the home");
        // With a hand-set key the agent keeps the folder of its own for the key.
        let keyed = env_of(&[("GEMINI_API_KEY", "k"), ("AGENTMUX_AGY_HOME", account.to_str().unwrap()), ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1"), ("AGENTMUX_AGENT_UID", "u")]);
        let args = launch_args_in("agy", &keyed, &keyed, base(), std::path::Path::new("unused")).unwrap();
        assert_eq!(args.iter().filter(|a| a.starts_with("--gemini-dir=")).count(), 1);
        assert!(account.join("agents").join("u").is_dir());
    }

    /// A key-only agent (no account of its own) is given a folder under AgentMux's data folder; it used to be ignored, and the agent
    /// ran on the machine's own Google sign-in.
    #[test]
    fn a_key_only_agent_gets_a_folder_of_its_own_under_the_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        let keys = dir.path().join("agy-keys");
        let env = env_of(&[("GEMINI_API_KEY", "secret-key-value"), ("AGENTMUX_AGENT_UID", "u-1")]);
        let args = launch_args_in("agy", &env, &env, base(), &keys).unwrap();
        let folder = keys.join("agents").join("u-1");
        assert_eq!(args.last(), Some(&format!("--gemini-dir={}", folder.display())));
        let file = folder.join("antigravity-cli").join("settings.json");
        assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(file).unwrap()).unwrap(), json!({ "modelProvider": "gemini" }));
    }

    /// A key that cannot be used stops the launch with the reason, never a quiet run on the machine's own sign-in.
    #[test]
    fn a_key_that_cannot_be_used_stops_the_launch_and_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let unread = env_of(&[("GEMINI_API_KEY", ""), ("AGENTMUX_AGENT_UID", "u")]);
        let own = env_of(&[("GEMINI_API_KEY", "vault:an-entry"), ("AGENTMUX_AGENT_UID", "u")]);
        let why = launch_args_in("agy", &unread, &own, base(), dir.path()).unwrap_err();
        assert!(why.contains("Gemini API key could not be read"), "{why}");
        let no_id = env_of(&[("GEMINI_API_KEY", "k")]);
        let why = launch_args_in("agy", &no_id, &no_id, base(), dir.path()).unwrap_err();
        assert!(why.contains("no id"), "{why}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nothing was made");
    }

    #[test]
    fn an_agent_with_no_key_and_any_other_harness_keep_their_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_str().unwrap();
        let keyless = env_of(&[("AGENTMUX_AGY_HOME", home), ("AGENTMUX_AGENT_UID", "u")]);
        assert_eq!(launch_args_in("agy", &keyless, &keyless, base(), std::path::Path::new("unused")).unwrap(), base());
        let empty_key = env_of(&[("GEMINI_API_KEY", " "), ("AGENTMUX_AGY_HOME", home), ("AGENTMUX_AGENT_UID", "u")]);
        assert_eq!(launch_args_in("agy", &empty_key, &empty_key, base(), std::path::Path::new("unused")).unwrap(), base(), "a Vault reference that was refused leaves the key empty");
        let keyed = env_of(&[("GEMINI_API_KEY", "k"), ("AGENTMUX_AGY_HOME", home), ("AGENTMUX_AGENT_UID", "u")]);
        assert_eq!(launch_args_in("gemini", &keyed, &keyed, base(), std::path::Path::new("unused")).unwrap(), base());
        assert!(!dir.path().join("agents").exists(), "nothing was made");
    }
}
