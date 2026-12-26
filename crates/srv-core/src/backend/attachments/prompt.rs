// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Turning a message's attachments into what the agent receives
//! (docs/specs/SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26.md §6.6,
//! SPEC_AGENT_PANE_FILE_ATTACHMENTS_2026_09_26.md §7):
//!
//! - every provider gets a numbered list appended to the text, in an
//!   `<attached_files>` block: each image's send-copy, each other file as a
//!   copy under its real name, plus notes (type, pages, text version), so
//!   any agent that can open a local file can reach every attachment;
//! - Claude (stream-json) additionally gets images inline as `image` blocks
//!   and PDFs of up to 100 pages as `document` blocks, within a count and
//!   size budget.
//!
//! The block is also how the pane rebuilds the tiles on reload: each line
//! names the attachment and ends with a path that carries the attachment id
//! (a `<sha256>.` file name or a `named/<sha256>/` folder).

use std::path::PathBuf;

use base64::Engine;

use super::{is_valid_id, Service};
use crate::backend::rpc_types::AttachmentRef;

/// Inline at most this many base64 bytes in one Claude message. The API
/// caps a request at 32 MB, and the whole conversation is resent each turn.
pub const INLINE_MAX_B64_BYTES: usize = 20 * 1024 * 1024;
pub const DEFAULT_INLINE_MAX_COUNT: usize = 20;
/// Inline at most this much base64 across one Claude session. Claude Code
/// keeps every inline image in its own session transcript.
pub const DEFAULT_SESSION_INLINE_MB: u64 = 50;
/// Claude's PDF support takes at most 100 pages per request on models with
/// less than a 1M-token context; longer PDFs go by path and text version.
pub const INLINE_PDF_MAX_PAGES: u32 = 100;

pub const BLOCK_OPEN: &str = "<attached_files>";
pub const BLOCK_CLOSE: &str = "</attached_files>";
/// Between a file's name (and note) and its path.
const BEFORE_PATH: &str = " — ";
const GONE: &str = "(no longer available)";

/// One attachment resolved to the file the agent gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// 1-based, matching the composer's tile badges.
    pub number: usize,
    pub name: String,
    pub path: PathBuf,
    pub mime: String,
    pub page_count: Option<u32>,
    /// Shown in square brackets after the name.
    pub note: Option<String>,
}

impl Resolved {
    fn is_image(&self) -> bool {
        self.mime.starts_with("image/") && self.mime != "image/svg+xml"
    }

    /// Whether Claude can take this inline: a decoded image, or a PDF short
    /// enough for its document support.
    fn inlineable(&self) -> bool {
        self.is_image()
            || (self.mime == "application/pdf"
                && self.page_count.is_some_and(|n| n <= INLINE_PDF_MAX_PAGES))
    }
}

/// Everything a turn needs from its attachments.
#[derive(Debug, Clone, Default)]
pub struct Prepared {
    /// Appended to the message text.
    pub list: String,
    /// Anthropic `image` / `document` content blocks, in order. Empty unless
    /// asked for.
    pub inline: Vec<serde_json::Value>,
}

/// Resolve refs to what the agent gets. Refs whose files are gone (swept, or
/// never finished processing) come back as names in the second list.
/// Blocking.
pub fn resolve(svc: &Service, refs: &[AttachmentRef]) -> (Vec<Resolved>, Vec<String>) {
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for (i, r) in refs.iter().enumerate() {
        let name = clean_name(&r.name);
        match svc.send_target(&r.id, &name) {
            Some(t) => found.push(Resolved {
                number: i + 1,
                name,
                path: t.path,
                mime: t.mime,
                page_count: t.page_count,
                note: t.note,
            }),
            None => missing.push(name),
        }
    }
    (found, missing)
}

/// Build the list and (when `inline_max_count > 0`) the inline blocks, using
/// at most `inline_budget` base64 bytes (further capped at
/// [`INLINE_MAX_B64_BYTES`] per message). Reads the inlined files from disk.
/// Blocking.
pub fn prepare(
    items: &[Resolved],
    missing: &[String],
    inline_max_count: usize,
    inline_budget: u64,
) -> Prepared {
    prepare_from(None, items, missing, inline_max_count, inline_budget)
}

/// [`prepare`] for files another agent sent with a jekt: the list's lead
/// names `sender` (`jekt_list_block`).
pub fn prepare_from(
    sender: Option<&str>,
    items: &[Resolved],
    missing: &[String],
    inline_max_count: usize,
    inline_budget: u64,
) -> Prepared {
    let mut inline = Vec::new();
    let mut inlined: Vec<usize> = Vec::new();
    let mut budget = (INLINE_MAX_B64_BYTES as u64).min(inline_budget) as usize;
    for item in items.iter().filter(|i| i.inlineable()) {
        if inline.len() >= inline_max_count {
            break;
        }
        let Ok(bytes) = std::fs::read(&item.path) else {
            continue;
        };
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
        if encoded.len() > budget {
            // A smaller one further down may still fit.
            continue;
        }
        budget -= encoded.len();
        inline.push(if item.is_image() {
            serde_json::json!({
                "type": "image",
                "source": { "type": "base64", "media_type": item.mime, "data": encoded },
            })
        } else {
            serde_json::json!({
                "type": "document",
                "source": { "type": "base64", "media_type": "application/pdf", "data": encoded },
                "title": item.name,
            })
        });
        inlined.push(item.number);
    }
    Prepared {
        list: list_block_from(sender, items, missing, &inlined),
        inline,
    }
}

/// The decoded pictures among `items`, as the paths of their send-copies, in the order of the tray: what a
/// provider that takes a picture by path (Codex's `localImage`) is given, besides the list in the text.
pub fn image_paths(items: &[Resolved]) -> Vec<String> {
    items.iter().filter(|i| i.is_image()).map(|i| i.path.to_string_lossy().into_owned()).collect()
}

/// Base64 bytes carried by inline blocks, for the session budget.
pub fn inline_bytes(blocks: &[serde_json::Value]) -> u64 {
    blocks
        .iter()
        .filter_map(|b| b.pointer("/source/data").and_then(|d| d.as_str()))
        .map(|d| d.len() as u64)
        .sum()
}

/// The `<attached_files>` block. `inlined` holds the numbers of the items
/// Claude was also given inline.
pub fn list_block(items: &[Resolved], missing: &[String], inlined: &[usize]) -> String {
    list_block_from(None, items, missing, inlined)
}

/// The `<attached_files>` block for files another agent sent with a jekt
/// (SPEC_JEKT_FILE_TRANSFER_2026_10_05.md §6.2): the same list, with a lead
/// naming the sender instead of the user.
pub fn jekt_list_block(sender: &str, items: &[Resolved], missing: &[String], inlined: &[usize]) -> String {
    list_block_from(Some(sender), items, missing, inlined)
}

fn list_block_from(sender: Option<&str>, items: &[Resolved], missing: &[String], inlined: &[usize]) -> String {
    let total = items.len() + missing.len();
    let all_images = missing.is_empty() && items.iter().all(|i| i.is_image());
    let (one, many) = if all_images {
        ("image", "images")
    } else {
        ("file", "files")
    };
    let mut out = String::new();
    out.push_str(BLOCK_OPEN);
    out.push('\n');
    let noun = if total == 1 { one } else { many };
    out.push_str(&match sender {
        None => format!("The user attached {total} {noun}. The numbers match how the user refers to them."),
        Some(sender) => format!("{sender} sent {total} {noun} with this message."),
    });
    if !inlined.is_empty() && inlined.len() == items.len() {
        out.push_str(" They are shown above; the files are listed here too.");
    } else if !inlined.is_empty() {
        // Name the inlined ones by their real numbers: a missing or
        // non-inlined attachment shifts them off 1..=n.
        let (one, many) = if all_images {
            ("Image", "Images")
        } else {
            ("File", "Files")
        };
        let noun = if inlined.len() == 1 { one } else { many };
        let verb = if inlined.len() == 1 { "is" } else { "are" };
        out.push_str(&format!(
            " {noun} {} {verb} shown above. Open the others from these paths with your file or image viewing tool when you need them.",
            number_list(inlined)
        ));
    } else if !items.is_empty() {
        out.push_str(
            " Open them from these paths with your file or image viewing tool when you need them.",
        );
    }
    out.push('\n');
    for item in items {
        let note = item
            .note
            .as_deref()
            .map(|n| format!(" [{n}]"))
            .unwrap_or_default();
        out.push_str(&format!(
            "{}. {}{note}{BEFORE_PATH}{}\n",
            item.number,
            item.name,
            item.path.display()
        ));
    }
    for name in missing {
        out.push_str(&format!("- {name}{BEFORE_PATH}{GONE}\n"));
    }
    out.push_str(BLOCK_CLOSE);
    out
}

/// "1–3", "2, 4 and 5", "1 and 2": runs of three or more consecutive
/// numbers collapse to a range.
fn number_list(nums: &[usize]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < nums.len() {
        let mut j = i;
        while j + 1 < nums.len() && nums[j + 1] == nums[j] + 1 {
            j += 1;
        }
        if j - i >= 2 {
            parts.push(format!("{}–{}", nums[i], nums[j]));
        } else {
            parts.extend(nums[i..=j].iter().map(|n| n.to_string()));
        }
        i = j + 1;
    }
    match parts.len() {
        0 => String::new(),
        1 => parts.remove(0),
        n => format!("{} and {}", parts[..n - 1].join(", "), parts[n - 1]),
    }
}

/// The user's text with the attachment list after it.
pub fn append(message: &str, list: &str) -> String {
    if list.is_empty() {
        return message.to_string();
    }
    let trimmed = message.trim_end();
    if trimmed.is_empty() {
        list.to_string()
    } else {
        format!("{trimmed}\n\n{list}")
    }
}

/// A message with the list [`append`] put after it, taken apart again.
#[derive(Debug, PartialEq, Eq)]
pub struct Split<'a> {
    pub text: &'a str,
    pub files: Vec<AttachmentRef>,
    /// How many files the list names that are gone.
    pub gone: usize,
}

/// Take the list off the end of `message`; `None` when it ends in none. The pane does the same with a stored message
/// (`attached-images.ts`): a file's line ends in a path that carries its id.
pub fn split(message: &str) -> Option<Split<'_>> {
    let (text, list) = message.trim_end().strip_suffix(BLOCK_CLOSE)?.rsplit_once(BLOCK_OPEN)?;
    let mut files = Vec::new();
    let mut gone = 0;
    for line in list.lines() {
        if let Some(file) = listed_file(line) {
            files.push(file);
        } else if (line.starts_with("- ") && line.ends_with(GONE)) || numbered(line).is_some() {
            gone += 1;
        }
    }
    (gone > 0 || !files.is_empty()).then(|| Split { text: text.trim_end(), files, gone })
}

/// What follows the number of a file's line.
fn numbered(line: &str) -> Option<&str> {
    let (number, entry) = line.split_once(". ")?;
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) && entry.contains(BEFORE_PATH)).then_some(entry)
}

fn listed_file(line: &str) -> Option<AttachmentRef> {
    let entry = numbered(line)?;
    // A name can hold the separator too, and a named copy's path repeats the name: the path is the first end that
    // carries an id.
    entry.rmatch_indices(BEFORE_PATH).find_map(|(at, sep)| {
        let mut parts = entry[at + sep.len()..].rsplit(['/', '\\']);
        let (file, folder, above) = (parts.next()?, parts.next().unwrap_or_default(), parts.next());
        let named = above == Some("named") && is_valid_id(folder);
        let id = if named { folder } else { file.split_once('.')?.0 };
        is_valid_id(id).then(|| AttachmentRef { id: id.to_string(), name: without_note(&entry[..at], named.then_some(file)) })
    })
}

/// `name [note]` → `name`. A named copy's own name says where the note starts; else it is the last bracketed part.
fn without_note(label: &str, copy: Option<&str>) -> String {
    let after_copy = copy.filter(|c| label.strip_prefix(c).is_some_and(|rest| rest.is_empty() || rest.starts_with(" [")));
    let name = after_copy.or_else(|| label.strip_suffix(']').and_then(|l| l.rsplit_once(" [")).map(|(name, _)| name));
    name.unwrap_or(label).to_string()
}

/// Names go into a one-line list entry; keep them on one line and short.
fn clean_name(name: &str) -> String {
    let one_line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = one_line.trim();
    let short: String = trimmed.chars().take(120).collect();
    if short.is_empty() {
        "image".to_string()
    } else {
        short
    }
}

/// A Claude stream-json user line. With no images, `content` is the plain
/// string it always was; with images, the image blocks come first and the
/// text last, as the Messages API recommends.
pub fn claude_user_line(message: String, images: Vec<serde_json::Value>) -> String {
    let content = if images.is_empty() {
        serde_json::Value::String(message)
    } else {
        let mut blocks = images;
        blocks.push(serde_json::json!({ "type": "text", "text": message }));
        serde_json::Value::Array(blocks)
    };
    serde_json::json!({
        "type": "user",
        "message": { "role": "user", "content": content }
    })
    .to_string()
}

/// The form of a Claude stdin line that AgentMux stores for replay: image
/// blocks dropped and the content collapsed back to its text, which still
/// holds the `<attached_images>` list. Every reader of stored user lines
/// expects `content` to be a string, and a stored line should never carry
/// megabytes of base64. Lines without an array `content` pass through.
pub fn persisted_line(json_str: &str) -> std::borrow::Cow<'_, str> {
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return json_str.into();
    };
    let Some(content) = v.pointer_mut("/message/content") else {
        return json_str.into();
    };
    let Some(blocks) = content.as_array() else {
        return json_str.into();
    };
    let text: Vec<&str> = blocks
        .iter()
        .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
        .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
        .collect();
    *content = serde_json::Value::String(text.join("\n\n"));
    v.to_string().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(n: usize, name: &str, path: &str) -> Resolved {
        Resolved {
            number: n,
            name: name.into(),
            path: path.into(),
            mime: "image/png".into(),
            page_count: None,
            note: None,
        }
    }

    fn file(
        n: usize,
        name: &str,
        path: &str,
        mime: &str,
        pages: Option<u32>,
        note: Option<&str>,
    ) -> Resolved {
        Resolved {
            number: n,
            name: name.into(),
            path: path.into(),
            mime: mime.into(),
            page_count: pages,
            note: note.map(str::to_string),
        }
    }

    #[test]
    fn the_pictures_a_provider_takes_by_path_are_the_decoded_images_in_tray_order() {
        let items = vec![
            item(1, "a.png", "/s/aa.send.png"),
            file(2, "notes.pdf", "/s/named/bb/notes.pdf", "application/pdf", Some(3), None),
            file(3, "logo.svg", "/s/named/cc/logo.svg", "image/svg+xml", None, None),
            item(4, "b.jpg", "/s/dd.send.jpg"),
        ];
        assert_eq!(image_paths(&items), vec!["/s/aa.send.png".to_string(), "/s/dd.send.jpg".to_string()]);
        assert!(image_paths(&[]).is_empty());
    }

    #[test]
    fn a_list_reads_back_as_the_files_it_was_made_from() {
        let id = |c: char| c.to_string().repeat(64);
        let named = |n, c, name: &str, note: Option<&str>| {
            file(n, name, &format!("/x [y]/named/{}/{name}", id(c)), "application/pdf", None, note)
        };
        let items = vec![
            item(1, "a.png", &format!("C:\\data\\derived\\aa\\{}.v1-e2000.send.png", id('a'))),
            named(2, 'b', "one — two.pdf", Some("PDF, 2 pages; text version: /x [y]/t.txt")),
            named(3, 'c', "draft [old]", None),
            item(5, "shot.png", &format!("/work/.agentmux-attachments/{}.v1-e2000.send.jpg", id('d'))),
        ];
        let message = append("look\n\nat these", &list_block(&items, &["swept.txt".into()], &[1]));
        let back = split(&message).unwrap();
        assert_eq!((back.text, back.gone), ("look\n\nat these", 1));
        let files: Vec<_> = back.files.iter().map(|f| (f.id.clone(), f.name.as_str())).collect();
        assert_eq!(files, [(id('a'), "a.png"), (id('b'), "one — two.pdf"), (id('c'), "draft [old]"), (id('d'), "shot.png")]);
    }

    #[test]
    fn words_that_only_look_like_a_list_stay_words() {
        for words in ["plain", "why does <attached_files> appear?", "<attached_files>\nnothing listed\n</attached_files>"] {
            assert_eq!(split(words), None, "{words}");
        }
        assert_eq!(split(&list_block(&[], &["a.png".into()], &[])).unwrap(), Split { text: "", files: vec![], gone: 1 });
    }

    #[test]
    fn list_numbers_items_and_names_missing_ones() {
        let items = vec![
            item(1, "a.png", "/s/aa.v1-e2000.send.png"),
            item(3, "c.png", "/s/cc.v1-e2000.send.png"),
        ];
        let list = list_block(&items, &["b.png".into()], &[]);
        assert!(list.starts_with(BLOCK_OPEN));
        assert!(list.ends_with(BLOCK_CLOSE));
        assert!(
            list.contains("The user attached 3 files."),
            "a missing one isn't known to be an image"
        );
        assert!(list.contains("\n1. a.png — /s/aa.v1-e2000.send.png\n"));
        assert!(list.contains("\n3. c.png — /s/cc.v1-e2000.send.png\n"));
        assert!(list.contains("- b.png — (no longer available)"));
    }

    #[test]
    fn list_says_which_images_are_inline() {
        let items = vec![item(1, "a", "/a"), item(2, "b", "/b")];
        assert!(list_block(&items, &[], &[1, 2]).contains("They are shown above"));
        assert!(list_block(&items, &[], &[1]).contains("Image 1 is shown above"));
        assert!(list_block(&items, &[], &[]).contains("Open them from these paths"));
        assert!(list_block(&items, &[], &[]).contains("The user attached 2 images."));
    }

    #[test]
    fn prepare_from_names_the_sender_and_says_what_is_inline() {
        let d = tempfile::tempdir().unwrap();
        let png = d.path().join("a.png");
        std::fs::write(&png, b"not really a png").unwrap();
        let items = vec![item(1, "a.png", png.to_str().unwrap())];
        let p = prepare_from(Some("agentx"), &items, &[], 5, u64::MAX);
        assert_eq!(p.inline.len(), 1);
        assert!(p.list.contains("agentx sent 1 image with this message. They are shown above"), "{}", p.list);
        let none = prepare_from(Some("agentx"), &items, &[], 0, u64::MAX);
        assert!(none.inline.is_empty() && !none.list.contains("shown above"), "{}", none.list);
    }

    #[test]
    fn a_jekt_list_names_its_sender_and_keeps_the_item_lines() {
        let items = vec![item(1, "a.png", "/s/aa.v1-e2000.send.png")];
        let list = jekt_list_block("agentx", &items, &[], &[]);
        assert!(list.contains("agentx sent 1 image with this message. Open them"), "{list}");
        assert!(!list.contains("The user"));
        assert!(list.contains("\n1. a.png — /s/aa.v1-e2000.send.png\n"));
    }

    #[test]
    fn inline_text_uses_real_numbers_when_an_earlier_image_is_missing() {
        // refs = [missing, #2, #3]; one inlined.
        let items = vec![item(2, "b", "/b"), item(3, "c", "/c")];
        let list = list_block(&items, &["a".into()], &[2]);
        assert!(list.contains("File 2 is shown above"), "{list}");
        assert!(!list.contains("File 1 "));
    }

    #[test]
    fn files_carry_notes_and_mixed_lists_say_files() {
        let items = vec![
            item(1, "shot.png", "/s/aa.v1-e2000.send.png"),
            file(
                2,
                "spec.pdf",
                "/s/named/cc/spec.pdf",
                "application/pdf",
                Some(12),
                Some("PDF, 12 pages; text version: /t.txt"),
            ),
            file(
                3,
                "notes.md",
                "/s/named/dd/notes.md",
                "text/plain; charset=utf-8",
                None,
                None,
            ),
        ];
        let list = list_block(&items, &[], &[1, 2]);
        assert!(list.contains("The user attached 3 files."), "{list}");
        assert!(list.contains("Files 1 and 2 are shown above"), "{list}");
        assert!(
            list.contains(
                "\n2. spec.pdf [PDF, 12 pages; text version: /t.txt] — /s/named/cc/spec.pdf\n"
            ),
            "{list}"
        );
        assert!(
            list.contains("\n3. notes.md — /s/named/dd/notes.md\n"),
            "{list}"
        );
    }

    #[test]
    fn short_pdfs_go_inline_as_documents_long_ones_and_text_do_not() {
        let d = tempfile::tempdir().unwrap();
        let write = |name: &str| {
            let p = d.path().join(name);
            std::fs::write(&p, b"%PDF-1.4 tiny").unwrap();
            p
        };
        let items = vec![
            file(
                1,
                "short.pdf",
                write("s.pdf").to_str().unwrap(),
                "application/pdf",
                Some(3),
                None,
            ),
            file(
                2,
                "long.pdf",
                write("l.pdf").to_str().unwrap(),
                "application/pdf",
                Some(250),
                None,
            ),
            file(
                3,
                "unknown.pdf",
                write("u.pdf").to_str().unwrap(),
                "application/pdf",
                None,
                None,
            ),
            file(
                4,
                "notes.md",
                write("n.md").to_str().unwrap(),
                "text/plain; charset=utf-8",
                None,
                None,
            ),
        ];
        let p = prepare(&items, &[], 20, u64::MAX);
        assert_eq!(p.inline.len(), 1);
        assert_eq!(p.inline[0]["type"], "document");
        assert_eq!(p.inline[0]["source"]["media_type"], "application/pdf");
        assert_eq!(p.inline[0]["title"], "short.pdf");
        assert!(p.list.contains("File 1 is shown above"), "{}", p.list);
        // The stored line drops document blocks like image blocks.
        let line = claude_user_line("see".into(), p.inline.clone());
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&persisted_line(&line)).unwrap()["message"]
                ["content"],
            "see"
        );
    }

    #[test]
    fn number_lists_read_naturally() {
        assert_eq!(number_list(&[1]), "1");
        assert_eq!(number_list(&[1, 2]), "1 and 2");
        assert_eq!(number_list(&[1, 2, 3]), "1–3");
        assert_eq!(number_list(&[2, 4, 5]), "2, 4 and 5");
        assert_eq!(number_list(&[1, 2, 3, 7]), "1–3 and 7");
    }

    #[test]
    fn append_puts_the_list_after_the_text() {
        assert_eq!(append("look\n", "<L>"), "look\n\n<L>");
        assert_eq!(append("   ", "<L>"), "<L>");
        assert_eq!(append("hi", ""), "hi");
    }

    #[test]
    fn names_stay_on_one_line() {
        assert_eq!(clean_name("a\nb\tc.png"), "a b c.png");
        assert_eq!(clean_name("  "), "image");
        assert_eq!(clean_name(&"x".repeat(500)).chars().count(), 120);
    }

    #[test]
    fn prepare_inlines_within_count_and_reads_files() {
        let d = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (0..3)
            .map(|i| {
                let p = d.path().join(format!("{i}.png"));
                std::fs::write(&p, [0x89, b'P', b'N', b'G', i]).unwrap();
                p
            })
            .collect();
        let items: Vec<_> = paths
            .iter()
            .enumerate()
            .map(|(i, p)| Resolved {
                number: i + 1,
                name: format!("{i}.png"),
                path: p.clone(),
                mime: "image/png".into(),
                page_count: None,
                note: None,
            })
            .collect();
        let p = prepare(&items, &[], 2, u64::MAX);
        assert_eq!(p.inline.len(), 2);
        assert_eq!(p.inline[0]["source"]["media_type"], "image/png");
        assert!(p.list.contains("Images 1 and 2 are shown above"));
        assert_eq!(
            inline_bytes(&p.inline),
            16,
            "two 5-byte files are 8 base64 chars each"
        );
        assert!(prepare(&items, &[], 0, u64::MAX).inline.is_empty());
        // A spent session budget means paths only.
        let spent = prepare(&items, &[], 20, 10);
        assert_eq!(spent.inline.len(), 1);
        assert!(prepare(&items, &[], 20, 0).inline.is_empty());
    }

    #[test]
    fn claude_line_without_images_is_unchanged_and_with_images_puts_text_last() {
        // Exactly the expression `send_message_from` used before images existed.
        let before = serde_json::json!({
            "type": "user",
            "message": { "role": "user", "content": "hi" }
        })
        .to_string();
        assert_eq!(claude_user_line("hi".into(), vec![]), before);
        let img = serde_json::json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AA" } });
        let line = claude_user_line("look".into(), vec![img.clone()]);
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["message"]["content"][0], img);
        assert_eq!(
            v["message"]["content"][1],
            serde_json::json!({ "type": "text", "text": "look" })
        );
        // What gets stored is the text alone.
        let stored: serde_json::Value = serde_json::from_str(&persisted_line(&line)).unwrap();
        assert_eq!(stored["message"]["content"], "look");
    }

    #[test]
    fn persisted_line_drops_images_and_keeps_text_as_a_string() {
        let line = serde_json::json!({
            "type": "user",
            "message": { "role": "user", "content": [
                { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" } },
                { "type": "text", "text": "hello\n\n<attached_images>\n1. a — /p\n</attached_images>" }
            ]}
        })
        .to_string();
        let stored = persisted_line(&line);
        let v: serde_json::Value = serde_json::from_str(&stored).unwrap();
        assert_eq!(
            v["message"]["content"],
            "hello\n\n<attached_images>\n1. a — /p\n</attached_images>"
        );
        assert!(!stored.contains("AAAA"));
        // Plain string content is untouched, byte for byte.
        let plain = r#"{"type":"user","message":{"role":"user","content":"hi"}}"#;
        assert_eq!(persisted_line(plain), plain);
    }
}
