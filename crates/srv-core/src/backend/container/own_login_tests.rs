use super::*;
use std::path::PathBuf;

#[test]
fn an_account_has_one_folder_and_another_account_another() {
    let root = Path::new("/root");
    let (a, b) = (login_dir(root, "/acct/a"), login_dir(root, "/acct/b"));
    assert_eq!(a, login_dir(root, "/acct/a"), "the same account always names the same folder");
    assert_ne!(a, b);
    assert!(a.starts_with(root.join(LOGIN_ROOT)));
}

/// Inside srv `AGENTMUX_DATA_HOME` is this version's own data folder. The login must not be kept there, or every upgrade
/// signs the containers out.
#[test]
fn every_version_of_a_channel_has_one_login_folder_and_another_instance_has_its_own() {
    let _lock = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _env = crate::test_support::EnvRestore::of(&["AGENTMUX_HOME_OVERRIDE", "AGENTMUX_DATA_HOME", "AGENTMUX_STATE_DIR", "AGENTMUX_SHARED_DIR"]);
    let install = tempfile::tempdir().unwrap();
    let shared = install.path().join("shared");
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
    std::env::set_var("AGENTMUX_STATE_DIR", &shared);
    std::env::set_var("AGENTMUX_SHARED_DIR", &shared);
    let login_in = |version: &str| {
        std::env::set_var("AGENTMUX_DATA_HOME", install.path().join("channels/stable/versions").join(version).join("data"));
        PathBuf::from(login_dir_for("/acct/a").unwrap())
    };
    let first = login_in("1.0.0");
    assert_eq!(login_in("1.0.1"), first, "an upgrade, or a rollback, finds the same login");
    assert!(first.starts_with(&shared), "{}", first.display());

    // A channel of its own, as a dev build or a local package build is, has a state folder of its own.
    std::env::set_var("AGENTMUX_STATE_DIR", install.path().join("channels/local-a/state"));
    assert_ne!(login_in("1.0.0"), first);

    // An isolated instance keeps everything under its own root, whatever state folder it inherited.
    let isolated = tempfile::tempdir().unwrap();
    std::env::set_var("AGENTMUX_STATE_DIR", &shared);
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", isolated.path());
    let other = login_in("1.0.0");
    assert!(other.starts_with(isolated.path()), "{}", other.display());
}

#[test]
fn a_login_folder_is_made_empty_and_what_is_in_it_is_never_touched() {
    let root = tempfile::tempdir().unwrap();
    let dir = login_dir(root.path(), "/acct/a");
    ensure_dir_under(root.path(), dir.to_str().unwrap()).unwrap();
    assert!(dir.is_dir());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "nothing is put in it: a missing file is signed out");
    // A sign-in the CLI wrote, and the lock beside it, stay exactly as they are through every later start.
    std::fs::write(dir.join(".credentials.json"), b"signed in").unwrap();
    std::fs::create_dir(dir.join(".oauth_refresh.lock")).unwrap();
    ensure_dir_under(root.path(), dir.to_str().unwrap()).unwrap();
    assert_eq!(std::fs::read(dir.join(".credentials.json")).unwrap(), b"signed in");
    assert!(dir.join(".oauth_refresh.lock").is_dir());
}

/// On a Linux host whose user is not uid 1000 the container's agent user is "other" to the folder AgentMux makes, so the
/// account's folder is writable by anyone; the folder above it is the user's alone, so no one else can reach it.
#[cfg(unix)]
#[test]
fn the_account_folder_is_writable_for_the_agent_user_and_unreachable_for_other_users() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = tempfile::tempdir().unwrap();
    let dir = login_dir(root.path(), "/acct/a");
    ensure_dir_under(root.path(), dir.to_str().unwrap()).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(&dir), ACCOUNT_MODE, "writable by the agent user, sticky");
    assert_eq!(mode(dir.parent().unwrap()), SHARED_MODE, "the way to it is the user's alone");
    assert_eq!(mode(&dir) & 0o1000, 0o1000, "no one removes another's files in it");
}

#[test]
fn the_staged_copies_an_earlier_version_left_are_removed_and_nothing_else_is() {
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join("container-credentials").join("agentmux-x").join("abc");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join(".credentials.json"), b"a copy").unwrap();
    let login = login_dir(root.path(), "/acct/a");
    ensure_dir_under(root.path(), login.to_str().unwrap()).unwrap();
    std::fs::write(login.join(".credentials.json"), b"signed in").unwrap();
    remove_old_staging_under(root.path());
    assert!(!root.path().join("container-credentials").exists());
    assert_eq!(std::fs::read(login.join(".credentials.json")).unwrap(), b"signed in", "a container's own login is not touched");
    remove_old_staging_under(root.path());
}

#[test]
fn only_a_folder_under_the_login_root_is_made() {
    let root = tempfile::tempdir().unwrap();
    let elsewhere = root.path().join("not-a-login-folder");
    ensure_dir_under(root.path(), elsewhere.to_str().unwrap()).unwrap();
    assert!(!elsewhere.exists());
}

#[test]
fn a_folder_that_holds_or_is_above_the_logins_is_exposed() {
    let root = Path::new("/data");
    assert!(is_exposed(root, &["/data".to_string()]));
    assert!(is_exposed(root, &["/data/container-logins".to_string()]));
    assert!(!is_exposed(root, &["/data/container-logins/abc".to_string(), "/work".to_string(), String::new()]));
}

#[test]
fn the_sign_in_message_says_what_to_run_and_where() {
    let message = sign_in_message();
    assert!(message.contains("claude auth login") && message.contains("Shell drawer"));
    assert!(message.contains("every container agent on this Claude account"), "one login for the account, not one per container");
}

#[test]
fn the_login_folder_is_outside_the_agents_own_claude_volume() {
    assert!(!CONTAINER_LOGIN_DIR.starts_with("/home/agent/.claude/"), "a mount inside the volume would be hidden by it");
    assert_eq!(STORAGE_DIR_ENV, "CLAUDE_SECURESTORAGE_CONFIG_DIR");
}
