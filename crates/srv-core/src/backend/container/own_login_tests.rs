use super::*;

#[test]
fn an_account_has_one_folder_and_another_account_another() {
    let root = Path::new("/root");
    let (a, b) = (login_dir(root, "/acct/a"), login_dir(root, "/acct/b"));
    assert_eq!(a, login_dir(root, "/acct/a"), "the same account always names the same folder");
    assert_ne!(a, b);
    assert!(a.starts_with(root.join(LOGIN_ROOT)));
}

#[test]
fn a_login_file_is_made_signed_out_and_an_existing_one_is_never_touched() {
    let root = tempfile::tempdir().unwrap();
    let dir = login_dir(root.path(), "/acct/a");
    ensure_file_under(root.path(), dir.to_str().unwrap()).unwrap();
    let file = dir.join(CLAUDE_CREDENTIALS_FILE);
    assert_eq!(std::fs::read(&file).unwrap(), SIGNED_OUT);
    // A sign-in the CLI wrote stays exactly as it is through every later start.
    std::fs::write(&file, b"signed in").unwrap();
    ensure_file_under(root.path(), dir.to_str().unwrap()).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"signed in");
}

#[test]
fn only_a_folder_under_the_login_root_gets_a_file() {
    let root = tempfile::tempdir().unwrap();
    let elsewhere = root.path().join("not-a-login-folder");
    std::fs::create_dir_all(&elsewhere).unwrap();
    ensure_file_under(root.path(), elsewhere.to_str().unwrap()).unwrap();
    assert!(!elsewhere.join(CLAUDE_CREDENTIALS_FILE).exists());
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
}
