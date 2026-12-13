// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_program_is_known_by_its_file_name_not_its_folders() {
    for (path, provider) in [
        ("C:/Users/u/.agentmux/shared/cli/claude/2.1.337/node_modules/.bin/claude.cmd", "claude"),
        ("/usr/local/bin/claude", "claude"),
        ("/opt/claude-tools/codex", "codex"),
        ("C:/work/claude/codex.exe", "codex"),
        ("/home/u/.copilot/bin/copilot", "copilot"),
        ("C:/Users/u/AppData/Local/agy/bin/agy.exe", "agy"),
        ("/home/u/.grok/bin/grok", "grok"),
        ("C:/Users/u/AppData/Local/muse/muse-bin-1.4.7-R6101.1.exe", "muse"),
    ] {
        assert_eq!(provider_of_cli(path), Some(provider), "{path}");
    }
}

#[test]
fn a_program_that_is_none_of_them_is_not_guessed_from_its_path() {
    assert_eq!(provider_of_cli("/opt/claude/bin/pi-acp"), None);
    assert_eq!(provider_of_cli("/opt/claude/bin/node"), None);
    assert_eq!(provider_of_cli("/usr/bin/claudette"), None);
    assert_eq!(provider_of_cli(""), None);
}

#[test]
fn each_harness_has_its_sign_in_file_under_its_config_folder() {
    let dir = Path::new("/cfg");
    assert_eq!(credential_file("claude", dir), Some(dir.join(".credentials.json")));
    assert_eq!(credential_file("codex", dir), Some(dir.join("auth.json")));
    assert_eq!(credential_file("grok", dir), Some(dir.join("auth.json")));
    assert_eq!(credential_file("muse", dir), Some(dir.join("muse").join("auth.json")));
    assert_eq!(credential_file("agy", dir), Some(dir.join("antigravity-cli").join("antigravity-oauth-token")));
    assert_eq!(credential_file("copilot", dir), None);
    assert_eq!(credential_file("github", dir), None);
}

#[test]
fn the_config_folder_variable_finds_the_same_file() {
    let dir = Path::new("/cfg");
    for f in SIGN_IN_FILES {
        assert_eq!(credential_file_for_env_var(f.dir_env_var, dir), credential_file(f.provider, dir), "{}", f.provider);
    }
    assert_eq!(credential_file_for_env_var("OPENCLAW_HOME", dir), None);
}

#[test]
fn only_the_harness_refusing_it_is_signed_out() {
    assert_eq!(SignIn::SignedIn.answer(), Some(true));
    assert_eq!(SignIn::SignedOut.answer(), Some(false));
    assert_eq!(SignIn::Unknown.answer(), None);
}

#[test]
fn an_expired_refused_or_invalid_login_cannot_run_an_agent() {
    for status in ["expired", "needs_reauth", "invalid"] {
        assert!(status_blocks_agent(status), "{status}");
    }
    for status in ["valid", "ok", "unknown", ""] {
        assert!(!status_blocks_agent(status), "{status}");
    }
}
