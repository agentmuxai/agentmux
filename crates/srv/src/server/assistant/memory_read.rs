// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `Memory` tool of a connected assistant: `read`, and nothing else (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, D5).
//!
//! - `scope: personal` is the assistant's own folder, one per connection, in the config folder. A note is named by its file
//!   name alone: no separator, no `..`, no link, so a name can never leave the folder. Needs `memory:own`.
//! - `scope: brief` is the brief for outside assistants: one Global Memory entry, named here by its **id**, so a renamed or
//!   look-alike entry cannot stand in for it, and read only if it is an ordinary Global Memory entry. Needs `memory:brief`.
//!
//! Any other scope is refused with what it would need (there is none: an assistant reads no other memory). A result is at
//! most 40 KB.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::entry::Entry;
use super::gate::Answer;
use crate::server::AppState;

/// The Global Memory entry that is the brief for outside assistants, by id.
pub(crate) const BRIEF_ENTRY_ID: &str = "572b55ec-6864-4dbd-a76a-0240688471f5";
/// The most a result carries.
const MAX_BYTES: usize = 40 * 1024;
/// The most notes a listing names.
const MAX_NOTES: usize = 100;

/// Whether Windows treats the name as a device, not a file: CON, PRN, AUX, NUL, COM0 to COM9 and LPT0 to LPT9, in any case, with
/// or without an extension ("con.txt" is the console too). Opening one reads or blocks on the device instead of a note.
fn is_windows_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    match stem.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" => true,
        s => s.len() == 4 && (s.starts_with("COM") || s.starts_with("LPT")) && s.as_bytes()[3].is_ascii_digit(),
    }
}

/// A note's file name: letters, digits, `.`, `_` and `-`, starting with a letter or digit, short, not ending in a dot (Windows
/// drops it) and not a Windows device name. The same on every system, so a note one computer keeps can be read on another.
fn valid_note_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.len() <= 80
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !name.contains("..")
        && !name.ends_with('.')
        && !is_windows_device_name(name)
}

/// `text` cut to the cap at a character boundary, and whether it was cut.
fn capped(text: &str) -> (String, bool) {
    if text.len() <= MAX_BYTES {
        return (text.to_string(), false);
    }
    let mut end = MAX_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

/// At most `MAX_BYTES + 1` bytes of the file: one more than a result carries, so a note over the cap is known to be cut while a
/// huge file planted in the folder costs no more memory than a small one.
fn read_up_to_cap(file: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(file)?.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The connection's own folder: one per connection, named by what the connection id is made of.
fn personal_dir(entry: &Entry) -> PathBuf {
    let safe: String = entry.id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')).take(80).collect();
    crate::backend::base::get_mux_config_dir().join("assistants").join(safe).join("memory")
}

/// The notes in `dir` (regular files only, by name and size), or one note's text.
fn read_personal(dir: &Path, path: &str) -> Answer {
    if path.is_empty() {
        let mut notes: Vec<Value> = Vec::new();
        if let Ok(read) = std::fs::read_dir(dir) {
            for item in read.flatten() {
                let name = item.file_name().to_string_lossy().to_string();
                let Ok(meta) = std::fs::symlink_metadata(item.path()) else { continue };
                if meta.is_file() && valid_note_name(&name) {
                    notes.push(json!({ "name": name, "bytes": meta.len() }));
                }
            }
        }
        notes.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        notes.truncate(MAX_NOTES);
        return Answer::ok(json!({ "scope": "personal", "notes": notes }).to_string());
    }
    if !valid_note_name(path) {
        return Answer::refused("path must be the file name of a note in your own folder, with no folder in it");
    }
    let file = dir.join(path);
    match std::fs::symlink_metadata(&file) {
        Ok(meta) if meta.is_file() => match read_up_to_cap(&file) {
            Ok(bytes) => {
                let (text, cut) = capped(&String::from_utf8_lossy(&bytes));
                Answer::ok(json!({ "scope": "personal", "name": path, "truncated": cut, "text": text }).to_string())
            }
            Err(_) => Answer::refused("that note could not be read"),
        },
        _ => Answer::refused("no such note in your own folder"),
    }
}

/// The brief's text when the entry is an ordinary Global Memory entry, or why it is not served.
fn brief_text(is_global: bool, is_system: bool, instructions: &str, hostname: &str) -> Result<String, String> {
    if is_system || !is_global {
        return Err("the brief for outside assistants is not an ordinary Global Memory entry on this computer, so it is not served".to_string());
    }
    // Any agent can edit this entry and it goes to the vendor: a private fact written into it is not served.
    if let Err(why) = super::outbound_scan::screen(instructions, hostname) {
        return Err(format!("the brief for outside assistants is not served: {why}"));
    }
    Ok(instructions.to_string())
}

/// What the window shows of the brief: when it was last saved and whether it is served (or why not). The same check as serving it.
pub(super) fn brief_status(state: &AppState) -> super::manage::AssistantBrief {
    let found = state.id_store.bundle_get(BRIEF_ENTRY_ID).ok().flatten();
    brief_info(found.as_ref().map(|b| (b.is_global, b.is_system, b.instructions.as_str(), b.updated_at)), &state.hostname)
}

fn brief_info(found: Option<(bool, bool, &str, i64)>, hostname: &str) -> super::manage::AssistantBrief {
    match found {
        Some((is_global, is_system, instructions, updated_at)) => {
            let served = brief_text(is_global, is_system, instructions, hostname);
            super::manage::AssistantBrief { changed_at: Some(updated_at), served: served.is_ok(), why_not: served.err() }
        }
        None => super::manage::AssistantBrief { changed_at: None, served: false, why_not: Some("the brief for outside assistants is not set up on this computer yet".to_string()) },
    }
}

fn brief(state: &AppState) -> Answer {
    match state.id_store.bundle_get(BRIEF_ENTRY_ID) {
        Ok(Some(b)) => match brief_text(b.is_global, b.is_system, &b.instructions, &state.hostname) {
            Ok(text) => {
                let (text, cut) = capped(&text);
                Answer::ok(json!({ "scope": "brief", "truncated": cut, "text": text }).to_string())
            }
            Err(why) => Answer::refused(why),
        },
        _ => Answer::refused("the brief for outside assistants is not set up on this computer yet"),
    }
}

/// One `Memory` call.
pub(super) fn run(state: &AppState, entry: &Entry, args: &Value) -> Answer {
    let Some(args) = args.as_object() else { return Answer::refused("arguments must be an object") };
    if let Some(key) = args.keys().find(|k| !matches!(k.as_str(), "action" | "scope" | "path")) {
        return Answer::refused(format!("no argument named {}", key.chars().take(40).collect::<String>()));
    }
    if args.get("action").and_then(Value::as_str) != Some("read") {
        return Answer::refused("the only action is read");
    }
    let path = args.get("path").and_then(Value::as_str).unwrap_or("").trim();
    match args.get("scope").and_then(Value::as_str) {
        // A public-only vendor receives no memory but the brief: its own folder holds what a dream pass wrote from the person's notes.
        Some("personal") if entry.public_only() => Answer::refused("this assistant's vendor is limited to public work, so it reads no memory but the brief"),
        Some("personal") if entry.holds("memory:own") => read_personal(&personal_dir(entry), path),
        Some("personal") => Answer::refused("your own folder needs the scope memory:own, which this connection was not given"),
        Some("brief") if !path.is_empty() => Answer::refused("the brief is one text: leave path out"),
        Some("brief") if entry.holds("memory:brief") => brief(state),
        Some("brief") => Answer::refused("the brief needs the scope memory:brief, which this connection was not given"),
        _ => Answer::refused("scope must be personal (your own folder) or brief (the brief for outside assistants); no other memory is available to an assistant"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_named_by_a_file_name_and_nothing_that_leaves_the_folder() {
        for ok in ["notes.md", "a", "2026-12-16_plan.txt", "x.y.z"] {
            assert!(valid_note_name(ok), "{ok}");
        }
        let long = "x".repeat(81);
        for bad in ["", ".hidden", "../x", "a/b", "a\\b", "a..b", "-x", "name with space", "ünï", long.as_str(), "C:x", "a:b"] {
            assert!(!valid_note_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_windows_device_name_is_never_a_note_name_but_a_name_that_only_starts_like_one_is() {
        for bad in ["CON", "con", "Prn", "AUX", "nul", "NUL.txt", "con.md", "COM1", "com9.log", "LPT0", "lpt5.x", "aux.tar.gz", "a.", "notes."] {
            assert!(!valid_note_name(bad), "{bad}");
        }
        for ok in ["console.md", "conn", "com", "com10", "comm1", "lpt", "lpt10.md", "auxiliary", "nul2", "my.con", "x.nul", "COMa"] {
            assert!(valid_note_name(ok), "{ok}");
        }
    }

    #[test]
    fn a_result_is_capped_at_forty_kilobytes_on_a_character_boundary() {
        let (same, cut) = capped("short");
        assert_eq!((same.as_str(), cut), ("short", false));
        let long = "é".repeat(MAX_BYTES);
        let (text, cut) = capped(&long);
        assert!(cut && text.len() <= MAX_BYTES && text.chars().all(|c| c == 'é'));
    }

    #[test]
    fn the_own_folder_lists_reads_and_refuses_what_is_not_a_note() {
        let dir = std::env::temp_dir().join(format!("assistant-memory-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("b.md"), "second").unwrap();
        std::fs::write(dir.join("a.md"), "first").unwrap();
        let listed = read_personal(&dir, "");
        assert!(!listed.is_error);
        let v: Value = serde_json::from_str(&listed.text).unwrap();
        assert_eq!(v["notes"], json!([{ "name": "a.md", "bytes": 5 }, { "name": "b.md", "bytes": 6 }]), "files only, in order; the folder is not a note");
        let one: Value = serde_json::from_str(&read_personal(&dir, "a.md").text).unwrap();
        assert_eq!((one["text"].as_str(), one["truncated"].as_bool()), (Some("first"), Some(false)));
        for refused in ["../a.md", "sub", "missing.md", "a/b"] {
            assert!(read_personal(&dir, refused).is_error, "{refused}");
        }
        assert!(!read_personal(&dir.join("not-there"), "").is_error, "no folder yet is an empty list");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_note_over_the_cap_is_read_only_up_to_it_and_said_to_be_cut() {
        let dir = std::env::temp_dir().join(format!("assistant-memory-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("exact.md"), "x".repeat(MAX_BYTES)).unwrap();
        std::fs::write(dir.join("over.md"), "y".repeat(MAX_BYTES + 1)).unwrap();
        std::fs::write(dir.join("huge.md"), "z".repeat(MAX_BYTES * 5)).unwrap();
        assert_eq!(read_up_to_cap(&dir.join("huge.md")).unwrap().len(), MAX_BYTES + 1, "no more is read than the cap and one byte");
        for (name, cut) in [("exact.md", false), ("over.md", true), ("huge.md", true)] {
            let v: Value = serde_json::from_str(&read_personal(&dir, name).text).unwrap();
            assert_eq!(v["truncated"].as_bool(), Some(cut), "{name}");
            assert_eq!(v["text"].as_str().unwrap().len(), MAX_BYTES, "{name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_window_is_told_when_the_brief_changed_and_whether_it_is_served_and_never_what_it_says() {
        let ok = brief_info(Some((true, false, "rules", 1234)), "narko");
        assert_eq!((ok.changed_at, ok.served, ok.why_not), (Some(1234), true, None));
        let leaky = brief_info(Some((true, false, "the box at 10.0.0.12", 99)), "narko");
        assert_eq!((leaky.changed_at, leaky.served), (Some(99), false), "the time is shown even when it is held back");
        let why = leaky.why_not.unwrap();
        assert!(why.contains("not served") && !why.contains("10.0.0"), "{why}");
        let none = brief_info(None, "narko");
        assert_eq!((none.changed_at, none.served), (None, false));
        assert!(none.why_not.unwrap().contains("not set up"));
    }

    #[test]
    fn the_brief_is_served_only_as_an_ordinary_global_memory_entry() {
        assert_eq!(brief_text(true, false, "rules", "narko").unwrap(), "rules");
        assert!(brief_text(true, true, "rules", "narko").is_err(), "a system entry is not it");
        assert!(brief_text(false, false, "rules", "narko").is_err(), "an agent's own bundle is not it");
        let leaky = brief_text(true, false, "rules; the box at 10.0.0.12 and ghp_abcdefghijklmnop1234567890", "narko").unwrap_err();
        assert!(leaky.contains("not served") && leaky.contains("an IP address") && !leaky.contains("10.0.0"), "{leaky}");
    }
}
