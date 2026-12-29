// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a Gemini CLI agent has a way to sign in.
//!
//! The CLI has no sign-in command and no status command: words given to it are a prompt for the model. So nothing is run.
//! What it would sign in with is looked for instead: a variable in the agent's environment, a saved key or sign-in file, a
//! choice in its settings. Only that each is there is looked at; no key or credential is read.
//!
//! The CLI saves a key or a sign-in in the system's keychain where it uses one, and in a file otherwise. The keychain is not
//! read (on macOS that can put a prompt in front of the person), so a saved way in that was chosen with no file to show for
//! it is "can't tell", which holds no agent back. So is an `.env` file the CLI would load, which is not opened either.
//! "Signed out" is only for nothing chosen and nothing there.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use agentmux_common::sign_in::SignIn;

/// The folder the agent runs in, sent with the check so that a project's `.env` is seen. Not a variable of the CLI's.
pub const CHECK_CWD_VAR: &str = "AGENTMUX_CHECK_CWD";

/// The files the CLI saves a key or a Google sign-in in when it does not use the keychain, under its `.gemini` folder.
const SAVED_FILES: [&str; 2] = ["gemini-credentials.json", "oauth_creds.json"];

/// The settings choices that use a key or a sign-in the CLI saved: in one of [`SAVED_FILES`], or in the keychain.
const USES_SOMETHING_SAVED: [&str; 2] = ["gemini-api-key", "oauth-personal"];

/// What the settings file chooses.
enum Chosen {
    Nothing,
    /// A way in that needs nothing saved here: Vertex AI, this machine's Google credentials, a gateway, or a sign-in of the
    /// organisation's own.
    NothingSaved,
    Saved,
}

pub fn is_gemini_cli(cli_path: &str) -> bool {
    Path::new(cli_path)
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case("gemini"))
}

/// What was found for the agent whose environment is `auth_env` (over this process's, which the CLI inherits), and how.
pub fn check(auth_env: &HashMap<String, String>) -> (SignIn, Option<&'static str>) {
    check_in(auth_env, |name| std::env::var(name).ok(), agentmux_common::home::dir())
}

fn check_in(
    auth_env: &HashMap<String, String>,
    inherited: impl Fn(&str) -> Option<String>,
    user_home: Option<PathBuf>,
) -> (SignIn, Option<&'static str>) {
    let var = |name: &str| {
        auth_env
            .get(name)
            .cloned()
            .or_else(|| inherited(name))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let on = |name: &str| var(name).as_deref() == Some("true");
    let found = |how| (SignIn::SignedIn, Some(how));

    if var("GEMINI_API_KEY").is_some() {
        return found("API key");
    }
    if on("GOOGLE_GENAI_USE_VERTEXAI") {
        return found("Vertex AI");
    }
    if on("GOOGLE_GENAI_USE_GCA")
        || on("GEMINI_CLI_USE_COMPUTE_ADC")
        || on("CLOUD_SHELL")
        || var("GOOGLE_GEMINI_BASE_URL").is_some()
    {
        return found("set in the environment");
    }

    let Some(home) = cli_home(var("GEMINI_CLI_HOME"), user_home) else {
        return (SignIn::Unknown, None);
    };
    let folder = home.join(".gemini");
    let mut cannot_tell = false;
    for name in SAVED_FILES {
        match std::fs::metadata(folder.join(name)) {
            Ok(meta) if meta.is_file() && meta.len() > 0 => return found("credential file"),
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => cannot_tell = true,
        }
    }
    match chosen_in_settings(&folder.join("settings.json")) {
        Some(Chosen::NothingSaved) => return found("set in settings"),
        Some(Chosen::Nothing) => {}
        // Saved, with no file: it may be in the keychain.
        Some(Chosen::Saved) | None => cannot_tell = true,
    }
    let project = project_dir(auth_env);
    if cannot_tell || has_env_file(&home, project.as_deref()) {
        return (SignIn::Unknown, None);
    }
    (SignIn::SignedOut, None)
}

/// The CLI's home: the one set for it, with a `~` expanded as the launch expands it, else the person's.
fn cli_home(set: Option<String>, user_home: Option<PathBuf>) -> Option<PathBuf> {
    set.map(|v| crate::backend::base::expand_home_dir_safe(&v))
        .or(user_home)
}

/// The folder the agent runs in, as sent with the check: the pane writes it as the launch takes it, so maybe with a `~`.
fn project_dir(auth_env: &HashMap<String, String>) -> Option<PathBuf> {
    let sent = auth_env
        .get(CHECK_CWD_VAR)
        .map(|d| d.trim())
        .filter(|d| !d.is_empty())?;
    Some(crate::backend::base::expand_home_dir_safe(sent))
}

/// The way in the settings file chooses. `None` when the file is there and can't be read.
fn chosen_in_settings(path: &Path) -> Option<Chosen> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Some(Chosen::Nothing),
        Err(_) => return None,
    };
    let settings: serde_json::Value = serde_json::from_str(&text).ok()?;
    let auth = &settings["security"]["auth"];
    if auth["useExternal"].as_bool() == Some(true) {
        return Some(Chosen::NothingSaved);
    }
    Some(match auth["selectedType"].as_str() {
        None | Some("") => Chosen::Nothing,
        Some(choice) if USES_SOMETHING_SAVED.contains(&choice) => Chosen::Saved,
        Some(_) => Chosen::NothingSaved,
    })
}

/// Whether there is an `.env` file the CLI could load: in its own home, or in the agent's folder or one above it.
fn has_env_file(home: &Path, project: Option<&Path>) -> bool {
    let holds =
        |dir: &Path| dir.join(".env").is_file() || dir.join(".gemini").join(".env").is_file();
    holds(home) || project.is_some_and(|dir| dir.ancestors().any(holds))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(env: &[(&str, &str)], home: &Path) -> (SignIn, Option<&'static str>) {
        let env = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        check_in(&env, |_| None, Some(home.to_path_buf()))
    }

    fn home_with(file: &str, content: &str) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
        home
    }

    #[test]
    fn the_agents_folder_may_be_written_with_a_tilde() {
        let env = HashMap::from([(CHECK_CWD_VAR.to_string(), "~/agents/a".to_string())]);
        let dir = project_dir(&env).unwrap();
        assert!(
            !dir.starts_with("~") && dir.ends_with("agents/a"),
            "{dir:?}"
        );
    }

    #[test]
    fn the_clis_own_folder_may_be_written_with_a_tilde() {
        let home = cli_home(Some("~/gemini-home".to_string()), None).unwrap();
        assert!(
            !home.starts_with("~") && home.ends_with("gemini-home"),
            "{home:?}"
        );
    }

    #[test]
    fn nothing_there_is_signed_out() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(ask(&[], home.path()), (SignIn::SignedOut, None));
        assert_eq!(
            ask(
                &[
                    ("GEMINI_API_KEY", " "),
                    ("GOOGLE_GENAI_USE_VERTEXAI", "false")
                ],
                home.path()
            ),
            (SignIn::SignedOut, None)
        );
    }

    #[test]
    fn a_way_in_set_in_the_environment_is_enough() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            ask(&[("GEMINI_API_KEY", "vault:k")], home.path()),
            (SignIn::SignedIn, Some("API key"))
        );
        assert_eq!(
            ask(&[("GOOGLE_GENAI_USE_VERTEXAI", "true")], home.path()).0,
            SignIn::SignedIn
        );
        assert_eq!(
            ask(&[("GEMINI_CLI_USE_COMPUTE_ADC", "true")], home.path()).0,
            SignIn::SignedIn
        );
        let inherited = check_in(
            &HashMap::new(),
            |n| (n == "GEMINI_API_KEY").then(|| "k".to_string()),
            Some(home.path().to_path_buf()),
        );
        assert_eq!(inherited.0, SignIn::SignedIn);
    }

    #[test]
    fn a_saved_file_counts_when_it_holds_anything_and_is_looked_for_in_the_agents_own_folder() {
        for file in [
            ".gemini/gemini-credentials.json",
            ".gemini/oauth_creds.json",
        ] {
            let home = home_with(file, "opaque");
            assert_eq!(
                ask(&[], home.path()),
                (SignIn::SignedIn, Some("credential file")),
                "{file}"
            );
            let elsewhere = tempfile::tempdir().unwrap();
            let own = [("GEMINI_CLI_HOME", elsewhere.path().to_str().unwrap())];
            assert_eq!(
                ask(&own, home.path()).0,
                SignIn::SignedOut,
                "another folder's sign-in is not this agent's"
            );
        }
        assert_eq!(
            ask(&[], home_with(".gemini/oauth_creds.json", "").path()).0,
            SignIn::SignedOut
        );
    }

    #[test]
    fn a_settings_choice_counts_and_one_saved_where_it_is_not_looked_for_is_unknown() {
        let settings = |choice: &str| {
            home_with(
                ".gemini/settings.json",
                &format!(r#"{{"security":{{"auth":{{"selectedType":"{choice}"}}}}}}"#),
            )
        };
        assert_eq!(
            ask(&[], settings("vertex-ai").path()),
            (SignIn::SignedIn, Some("set in settings"))
        );
        for saved in USES_SOMETHING_SAVED {
            assert_eq!(
                ask(&[], settings(saved).path()),
                (SignIn::Unknown, None),
                "{saved}: it may be in the keychain"
            );
        }
        assert_eq!(ask(&[], settings("").path()).0, SignIn::SignedOut);
        assert_eq!(
            ask(
                &[],
                home_with(".gemini/settings.json", r#"{"theme":"dark"}"#).path()
            )
            .0,
            SignIn::SignedOut
        );
    }

    #[test]
    fn what_cannot_be_read_is_unknown_not_signed_out() {
        assert_eq!(
            ask(
                &[],
                home_with(".gemini/settings.json", "// a comment\n{}").path()
            )
            .0,
            SignIn::Unknown
        );
        assert_eq!(ask(&[], home_with(".env", "A=1").path()).0, SignIn::Unknown);
        assert_eq!(
            ask(&[], home_with(".gemini/.env", "A=1").path()).0,
            SignIn::Unknown
        );
        let project = home_with(".env", "A=1");
        let below = project.path().join("sub");
        std::fs::create_dir_all(&below).unwrap();
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            ask(&[(CHECK_CWD_VAR, below.to_str().unwrap())], home.path()).0,
            SignIn::Unknown
        );
    }
}
