// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::providers::get_provider;

fn write(dir: &Path, rel: &str) {
    let path = join(dir, rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "x").unwrap();
}

/// An account folder holding `files`, after the removal a delete of a `provider` account does.
fn deleted(provider: &str, files: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("account");
    for file in files {
        write(&dir, file);
    }
    remove_keeping(&dir, Some(&kept_for(get_provider(provider).unwrap()))).unwrap();
    (tmp, dir)
}

fn there(dir: &Path, rel: &str) -> bool {
    join(dir, rel).exists()
}

#[test]
fn grok_pi_and_dsh_keep_their_sessions_and_lose_the_login() {
    for provider in ["grok", "pi", "dsh"] {
        let (_tmp, dir) = deleted(provider, &["auth.json", "config.toml", "sessions/x"]);
        assert!(there(&dir, "sessions/x"), "{provider}");
        assert!(!there(&dir, "auth.json") && !there(&dir, "config.toml"), "{provider}");
    }
}

#[test]
fn a_hermes_account_keeps_what_its_agents_learned_and_no_sign_in() {
    let (_tmp, dir) = deleted(
        "hermes",
        &["auth.json", ".env", "config.yaml", "state.db", "profiles/u/memories/MEMORY.md", "profiles/u/auth.json", "profiles/u/.env", "agents/v/skills/s.md"],
    );
    for kept in ["state.db", "profiles/u/memories/MEMORY.md", "agents/v/skills/s.md"] {
        assert!(there(&dir, kept), "{kept}");
    }
    for gone in ["auth.json", ".env", "config.yaml", "profiles/u/auth.json", "profiles/u/.env"] {
        assert!(!there(&dir, gone), "{gone}");
    }
}

#[test]
fn opencode_keeps_its_session_database_beside_the_login_it_removes() {
    let (_tmp, dir) = deleted("opencode", &["opencode/auth.json", "opencode/opencode.db", "opencode/storage/s/1.json", "opencode/log/a"]);
    assert!(there(&dir, "opencode/opencode.db") && there(&dir, "opencode/storage/s/1.json"));
    assert!(!there(&dir, "opencode/auth.json") && !there(&dir, "opencode/log"));
}

#[test]
fn agy_keeps_conversations_and_takes_each_agents_token() {
    let (_tmp, dir) = deleted(
        "agy",
        &["antigravity-cli/antigravity-oauth-token", "antigravity-cli/brain/c/t.jsonl", "agents/u/antigravity-cli/antigravity-oauth-token", "agents/u/notes"],
    );
    assert!(there(&dir, "antigravity-cli/brain/c/t.jsonl") && there(&dir, "agents/u/notes"));
    assert!(!there(&dir, "antigravity-cli/antigravity-oauth-token"));
    assert!(!there(&dir, "agents/u/antigravity-cli/antigravity-oauth-token"));
}

#[test]
fn a_folder_with_nothing_to_keep_goes_whole() {
    let (_tmp, dir) = deleted("muse", &["muse/auth.json"]);
    assert!(!dir.exists());
    let (_tmp, dir) = deleted("grok", &["auth.json"]);
    assert!(!dir.exists());
}

#[test]
fn a_second_removal_deletes_nothing() {
    let (_tmp, dir) = deleted("hermes", &["auth.json", "profiles/u/memories/MEMORY.md"]);
    let again = remove_keeping(&dir, Some(&kept_for(get_provider("hermes").unwrap()))).unwrap();
    assert!(again.kept.is_some() && !again.removed_any);
}

#[test]
fn a_key_written_into_a_settings_copy_is_blanked_and_a_reference_to_one_stays() {
    let text = "model:\n  api_key: sk-written\n  base_url: x\nother:\n  - api_key: \"sk-two\"\n  api_key: \"${OPENAI_API_KEY}\"\n";
    let want = "model:\n  api_key: \"\"\n  base_url: x\nother:\n  - api_key: \"\"\n  api_key: \"${OPENAI_API_KEY}\"\n";
    assert_eq!(without_written_keys(text), Some((want.to_string(), true)));
    assert_eq!(without_written_keys("model:\n  api_key_env: MY_KEY\n"), Some(("model:\n  api_key_env: MY_KEY\n".to_string(), false)));
    assert_eq!(without_written_keys("model: {api_key: sk-written}\n"), None);
    assert_eq!(without_written_keys("model:\n  api_key: |\n    sk-written\n"), None);
}

#[test]
fn a_key_with_blanks_before_its_colon_is_blanked_too() {
    let want = "model:\n  api_key : \"\"\n";
    assert_eq!(without_written_keys("model:\n  api_key : sk-written\n"), Some((want.to_string(), true)));
    assert_eq!(without_written_keys("model:\n  \"api_key\" : sk-written\n"), None);
}

#[test]
fn a_key_written_on_the_lines_below_takes_the_file_with_it() {
    assert_eq!(without_written_keys("model:\n  api_key:\n    sk-written\n"), None);
    assert_eq!(without_written_keys("model:\n  api_key:\n\n    \"sk-written\"\n  base_url: x\n"), None);
    assert_eq!(without_written_keys("model:\n  api_key: sk-writ\n    ten\n"), None);
    let empty = "model:\n  api_key:\n  base_url: x\n";
    assert_eq!(without_written_keys(empty), Some((empty.to_string(), false)));
}

#[test]
fn a_commented_out_key_is_dropped_and_a_commented_reference_stays() {
    let want = "model:\n  base_url: x\n";
    assert_eq!(without_written_keys("model:\n  # api_key: sk-old\n  base_url: x\n"), Some((want.to_string(), true)));
    assert_eq!(without_written_keys("# api_key:\n#   sk-old\n"), None);
    let kept = "# api_key: ${OPENAI_API_KEY}\napi_key_env: MY_KEY\n";
    assert_eq!(without_written_keys(kept), Some((kept.to_string(), false)));
}
