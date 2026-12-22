// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Aider keeps its transcript in the repository itself: `.aider.chat.history.md`, one Markdown file with a
//! `#### ` line per prompt and the assistant's answer between prompts, and a header that names the time the
//! chat started. One file is one session in one repository, which is also its working folder.

use std::path::Path;

use super::{blank, ms_of_str, push, read_text, session_id_of, Parsed};
use crate::backend::move_in::session::{Role, Session};
use crate::backend::move_in::stores::Tool;

/// The most a transcript may be to be read whole. Aider transcripts are small; this is room, not a target.
const MAX_TRANSCRIPT_BYTES: u64 = 256 * 1024 * 1024;

pub fn parse(path: &Path) -> Result<Parsed, String> {
    let text = read_text(path, MAX_TRANSCRIPT_BYTES)?;
    let mut session = blank(Tool::Aider, path, session_id_of(Tool::Aider, path));
    session.cwd = path.parent().map(|p| p.to_string_lossy().into_owned());
    let mut answer = String::new();
    let mut prompts = 0usize;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# aider chat started at ") {
            session.started_ms = ms_of_str(rest.trim());
            continue;
        }
        if let Some(prompt) = line.strip_prefix("#### ") {
            prompts += 1;
            flush(&mut session, &mut answer);
            push(&mut session, Role::User, prompt.to_string(), None, None);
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
    flush(&mut session, &mut answer);
    if prompts == 0 {
        return Err("not an Aider transcript (no prompts)".to_string());
    }
    if session.messages.is_empty() {
        return Err("no messages in this transcript".to_string());
    }
    Ok(Parsed { sessions: vec![session], warnings: Vec::new() })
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
        let s = &parse(&path).unwrap().sessions[0];
        assert_eq!(s.cwd.as_deref(), Some(repo.to_string_lossy().as_ref()));
        assert_eq!(s.messages.len(), 4);
        assert_eq!(s.messages[0].text, "add a test for the parser");
        assert!(s.messages[1].text.contains("parser_test.go"));
        assert!(!s.messages[1].text.contains("Tokens"), "the tool's own token lines are not the conversation");
        assert_eq!(s.started_ms, Some(1_779_271_200_000));
    }

    #[test]
    fn a_markdown_file_that_is_not_a_transcript_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".aider.chat.history.md");
        std::fs::write(&path, "# notes\n\nnothing here\n").unwrap();
        assert!(parse(&path).unwrap_err().contains("not an Aider transcript"));
    }
}
