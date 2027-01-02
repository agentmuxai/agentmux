// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn who(email: &str, organization: Option<&str>) -> Who {
    let organization_id = organization.map(|o| format!("id-{o}"));
    Who { email: Some(email.to_string()), organization_id, organization: organization.map(str::to_string) }
}

/// A login for another account, or another organisation of the same address, never replaces the shared one.
#[test]
fn a_sign_in_as_another_account_is_refused() {
    let agent = who("a@example.com", Some("Team"));
    assert!(other_account(&agent, &who("b@example.com", Some("Team"))).is_some());
    assert!(other_account(&agent, &who("a@example.com", Some("Personal"))).is_some());
    assert!(other_account(&agent, &who("A@example.com", Some("Team"))).is_none());
    assert!(other_account(&Who::default(), &agent).is_none());
    // A renamed organisation is the same one.
    assert!(other_account(&agent, &Who { organization: Some("Renamed".to_string()), ..agent.clone() }).is_none());
}

#[test]
fn only_a_signed_in_answer_counts() {
    let yes = "{\n  \"loggedIn\": true,\n  \"email\": \"a@example.com\",\n  \"orgId\": \"id-Team\",\n  \"orgName\": \"Team\"\n}";
    assert_eq!(signed_in_as(yes), Some(who("a@example.com", Some("Team"))));
    assert_eq!(signed_in_as("{\"loggedIn\": false, \"authMethod\": \"none\"}"), None);
}

/// A sign-in that did not succeed leaves the login that was there.
#[cfg(unix)]
#[test]
fn the_shared_login_is_replaced_only_by_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let (staging, shared) = (dir.path().join("staging"), dir.path().join("shared"));
    std::fs::create_dir_all(staging.join("store")).unwrap();
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join(".credentials.json"), "old").unwrap();
    let commit = || std::process::Command::new("sh").arg("-c").arg(COMMIT_SCRIPT).arg("commit").arg(&staging).arg(&shared).status().unwrap();
    assert!(!commit().success());
    assert_eq!(std::fs::read_to_string(shared.join(".credentials.json")).unwrap(), "old");
    std::fs::write(staging.join("store/.credentials.json"), "new").unwrap();
    // A refresh holding the CLI's lock: nothing is changed.
    std::fs::create_dir(shared.join(".oauth_refresh.lock")).unwrap();
    assert!(!commit().success());
    assert_eq!(std::fs::read_to_string(shared.join(".credentials.json")).unwrap(), "old");
    std::fs::remove_dir(shared.join(".oauth_refresh.lock")).unwrap();
    assert!(commit().success());
    assert_eq!(std::fs::read_to_string(shared.join(".credentials.json")).unwrap(), "new");
    assert!(!shared.join(".oauth_refresh.lock").exists());
    assert!(!shared.join(".storage-write.lock").exists());
}

/// A hung image download or install must end the sign-in, or every later one of the account would join it.
#[tokio::test]
async fn readying_that_hangs_ends_the_sign_in() {
    let mgr = AuthSessionManager::new();
    let never = std::future::pending::<Result<(), String>>();
    let why = keeping_the_session(&mgr, "auth-x", Duration::from_millis(20), never).await.unwrap_err();
    assert!(why.contains("to get ready"), "{why}");
}

#[test]
fn with_no_login_on_this_computer_the_saved_address_still_refuses_another_account() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path().to_string_lossy().into_owned();
    let account = IdentityAccount {
        id: "a".into(),
        name: "a".into(),
        provider: "claude".into(),
        kind: "oauth".into(),
        display_name: String::new(),
        secret_ref: SecretRef::OAuthConfigDir { dir: dir.clone() },
        context: serde_json::json!({ "email": "a@example.com" }),
        status: "valid".into(),
        created_at: 0,
        updated_at: 0,
    };
    let expected = expected_for(&[account], &dir);
    assert!(other_account(&expected, &who("b@example.com", None)).is_some(), "the footer would keep naming the first");
    assert!(other_account(&expected, &who("A@example.com", None)).is_none());
}
