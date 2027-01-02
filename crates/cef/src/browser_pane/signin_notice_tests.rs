// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn called(name: &str, session: Option<&str>, context: i64, payload: &str) -> Vec<u8> {
    let mut m = serde_json::json!({
        "method": "Runtime.bindingCalled",
        "params": { "name": name, "payload": payload, "executionContextId": context },
    });
    if let Some(s) = session {
        m["sessionId"] = serde_json::json!(s);
    }
    m.to_string().into_bytes()
}

const SIGNIN: &str = r#"{"kind":"signin","username":"alex","password":"correct horse"}"#;

#[test]
fn only_an_http_origin_with_a_host_is_savable() {
    for ok in ["https://accounts.example.com", "http://localhost:8080"] {
        assert!(savable(ok), "{ok}");
    }
    for bad in ["", "null", "://", "about:blank", "data:", "file://", "https://", "https://a.example/path", "chrome-extension://abc"] {
        assert!(!savable(bad), "{bad}");
    }
}

#[test]
fn our_binding_s_call_is_taken_and_nothing_else_is() {
    // Ours: taken, even with no world noted for it (then dropped).
    assert!(take(910_001, &called(BINDING, None, 3, SIGNIN)));
    // Someone else's binding, another event, a console line naming ours, garbage: handed on.
    assert!(!take(910_001, &called("agentmuxSideButton", None, 3, "{}")));
    assert!(!take(910_001, br#"{"method":"Page.loadEventFired","params":{}}"#));
    let console = serde_json::json!({ "method": "Runtime.consoleAPICalled", "params": { "args": [{ "value": BINDING }] } });
    assert!(!take(910_001, console.to_string().as_bytes()));
    assert!(!take(910_001, b"agentmuxSignIn but not json"));
}

#[test]
fn a_sign_in_is_named_by_the_world_it_came_from_never_by_the_page() {
    note_world(910_002, None, "main", 7, "https://accounts.example.com");
    note_world(910_002, Some("S1"), "child", 7, "https://widget.example.net");
    note_world(910_002, None, "blank", 9, "://");
    assert_eq!(origin_of(910_002, None, 7).as_deref(), Some("https://accounts.example.com"));
    assert_eq!(origin_of(910_002, Some("S1"), 7).as_deref(), Some("https://widget.example.net"), "the same context id in another session is another frame");
    assert_eq!(origin_of(910_002, None, 9), None, "an opaque frame is refused");
    assert_eq!(origin_of(910_002, None, 8), None);
    // A frame's new document replaces its world.
    note_world(910_002, None, "main", 11, "https://accounts.example.com");
    assert_eq!(origin_of(910_002, None, 7), None);
    // Frames that left the page are forgotten.
    keep_frames(910_002, &["child".to_string()].into());
    assert_eq!(origin_of(910_002, None, 11), None);
    assert!(origin_of(910_002, Some("S1"), 7).is_some());
    forget(910_002);
    assert_eq!(origin_of(910_002, Some("S1"), 7), None);
}

#[test]
fn the_listener_reports_seven_kinds() {
    assert!(matches!(serde_json::from_str::<Notice>(SIGNIN), Ok(Notice::Signin { .. })));
    let field = r#"{"kind":"newpassword","field":"t-1","username":"alex","passwordrules":"required: digit;","maxlength":32}"#;
    match serde_json::from_str::<Notice>(field) {
        Ok(Notice::NewPassword { field, passwordrules, minlength, maxlength, .. }) => {
            assert_eq!(field, "t-1");
            assert_eq!((passwordrules.as_deref(), minlength, maxlength), (Some("required: digit;"), None, Some(32)));
        }
        _ => panic!("a new-password field with its limits"),
    }
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"newpassword","username":""}"#), Ok(Notice::NewPassword { .. })), "a field with no limits");
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"signup","username":"alex","password":"pw"}"#), Ok(Notice::Signup { .. })));
    assert!(serde_json::from_str::<Notice>(r#"{"kind":"signup","username":"alex"}"#).is_err(), "a sign-up without a password");
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"change","username":"alex","password":"new"}"#), Ok(Notice::Change { .. })));
    assert!(serde_json::from_str::<Notice>(r#"{"kind":"change","username":"alex"}"#).is_err(), "a change without a new password");
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"identifier","username":"alex"}"#), Ok(Notice::Identifier { .. })));
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"left"}"#), Ok(Notice::Left)));
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"changeposted"}"#), Ok(Notice::ChangePosted)));
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"changeleft"}"#), Ok(Notice::ChangeLeft)));
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"changeback"}"#), Ok(Notice::ChangeBack)));
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"landed","form":true,"ok":false}"#), Ok(Notice::Landed { form: true, ok: false, .. })));
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"form"}"#), Ok(Notice::Form)));
    assert!(serde_json::from_str::<Notice>(r#"{"kind":"signin","username":"alex"}"#).is_err(), "a sign-in without a password");
    assert!(serde_json::from_str::<Notice>(r#"{"kind":"other"}"#).is_err());
}

#[test]
fn the_listener_reports_what_the_person_does_in_a_login_field() {
    let open = serde_json::from_str::<Notice>(r#"{"kind":"open","role":"username","text":"al"}"#);
    assert!(matches!(&open, Ok(Notice::Open { role, text: Some(t) }) if role == "username" && t.0.as_str() == "al"));
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"open","role":"password"}"#), Ok(Notice::Open { text: None, .. })), "no text for a password field");
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"key","key":"ArrowDown"}"#), Ok(Notice::Key { .. })));
    assert!(matches!(serde_json::from_str::<Notice>(r#"{"kind":"close"}"#), Ok(Notice::Close)));
    assert!(serde_json::from_str::<Notice>(r#"{"kind":"key"}"#).is_err(), "a key without its name");
}

#[test]
fn a_report_about_the_list_goes_to_srv_by_its_own_method_with_the_frames_origin_from_the_host() {
    let (method, args) = list_report(serde_json::from_str(r#"{"kind":"open","role":"username","text":"al"}"#).unwrap(), "b1", "https://shop.example.com");
    assert_eq!(method, "FieldOpen");
    assert_eq!(args, serde_json::json!({ "block_id": "b1", "origin": "https://shop.example.com", "role": "username", "text": "al" }));
    let (method, args) = list_report(serde_json::from_str(r#"{"kind":"key","key":"Escape"}"#).unwrap(), "b1", "https://shop.example.com");
    assert_eq!((method, args), ("FieldKey", serde_json::json!({ "block_id": "b1", "key": "Escape" })));
    let (method, args) = list_report(serde_json::from_str(r#"{"kind":"close"}"#).unwrap(), "b1", "https://shop.example.com");
    assert_eq!((method, args), ("FieldClose", serde_json::json!({ "block_id": "b1" })));
}

#[test]
fn the_list_asks_only_for_the_text_of_a_user_name_field_and_only_on_the_persons_own_events() {
    // The one text a report carries is a user name field's, clipped; a password field's value is never read there.
    assert_eq!(SCRIPT.matches(r#"text: role === "username" ? el.value.slice(0, 64) : undefined"#).count(), 1);
    let start = SCRIPT.find("const loginRole").expect("the list's rules");
    let end = SCRIPT.find("const watchLeaving").expect("what follows them");
    let list = &SCRIPT[start..end];
    assert!(!list.contains("password.value") && !list.contains("pw.value"), "no password value in the list's code");
    assert_eq!(list.matches("isTrusted").count(), 4, "pointerdown, focusin, keydown and input each count only the person's own");
}

#[test]
fn the_list_is_asked_for_only_in_a_login_field_the_listener_already_knows() {
    for needle in ["const loginRole", "newPasswordField(el)", "changeField(group) === el", "passwords.some(newPasswordField)", "window.__agentmuxList"] {
        assert!(SCRIPT.contains(needle), "{needle}");
    }
}

#[test]
fn the_listener_reads_a_password_change_by_its_new_password_and_never_sends_the_current_one() {
    for needle in ["const changeField", r#"kind: "change""#, "password: changed.value", r#"autocomplete(p).includes("current-password")"#] {
        assert!(SCRIPT.contains(needle), "{needle}");
    }
    // Only the field for the new password is read: the current one's value is never taken.
    assert!(!SCRIPT.contains("current.value"));
}

#[test]
fn the_listener_counts_only_the_persons_own_sign_ins() {
    assert!(SCRIPT.contains(&format!("window.{BINDING}(")));
    for needle in ["e.isTrusted", "new-password", r#"type === "password""#, "capture: true", "\"submit\"", "\"keydown\"", "\"click\"", "\"focusin\"", "personAt < PERSON_MS"] {
        assert!(SCRIPT.contains(needle), "{needle}");
    }
}

#[test]
fn a_change_sent_after_an_agents_input_is_the_agents_for_as_long_as_the_listener_takes_it() {
    let window = SCRIPT
        .split_once("const PERSON_MS = ")
        .and_then(|(_, rest)| rest.split_once(';'))
        .and_then(|(ms, _)| ms.parse::<u64>().ok())
        .expect("the listener's window");
    // The report reaches the host a moment after the submit: the half second is for that.
    assert!(crate::browser_pane::agent_input::CHANGE_GRACE >= std::time::Duration::from_millis(window + 500));
}

#[tokio::test]
async fn a_panes_notices_reach_srv_in_the_order_they_were_seen() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let tx = in_order(&tokio::runtime::Handle::current(), move |method, _| {
        let log = log.clone();
        async move {
            // The offer's request is the slower one: the settle must still wait for it.
            if method == "Offer" {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            log.lock().push(method);
        }
    });
    tx.send(("Offer", serde_json::json!({}))).unwrap();
    tx.send(("Settled", serde_json::json!({}))).unwrap();
    drop(tx);
    for _ in 0..100 {
        if seen.lock().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(*seen.lock(), ["Offer", "Settled"]);
}

#[test]
fn a_sign_in_is_settled_by_the_frame_it_was_sent_from() {
    let b = 910_031;
    note_world(b, Some("S1"), "IFRAME-1", 12, "https://login.example.net");
    // No pane: nothing is sent, but the frame is still noted.
    assert!(take(b, &called(BINDING, Some("S1"), 12, SIGNIN)));
    assert!(signed_in_from(b, "IFRAME-1"));
    assert!(!signed_in_from(b, "MAIN"), "another frame's navigation says nothing about it");
    forget(b);
    assert!(!signed_in_from(b, "IFRAME-1"));
}

#[test]
fn the_forms_a_page_showed_are_kept_to_tell_srv_again_until_the_pane_goes() {
    let b = 910_041;
    FORMS.lock().entry(b).or_default().insert("https://login.example.net".to_string());
    FORMS.lock().entry(b).or_default().insert("https://accounts.example.org".to_string());
    let mine: Vec<String> = forms().into_iter().filter(|(id, _)| *id == b).map(|(_, o)| o).collect();
    assert_eq!(mine, ["https://accounts.example.org", "https://login.example.net"]);
    forget(b);
    assert!(forms().iter().all(|(id, _)| *id != b));
}
