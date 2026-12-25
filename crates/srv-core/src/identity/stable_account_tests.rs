// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::*;

fn signed_in_dir(account: &str, org: &str, email: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let claude_json = json!({ "oauthAccount": { "accountUuid": account, "organizationUuid": org, "emailAddress": email } });
    std::fs::write(dir.path().join(".claude.json"), claude_json.to_string()).unwrap();
    dir
}

fn account(id: &str, provider: &str, dir: &std::path::Path, email: &str) -> IdentityAccount {
    IdentityAccount {
        id: id.to_string(),
        name: id.to_string(),
        provider: provider.to_string(),
        kind: "oauth".to_string(),
        display_name: String::new(),
        secret_ref: SecretRef::OAuthConfigDir { dir: dir.display().to_string() },
        context: json!({ "email": email }),
        status: "valid".to_string(),
        created_at: 0,
        updated_at: 0,
    }
}

#[test]
fn one_provider_account_has_one_id_whatever_its_local_id_and_email_case() {
    let (a, b) = (signed_in_dir("acc-1", "org-1", "Me@Example.com"), signed_in_dir("acc-1", "org-1", "me@example.com"));
    let on_this_machine = stable_account_id(&account("local-uuid-1", "claude", a.path(), "Me@Example.com")).unwrap();
    let on_another = stable_account_id(&account("other-uuid-9", "claude-code", b.path(), "me@example.com")).unwrap();
    assert_eq!(on_this_machine, on_another);
    assert!(on_this_machine.starts_with("claude:"), "{on_this_machine}");
}

#[test]
fn one_email_in_two_organizations_is_two_accounts() {
    let (personal, team) = (signed_in_dir("acc-1", "org-personal", "me@example.com"), signed_in_dir("acc-1", "org-team", "me@example.com"));
    let id = |dir: &tempfile::TempDir| stable_account_id(&account("x", "claude", dir.path(), "me@example.com")).unwrap();
    assert_ne!(id(&personal), id(&team));
}

#[test]
fn the_id_holds_neither_the_provider_ids_nor_the_email() {
    let dir = signed_in_dir("acc-secret-uuid", "org-secret-uuid", "me@example.com");
    let id = stable_account_id(&account("x", "claude", dir.path(), "me@example.com")).unwrap();
    assert!(!id.contains("acc-secret") && !id.contains("org-secret") && !id.contains("example"), "{id}");
}

#[test]
fn without_provider_ids_the_email_names_the_account() {
    let empty = tempfile::tempdir().unwrap();
    let id = |email: &str| stable_account_id(&account("x", "codex", empty.path(), email));
    assert_eq!(id("A@b.com"), id(" a@B.com "));
    assert_ne!(id("a@b.com"), id("c@b.com"));
    assert!(id("a@b.com").unwrap().starts_with("codex:e"));
}

#[test]
fn only_the_shape_a_stable_id_has_passes_for_one() {
    for ok in ["claude:0123456789abcdef", "claude:e0123456789abcde", "codex:e1"] {
        assert!(is_stable_id(ok), "{ok}");
    }
    for bad in ["", "claude", "claude:", ":abc", "me@example.com", "claude:ABC", "claude:a b", "claude:a:b", &"x".repeat(80)] {
        assert!(!is_stable_id(bad), "{bad}");
    }
    let dir = signed_in_dir("acc-1", "org-1", "me@example.com");
    let made = stable_account_id(&account("x", "claude", dir.path(), "me@example.com")).unwrap();
    assert!(is_stable_id(&made), "{made}");
}

#[test]
fn an_account_with_no_provider_ids_and_no_email_has_no_stable_id() {
    let empty = tempfile::tempdir().unwrap();
    let mut a = account("x", "anthropic", empty.path(), "");
    a.context = json!({});
    assert_eq!(stable_account_id(&a), None);
}

#[test]
fn two_codex_workspaces_of_one_email_are_two_accounts() {
    let signed_in = |workspace: &str| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("auth.json"), json!({ "tokens": { "account_id": workspace } }).to_string()).unwrap();
        dir
    };
    let (one, two, again) = (signed_in("ws-one"), signed_in("ws-two"), signed_in("ws-one"));
    let of = |dir: &tempfile::TempDir, email: &str| account("x", "codex", dir.path(), email);
    let id = |dir: &tempfile::TempDir, email: &str| stable_account_id(&of(dir, email)).unwrap();
    assert_ne!(id(&one, "me@example.com"), id(&two, "me@example.com"));
    assert_eq!(id(&one, "me@example.com"), id(&again, "Me@Example.com"), "the same on every machine");
    assert_ne!(id(&one, "me@example.com"), id(&one, "you@example.com"), "two members of one workspace");
    let got = id(&one, "me@example.com");
    assert!(is_stable_id(&got) && !got.starts_with("codex:e") && !got.contains("ws-one"), "{got}");
    // What an older build sends for either of them: the email alone.
    assert_eq!(email_form_id(&of(&one, "me@example.com")), email_form_id(&of(&two, "me@example.com")));
}

#[test]
fn a_sealed_codex_sign_in_keeps_the_id_it_had_while_running() {
    let auth = json!({ "tokens": { "account_id": "ws-one" } }).to_string();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("auth.json"), &auth).unwrap();
    let a = account("x", "codex", dir.path(), "me@example.com");
    let running = stable_account_id(&a);
    crate::identity::account_identity_files::keep_codex_workspace(dir.path(), &auth);
    std::fs::remove_file(dir.path().join("auth.json")).unwrap();
    std::fs::write(dir.path().join("auth.json.sealed"), "{\"sealed\":true}").unwrap();
    assert_eq!(stable_account_id(&a), running);
}
