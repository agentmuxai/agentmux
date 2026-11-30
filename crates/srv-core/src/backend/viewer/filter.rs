// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a paired device is never shown from an agent's transcript, beyond the values srv holds secret
//! (`transcript::withhold`, which runs first): docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md
//! §5.3. One step, run on every line a feed sends (its snapshot, a resume and each append):
//!
//! - **a hidden memory re-delivery** (the turn that hands an agent its memory again after its context was reset) is
//!   replaced by an `amx_withheld` record: the agent's memory is not part of what its pane shows;
//! - **an attachment's host path** in the `<attached_files>` list of a message is cut to the attachment's own file
//!   name, which still carries its id (`<sha256>.….send.png`, `\named\<sha256>\<name>`), so a viewer can name and
//!   fetch it but learns nothing of the host's folders;
//! - **inline picture and document bytes** in a person's message are dropped (the writer already leaves them out; this
//!   holds for a line written another way);
//! - **secret-shaped strings** (a credential-prefixed token, a private key) in any text of a record are blanked, a
//!   best-effort pass (`agentmux_common::redact::redact_token_shapes`) that skips base64 data and signatures.
//!
//! A line is replaced, never dropped, so the feed's line positions (`gen:line`) still count every line.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::backend::attachments::prompt::{BLOCK_CLOSE, BLOCK_OPEN};
use crate::backend::memory::delivery::REINJECTION_SIGNATURE;

/// The type of the record that stands in for a line a device is not shown.
pub const WITHHELD_TYPE: &str = "amx_withheld";

/// How a hidden turn opens.
const SYSTEM_REMINDER: &str = "<system-reminder>";

/// Each line of `lines` as a paired device may be shown it.
pub fn for_viewer(lines: &mut [String]) {
    for line in lines.iter_mut() {
        if let Some(out) = filtered(line) {
            *line = out;
        }
    }
}

/// `line` as a device may be shown it, or `None` when it is shown as written.
fn filtered(line: &str) -> Option<String> {
    let body = line.trim_end_matches('\n');
    let newline = if body.len() < line.len() { "\n" } else { "" };
    let suspect = body.contains(REINJECTION_SIGNATURE)
        || body.contains(BLOCK_OPEN)
        || body.contains("\"base64\"")
        || may_hold_token(body);
    if !suspect {
        return None;
    }
    let Ok(mut record) = serde_json::from_str::<Value>(body) else {
        // Not a record: only the secret-shape pass applies.
        let out = agentmux_common::redact::redact_token_shapes(body);
        return (out != body).then(|| format!("{out}{newline}"));
    };
    if carries_reinjection(&record) {
        return Some(format!("{}{newline}", json!({ "type": WITHHELD_TYPE, "what": "memory" })));
    }
    let mut changed = drop_inline_bytes(&mut record);
    changed |= scrub_strings(&mut record);
    changed.then(|| format!("{}{newline}", serde_json::to_string(&record).unwrap_or_default()))
}

/// Whether `body`, a line as written (JSON, with its escapes), may hold a secret-shaped string once decoded: a
/// credential prefix or a PEM header anywhere in it. A substring test, not the word test of `redact_token_shapes`, so
/// an escape before a token (`\nghp_…` in the JSON of a line break) can't hide it; the strings are then decoded and
/// redacted one by one.
fn may_hold_token(body: &str) -> bool {
    body.contains("-----BEGIN") || agentmux_common::redact::SECRET_PREFIXES.iter().any(|p| body.contains(p))
}

/// Whether a string of `record` is a hidden memory re-delivery (what `is_hidden_reinjection_text` and the pane's
/// `isMemoryReinjectionMessage` recognise).
fn carries_reinjection(record: &Value) -> bool {
    match record {
        Value::String(s) => s.trim_start().starts_with(SYSTEM_REMINDER) && s.contains(REINJECTION_SIGNATURE),
        Value::Array(items) => items.iter().any(carries_reinjection),
        Value::Object(map) => map.values().any(carries_reinjection),
        _ => false,
    }
}

/// Drops the inline `image` and `document` blocks of a person's message (`{"type": "user", "message": {"content":
/// [...]}}`), which carry the file's bytes. A tool's result, nested inside a block, is not one.
fn drop_inline_bytes(record: &mut Value) -> bool {
    let is_user = record.get("type").and_then(Value::as_str) == Some("user");
    let Some(content) = record.pointer_mut("/message/content").and_then(Value::as_array_mut).filter(|_| is_user) else {
        return false;
    };
    let before = content.len();
    content.retain(|block| {
        let kind = block.get("type").and_then(Value::as_str);
        let inline = block.pointer("/source/type").and_then(Value::as_str) == Some("base64");
        !(inline && matches!(kind, Some("image" | "document")))
    });
    content.len() != before
}

/// Cuts attachment paths and blanks secret-shaped strings in every text of `value`, skipping `amx` (srv's own stamp)
/// and the encoded values of [`is_opaque`]. Whether anything changed.
fn scrub_strings(value: &mut Value) -> bool {
    match value {
        // srv's stamp is skipped where srv writes it, at the top of a record; an `amx` deeper down is the agent's.
        Value::Object(map) => map
            .iter_mut()
            .filter(|(key, _)| key.as_str() != "amx")
            .fold(false, |changed, (_, item)| scrub(item) | changed),
        other => scrub(other),
    }
}

/// Whether `key` of an object whose `type` is `kind` holds encoded bytes, never words: a base64 source's `data`, a
/// thinking block's `signature`, a redacted thinking block's `data`. A key of the same name anywhere else (a tool's
/// input, a structured result) is text like any other.
fn is_opaque(kind: Option<&str>, key: &str) -> bool {
    matches!((kind, key), (Some("base64" | "redacted_thinking"), "data") | (Some("thinking"), "signature"))
}

fn scrub(value: &mut Value) -> bool {
    match value {
        Value::String(s) => {
            let mut out = if s.contains(BLOCK_OPEN) { attachment_names(s) } else { s.clone() };
            out = agentmux_common::redact::redact_token_shapes(&out);
            let changed = out != *s;
            *s = out;
            changed
        }
        Value::Array(items) => items.iter_mut().fold(false, |changed, item| scrub(item) | changed),
        Value::Object(map) => {
            let kind = map.get("type").and_then(Value::as_str).map(str::to_string);
            map.iter_mut()
                .filter(|(key, _)| !is_opaque(kind.as_deref(), key))
                .fold(false, |changed, (_, item)| scrub(item) | changed)
        }
        _ => false,
    }
}

/// An attachment's file inside the host's attachment store: a derived file named by its id, or a named copy in a
/// folder named by its id. The separator before it is the match's first character.
fn attachment_file() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[\\/](named[\\/])?[0-9a-f]{64}").expect("a valid pattern"))
}

/// `text` with every path inside each of its `<attached_files>` blocks cut to the attachment's own name. Every block,
/// not only the first: a message may quote a list before the one the writer appends (`attachments::prompt`).
fn attachment_names(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find(BLOCK_OPEN) {
        let close = rest[open..].find(BLOCK_CLOSE).map_or(rest.len(), |at| open + at);
        let block: Vec<String> = rest[open..close].split('\n').map(cut_paths).collect();
        out.push_str(&rest[..open]);
        out.push_str(&block.join("\n"));
        rest = &rest[close..];
        // Past this block's close, so the next search starts after it.
        let past = rest.len().min(BLOCK_CLOSE.len());
        out.push_str(&rest[..past]);
        rest = &rest[past..];
    }
    out.push_str(rest);
    out
}

/// One line of the list with each attachment path cut: `C:\…\derived\ab\<id>.send.png` becomes `<id>.send.png`,
/// `/…/named/<id>/c.pdf` becomes `/named/<id>/c.pdf`.
fn cut_paths(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut copied = 0;
    for found in attachment_file().find_iter(line) {
        let sep = found.start();
        if sep < copied {
            continue;
        }
        let start = path_start(line, copied, sep);
        let named = found.as_str()[1..].starts_with("named");
        out.push_str(&line[copied..start]);
        copied = if named { sep } else { sep + 1 };
    }
    out.push_str(&line[copied..]);
    out
}

/// Where the absolute path that reaches `sep` starts, at or after `from`: the last drive (`C:\`), root `/` or `\`
/// that follows a space or the start of the text. Without one, after the last space.
fn path_start(line: &str, from: usize, sep: usize) -> usize {
    let bytes = line.as_bytes();
    let after_gap = |p: usize| p == from || bytes[p - 1].is_ascii_whitespace();
    let is_drive = |p: usize| p + 2 < bytes.len() && bytes[p].is_ascii_alphabetic() && bytes[p + 1] == b':' && matches!(bytes[p + 2], b'\\' | b'/');
    let is_root = |p: usize| matches!(bytes[p], b'/' | b'\\');
    (from..=sep)
        .rev()
        .find(|&p| after_gap(p) && (is_drive(p) || is_root(p)))
        .or_else(|| {
            let (at, gap) = line[from..sep].char_indices().rfind(|(_, c)| c.is_whitespace())?;
            Some(from + at + gap.len_utf8())
        })
        .unwrap_or(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn user(content: Value) -> String {
        json!({ "type": "user", "message": { "role": "user", "content": content } }).to_string()
    }

    fn one(line: &str) -> String {
        let mut lines = vec![line.to_string()];
        for_viewer(&mut lines);
        lines.pop().unwrap()
    }

    #[test]
    fn an_ordinary_line_is_shown_as_written() {
        let line = format!("{}\n", user(json!("hello, \"input_tokens\": 3, password=fine")));
        assert_eq!(one(&line), line);
    }

    #[test]
    fn a_memory_redelivery_is_replaced_and_keeps_its_newline() {
        let text = format!("{SYSTEM_REMINDER}\n{REINJECTION_SIGNATURE} Personal note: the canary\n</system-reminder>");
        let out = one(&format!("{}\n", user(json!([{ "type": "text", "text": text }]))));
        assert!(!out.contains("canary"), "{out}");
        assert!(out.ends_with('\n'));
        let record: Value = serde_json::from_str(out.trim_end()).unwrap();
        assert_eq!((record["type"].as_str(), record["what"].as_str()), (Some(WITHHELD_TYPE), Some("memory")));
    }

    #[test]
    fn a_message_that_only_mentions_the_signature_is_kept() {
        let line = user(json!(format!("why did it say \"{REINJECTION_SIGNATURE}\"?")));
        assert_eq!(one(&line), line);
    }

    #[test]
    fn attachment_paths_are_cut_to_the_attachments_own_names() {
        let list = format!(
            "look\n{BLOCK_OPEN}\nThe user attached 3 files.\n\
             1. a.png — C:\\Users\\Some One\\.agentmux\\attachments\\derived\\ab\\{ID}.v1-e2000.send.png\n\
             2. c.pdf [PDF, 2 pages; text version: /home/some one/.agentmux/attachments/derived/01/{ID}.v1.text.txt] — /home/some one/.agentmux/attachments/named/{ID}/c.pdf\n\
             - gone.txt — (no longer available)\n{BLOCK_CLOSE}"
        );
        let out = one(&user(json!(list)));
        let text = serde_json::from_str::<Value>(&out).unwrap()["message"]["content"].as_str().unwrap().to_string();
        assert!(!text.contains("Some One") && !text.contains("some one") && !text.contains(".agentmux"), "{text}");
        assert!(text.contains(&format!("1. a.png — {ID}.v1-e2000.send.png\n")), "{text}");
        assert!(text.contains(&format!("text version: {ID}.v1.text.txt] — /named/{ID}/c.pdf\n")), "{text}");
        assert!(text.starts_with("look\n") && text.contains("- gone.txt — (no longer available)"));
    }

    #[test]
    fn every_attachment_list_is_cut_also_the_real_one_after_a_quoted_example() {
        let list = |folder: &str| format!("{BLOCK_OPEN}\n1. a.png — /home/{folder}/attachments/derived/ab/{ID}.send.png\n{BLOCK_CLOSE}");
        let text = format!("like this:\n{}\nthanks\n{}", list("quoted"), list("real"));
        let out = one(&user(json!(text)));
        assert!(!out.contains("/home/"), "{out}");
        assert_eq!(out.matches(&format!("1. a.png — {ID}.send.png")).count(), 2, "{out}");
        assert!(out.contains("thanks"));
    }

    #[test]
    fn a_path_outside_the_list_is_left_as_the_hosts_pane_shows_it() {
        let line = user(json!(format!("see /home/me/{ID}.txt")));
        assert_eq!(one(&line), line);
    }

    #[test]
    fn inline_bytes_in_a_persons_message_are_dropped_and_a_tools_picture_is_not() {
        let image = json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "iVBORcanary" } });
        let out = one(&user(json!([{ "type": "text", "text": "hi" }, image.clone()])));
        assert!(!out.contains("canary") && out.contains("\"hi\""), "{out}");
        let tool = user(json!([{ "type": "tool_result", "tool_use_id": "t1", "content": [image] }]));
        assert_eq!(one(&tool), tool);
    }

    #[test]
    fn a_token_right_after_a_line_break_or_a_tab_is_blanked_though_its_json_reads_nghp_() {
        let token = ["ghp_", "canaryCANARYcanary0123456789"].concat();
        for text in [format!("result:\n{token}"), format!("key\t{token}")] {
            let line = user(json!([{ "type": "tool_result", "tool_use_id": "t1", "content": text }]));
            assert!(line.contains("\\nghp_") || line.contains("\\tghp_"), "the escape sits before the token: {line}");
            let out = one(&line);
            assert!(!out.contains("canaryCANARY") && out.contains("[redacted secret]"), "{out}");
        }
    }

    #[test]
    fn a_token_under_a_key_named_data_signature_or_amx_in_a_tools_input_is_blanked() {
        let token = ["ghp_", "canaryCANARYcanary0123456789"].concat();
        let line = json!({
            "type": "assistant",
            "message": { "content": [{ "type": "tool_use", "id": "t1", "name": "post", "input": {
                "data": token, "signature": token, "sig": token, "amx": { "note": token },
            } }] },
        })
        .to_string();
        let out = one(&line);
        assert!(!out.contains("canaryCANARY"), "{out}");
    }

    #[test]
    fn encoded_bytes_where_they_really_are_are_kept() {
        let looks_like_a_token = ["AKIA", "ABCDEFGHIJKLMNOPQRST"].concat();
        let line = json!({
            "type": "assistant",
            "message": { "content": [
                { "type": "thinking", "thinking": "hm", "signature": looks_like_a_token },
                { "type": "redacted_thinking", "data": looks_like_a_token },
                { "type": "tool_result", "content": [{ "type": "image", "source": { "type": "base64", "data": looks_like_a_token } }] },
            ] },
        })
        .to_string();
        assert_eq!(one(&line), line);
    }

    #[test]
    fn a_token_in_a_tools_output_is_blanked_and_signatures_are_not_touched() {
        let token = ["ghp_", "canaryCANARYcanary0123456789"].concat();
        let sig = ["AKIA", "ABCDEFGHIJKLMNOPQRST"].concat();
        let line = json!({
            "type": "user",
            "message": { "content": [{ "type": "tool_result", "content": format!("export GH={token}\n") }] },
            "amx": { "sig": sig },
        })
        .to_string();
        let out = one(&line);
        assert!(!out.contains("canaryCANARY") && out.contains("[redacted secret]"), "{out}");
        assert!(out.contains(&sig), "srv's stamp is left as it is: {out}");
    }
}
