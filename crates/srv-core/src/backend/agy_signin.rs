// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which sign-in an Antigravity CLI (`agy`) agent uses, found by AgentMux so the person types no variable.
//!
//! In this order:
//! 1. agy's own Google sign-in (`agy` or `agy acp --login`). agy keeps it, in a store of its own; AgentMux never reads or copies
//!    it. `agy usage` is the question to ask: it exits 0 with the account's quota when signed in, and 1 with "Please sign in"
//!    when not.
//! 2. Google Cloud's Application Default Credentials on this machine, with a project AgentMux can read from gcloud's own
//!    configuration: the launch gets the variables agy needs for that route (`cloud_env`) from AgentMux, never from the
//!    person's environment list. Picking the route checks only that those credentials exist; the address their file names, if
//!    it names one, is read for the account chip (`run_identity`), and nothing else of the file.
//! 3. Neither: the sign-in panel (`agy acp --login`), and the agent starts once it succeeds.
//!
//! A person who chose a route by hand (a Gemini API key, `AGY_ADC_AUTH`, or `GOOGLE_CLOUD_PROJECT` in the agent's environment)
//! keeps it: nothing is picked for them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The Vertex location `agy`'s `agent-platform` method is given.
const LOCATION: &str = "global";

/// The switch that makes agy keep its sign-in in a file of its own home instead of the operating system's credential store.
/// Every launch and every sign-in of an agent's own account sets it (the account's folder then holds the account alone).
pub const FILE_STORAGE_VAR: &str = "AGY_CLI_FORCE_FILE_TOKEN_STORAGE";
/// The launch environment's name for the folder of the agent's own account (set when one is bound).
pub const ACCOUNT_DIR_VAR: &str = "AGENTMUX_AGY_HOME";

/// The agent is bound to an account of its own: a folder of its own to sign in to, not the machine's.
pub fn has_own_account(env: &HashMap<String, String>) -> bool {
    env.get(ACCOUNT_DIR_VAR).is_some_and(|v| !v.trim().is_empty()) && env.get(FILE_STORAGE_VAR).is_some_and(|v| v.trim() == "1")
}

/// The file agy keeps an account's sign-in in, inside the account's folder (with [`FILE_STORAGE_VAR`] set).
const TOKEN_FILE: [&str; 2] = ["antigravity-cli", "antigravity-oauth-token"];

/// When agy last wrote the sign-in in an account's folder, and how long that file is. A rejected sign-in's file is still
/// there, so only a different answer shows that a reconnect wrote a new one. `None` when the folder holds none.
pub fn sign_in_stamp(dir: &Path) -> Option<String> {
    let file = std::fs::metadata(dir.join(TOKEN_FILE[0]).join(TOKEN_FILE[1])).ok()?;
    let written = file.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{}:{}", written.as_nanos(), file.len()))
}

/// An agy agent whose account folder (`AGENTMUX_AGY_HOME`) holds a sign-in runs on it: the launch sets [`FILE_STORAGE_VAR`] (the
/// sign-in wrote its token to a file because it was made with the switch, and agy reads that file only with it) so
/// [`has_own_account`] holds and `agy_home` names the folder as agy's home. Without this a launch on an agent whose own
/// environment lacked the switch started agy on the machine's `~/.gemini`, which has no token: "You are not logged into
/// Antigravity", though the person had just signed in. An agent on a route chosen by hand (a Gemini API key, `AGY_ADC_AUTH`, a
/// Google Cloud project, a Vertex service account) keeps its own folder (`agy_home`), and an account folder with no sign-in in it
/// changes nothing: the agent runs on the machine's own sign-in as before.
pub fn claim_signed_in_account(provider: &str, env: &mut HashMap<String, String>) {
    let named = |env: &HashMap<String, String>, key: &str| env.get(key).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    // A route chosen by hand is launched as chosen, exactly as `apply_to_launch` has it: claiming the folder's
    // sign-in here would also switch agy to the folder (`agy_home`), including for an agent the Vertex launch step
    // has just put on its route (`GOOGLE_CLOUD_PROJECT`, `AGY_ADC_AUTH` in env by now).
    if provider != "agy" || has_own_account(env) || chosen_by_hand(env) {
        return;
    }
    let Some(folder) = named(env, ACCOUNT_DIR_VAR) else { return };
    if TOKEN_FILE.iter().fold(PathBuf::from(folder), |p, part| p.join(part)).is_file() {
        env.insert(FILE_STORAGE_VAR.to_string(), "1".to_string());
    }
}

/// The Google email an agy account signed in with: agy's own login log in the account's folder says it
/// (`applyAuthResult: email=<address>, ...`). The newest log that names one wins; `None` when no log does.
pub fn account_email(dir: &Path) -> Option<String> {
    let logs = dir.join("antigravity-cli").join("log");
    let mut files: Vec<_> = std::fs::read_dir(logs).ok()?.filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "log")).collect();
    files.sort_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
    files.iter().rev().find_map(|e| email_in_log(&std::fs::read_to_string(e.path()).ok()?))
}

/// The email of the last `applyAuthResult: email=<address>,` line of an agy log.
fn email_in_log(text: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        let rest = line.split("applyAuthResult: email=").nth(1)?;
        let email = rest.split([',', ' ']).next()?.trim();
        email.contains('@').then(|| email.to_string())
    })
}

/// Whether `email` is of a Google Workspace (or other managed) domain: the personal Google accounts are gmail.com and googlemail.com.
pub fn is_workspace_address(email: &str) -> bool {
    let email = email.trim().to_ascii_lowercase();
    match email.rsplit_once('@') {
        Some((user, domain)) if !user.is_empty() && !domain.is_empty() => !matches!(domain, "gmail.com" | "googlemail.com"),
        _ => false,
    }
}

/// The Google address an agy agent with launch environment `env` is signed in as, read from agy's login log: the account's folder
/// for an agent on an account of its own, else the machine's own agy home (`~/.gemini`). An agent on a route chosen by hand (a Gemini
/// API key, a Google Cloud project) has none: its quota is not that account's.
pub fn signed_in_address(env: &HashMap<String, String>) -> Option<String> {
    if chosen_by_hand(env) {
        return None;
    }
    if has_own_account(env) {
        return account_email(Path::new(env.get(ACCOUNT_DIR_VAR)?.trim()));
    }
    account_email(&agentmux_common::home::dir()?.join(".gemini"))
}

/// How long `agy usage` may take to answer.
const PROBE_SECS: u64 = 10;

/// The sign-in an agent uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgySignIn {
    /// agy's own Google sign-in.
    Own,
    /// Google Cloud's Application Default Credentials, billed to this project.
    Cloud { project: String },
    /// None: the person signs in.
    Needed,
}

impl AgySignIn {
    /// What the person is told it is, for the card and the launch log.
    pub fn label(&self) -> Option<String> {
        match self {
            AgySignIn::Own => Some("Google account".to_string()),
            AgySignIn::Cloud { project } => Some(format!("Google Cloud project {project}")),
            AgySignIn::Needed => None,
        }
    }
}

/// `cli_path` is Antigravity CLI's program.
pub fn is_agy_cli(cli_path: &str) -> bool {
    Path::new(cli_path).file_stem().is_some_and(|s| s.eq_ignore_ascii_case("agy"))
}

/// The person chose how this agent signs in: a Gemini API key, `AGY_ADC_AUTH`, a Google Cloud project or a Vertex service account (`agy_vertex`) in its environment.
pub fn chosen_by_hand(env: &HashMap<String, String>) -> bool {
    ["GEMINI_API_KEY", "AGY_ADC_AUTH", "GOOGLE_CLOUD_PROJECT", "AGY_VERTEX_CREDENTIALS_ENTRY"].iter().any(|k| env.get(*k).is_some_and(|v| !v.trim().is_empty()))
}

/// The variables the launch gives an agent on Google Cloud's credentials (AgentMux's own: they are never written to the agent's
/// environment list). `AGY_ADC_AUTH` makes the ACP step that asks agy to use them (`acp_auth`) run.
pub fn cloud_env(project: &str) -> [(&'static str, String); 4] {
    [
        ("AGY_ADC_AUTH", "true".to_string()),
        ("GOOGLE_CLOUD_PROJECT", project.to_string()),
        ("GOOGLE_CLOUD_QUOTA_PROJECT", project.to_string()),
        ("GOOGLE_CLOUD_LOCATION", LOCATION.to_string()),
    ]
}

/// What this machine's Google Cloud setup says: the project gcloud is set to, and whether Application Default Credentials exist.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Gcloud {
    pub project: Option<String>,
    pub adc: bool,
}

/// gcloud's configuration folder: `CLOUDSDK_CONFIG`, else `%APPDATA%\gcloud` on Windows and `~/.config/gcloud` elsewhere.
pub(crate) fn config_dir(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(dir) = var("CLOUDSDK_CONFIG") {
        return Some(PathBuf::from(dir));
    }
    if cfg!(windows) {
        var("APPDATA").map(|a| PathBuf::from(a).join("gcloud"))
    } else {
        agentmux_common::home::dir().map(|h| h.join(".config").join("gcloud"))
    }
}

/// The `project` of the `[core]` section of a gcloud configuration file.
fn core_project(text: &str) -> Option<String> {
    let mut in_core = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_core = line == "[core]";
        } else if in_core {
            if let Some((key, value)) = line.split_once('=') {
                let value = value.trim();
                if key.trim() == "project" && !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

/// The project gcloud is set to: the environment's (`CLOUDSDK_CORE_PROJECT`), else the `[core]` project of its active
/// configuration. A configuration name that is not a plain name is not followed.
fn project_in(var: &dyn Fn(&str) -> Option<String>, dir: &Path) -> Option<String> {
    if let Some(project) = var("CLOUDSDK_CORE_PROJECT") {
        return Some(project);
    }
    let active = std::fs::read_to_string(dir.join("active_config")).unwrap_or_default();
    let name = Some(active.trim()).filter(|n| !n.is_empty()).unwrap_or("default");
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
        return None;
    }
    core_project(&std::fs::read_to_string(dir.join("configurations").join(format!("config_{name}"))).ok()?)
}

/// Read this machine's Google Cloud setup. `var` reads an environment variable (empty ones as absent).
pub fn read_gcloud(var: &dyn Fn(&str) -> Option<String>) -> Gcloud {
    let dir = config_dir(var);
    let project = dir.as_deref().and_then(|d| project_in(var, d)).or_else(|| var("CLOUDSDK_CORE_PROJECT"));
    let adc = var("GOOGLE_APPLICATION_CREDENTIALS").is_some_and(|p| Path::new(&p).is_file())
        || dir.is_some_and(|d| d.join("application_default_credentials.json").is_file());
    Gcloud { project, adc }
}

/// The order above, given what was found.
pub fn decide(own: bool, gcloud: Gcloud) -> AgySignIn {
    if own {
        return AgySignIn::Own;
    }
    match gcloud {
        Gcloud { project: Some(project), adc: true } => AgySignIn::Cloud { project },
        _ => AgySignIn::Needed,
    }
}

/// agy is signed in with its own Google account: `agy usage` exits 0 with the quota, and 1 with "Please sign in" when it is not.
/// Any other answer (it timed out, or did not run) counts as not signed in.
pub async fn own_login(cli_path: &str) -> bool {
    let mut cmd = crate::backend::pane_env::make_cli_cmd(cli_path);
    crate::backend::pane_env::sanitize_external_command(&mut cmd);
    cmd.arg("usage").stdin(std::process::Stdio::null()).kill_on_drop(true);
    match tokio::time::timeout(std::time::Duration::from_secs(PROBE_SECS), cmd.output()).await {
        Ok(Ok(out)) => out.status.success() && !out.stdout.iter().all(u8::is_ascii_whitespace),
        _ => false,
    }
}

/// The sign-in an agent on `cli_path` uses now.
pub async fn resolve(cli_path: &str) -> AgySignIn {
    let own = own_login(cli_path).await;
    let var = |name: &str| std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    decide(own, if own { Gcloud::default() } else { read_gcloud(&var) })
}

/// `resolve` for a caller that is not async (the controller's start): it runs on a thread of its own, so it answers from inside a
/// runtime too. No answer within the probe's time, or a failure to ask, is "none".
pub fn resolve_blocking(cli_path: &str) -> AgySignIn {
    let cli_path = cli_path.to_string();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map(|runtime| runtime.block_on(resolve(&cli_path)))
            .unwrap_or(AgySignIn::Needed)
    })
    .join()
    .unwrap_or(AgySignIn::Needed)
}

/// An agy agent's launch environment, when the person chose no route by hand: with no sign-in of agy's own and Google Cloud's
/// credentials and a project on this computer, it carries the variables for that route (`cloud_env`), which the ACP
/// `authenticate` step (`acp_auth`) reads. Every launch of an ACP agent goes through here (the controller's start), whichever way
/// the pane was opened. The agent's own variables and any other harness are left as they are.
pub fn apply_to_launch(provider: &str, cli_path: &str, env: &mut HashMap<String, String>) {
    // An agent on an account of its own signs in to that account's folder: neither the machine's sign-in nor Google Cloud's applies.
    if provider != "agy" || chosen_by_hand(env) || has_own_account(env) {
        return;
    }
    if let AgySignIn::Cloud { project } = resolve_blocking(cli_path) {
        env.extend(cloud_env(&project).into_iter().map(|(name, value)| (name.to_string(), value)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn the_sign_in_stamp_changes_only_when_the_file_is_written_again() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(sign_in_stamp(dir.path()), None, "no sign-in yet");
        std::fs::create_dir_all(dir.path().join(TOKEN_FILE[0])).unwrap();
        let token = dir.path().join(TOKEN_FILE[0]).join(TOKEN_FILE[1]);
        std::fs::write(&token, "old").unwrap();
        let old = sign_in_stamp(dir.path()).expect("a sign-in");
        assert_eq!(sign_in_stamp(dir.path()).as_deref(), Some(old.as_str()), "read again, unchanged");
        std::fs::write(&token, "a new one").unwrap();
        assert_ne!(sign_in_stamp(dir.path()), Some(old));
    }

    fn gcloud_folder(active: Option<&str>, config: &str, config_text: &str, adc: bool) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("configurations")).unwrap();
        if let Some(active) = active {
            std::fs::write(dir.path().join("active_config"), active).unwrap();
        }
        std::fs::write(dir.path().join("configurations").join(format!("config_{config}")), config_text).unwrap();
        if adc {
            std::fs::write(dir.path().join("application_default_credentials.json"), "{}").unwrap();
        }
        dir
    }

    fn lookup(dir: &Path, extra: &[(&'static str, String)]) -> impl Fn(&str) -> Option<String> {
        let mut vars: HashMap<String, String> = extra.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        vars.insert("CLOUDSDK_CONFIG".to_string(), dir.to_string_lossy().into_owned());
        move |name: &str| vars.get(name).cloned()
    }

    #[test]
    fn an_account_folder_with_a_sign_in_is_the_agents_own_account_at_launch() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_string_lossy().into_owned();
        let only_folder = env(&[(ACCOUNT_DIR_VAR, &folder)]);

        let mut empty = only_folder.clone();
        claim_signed_in_account("agy", &mut empty);
        assert_eq!(empty, only_folder, "no sign-in in the folder: the machine's own sign-in, as before");

        std::fs::create_dir_all(dir.path().join("antigravity-cli")).unwrap();
        std::fs::write(dir.path().join("antigravity-cli").join("antigravity-oauth-token"), "{}").unwrap();
        let mut signed_in = only_folder.clone();
        claim_signed_in_account("agy", &mut signed_in);
        assert!(has_own_account(&signed_in), "the sign-in's folder is agy's home");

        let mut keyed = env(&[(ACCOUNT_DIR_VAR, &folder), ("GEMINI_API_KEY", "k")]);
        claim_signed_in_account("agy", &mut keyed);
        assert!(!has_own_account(&keyed), "a Gemini API key keeps its own folder");

        // Every route chosen by hand, not only the API key: the Vertex launch step has already put its variables
        // in env by the time this runs, and claiming the folder would switch the launch to the folder's sign-in.
        for route in [("GOOGLE_CLOUD_PROJECT", "p"), ("AGY_ADC_AUTH", "true"), ("AGY_VERTEX_CREDENTIALS_ENTRY", "vault:e")] {
            let mut chosen = env(&[(ACCOUNT_DIR_VAR, &folder), route]);
            claim_signed_in_account("agy", &mut chosen);
            assert!(!has_own_account(&chosen), "a route chosen by hand ({}) is launched as chosen", route.0);
        }

        let mut other = only_folder.clone();
        claim_signed_in_account("claude", &mut other);
        assert_eq!(other, only_folder, "another harness is left as it is");

        let mut none = env(&[]);
        claim_signed_in_account("agy", &mut none);
        assert!(none.is_empty(), "no account folder named");
    }

    #[test]
    fn only_gmail_addresses_are_personal_accounts() {
        for personal in ["a@gmail.com", " A@GMAIL.com ", "x@googlemail.com"] {
            assert!(!is_workspace_address(personal), "{personal}");
        }
        for managed in ["me@example-corp.com", "x@sub.gmail.com.example.org"] {
            assert!(is_workspace_address(managed), "{managed}");
        }
        for not_an_address in ["", "no-at-sign", "@example.com", "me@"] {
            assert!(!is_workspace_address(not_an_address), "{not_an_address:?}");
        }
    }

    #[test]
    fn an_account_agents_address_is_read_from_its_folder_and_a_chosen_route_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("antigravity-cli").join("log");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("cli-1.log"), "I1212 09:50:22 99 server_oauth.go:314] applyAuthResult: email=me@example-corp.com, authMethod=consumer\n").unwrap();
        let folder = dir.path().to_string_lossy().into_owned();
        let own = env(&[(ACCOUNT_DIR_VAR, &folder), (FILE_STORAGE_VAR, "1")]);
        assert_eq!(signed_in_address(&own).as_deref(), Some("me@example-corp.com"));
        let with_key = env(&[(ACCOUNT_DIR_VAR, &folder), (FILE_STORAGE_VAR, "1"), ("GEMINI_API_KEY", "vault:k")]);
        assert_eq!(signed_in_address(&with_key), None, "a key is not the account's quota");
        let on_project = env(&[("GOOGLE_CLOUD_PROJECT", "proj-12345")]);
        assert_eq!(signed_in_address(&on_project), None, "a Google Cloud project is not the account's quota");
    }

    #[test]
    fn an_accounts_email_is_read_from_agys_login_log() {
        let log = "I1212 09:50:22.574854 99 server_oauth.go:314] applyAuthResult: email=a@example.com, authMethod=consumer, quotaProject=\n";
        assert_eq!(email_in_log(log).as_deref(), Some("a@example.com"));
        let two = format!("{log}I1212 09:51:00 99 server_oauth.go:314] applyAuthResult: email=b@example.com, authMethod=consumer\n");
        assert_eq!(email_in_log(&two).as_deref(), Some("b@example.com"), "the last line wins");
        assert_eq!(email_in_log("applyAuthResult: email=, authMethod=consumer"), None);
        assert_eq!(email_in_log("nothing here"), None);
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(account_email(dir.path()), None);
        let logs = dir.path().join("antigravity-cli").join("log");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("acp-login-1-2.log"), log).unwrap();
        std::fs::write(logs.join("acp-server-1-3.log"), "no sign-in line\n").unwrap();
        assert_eq!(account_email(dir.path()).as_deref(), Some("a@example.com"));
    }

    #[test]
    fn an_agent_with_an_account_of_its_own_is_never_given_the_machines_sign_in_routes() {
        let own = env(&[("AGENTMUX_AGY_HOME", "/accounts/a1/agy"), ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1")]);
        assert!(has_own_account(&own));
        assert!(!has_own_account(&env(&[("AGENTMUX_AGY_HOME", "/accounts/a1/agy")])), "the folder alone is the API-key case");
        assert!(!has_own_account(&env(&[("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1")])));
        let mut launch = own.clone();
        apply_to_launch("agy", "agy", &mut launch);
        assert_eq!(launch, own, "nothing is added to a launch on an account of its own");
    }

    #[test]
    fn a_route_the_person_chose_by_hand_is_left_alone() {
        assert!(chosen_by_hand(&env(&[("GEMINI_API_KEY", "vault:k")])));
        assert!(chosen_by_hand(&env(&[("AGY_ADC_AUTH", "true")])));
        assert!(chosen_by_hand(&env(&[("GOOGLE_CLOUD_PROJECT", "p")])));
        assert!(chosen_by_hand(&env(&[("AGY_VERTEX_CREDENTIALS_ENTRY", "vault:sa")])));
        assert!(!chosen_by_hand(&env(&[("GOOGLE_CLOUD_LOCATION", "global"), ("GEMINI_API_KEY", " ")])), "a location alone, or an empty key, is no choice");
        assert!(!chosen_by_hand(&env(&[])));
    }

    #[test]
    fn agys_own_sign_in_comes_first_then_google_cloud_then_the_panel() {
        let cloud = Gcloud { project: Some("p1".into()), adc: true };
        assert_eq!(decide(true, Gcloud { project: Some("p1".into()), adc: true }), AgySignIn::Own, "a person signed in to agy keeps it, whatever else is set up");
        assert_eq!(decide(false, cloud), AgySignIn::Cloud { project: "p1".into() });
        assert_eq!(decide(false, Gcloud { project: Some("p1".into()), adc: false }), AgySignIn::Needed, "a project without credentials is no sign-in");
        assert_eq!(decide(false, Gcloud { project: None, adc: true }), AgySignIn::Needed, "credentials without a project cannot be billed");
        assert_eq!(decide(false, Gcloud::default()), AgySignIn::Needed);
    }

    #[test]
    fn the_project_and_the_credentials_are_read_from_gcloud_s_own_files() {
        let dir = gcloud_folder(None, "default", "[core]\naccount = a@example.com\nproject = my-proj\n\n[compute]\nregion = x\n", true);
        let found = read_gcloud(&lookup(dir.path(), &[]));
        assert_eq!(found, Gcloud { project: Some("my-proj".into()), adc: true });
        assert_eq!(decide(false, found), AgySignIn::Cloud { project: "my-proj".into() });
    }

    #[test]
    fn the_active_configuration_is_the_one_read_and_a_project_in_another_section_is_not_one() {
        let dir = gcloud_folder(Some("work\n"), "work", "[compute]\nproject = not-this\n[core]\nproject = work-proj\n", false);
        assert_eq!(read_gcloud(&lookup(dir.path(), &[])), Gcloud { project: Some("work-proj".into()), adc: false });
        let other = gcloud_folder(None, "default", "[compute]\nproject = not-this\n", true);
        assert_eq!(read_gcloud(&lookup(other.path(), &[])).project, None);
    }

    #[test]
    fn a_configuration_name_that_is_not_a_plain_name_is_not_followed() {
        let dir = gcloud_folder(Some("../../etc/x"), "default", "[core]\nproject = p\n", true);
        assert_eq!(read_gcloud(&lookup(dir.path(), &[])).project, None);
    }

    #[test]
    fn the_environment_names_the_project_and_the_credentials_file() {
        let dir = tempfile::tempdir().unwrap();
        let creds = dir.path().join("creds.json");
        std::fs::write(&creds, "{}").unwrap();
        let vars = [("CLOUDSDK_CORE_PROJECT", "env-proj".to_string()), ("GOOGLE_APPLICATION_CREDENTIALS", creds.to_string_lossy().into_owned())];
        assert_eq!(read_gcloud(&lookup(dir.path(), &vars)), Gcloud { project: Some("env-proj".into()), adc: true });
        let missing = [("GOOGLE_APPLICATION_CREDENTIALS", dir.path().join("none.json").to_string_lossy().into_owned())];
        assert!(!read_gcloud(&lookup(dir.path(), &missing)).adc, "a path with no file is no credentials");
    }

    #[test]
    fn the_cloud_route_is_given_the_variables_agy_needs_and_the_card_says_which_sign_in() {
        let vars: HashMap<_, _> = cloud_env("p1").into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        assert_eq!(vars["AGY_ADC_AUTH"], "true");
        assert_eq!((vars["GOOGLE_CLOUD_PROJECT"].as_str(), vars["GOOGLE_CLOUD_QUOTA_PROJECT"].as_str()), ("p1", "p1"));
        assert_eq!(vars["GOOGLE_CLOUD_LOCATION"], "global");
        assert_eq!(AgySignIn::Own.label().as_deref(), Some("Google account"));
        assert_eq!(AgySignIn::Cloud { project: "p1".into() }.label().as_deref(), Some("Google Cloud project p1"));
        assert_eq!(AgySignIn::Needed.label(), None);
    }

    #[test]
    fn only_the_agy_program_is_agy() {
        assert!(is_agy_cli("/home/u/.local/bin/agy") && is_agy_cli("agy.cmd") && is_agy_cli("/x/agy.exe"));
        // A Windows path splits on its backslashes only on Windows.
        assert_eq!(is_agy_cli("C:\\Users\\u\\AppData\\Local\\agy\\bin\\agy.exe"), cfg!(windows));
        assert!(!is_agy_cli("/usr/bin/claude") && !is_agy_cli("/opt/agy-tools/other"));
    }

    /// A stand-in for agy: a program with `body` as its script.
    #[cfg(unix)]
    fn script_in(dir: &Path, name: &str, body: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// Every ACP launch of an agy agent, however its pane was opened, carries the cloud route's variables only when agy has no
    /// sign-in of its own and this computer has the credentials and a project; a route the person chose, and any other harness,
    /// are left as they are.
    #[cfg(unix)]
    #[test]
    fn a_launch_carries_the_cloud_route_only_when_agy_has_no_sign_in_of_its_own() {
        let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let signed_in = script_in(dir.path(), "agy-in", "echo 'Weekly Limit Remaining 99%'");
        let signed_out = script_in(dir.path(), "agy-out", "echo 'Error: Please sign in' >&2; exit 1");
        let with_cloud = gcloud_folder(None, "default", "[core]\nproject = p-found\n", true);
        let without = gcloud_folder(None, "default", "[core]\nproject = p-found\n", false);
        let launch = |provider: &str, cli: &str, pairs: &[(&str, &str)]| {
            let mut env = env(pairs);
            apply_to_launch(provider, cli, &mut env);
            let mut names: Vec<String> = env.keys().cloned().collect();
            names.sort();
            (names, env)
        };
        for name in ["CLOUDSDK_CORE_PROJECT", "GOOGLE_APPLICATION_CREDENTIALS"] {
            std::env::remove_var(name);
        }
        std::env::set_var("CLOUDSDK_CONFIG", with_cloud.path());
        let (own, _) = launch("agy", &signed_in, &[]);
        let (cloud_names, cloud) = launch("agy", &signed_out, &[]);
        let (by_hand, _) = launch("agy", &signed_out, &[("GEMINI_API_KEY", "k")]);
        let (other, _) = launch("claude", &signed_out, &[]);
        std::env::set_var("CLOUDSDK_CONFIG", without.path());
        let (asks, _) = launch("agy", &signed_out, &[]);
        std::env::remove_var("CLOUDSDK_CONFIG");

        assert!(own.is_empty(), "agy's own sign-in is used as it is");
        assert_eq!(cloud_names, ["AGY_ADC_AUTH", "GOOGLE_CLOUD_LOCATION", "GOOGLE_CLOUD_PROJECT", "GOOGLE_CLOUD_QUOTA_PROJECT"]);
        assert_eq!((cloud["GOOGLE_CLOUD_PROJECT"].as_str(), cloud["AGY_ADC_AUTH"].as_str()), ("p-found", "true"));
        assert_eq!(by_hand, ["GEMINI_API_KEY"], "the key the person set is the route");
        assert!(other.is_empty(), "another harness is not touched");
        assert!(asks.is_empty(), "no credentials: nothing is set, and the panel asks the person to sign in");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn agys_own_sign_in_is_the_exit_status_of_usage() {
        let dir = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| script_in(dir.path(), name, body);
        assert!(own_login(&script("signed-in", "echo 'Weekly Limit Remaining 99%'")).await);
        assert!(!own_login(&script("signed-out", "echo 'Error: Please sign in' >&2; exit 1")).await);
        assert!(!own_login(&script("silent", "exit 0")).await, "an answer with nothing in it is not a sign-in");
        assert!(!own_login(&dir.path().join("missing").to_string_lossy()).await, "no program is no sign-in");
    }
}
