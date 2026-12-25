// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pasted sign-in code reaches no line of the host log (`cli_login::line_for_log`).

use super::{line_for_log, CliLoginStdin};
use std::io::{BufRead, BufReader, Cursor, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// A made-up code, built here so that none is written in the source.
fn code() -> String {
    (0..48u32).map(|i| char::from(b'a' + ((i * 7) % 26) as u8)).collect()
}

/// What the log gets when the terminal's output arrives in these reads.
fn logged(reads: &[String], code_sent: bool) -> Vec<String> {
    let mut stream: Box<dyn Read> = Box::new(std::io::empty());
    for r in reads {
        stream = Box::new(stream.chain(Cursor::new(r.clone().into_bytes())));
    }
    let sent = AtomicBool::new(code_sent);
    BufReader::new(stream).lines().map(|l| line_for_log(l.unwrap().trim_end(), false, &sent)).collect()
}

fn holds_part_of(lines: &[String], code: &str) -> bool {
    code.as_bytes().windows(6).any(|w| lines.iter().any(|l| l.contains(std::str::from_utf8(w).unwrap())))
}

#[test]
fn an_echoed_code_is_not_logged_whole_wrapped_or_in_pieces() {
    let c = code();
    let (head, tail) = c.split_at(20);
    let echoes = [
        vec![format!("Paste code here if prompted > {c}\r\n")],
        vec![format!("Paste code here if prompted > {head}\r\n"), format!("{tail}\r\n")],
        vec![format!("> {head}\x1b[1C"), format!("{tail}\x1b[K\r\n")],
        vec![format!("OAuth error: Invalid code {c}\r\n")],
    ];
    for reads in echoes {
        let lines = logged(&reads, true);
        assert!(!lines.is_empty());
        assert!(!holds_part_of(&lines, &c), "{lines:?}");
    }
}

#[test]
fn the_answer_to_a_code_is_logged_in_fixed_words() {
    assert_eq!(logged(&["Login successful.\r\n".to_string()], true), ["code sent: the CLI reports success"]);
    assert_eq!(logged(&["OAuth error: Invalid code\r\n".to_string()], true), ["code sent: the CLI reports an error"]);
    assert_eq!(logged(&["Anything else\r\n".to_string()], true), ["code sent"]);
}

#[test]
fn before_a_code_the_prompt_is_named_and_other_lines_stay() {
    let reads = ["Opening browser to sign in\r\n".to_string(), "\x1b[1mPaste code here if prompted > \x1b[0m\r\n".to_string()];
    assert_eq!(logged(&reads, false), ["Opening browser to sign in", "code prompt shown"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn delivering_a_code_marks_the_terminal_and_enter_alone_does_not() {
    let sent = Arc::new(AtomicBool::new(false));
    let mut stdin = CliLoginStdin::Pty(Box::new(std::io::sink()), sent.clone());
    stdin.write_line("").await.unwrap();
    assert!(!sent.load(Ordering::SeqCst));
    stdin.write_line(&code()).await.unwrap();
    assert!(sent.load(Ordering::SeqCst));
}
