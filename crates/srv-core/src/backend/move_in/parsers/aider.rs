// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Aider keeps its transcript in the repository itself: `.aider.chat.history.md`, one Markdown file with a
//! `#### ` line for each line of a prompt, the assistant's answer between prompts, and a header that names the
//! local time each chat started. One file is one session in one repository, which is also its working folder.

use std::path::Path;

use chrono::{Local, NaiveDateTime, TimeZone};

use super::{blank, push, read_text, session_id_of, Parsed};
use crate::backend::move_in::session::{Role, Session};
use crate::backend::move_in::stores::Tool;

/// The most a transcript may be to be read whole. Aider transcripts are small; this is room, not a target.
const MAX_TRANSCRIPT_BYTES: u64 = 256 * 1024 * 1024;

pub fn parse(path: &Path) -> Result<Parsed, String> {
    parse_in(path, &Local)
}

/// [`parse`], reading the header's clock time in `zone`: where the tests name one.
fn parse_in<Z: TimeZone>(path: &Path, zone: &Z) -> Result<Parsed, String> {
    let text = read_text(path, MAX_TRANSCRIPT_BYTES)?;
    let mut session = blank(Tool::Aider, path, session_id_of(Tool::Aider, path));
    session.cwd = path.parent().map(|p| p.to_string_lossy().into_owned());
    let mut answer = String::new();
    let mut prompts = 0usize;
    // The `#### ` lines in a row read so far: one prompt.
    let mut prompt: Vec<&str> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("#### ").or_else(|| (line == "####").then_some("")) {
            if prompt.is_empty() {
                prompts += 1;
                flush(&mut session, &mut answer);
            }
            // Aider ends each line with the two spaces of a Markdown line break.
            prompt.push(rest.trim_end());
            continue;
        }
        flush_prompt(&mut session, &mut prompt);
        if let Some(rest) = line.strip_prefix("# aider chat started at ") {
            // Every chat is added to the same file: the session started with the first one.
            session.started_ms = session.started_ms.or_else(|| ms_in(rest.trim(), zone));
            continue;
        }
        // The tool's own token accounting and quoted context are not the conversation.
        if line.starts_with('>') {
            continue;
        }
        if !answer.is_empty() {
            answer.push('\n');
        }
        answer.push_str(line);
    }
    flush_prompt(&mut session, &mut prompt);
    flush(&mut session, &mut answer);
    if prompts == 0 {
        return Err("not an Aider transcript (no prompts)".to_string());
    }
    if session.messages.is_empty() {
        return Err("no messages in this transcript".to_string());
    }
    Ok(Parsed { sessions: vec![session], warnings: Vec::new() })
}

/// A `YYYY-MM-DD HH:MM:SS` clock time in `zone`, as Unix milliseconds.
fn ms_in<Z: TimeZone>(text: &str, zone: &Z) -> Option<i64> {
    let at = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").ok()?;
    zone.from_local_datetime(&at).earliest().map(|t| t.timestamp_millis())
}

/// The prompt lines collected, as one message from the person.
fn flush_prompt(session: &mut Session, lines: &mut Vec<&str>) {
    let text = lines.join("\n");
    if !text.trim().is_empty() {
        push(session, Role::User, text, None, None);
    }
    lines.clear();
}

/// The answer text collected since the last prompt, as one assistant message.
fn flush(session: &mut Session, answer: &mut String) {
    let text = answer.trim();
    if !text.is_empty() {
        push(session, Role::Assistant, text.to_string(), None, None);
    }
    answer.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    const HISTORY: &str = r#"# aider chat started at 2026-05-20 10:00:00

#### add a test for the parser

I will add `parser_test.go`.

> Tokens: 1.2k sent, 300 received.

#### and run it

> Running go test ./...
All tests pass.
"#;

    #[test]
    fn a_repository_transcript_reads_prompts_and_answers() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("site");
        std::fs::create_dir_all(&repo).unwrap();
        let path = repo.join(".aider.chat.history.md");
        std::fs::write(&path, HISTORY).unwrap();
        let s = &parse_in(&path, &chrono::Utc).unwrap().sessions[0];
        assert_eq!(s.cwd.as_deref(), Some(repo.to_string_lossy().as_ref()));
        assert_eq!(s.messages.len(), 4);
        assert_eq!(s.messages[0].text, "add a test for the parser");
        assert!(s.messages[1].text.contains("parser_test.go"));
        assert!(!s.messages[1].text.contains("Tokens"), "the tool's own token lines are not the conversation");
        assert_eq!(s.started_ms, Some(1_779_271_200_000));
    }

    fn history_of(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".aider.chat.history.md");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    #[test]
    fn a_prompt_of_several_lines_is_one_message() {
        let text = "#### fix these:  \n####   \n#### the parser and the tests  \n\nBoth are fixed.\n\n#### thanks  \n";
        let (_dir, path) = history_of(text);
        let s = &parse(&path).unwrap().sessions[0];
        let said: Vec<&str> = s.messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(said, ["fix these:\n\nthe parser and the tests", "Both are fixed.", "thanks"]);
    }

    #[test]
    fn a_session_starts_with_its_first_chat_at_the_local_time_written() {
        let text = "# aider chat started at 2026-05-20 10:00:00\n\n#### one  \n\nYes.\n\n# aider chat started at 2026-06-02 09:30:00\n\n#### two  \n";
        let (_dir, path) = history_of(text);
        let two_hours_east = chrono::FixedOffset::east_opt(2 * 3600).unwrap();
        let s = &parse_in(&path, &two_hours_east).unwrap().sessions[0];
        assert_eq!(s.started_ms, Some(1_779_264_000_000), "08:00 UTC on the first chat's day");
    }

    #[test]
    fn a_markdown_file_that_is_not_a_transcript_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".aider.chat.history.md");
        std::fs::write(&path, "# notes\n\nnothing here\n").unwrap();
        assert!(parse(&path).unwrap_err().contains("not an Aider transcript"));
    }
}
