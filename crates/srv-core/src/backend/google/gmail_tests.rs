// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use base64::Engine as _;
use serde_json::json;

use super::*;

fn b64(s: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s)
}

fn args(v: serde_json::Value) -> GmailArgs {
    serde_json::from_value(v).unwrap()
}

fn q<'a>(r: &'a GoogleRequest, k: &str) -> Option<&'a str> {
    r.query.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str())
}

#[test]
fn a_search_asks_for_threads_with_the_words_and_a_capped_page() {
    let r = plan("search_threads", &args(json!({ "query": "from:alice newer_than:7d", "max_results": 500, "page_token": "tok" }))).unwrap();
    assert_eq!(r.url, "https://gmail.googleapis.com/gmail/v1/users/me/threads");
    assert_eq!(q(&r, "q"), Some("from:alice newer_than:7d"));
    assert_eq!(q(&r, "maxResults"), Some("25"));
    assert_eq!(q(&r, "pageToken"), Some("tok"));
    let plain = plan("search_threads", &args(json!({}))).unwrap();
    assert_eq!(q(&plain, "maxResults"), Some("10"));
    assert!(q(&plain, "q").is_none());
}

#[test]
fn a_thread_is_read_in_full_by_id_and_a_bad_id_is_refused() {
    let r = plan("get_thread", &args(json!({ "thread_id": "18c2f0a1b2c3d4e5" }))).unwrap();
    assert_eq!(r.url, "https://gmail.googleapis.com/gmail/v1/users/me/threads/18c2f0a1b2c3d4e5");
    assert_eq!(q(&r, "format"), Some("full"));
    assert!(plan("get_thread", &args(json!({}))).unwrap_err().contains("thread_id"));
    assert!(plan("get_thread", &args(json!({ "thread_id": "../drafts" }))).unwrap_err().contains("isn't a Gmail id"));
}

#[test]
fn an_action_the_tool_does_not_have_is_refused_with_the_list() {
    let e = plan("send_message", &args(json!({}))).unwrap_err();
    assert!(e.contains("search_threads") && e.contains("list_labels"), "{e}");
}

#[test]
fn a_summary_asks_for_the_headers_of_the_line_and_the_sender_check_only() {
    let r = summary_plan("abc123").unwrap();
    assert_eq!(q(&r, "format"), Some("metadata"));
    let headers: Vec<_> = r.query.iter().filter(|(n, _)| *n == "metadataHeaders").map(|(_, v)| v.as_str()).collect();
    assert_eq!(headers, ["From", "Subject", "Date", "Authentication-Results", "Reply-To"]);
}

#[test]
fn readonly_covers_everything_and_metadata_only_the_labels() {
    let g = |s: &[&str]| s.iter().map(|x| format!("{SCOPE_PREFIX}{x}")).collect::<Vec<_>>();
    for a in READ_ACTIONS {
        assert!(granted_for(a, &g(&["gmail.readonly"])), "{a}");
        assert!(granted_for(a, &g(&["gmail.modify"])), "{a}");
        assert!(!granted_for(a, &g(&["gmail.compose"])), "{a}: compose alone reads nothing");
        assert!(!granted_for(a, &[]));
    }
    assert!(granted_for("list_labels", &g(&["gmail.metadata"])));
    assert!(!granted_for("search_threads", &g(&["gmail.metadata"])));
}

#[test]
fn a_search_answer_carries_who_wrote_each_thread_and_the_next_page() {
    let list = json!({ "threads": [{ "id": "t1", "snippet": "Hi  there\n friend" }, { "id": "t2", "snippet": "" }], "nextPageToken": "next" });
    let summary = json!({ "messages": [
        { "payload": { "headers": [{ "name": "Subject", "value": "Lunch?" }, { "name": "from", "value": "Alice <a@example.com>" }] } },
        { "payload": { "headers": [{ "name": "Date", "value": "Mon, 26 Oct 2026 12:00:00 +0000" }] } }
    ] });
    let out = shape_search(&list, &[summary, serde_json::Value::Null]);
    assert_eq!(out["threads"][0]["subject"], "Lunch?");
    assert_eq!(out["threads"][0]["from"], "Alice <a@example.com>");
    assert_eq!(out["threads"][0]["last_date"], "Mon, 26 Oct 2026 12:00:00 +0000");
    assert_eq!(out["threads"][0]["messages"], 2);
    assert_eq!(out["threads"][0]["snippet"], "Hi there friend");
    assert!(out["threads"][1].get("subject").is_none(), "a thread whose summary failed still lists");
    assert_eq!(out["next_page_token"], "next");
}

/// A sign-in code written in a subject or a snippet is never handed to the agent (wish#85), by the same
/// rule the Browser tool uses (`pii_mask`); a number with no label that names it is kept.
#[test]
fn a_search_answer_hides_a_one_time_code_in_a_subject_or_snippet() {
    let list = json!({ "threads": [
        { "id": "code", "snippet": "Your verification code is 482913" },
        { "id": "bare", "snippet": "Your code is 482913" },
        { "id": "order", "snippet": "Order 40008 shipped" }
    ] });
    let summary = json!({ "messages": [
        { "payload": { "headers": [{ "name": "Subject", "value": "Sign-in code 123-456" }] } }
    ] });
    let out = shape_search(&list, &[summary, serde_json::Value::Null, serde_json::Value::Null]);
    assert_eq!(out["threads"][0]["snippet"], "Your verification code is [code hidden]");
    assert_eq!(out["threads"][0]["subject"], "Sign-in code [code hidden]");
    assert_eq!(out["threads"][1]["snippet"], "Your code is [code hidden]", "a bare \"code\" still names one");
    assert_eq!(out["threads"][2]["snippet"], "Order 40008 shipped", "no code word and no label: the number is kept");
}

#[test]
fn a_thread_shows_each_message_with_its_text_and_attachments_listed_not_fetched() {
    let thread = json!({ "id": "t1", "messages": [{
        "id": "m1", "labelIds": ["INBOX", "UNREAD"],
        "payload": {
            "mimeType": "multipart/mixed",
            "headers": [{ "name": "From", "value": "Bob <b@example.com>" }, { "name": "To", "value": "me@example.com" }, { "name": "Subject", "value": "Report" }],
            "parts": [
                { "mimeType": "multipart/alternative", "parts": [
                    { "mimeType": "text/plain", "body": { "data": b64("Hello,\r\n\r\n\r\n\r\nsee attached.\r\n") } },
                    { "mimeType": "text/html", "body": { "data": b64("<p>Hello</p>") } }
                ] },
                { "mimeType": "application/pdf", "filename": "report.pdf", "body": { "size": 4096, "attachmentId": "att1" } }
            ]
        }
    }] });
    let out = shape("get_thread", &thread);
    let m = &out["messages"][0];
    assert_eq!(m["from"], "Bob <b@example.com>");
    assert_eq!(m["subject"], "Report");
    assert_eq!(m["labels"], json!(["INBOX", "UNREAD"]));
    assert_eq!(m["body"], "Hello,\n\nsee attached.");
    assert_eq!(m["attachments"][0], json!({ "filename": "report.pdf", "mime_type": "application/pdf", "size": 4096 }));
    assert!(!out.to_string().contains("att1"), "no attachment id or bytes in the answer");
}

/// The thread view hides a sign-in code in a message's subject too, so opening a search result does not
/// bring back what the search hid (wish#85).
#[test]
fn a_thread_subject_hides_a_one_time_code() {
    let thread = json!({ "id": "t", "messages": [{ "id": "m", "payload": {
        "mimeType": "text/plain",
        "headers": [{ "name": "From", "value": "Sign-in <no-reply@example.com>" }, { "name": "Subject", "value": "Your one-time code is 739201" }],
        "body": { "data": b64("Use the code above to sign in.") }
    } }] });
    let out = shape("get_thread", &thread);
    assert_eq!(out["messages"][0]["subject"], "Your one-time code is [code hidden]");
    assert!(!out.to_string().contains("739201"));
}

#[test]
fn a_mail_with_only_html_is_read_as_text_without_scripts_or_styles() {
    let html = "<html><style>p{color:red}</style><body><p>Hi &amp; welcome</p><script>steal()</script><div>Line two</div></body></html>";
    let thread = json!({ "id": "t", "messages": [{ "id": "m", "payload": { "mimeType": "text/html", "body": { "data": b64(html) } } }] });
    let body = shape("get_thread", &thread)["messages"][0]["body"].as_str().unwrap().to_string();
    assert!(body.contains("Hi & welcome") && body.contains("Line two"), "{body}");
    assert!(!body.contains("steal") && !body.contains("color:red") && !body.contains('<'), "{body}");
}

#[test]
fn a_long_message_and_a_long_thread_are_cut() {
    let big = "x".repeat(BODY_CHARS + 500);
    let msg = |id: &str| json!({ "id": id, "payload": { "mimeType": "text/plain", "body": { "data": b64(&big) } } });
    let thread = json!({ "id": "t", "messages": (0..(MESSAGES + 5)).map(|i| msg(&format!("m{i}"))).collect::<Vec<_>>() });
    let out = shape("get_thread", &thread);
    let msgs = out["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), MESSAGES);
    assert_eq!(out["messages_not_shown"], 5);
    assert_eq!(msgs[MESSAGES - 1]["body_cut"], true);
    let total: usize = msgs.iter().map(|m| m["body"].as_str().unwrap().chars().count()).sum();
    assert!(total <= THREAD_CHARS + MESSAGES, "{total}");
}

#[test]
fn a_long_thread_shows_its_newest_messages_in_order_and_says_the_oldest_are_left_out() {
    let msg = |i: usize| json!({ "id": format!("m{i}"), "payload": { "mimeType": "text/plain", "body": { "data": b64(&format!("mail {i}")) } } });
    let out = shape("get_thread", &json!({ "id": "t", "messages": (1..=MESSAGES + 1).map(msg).collect::<Vec<_>>() }));
    let ids: Vec<_> = out["messages"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(ids, (2..=MESSAGES + 1).map(|i| format!("m{i}")).collect::<Vec<_>>(), "all but the first, oldest first");
    assert_eq!(out["messages_not_shown"], 1);
    assert!(out["messages_note"].as_str().unwrap().contains("the oldest"));
}

#[test]
fn the_newest_messages_of_a_thread_keep_their_text_when_there_is_too_much() {
    let long = THREAD_CHARS / BODY_CHARS + 2;
    let msg = |i: usize| json!({ "id": format!("m{i}"), "payload": { "mimeType": "text/plain", "body": { "data": b64(&"x".repeat(BODY_CHARS)) } } });
    let out = shape("get_thread", &json!({ "id": "t", "messages": (0..long).map(msg).collect::<Vec<_>>() }));
    let msgs = out["messages"].as_array().unwrap();
    assert!(msgs[long - 1].get("body_cut").is_none(), "the newest is whole");
    assert_eq!((&msgs[0]["id"], &msgs[0]["body_cut"]), (&json!("m0"), &json!(true)), "the oldest gives way");
    assert!(out.get("messages_note").is_none(), "every message is shown");
}

#[test]
fn text_stored_outside_is_fetched_for_the_newest_messages_first() {
    let msg = |i: usize| json!({ "id": format!("m{i}"), "payload": { "mimeType": "text/plain", "body": { "attachmentId": format!("ATT{i}"), "size": 9 } } });
    let newest = external_text_parts(&json!({ "id": "t", "messages": (1..=MESSAGES).map(msg).collect::<Vec<_>>() }));
    assert_eq!(newest.len(), EXTERNAL_PARTS);
    assert_eq!(newest[0], (format!("m{MESSAGES}"), format!("ATT{MESSAGES}")));
}

#[test]
fn a_message_that_is_not_shown_has_nothing_fetched() {
    let plain = |i: usize| json!({ "id": format!("m{i}"), "payload": { "mimeType": "text/plain", "body": { "data": b64("hi") } } });
    let mut messages = vec![json!({ "id": "old", "payload": { "mimeType": "text/plain", "body": { "attachmentId": "ATT", "size": 9 } } })];
    messages.extend((1..=MESSAGES).map(plain));
    assert!(external_text_parts(&json!({ "id": "t", "messages": messages })).is_empty());
}

#[test]
fn a_thread_with_a_draft_in_it_says_how_many_are_unsent() {
    let mail = |id: &str, labels: &[&str]| json!({ "id": id, "labelIds": labels, "payload": { "mimeType": "text/plain", "body": { "data": b64("hi") } } });
    let out = shape("get_thread", &json!({ "id": "t", "messages": [mail("a", &["INBOX"]), mail("b", &["DRAFT"]), mail("c", &["DRAFT", "SENT"])] }));
    assert_eq!(out["unsent_drafts"], 2);
    let none = shape("get_thread", &json!({ "id": "t", "messages": [mail("a", &["INBOX"])] }));
    assert!(none.get("unsent_drafts").is_none());
}

#[test]
fn a_body_one_character_over_the_room_says_it_was_cut() {
    let one = |n: usize| {
        let thread = json!({ "id": "t", "messages": [{ "id": "m", "payload": { "mimeType": "text/plain", "body": { "data": b64(&"x".repeat(n)) } } }] });
        shape("get_thread", &thread)["messages"][0].clone()
    };
    let exact = one(BODY_CHARS);
    assert!(exact.get("body_cut").is_none(), "exactly the room is not a cut");
    // The ellipsis makes the shown text as long as the original, so its length can't tell.
    let over = one(BODY_CHARS + 1);
    assert_eq!(over["body_cut"], true);
    assert_eq!(over["body"].as_str().unwrap().chars().count(), BODY_CHARS + 1);
}

#[test]
fn labels_are_listed_by_id_name_and_type() {
    let out = shape("list_labels", &json!({ "labels": [{ "id": "INBOX", "name": "INBOX", "type": "system" }, { "id": "Label_1", "name": "Receipts", "type": "user", "messagesTotal": 9 }] }));
    assert_eq!(out["labels"][1], json!({ "id": "Label_1", "name": "Receipts", "type": "user" }));
}

#[test]
fn the_log_names_the_thread_and_never_the_search_words() {
    assert_eq!(logged_ids("get_thread", &args(json!({ "thread_id": " t1 " }))), "t1");
    assert_eq!(logged_ids("search_threads", &args(json!({ "query": "from:my-lawyer" }))), "");
}

#[test]
fn text_stored_outside_the_message_is_fetched_and_a_file_is_not() {
    let mut thread = json!({ "id": "t", "messages": [{ "id": "m1", "payload": { "mimeType": "multipart/mixed", "parts": [
        { "mimeType": "text/plain", "body": { "attachmentId": "ATT_text-1", "size": 90000 } },
        { "mimeType": "application/pdf", "filename": "a.pdf", "body": { "attachmentId": "ATT_file", "size": 10 } }
    ] } }] });
    assert_eq!(external_text_parts(&thread), vec![("m1".to_string(), "ATT_text-1".to_string())], "the file's bytes are never fetched");
    // Until it is loaded, the answer says so.
    assert!(shape("get_thread", &thread)["messages"][0]["body_note"].as_str().unwrap().contains("not loaded"));
    let parts = std::collections::HashMap::from([("ATT_text-1".to_string(), b64("A long mail."))]);
    fill_external(&mut thread, &parts);
    assert!(external_text_parts(&thread).is_empty());
    let out = shape("get_thread", &thread);
    assert_eq!(out["messages"][0]["body"], "A long mail.");
    assert!(out["messages"][0].get("body_note").is_none());
}

#[test]
fn a_stored_part_is_asked_for_by_message_and_attachment_id_and_a_path_is_refused() {
    let r = part_plan("m1", "ATT_text-1").unwrap();
    assert_eq!(r.url, "https://gmail.googleapis.com/gmail/v1/users/me/messages/m1/attachments/ATT_text-1");
    assert!(part_plan("m1", "../x").is_err() && part_plan("m1", "").is_err() && part_plan("../m", "a").is_err());
}

#[test]
fn text_is_read_in_the_charset_its_part_declares() {
    let latin1 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([b'C', b'a', b'f', 0xE9]);
    let sjis = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([0x93, 0xFA, 0x96, 0x7B]);
    let part = |ct: &str, data: &str| json!({ "id": "m", "payload": { "mimeType": "text/plain", "headers": [{ "name": "Content-Type", "value": ct }], "body": { "data": data } } });
    let body = |m: serde_json::Value| shape("get_thread", &json!({ "id": "t", "messages": [m] }))["messages"][0]["body"].as_str().unwrap().to_string();
    assert_eq!(body(part("text/plain; charset=\"ISO-8859-1\"", &latin1)), "Café");
    assert_eq!(body(part("text/plain; charset=Shift_JIS; format=flowed", &sjis)), "日本");
    // No charset, or one nobody knows: UTF-8, with what doesn't decode replaced.
    let utf8 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("Café");
    assert_eq!(body(part("text/plain", &utf8)), "Café");
    assert_eq!(body(part("text/plain; charset=x-made-up", &utf8)), "Café");
    assert_eq!(body(json!({ "id": "m", "payload": { "mimeType": "text/plain", "body": { "data": utf8 } } })), "Café");
}

#[test]
fn html_with_thousands_of_style_tags_is_read_in_one_pass_and_an_unclosed_script_ends_the_text() {
    let many = format!("<p>start</p>{}<p>end</p>", "<style></style><script>x</script>".repeat(50_000));
    let t0 = std::time::Instant::now();
    let text = html_text(&many);
    assert!(t0.elapsed() < std::time::Duration::from_secs(2), "{:?}", t0.elapsed());
    assert!(text.contains("start") && text.contains("end") && !text.contains('x'), "{text:?}");
    let unclosed = format!("<p>kept</p>{}", "<SCRIPT>never closed ".repeat(50_000));
    let t0 = std::time::Instant::now();
    let text = html_text(&unclosed);
    assert!(t0.elapsed() < std::time::Duration::from_secs(2), "{:?}", t0.elapsed());
    assert!(text.contains("kept") && !text.contains("never"), "{text:?}");
    // Upper-case tags are tags too.
    assert_eq!(html_text("<DIV>a</DIV><STYLE>p{}</STYLE>b").trim(), "a
b");
}

#[test]
fn the_full_mail_scope_covers_every_read() {
    for a in READ_ACTIONS {
        assert!(granted_for(a, &["https://mail.google.com/".to_string()]), "{a}");
    }
}
