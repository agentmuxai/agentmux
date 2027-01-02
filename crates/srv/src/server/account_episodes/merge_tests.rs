// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One login per email per provider (`merge.rs`): the logins of one account merge into one, the
//! agents and their history go with it, and a valid credential is never the one removed.

use super::*;

/// The folder the removed logins' credentials must be inside, as the data root is in production.
fn identities_root() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("am-episodes-tests-{}", std::process::id()))
}

/// A login of `email` whose config dir records the provider account `who` in organisation `org`:
/// the same two are one account, whatever the slot.
fn login(state: &AppState, id: &str, status: &str, email: &str, who: &str, org: &str, created_at: i64) {
    let mut a = account(id, "claude", status);
    a.context = json!({ "email": email });
    a.created_at = created_at;
    let dir = match &a.secret_ref {
        SecretRef::OAuthConfigDir { dir } => dir.clone(),
        _ => unreachable!(),
    };
    let recorded = json!({ "oauthAccount": { "emailAddress": email, "accountUuid": who, "organizationUuid": org } });
    std::fs::write(std::path::Path::new(&dir).join(".claude.json"), recorded.to_string()).unwrap();
    // A conversation in the login's own config dir.
    std::fs::create_dir_all(std::path::Path::new(&dir).join("projects")).unwrap();
    std::fs::write(std::path::Path::new(&dir).join("projects").join("chat.jsonl"), "{}").unwrap();
    state.id_store.identity_upsert(&a).unwrap();
}

fn ids(state: &AppState) -> Vec<String> {
    let mut ids: Vec<String> = state.id_store.identity_list(None).unwrap().into_iter().map(|a| a.id).collect();
    ids.sort();
    ids
}

fn signed_in_file(state: &AppState, id: &str) -> bool {
    std::path::Path::new(&dir_of(state, id)).join(".credentials.json").exists()
}

fn history_kept(state: &AppState, id: &str) -> bool {
    std::path::Path::new(&dir_of(state, id)).join("projects").join("chat.jsonl").exists()
}

/// Two more agents on login `id`, so the merge keeps it.
fn busier(state: &AppState, id: &str) {
    for agent in ["extra-1", "extra-2"] {
        agent_def(state, agent);
        state.identity_store.agent_identity_link(agent, id, "claude").unwrap();
    }
}

fn sign_in_path(state: &AppState, id: &str) -> std::path::PathBuf {
    std::path::Path::new(&dir_of(state, id)).join(".credentials.json")
}

/// The sign-in file of `id` holds `token` and was written `ago` seconds ago.
fn wrote(state: &AppState, id: &str, token: &str, ago: u64) {
    let body = format!(r#"{{"claudeAiOauth":{{"accessToken":"{token}","refreshToken":"r","expiresAt":4102444800000}}}}"#);
    let path = sign_in_path(state, id);
    std::fs::write(&path, body).unwrap();
    let at = std::time::SystemTime::now() - std::time::Duration::from_secs(ago);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
}

fn holds(state: &AppState, id: &str, token: &str) -> bool {
    std::fs::read_to_string(sign_in_path(state, id)).is_ok_and(|body| body.contains(&format!("\"{token}\"")))
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn signing_in_again_renews_the_login_the_agents_are_on_and_none_of_them_moves() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "ME@example.com", "u1", "o1", 2);
    wrote(&state, "old", "before", 100);
    wrote(&state, "new", "after", 0);
    for agent in ["a1", "a2"] {
        agent_def(&state, agent);
        state.identity_store.agent_identity_link(agent, "old", "claude").unwrap();
    }
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "a1", "Agent a1", "old", None, true).await;

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["old"], "the login in use stays, the new one is gone");
    assert!(holds(&state, "old", "after"), "with the new sign-in in it");
    assert_eq!(linked_account(&state, "a1"), ["old"]);
    assert_eq!(linked_account(&state, "a2"), ["old"]);
    assert_eq!(meta_of(&state, &block, "agent:desired"), serde_json::Value::Null, "nothing restarted");
    assert_eq!(pending_of(&state, &block), None, "and no move waits for its turn to end");
    cleanup(&[&block]);
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_merge_cut_off_after_the_move_finishes_on_the_login_that_has_it() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    wrote(&state, "old", "after", 0);
    std::fs::remove_file(sign_in_path(&state, "new")).unwrap();
    agent_def(&state, "a1");
    state.identity_store.agent_identity_link("a1", "old", "claude").unwrap();

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["old"]);
    assert!(holds(&state, "old", "after"));
    assert_eq!(linked_account(&state, "a1"), ["old"]);
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_sign_in_that_cannot_be_moved_deletes_nothing() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    wrote(&state, "old", "before", 100);
    wrote(&state, "new", "after", 0);
    agent_def(&state, "a1");
    state.identity_store.agent_identity_link("a1", "old", "claude").unwrap();
    // The CLI holds its refresh lock for longer than the merge waits.
    std::fs::create_dir(std::path::Path::new(&dir_of(&state, "old")).join(".oauth_refresh.lock")).unwrap();

    let answer = call(&state, None, COMMAND_IDENTITY_ACCOUNT_SIGNED_IN, json!({ "account_id": "new" })).await.unwrap();

    assert_eq!(answer["account_id"], json!("old"), "the pane stays on the login its agent is on");
    assert_eq!(answer["not_moved"], json!(true));
    assert_eq!(ids(&state), ["new", "old"]);
    assert!(holds(&state, "old", "before") && holds(&state, "new", "after"));

    // The lock is let go, and the CLI has refreshed the old login meanwhile: the new sign-in still goes in.
    std::fs::remove_dir(std::path::Path::new(&dir_of(&state, "old")).join(".oauth_refresh.lock")).unwrap();
    wrote(&state, "old", "refreshed", 0);
    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["old"]);
    assert!(holds(&state, "old", "after"));
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_sign_in_still_waiting_to_move_is_not_written_over_a_later_one() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    wrote(&state, "old", "before", 100);
    wrote(&state, "new", "after", 50);
    agent_def(&state, "a1");
    state.identity_store.agent_identity_link("a1", "old", "claude").unwrap();
    let lock = std::path::Path::new(&dir_of(&state, "old")).join(".oauth_refresh.lock");
    std::fs::create_dir(&lock).unwrap();
    call(&state, None, COMMAND_IDENTITY_ACCOUNT_SIGNED_IN, json!({ "account_id": "new" })).await.unwrap();

    // The person signs in again, on the login the agent is on.
    std::fs::remove_dir(&lock).unwrap();
    wrote(&state, "old", "again", 0);
    call(&state, None, COMMAND_IDENTITY_ACCOUNT_SIGNED_IN, json!({ "account_id": "old" })).await.unwrap();

    assert!(holds(&state, "old", "again"));
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_sign_in_whose_account_has_no_address_yet_is_still_paired_with_the_one_held() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    // As the pane saves it: the address is only in the folder the CLI signed in to.
    let mut new = state.id_store.identity_get("new").unwrap().unwrap();
    new.context = json!({});
    state.id_store.identity_delete("new").unwrap();
    state.id_store.identity_upsert(&new).unwrap();
    wrote(&state, "old", "before", 100);
    wrote(&state, "new", "after", 0);
    agent_def(&state, "a1");
    state.identity_store.agent_identity_link("a1", "old", "claude").unwrap();

    let answer = call(&state, None, COMMAND_IDENTITY_ACCOUNT_SIGNED_IN, json!({ "account_id": "new" })).await.unwrap();

    assert_eq!(answer["account_id"], json!("old"));
    assert!(holds(&state, "old", "after"));
}

/// Stopped agents on both logins: the login with more of them stays, and it takes the newest sign-in.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn with_stopped_agents_on_both_logins_the_newest_sign_in_is_not_deleted() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    wrote(&state, "old", "before", 100);
    wrote(&state, "new", "after", 0);
    busier(&state, "old");
    agent_def(&state, "a3");
    state.identity_store.agent_identity_link("a3", "new", "claude").unwrap();

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["old"]);
    assert!(holds(&state, "old", "after"));
    assert_eq!(linked_account(&state, "a3"), ["old"]);
}

/// The newest sign-in is on a login a pane is on: its file can't be taken, so that login stays until it can.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_newer_sign_in_a_pane_is_on_is_not_deleted_and_moves_once_the_pane_is_stopped() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    wrote(&state, "old", "before", 100);
    wrote(&state, "new", "after", 10);
    busier(&state, "old");
    agent_def(&state, "a3");
    state.identity_store.agent_identity_link("a3", "new", "claude").unwrap();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "a3", "Agent a3", "new", None, true).await;

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["new", "old"]);
    assert!(holds(&state, "new", "after"), "not taken from under the pane, and not deleted");

    // The kept login's CLI refreshes meanwhile: that is no newer sign-in.
    wrote(&state, "old", "refreshed", 0);
    crate::server::prep::set_block_meta(&state, &[block.as_str()], &[("agent:desired", json!("stopped"))]);
    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["old"]);
    assert!(holds(&state, "old", "after"));
    cleanup(&[&block]);
}

/// A later sign-in replaces one still waiting to move, and the older one is not moved over it afterwards.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_later_sign_in_replaces_one_still_waiting_to_move() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    wrote(&state, "old", "before", 100);
    wrote(&state, "new", "second", 20);
    busier(&state, "old");
    agent_def(&state, "a3");
    state.identity_store.agent_identity_link("a3", "new", "claude").unwrap();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "a3", "Agent a3", "new", None, true).await;
    merge::run_in(&state, Some(&identities_root()));

    login(&state, "third", "valid", "me@example.com", "u1", "o1", 3);
    wrote(&state, "third", "third", 0);
    merge::run_in(&state, Some(&identities_root()));
    assert!(holds(&state, "old", "third"));

    crate::server::prep::set_block_meta(&state, &[block.as_str()], &[("agent:desired", json!("stopped"))]);
    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["old"]);
    assert!(holds(&state, "old", "third"));
    cleanup(&[&block]);
}

/// While the move waits for the CLI's lock, the login kept is signed in to another account in the same folder. The
/// sign-in of the first account does not go into it.
#[cfg(not(target_os = "macos"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_that_became_another_account_while_the_move_waited_is_left_alone() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    wrote(&state, "old", "before", 100);
    wrote(&state, "new", "after", 0);
    agent_def(&state, "a1");
    state.identity_store.agent_identity_link("a1", "old", "claude").unwrap();
    let dir = std::path::PathBuf::from(dir_of(&state, "old"));
    std::fs::create_dir(dir.join(".oauth_refresh.lock")).unwrap();
    let signing_in = {
        let (state, dir) = (state.clone(), dir.clone());
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let other = json!({ "oauthAccount": { "emailAddress": "me@example.com", "accountUuid": "u1", "organizationUuid": "team" } });
            std::fs::write(dir.join(".claude.json"), other.to_string()).unwrap();
            wrote(&state, "old", "team", 0);
            std::fs::remove_dir(dir.join(".oauth_refresh.lock")).unwrap();
        })
    };

    merge::run_in(&state, Some(&identities_root()));
    signing_in.join().unwrap();

    assert!(holds(&state, "old", "team"), "the team account's login holds the personal account's sign-in");
    assert_eq!(ids(&state), ["new", "old"]);
}

/// The CLI refreshes the kept login while holding the lock the move waits for: the new sign-in still goes in.
#[cfg(not(target_os = "macos"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refresh_while_the_move_waits_does_not_lose_the_new_sign_in() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    wrote(&state, "old", "before", 100);
    wrote(&state, "new", "after", 10);
    agent_def(&state, "a1");
    state.identity_store.agent_identity_link("a1", "old", "claude").unwrap();
    let lock = std::path::Path::new(&dir_of(&state, "old")).join(".oauth_refresh.lock");
    std::fs::create_dir(&lock).unwrap();
    let refreshing = {
        let state = state.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            wrote(&state, "old", "refreshed", 0);
            std::fs::remove_dir(&lock).unwrap();
        })
    };

    let answer = call(&state, None, COMMAND_IDENTITY_ACCOUNT_SIGNED_IN, json!({ "account_id": "new" })).await.unwrap();
    refreshing.join().unwrap();
    assert_eq!(answer["account_id"], json!("old"), "the pane is not linked to a login that will go");

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["old"]);
    assert!(holds(&state, "old", "after"));
}

/// The computer stopped right after the sign-in moved into a login that was signed out, before its status was saved:
/// the agents end on the login that holds the sign-in.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_renewal_of_a_signed_out_login_cut_off_after_the_move_keeps_the_sign_in() {
    let state = test_state();
    login(&state, "old", "needs_reauth", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    wrote(&state, "old", "after", 0);
    std::fs::remove_file(sign_in_path(&state, "new")).unwrap();
    agent_def(&state, "a1");
    state.identity_store.agent_identity_link("a1", "old", "claude").unwrap();

    merge::run_in(&state, Some(&identities_root()));

    let on = linked_account(&state, "a1");
    assert!(holds(&state, &on[0], "after"), "the agent is on login {on:?}, which has no sign-in; logins left: {:?}", ids(&state));
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn the_login_with_a_valid_sign_in_is_kept_over_a_newer_signed_out_one() {
    let state = test_state();
    login(&state, "good", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "dead", "needs_reauth", "me@example.com", "u1", "o1", 2);
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "dead", "claude").unwrap();

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["dead"], "the login the agent is on stays, with the sign-in that works");
    assert_eq!(linked_account(&state, "ag"), ["dead"], "its agent did not move");
    assert!(signed_in_file(&state, "dead"));
}

#[tokio::test]
async fn the_last_valid_credential_of_an_account_is_never_removed() {
    let state = test_state();
    // Neither login is signed in: the newest stays, and nothing of the other's folder is deleted
    // while the one kept has no valid sign-in to stand in for it.
    login(&state, "a", "needs_reauth", "me@example.com", "u1", "o1", 1);
    login(&state, "b", "needs_reauth", "me@example.com", "u1", "o1", 2);
    let a_dir = dir_of(&state, "a");

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["b"]);
    assert!(std::path::Path::new(&a_dir).join(".credentials.json").exists(), "its folder waits for the orphan sweep");
}

#[tokio::test]
async fn two_rows_on_one_folder_never_remove_the_folder_the_login_kept_uses() {
    let state = test_state();
    login(&state, "one", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "two", "valid", "me@example.com", "u1", "o1", 2);
    let shared = dir_of(&state, "two");
    let mut one = state.id_store.identity_get("one").unwrap().unwrap();
    one.secret_ref = SecretRef::OAuthConfigDir { dir: shared.clone() };
    state.id_store.identity_upsert(&one).unwrap();

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["two"]);
    assert!(signed_in_file(&state, "two"), "the folder both rows named is the login kept's");
}

#[tokio::test]
async fn a_different_email_of_the_same_provider_stays_a_separate_account() {
    let state = test_state();
    login(&state, "mine", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "yours", "valid", "you@example.com", "u2", "o2", 2);
    merge::run_in(&state, Some(&identities_root()));
    assert_eq!(ids(&state), ["mine", "yours"]);
    assert!(signed_in_file(&state, "mine") && signed_in_file(&state, "yours"));
}

#[tokio::test]
async fn one_email_in_a_personal_and_a_team_organisation_stays_two_accounts() {
    let state = test_state();
    login(&state, "personal", "valid", "me@example.com", "u1", "personal-org", 1);
    login(&state, "team", "valid", "me@example.com", "u1", "team-org", 2);
    merge::run_in(&state, Some(&identities_root()));
    assert_eq!(ids(&state), ["personal", "team"]);
}

#[tokio::test]
async fn another_providers_login_with_the_same_email_is_not_a_copy() {
    let state = test_state();
    login(&state, "claude-one", "valid", "me@example.com", "u1", "o1", 1);
    let mut other = account("codex-one", "codex", "valid");
    other.context = json!({ "email": "me@example.com" });
    state.id_store.identity_upsert(&other).unwrap();
    merge::run_in(&state, Some(&identities_root()));
    assert_eq!(ids(&state), ["claude-one", "codex-one"]);
}

#[tokio::test]
async fn a_pass_with_nothing_to_merge_changes_nothing_and_a_second_pass_does_nothing() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    merge::run_in(&state, Some(&identities_root()));
    let after = ids(&state);
    merge::run_in(&state, Some(&identities_root()));
    assert_eq!(ids(&state), after);
    assert_eq!(after, ["new"]);
}

#[tokio::test]
async fn a_login_outside_the_identities_root_keeps_its_folder() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    let old_dir = dir_of(&state, "old");
    // No root, or one the folder isn't in (the user's own `~/.claude`): the row goes, the folder is never deleted.
    merge::run_in(&state, Some(&std::env::temp_dir().join("an-unrelated-root")));
    assert_eq!(ids(&state), ["new"]);
    assert!(std::path::Path::new(&old_dir).join(".credentials.json").exists());
}

fn meta_of(state: &AppState, block: &str, key: &str) -> serde_json::Value {
    state.mstore.get::<Block>(block).unwrap().unwrap().meta.get(key).cloned().unwrap_or(serde_json::Value::Null)
}

#[tokio::test]
async fn the_never_fail_over_mark_goes_to_the_login_kept() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    state.id_store.identity_set_never_failover("old", true).unwrap();

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["new"]);
    let kept = state.id_store.identity_get("new").unwrap().unwrap();
    assert!(failover::is_never(&kept), "the person's mark survives the merge");
}

#[tokio::test]
async fn an_agent_stopped_on_purpose_is_linked_to_the_login_kept_and_stays_stopped() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "old", "claude").unwrap();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Agent ag", "old", None, false).await;
    crate::server::prep::set_block_meta(&state, &[block.as_str()], &[("agent:desired", json!("stopped"))]);
    busier(&state, "new");

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["new"], "the login is removed: no pane that may run is on it");
    assert_eq!(linked_account(&state, "ag"), ["new"]);
    assert_eq!(meta_of(&state, &block, "agent:desired"), json!("stopped"), "a merge never starts an agent");
    assert_eq!(meta_of(&state, &block, "agent:run_account"), json!("new"), "its pane no longer names a login that is gone");
    cleanup(&[&block]);
}

#[tokio::test]
async fn a_switch_someone_queued_to_another_account_is_not_overwritten() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    login(&state, "third", "valid", "other@example.com", "u9", "o9", 3);
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "old", "claude").unwrap();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Agent ag", "old", None, true).await;
    crate::server::prep::set_block_meta(&state, &[block.as_str()], &[("agent:pending_account", json!("third")), ("agent:pending_by", json!("operator"))]);
    busier(&state, "new");

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(meta_of(&state, &block, "agent:pending_account"), json!("third"), "the queued choice stays");
    assert_eq!(linked_account(&state, "ag"), ["old"], "the agent is left for its own switch");
    assert!(ids(&state).contains(&"old".to_string()), "so is the login it is on, until it has moved");
    cleanup(&[&block]);
}

#[tokio::test]
async fn a_switch_queued_to_a_duplicate_lands_on_the_login_kept() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    login(&state, "third", "valid", "other@example.com", "u9", "o9", 3);
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "third", "claude").unwrap();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Agent ag", "third", None, true).await;
    // The agent is mid-turn on another account, and a move to the duplicate waits for the turn to end.
    crate::server::prep::set_block_meta(&state, &[block.as_str()], &[("agent:pending_account", json!("old")), ("agent:pending_by", json!("operator"))]);

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["new", "third"], "the duplicate is removed");
    assert_eq!(meta_of(&state, &block, "agent:pending_account"), json!("new"), "the queued move goes to the login kept, not to a login that is gone");
    assert_eq!(linked_account(&state, "ag"), ["third"], "the agent stays where it is until its turn ends");
    cleanup(&[&block]);
}

#[tokio::test]
async fn a_stopped_panes_auth_env_follows_it_to_the_login_kept() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "old", "claude").unwrap();
    let var = crate::backend::providers::get_provider("claude").unwrap().auth_config_dir_env_var;
    let (old_dir, new_dir) = (dir_of(&state, "old"), dir_of(&state, "new"));
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Agent ag", "old", None, false).await;
    crate::server::prep::set_block_meta(&state, &[block.as_str()], &[("agent:desired", json!("stopped")), ("cmd:env", json!({ var: old_dir }))]);
    busier(&state, "new");

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["new"]);
    assert_eq!(meta_of(&state, &block, "cmd:env")[var], json!(new_dir), "a later sign-in check or recovery looks in the folder that is kept");
    assert_eq!(meta_of(&state, &block, "agent:desired"), json!("stopped"), "and the pane is not started");
    assert_eq!(meta_of(&state, &block, "agent:run_account"), json!("new"));
    cleanup(&[&block]);
}

/// A pane that was launched on the duplicate while its agent has since moved to the login kept (a switch
/// by stable id, a failover): nothing links the agent to the duplicate, but the pane still names it.
async fn pinned_pane(state: &AppState, agent: &str) -> String {
    login(state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(state, "new", "valid", "me@example.com", "u1", "o1", 2);
    agent_def(state, agent);
    state.identity_store.agent_identity_link(agent, "new", "claude").unwrap();
    let tab = new_tab(state).await;
    pane(state, &tab, agent, &format!("Agent {agent}"), "old", None, false).await
}

fn config_dir_env(state: &AppState, block: &str) -> Option<String> {
    let block = state.mstore.get::<Block>(block).unwrap().unwrap();
    blockcontroller::cmd_env_of(&block.meta).get("CLAUDE_CONFIG_DIR").cloned()
}

#[tokio::test]
async fn a_stopped_pane_still_on_the_duplicate_follows_its_agent_and_the_duplicate_goes() {
    let state = test_state();
    let block = pinned_pane(&state, "ag").await;
    crate::server::prep::set_block_meta(&state, &[block.as_str()], &[("agent:desired", json!("stopped"))]);

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(meta_of(&state, &block, "agent:run_account"), json!("new"), "the pane names the login its agent is on");
    assert_eq!(config_dir_env(&state, &block), Some(dir_of(&state, "new")));
    assert_eq!(meta_of(&state, &block, "agent:desired"), json!("stopped"), "a merge never starts an agent");
    assert_eq!(ids(&state), ["new"], "nothing names the duplicate any more");
    cleanup(&[&block]);
}

#[tokio::test]
async fn an_idle_running_pane_still_on_the_duplicate_restarts_on_its_agents_login() {
    let state = test_state();
    let block = pinned_pane(&state, "ag").await;

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(config_dir_env(&state, &block), Some(dir_of(&state, "new")), "the restart reads the login kept");
    assert_eq!(meta_of(&state, &block, "agent:desired"), json!("running"), "it was restarted");
    assert_eq!(meta_of(&state, &block, "agent:run_account"), json!("new"), "named even when nothing spawned yet, so it is not replaced again");
    assert_eq!(linked_account(&state, "ag"), ["new"], "the agent's own link is never changed here");
    assert_eq!(ids(&state), ["new"], "and the duplicate goes in the same pass");
    cleanup(&[&block]);
}

#[tokio::test]
async fn a_pane_in_a_turn_on_the_duplicate_is_left_for_the_next_pass() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "new", "claude").unwrap();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Agent ag", "old", None, true).await;

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(meta_of(&state, &block, "agent:run_account"), json!("old"), "not restarted under its turn");
    assert_eq!(meta_of(&state, &block, "agent:desired"), serde_json::Value::Null);
    assert!(ids(&state).contains(&"old".to_string()), "the login stays while a pane runs on it");
    cleanup(&[&block]);
}

#[tokio::test]
async fn a_pane_of_an_agent_with_no_login_of_its_own_is_left_alone() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    agent_def(&state, "ag");
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Agent ag", "old", None, false).await;

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(meta_of(&state, &block, "agent:run_account"), json!("old"));
    assert_eq!(meta_of(&state, &block, "agent:desired"), serde_json::Value::Null, "not restarted onto a login nobody chose");
    cleanup(&[&block]);
}

#[tokio::test]
async fn a_switch_by_stable_id_lands_on_the_login_the_merge_keeps() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    let accounts = state.id_store.identity_list(None).unwrap();
    let stable = crate::identity::stable_account::stable_account_id(&accounts[0]).expect("a stable id");

    let picked = accounts::pick(&state, &accounts, &stable, &[], "claude").unwrap();
    assert_eq!(picked.id, "new", "the newest valid login, not the oldest copy");
    let any = accounts::pick(&state, &accounts, "any with quota", &[], "claude").unwrap();
    assert_eq!(any.id, "new", "`any` never lands on a copy that is about to be removed");

    state.id_store.identity_set_status("new", "needs_reauth").unwrap();
    let accounts = state.id_store.identity_list(None).unwrap();
    assert_eq!(accounts::pick(&state, &accounts, &stable, &[], "claude").unwrap().id, "old", "a signed-in login still beats a newer signed-out one");
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_switch_does_not_land_on_a_newer_sign_in_while_agents_are_on_the_older_login() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    agent_def(&state, "a1");
    state.identity_store.agent_identity_link("a1", "old", "claude").unwrap();
    let accounts = state.id_store.identity_list(None).unwrap();
    let stable = crate::identity::stable_account::stable_account_id(&accounts[0]).expect("a stable id");

    assert_eq!(accounts::pick(&state, &accounts, &stable, &[], "claude").unwrap().id, "old");
    assert_eq!(accounts::pick(&state, &accounts, "any with quota", &[], "claude").unwrap().id, "old");
}

#[tokio::test]
async fn a_failure_from_the_duplicate_is_not_charged_to_the_login_kept() {
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "new", "claude").unwrap();
    let tab = new_tab(&state).await;
    let block = pane(&state, &tab, "ag", "Agent ag", "old", Some(failure("auth", None, None)), false).await;
    crate::server::prep::set_block_meta(&state, &[block.as_str()], &[("agent:desired", json!("stopped"))]);
    assert!(stored_failure(&state, &block).is_some_and(|f| !f.is_null()), "the pane starts with its failure");

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(meta_of(&state, &block, "agent:run_account"), json!("new"));
    assert!(stored_failure(&state, &block).is_none_or(|f| f.is_null()), "the old login's failure does not follow the pane to the login kept");
    cleanup(&[&block]);
}

/// A Codex login of `email` whose `auth.json` names the workspace `ws`.
fn codex_login(state: &AppState, id: &str, email: &str, ws: Option<&str>, created_at: i64) {
    let mut a = account(id, "codex", "valid");
    a.context = json!({ "email": email });
    a.created_at = created_at;
    let dir = match &a.secret_ref {
        SecretRef::OAuthConfigDir { dir } => dir.clone(),
        _ => unreachable!(),
    };
    let tokens = match ws {
        Some(ws) => json!({ "account_id": ws }),
        None => json!({}),
    };
    std::fs::write(std::path::Path::new(&dir).join("auth.json"), json!({ "tokens": tokens }).to_string()).unwrap();
    state.id_store.identity_upsert(&a).unwrap();
}

#[tokio::test]
async fn one_codex_email_in_two_workspaces_stays_two_accounts() {
    let state = test_state();
    codex_login(&state, "personal", "me@example.com", Some("ws-personal"), 1);
    codex_login(&state, "team", "me@example.com", Some("ws-team"), 2);
    codex_login(&state, "unsaid", "me@example.com", None, 3);

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["personal", "team", "unsaid"], "nothing is removed");
}

#[tokio::test]
async fn two_codex_logins_of_one_workspace_merge() {
    let state = test_state();
    codex_login(&state, "old", "me@example.com", Some("ws-1"), 1);
    codex_login(&state, "new", "me@example.com", Some("ws-1"), 2);

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["new"]);
}

/// Codex seals its sign-in at rest, so there may be no file to move: the newer login is the one kept.
#[tokio::test]
async fn a_newer_codex_sign_in_is_not_removed_for_the_login_the_agents_are_on() {
    let state = test_state();
    codex_login(&state, "old", "me@example.com", Some("ws-1"), 1);
    codex_login(&state, "new", "me@example.com", Some("ws-1"), 2);
    agent_def(&state, "a1");
    state.identity_store.agent_identity_link("a1", "old", "codex").unwrap();

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(ids(&state), ["new"]);
    assert_eq!(linked_account(&state, "a1"), ["new"]);
}

/// A merge of two logins of one account moves the agents by itself: nobody chose anything for them.
#[tokio::test]
async fn a_merge_keeps_the_route_a_moved_agent_waits_for() {
    use crate::backend::model_gateway::pending_route::{pending_of, set_pending, Pending};
    let state = test_state();
    login(&state, "old", "valid", "me@example.com", "u1", "o1", 1);
    login(&state, "new", "valid", "me@example.com", "u1", "o1", 2);
    agent_def(&state, "waiting");
    state.identity_store.agent_identity_link("waiting", "old", "claude").unwrap();
    let pending = Pending { harness: "claude".into(), route: "openrouter".into(), model: "deepseek/deepseek-v4-pro-0813".into(), key_label: "OpenRouter API key".into() };
    set_pending(&state.mstore, "waiting", &pending).unwrap();
    busier(&state, "new");

    merge::run_in(&state, Some(&identities_root()));

    assert_eq!(linked_account(&state, "waiting"), ["new"], "it was moved");
    assert_eq!(pending_of(&state.mstore, "waiting"), Some(pending));
}
