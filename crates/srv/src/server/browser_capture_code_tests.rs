// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use agentmux_common::api_types::UiAutomationAuth;

fn request() -> CaptureRequest {
    CaptureRequest {
        auth: UiAutomationAuth { agent_id: "builder".into(), ts_secs: 0, sig: String::new() },
        pane: None,
        ref_: None,
        card: None,
        into: None,
        entry: Some("login-github".into()),
        download: false,
        timeout_ms: None,
        reason: Some("add the staging account's authenticator key".into()),
        near: None,
        prefix: None,
        shape: None,
        min_length: None,
        max_length: None,
        copy: false,
        part: Some("totp".into()),
        qr: false,
    }
}

#[test]
fn a_key_shown_as_text_is_read_by_the_base32_shape_whatever_the_agent_leaves_out() {
    let w = wanted(&CaptureRequest { ref_: Some("e7".into()), ..request() }).unwrap();
    assert_eq!((w.entry.as_str(), w.ref_.as_str()), ("login-github", "e7"));
    let shape = w.shape.expect("a shape");
    assert_eq!(shape.name.as_deref(), Some("base32"));
    assert!(shape.matches("JBSWY3DPEHPK3PXP") && shape.matches("jbsw y3dp ehpk 3pxp") && !shape.matches("not a key at all, just words"));
    let by_label = wanted(&CaptureRequest { near: Some("Setup key".into()), ..request() }).unwrap();
    assert_eq!(by_label.ref_, "", "the host finds the text beside the label");
    assert!(wanted(&CaptureRequest { ref_: Some("e7".into()), shape: Some("base32".into()), ..request() }).is_ok());
    assert!(wanted(&CaptureRequest { ref_: Some("e7".into()), copy: true, ..request() }).is_ok(), "the page's own copy button works too");
}

#[test]
fn a_picture_names_its_element_and_takes_no_shape() {
    let w = wanted(&CaptureRequest { ref_: Some("e3".into()), qr: true, part: None, ..request() }).unwrap();
    assert_eq!((w.ref_.as_str(), w.shape.is_none()), ("e3", true));
    for bad in [
        CaptureRequest { qr: true, ..request() },
        CaptureRequest { ref_: Some("e3".into()), qr: true, shape: Some("base32".into()), ..request() },
        CaptureRequest { ref_: Some("e3".into()), qr: true, near: Some("QR".into()), ..request() },
        CaptureRequest { ref_: Some("e3".into()), qr: true, copy: true, ..request() },
        CaptureRequest { ref_: Some("e3".into()), qr: true, min_length: Some(16), ..request() },
    ] {
        assert!(wanted(&bad).is_err());
    }
}

#[test]
fn the_login_is_named_and_it_is_the_one_part_a_capture_fills() {
    let no_entry = wanted(&CaptureRequest { ref_: Some("e7".into()), entry: None, ..request() }).unwrap_err();
    assert!(no_entry.contains("entry"), "{no_entry}");
    assert!(wanted(&CaptureRequest { ref_: Some("e7".into()), entry: Some("  ".into()), ..request() }).is_err());
    let other_part = wanted(&CaptureRequest { ref_: Some("e7".into()), part: Some("password".into()), ..request() }).unwrap_err();
    assert!(other_part.contains("totp"), "{other_part}");
    assert!(wanted(&CaptureRequest { ref_: Some("e7".into()), shape: Some("stripe-secret".into()), ..request() }).is_err(), "a key is read as base32 or not at all");
    assert!(wanted(&CaptureRequest { ref_: Some("e7".into()), download: true, ..request() }).is_err());
    assert!(wanted(&CaptureRequest { ref_: Some("e7".into()), into: Some(Default::default()), ..request() }).is_err(), "a new entry is not made this way");
    assert!(wanted(&request()).is_err(), "neither a ref nor a label to read");
}

#[test]
fn what_the_agent_is_told_never_holds_a_key_and_says_where_the_code_is_used() {
    for (picture, marked) in [(true, true), (true, false), (false, true), (false, false)] {
        let note = kept_note(picture, marked);
        assert!(note.contains("Kept in the Vault") && note.contains("you never see the key"), "{note}");
        assert_eq!(note.contains("picture was read inside AgentMux"), picture);
        assert_eq!(note.contains("screenshots black it out"), marked);
    }
}
