// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::capture_cred_baseline;
use std::collections::HashMap;

#[test]
fn returns_none_when_no_config_dir_env_var_is_present() {
    let auth_env = HashMap::new();
    assert!(capture_cred_baseline(&auth_env, "CLAUDE_CONFIG_DIR").is_none());
}

#[test]
fn reports_none_mtime_for_a_credential_file_that_does_not_exist_yet() {
    let dir = std::env::temp_dir().join(format!("cli-login-baseline-test-{}", std::process::id()));
    // The file each harness really writes: Muse and Antigravity keep theirs below the folder, and a harness the table does
    // not list keeps the Claude file name.
    let cases = [
        ("CLAUDE_CONFIG_DIR", dir.join(".credentials.json")),
        ("CODEX_HOME", dir.join("auth.json")),
        ("GROK_HOME", dir.join("auth.json")),
        ("XDG_CONFIG_HOME", dir.join("muse").join("auth.json")),
        ("AGENTMUX_AGY_HOME", dir.join("antigravity-cli").join("antigravity-oauth-token")),
        ("OPENCLAW_HOME", dir.join(".credentials.json")),
    ];
    for (var, file) in cases {
        let env = HashMap::from([(var.to_string(), dir.to_string_lossy().to_string())]);
        let (path, mtime) = capture_cred_baseline(&env, var).expect("config dir was set");
        assert!(path == file && mtime.is_none(), "{var}: {path:?}; fresh mint: no file yet");
    }
}

#[test]
fn reports_a_real_mtime_for_an_existing_credential_file() {
    let dir = std::env::temp_dir().join(format!("cli-login-baseline-test-existing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cred_path = dir.join(".credentials.json");
    std::fs::write(&cred_path, "{}").unwrap();

    let mut auth_env = HashMap::new();
    auth_env.insert("CLAUDE_CONFIG_DIR".to_string(), dir.to_string_lossy().to_string());

    let (_, mtime) = capture_cred_baseline(&auth_env, "CLAUDE_CONFIG_DIR").expect("config dir was set");
    assert!(mtime.is_some(), "reconnect: the stale credential's baseline mtime must be captured");

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn reagent_p1_on_pr_2410_uses_the_providers_own_env_var_not_a_hardcoded_claude_one() {
    // OpenClaw uses OPENCLAW_HOME, not CLAUDE_CONFIG_DIR — before this
    // fix, capture_cred_baseline hardcoded the latter, so this exact
    // auth_env (a real OpenClaw spawn's) always returned None,
    // silently disabling the freshness guard for OpenClaw entirely.
    let dir = std::env::temp_dir().join(format!("cli-login-baseline-test-openclaw-{}", std::process::id()));
    let mut auth_env = HashMap::new();
    auth_env.insert("OPENCLAW_HOME".to_string(), dir.to_string_lossy().to_string());

    assert!(capture_cred_baseline(&auth_env, "CLAUDE_CONFIG_DIR").is_none());
    assert!(capture_cred_baseline(&auth_env, "OPENCLAW_HOME").is_some());
}

#[test]
fn a_sealed_credential_is_stamped_by_its_marker_so_a_relogin_counts_as_changed() {
    // While a Codex sign-in is sealed the file is gone and the marker is all there is; a login written
    // through it is re-sealed into the marker, so the file's mtime alone would never move.
    let dir = std::env::temp_dir().join(format!("cli-login-baseline-test-sealed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let marker = dir.join("auth.json.sealed");
    std::fs::write(&marker, "{}").unwrap();
    let env = HashMap::from([("CODEX_HOME".to_string(), dir.to_string_lossy().to_string())]);
    let (_, first) = capture_cred_baseline(&env, "CODEX_HOME").expect("config dir was set");
    assert!(first.is_some(), "the sealed marker is the credential's timestamp");
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&marker, "{}").unwrap();
    let (_, second) = capture_cred_baseline(&env, "CODEX_HOME").expect("config dir was set");
    assert!(second > first, "a re-seal moves the stamp: {first:?} -> {second:?}");
    std::fs::remove_dir_all(&dir).ok();
}