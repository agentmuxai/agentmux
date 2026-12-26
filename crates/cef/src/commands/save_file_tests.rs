// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_chosen_file_holds_the_bytes_before_the_answer_says_saved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    assert_eq!(finish(SaveAnswer::Chosen(path.clone()), b"hello"), Ok(true));
    assert_eq!(std::fs::read(&path).unwrap(), b"hello");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing else is left in the folder");
}

#[test]
fn replacing_a_file_leaves_only_the_new_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    for text in ["first", "a longer second text", "3rd", ""] {
        assert_eq!(finish(SaveAnswer::Chosen(path.clone()), text.as_bytes()), Ok(true));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }
}

#[test]
fn cancel_is_an_answer_and_a_dialog_that_never_opened_is_an_error() {
    assert_eq!(finish(SaveAnswer::Cancelled, b"x"), Ok(false));
    assert!(finish(SaveAnswer::Failed, b"x").is_err());
}

#[test]
fn a_file_that_cannot_be_written_is_an_error_that_names_no_path() {
    let dir = tempfile::tempdir().unwrap();
    // A folder that is gone.
    let gone = dir.path().join("gone-folder").join("notes.txt");
    let why = finish(SaveAnswer::Chosen(gone), b"x").unwrap_err();
    assert!(why.starts_with("the file could not be written"), "{why}");
    assert!(!why.contains("gone-folder") && !why.contains("notes.txt"), "{why}");
    // A folder where the file should be: it stays.
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    assert!(finish(SaveAnswer::Chosen(folder.clone()), b"x").is_err());
    assert!(folder.is_dir());
}

#[cfg(target_os = "windows")]
#[test]
fn a_read_only_file_is_an_error_and_keeps_its_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("locked.txt");
    std::fs::write(&path, b"old").unwrap();
    let writable = std::fs::metadata(&path).unwrap().permissions();
    let mut locked = writable.clone();
    locked.set_readonly(true);
    std::fs::set_permissions(&path, locked).unwrap();
    assert!(finish(SaveAnswer::Chosen(path.clone()), b"new text").is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"old");
    std::fs::set_permissions(&path, writable).unwrap();
}

#[cfg(target_os = "windows")]
#[test]
fn a_saved_file_is_marked_as_one_that_came_from_a_page() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tool.exe");
    assert_eq!(finish(SaveAnswer::Chosen(path.clone()), b"MZ"), Ok(true));
    let mark = std::fs::read_to_string(format!("{}:Zone.Identifier", path.display())).unwrap();
    assert!(mark.contains("ZoneId=3"), "{mark}");
}

/// Linux's always-full device: opening it works, writing does not.
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_is_an_error() {
    let mut full = OpenOptions::new().write(true).open("/dev/full").unwrap();
    assert!(write_over(&mut full, b"x").is_err());
}

#[test]
fn one_dialog_at_a_time_and_the_next_may_open_once_it_is_answered() {
    let first = OneDialog::open().expect("nothing is open");
    assert!(OneDialog::open().is_none());
    assert!(OneDialog::open().is_none(), "being refused does not free the open one's place");
    drop(first);
    assert!(OneDialog::open().is_some());
}

/// The route's answer to `len` bytes with `bearer` as the token. No test may get as far as a dialog, so none sends
/// both the right token and a body within the limit.
async fn status_of(state: Arc<AppState>, bearer: Option<&str>, len: usize) -> StatusCode {
    let mut request = axum::http::Request::builder().uri(ROUTE);
    if let Some(bearer) = bearer {
        request = request.header("authorization", format!("Bearer {bearer}"));
    }
    let request = request.body(axum::body::Body::from(vec![b'x'; len])).unwrap();
    handle(State(state), Query(SaveQuery { name: "a.txt".into(), window: "main".into() }), request).await.0
}

#[tokio::test]
async fn only_the_pages_token_may_save() {
    let state = Arc::new(AppState::default());
    for bearer in [None, Some("guess"), Some(""), Some(forward_token())] {
        assert_eq!(status_of(state.clone(), bearer, 3).await, StatusCode::UNAUTHORIZED, "{bearer:?}");
    }
}

#[tokio::test]
async fn more_than_the_limit_is_refused_before_any_dialog() {
    let state = Arc::new(AppState::default());
    let token = state.ipc_token.clone();
    assert_eq!(status_of(state, Some(&token), MAX_BYTES + 1).await, StatusCode::PAYLOAD_TOO_LARGE);
}
