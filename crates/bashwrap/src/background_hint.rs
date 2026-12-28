// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a call's terminal closes with the call (everywhere but on Windows, see `hold.rs`), a job started with `&` ends
//! with it: only a call made with the tool's `run_in_background` keeps running. A model that does not know loses a
//! download or a server and finds out later, with nothing in the output to say why. This module spots a command that
//! starts such a job, so the call's output can say what happened and what to do.

/// The line printed after the output of a call that started a job with `&`.
pub const BACKGROUND_JOB_HINT: &str = "\n[agentmux] This command started a job with `&`. A job started that way ends when the Bash call ends. \
To keep a long-running command going, make the call with run_in_background: true and read its output later.\n";

/// The hint for a call, or nothing: it is for a call that was not itself made as a background call and
/// whose command starts a job with `&`.
pub fn for_call(command: &str, declared_background: bool) -> &'static str {
    if !declared_background && starts_background_job(command) {
        BACKGROUND_JOB_HINT
    } else {
        ""
    }
}

/// Commands that deal with the job themselves, so a hint would be wrong or noise: `wait` ends the job before the
/// call does; `nohup`, `setsid` and `disown` are the model's own attempt to keep it. Only as a command that is run:
/// a file or an argument that is called `wait` is not one.
const OWN_HANDLING: &[&str] = &["wait", "nohup", "setsid", "disown"];

/// Words after which a command is still to come.
const KEYWORDS: &[&str] = &["if", "then", "elif", "else", "do", "while", "until", "time", "!"];

/// The word being read, and where the command stands.
#[derive(Default)]
struct Scan {
    word: String,
    /// The word has a quote or an escape in it.
    quoted: bool,
    /// The next word is the one that is run (the start, or after `;`, `|`, `&`, `(`, a new line).
    command_position: bool,
    found: bool,
    handled: bool,
}

impl Scan {
    fn end_word(&mut self) {
        let word = std::mem::take(&mut self.word);
        let quoted = std::mem::take(&mut self.quoted);
        if word.is_empty() && !quoted {
            return;
        }
        let assignment = word
            .split_once('=')
            .is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_'));
        if self.command_position && !quoted && OWN_HANDLING.contains(&word.as_str()) {
            self.handled = true;
        }
        // `NAME=value cmd` and `if cmd`: the assignment and the keyword are not the command.
        if !(self.command_position && (assignment || KEYWORDS.contains(&word.as_str()))) {
            self.command_position = false;
        }
    }

    fn separator(&mut self) {
        self.end_word();
        self.command_position = true;
    }
}

/// Whether `command` starts a job with `&`: an unquoted `&` that is not part of `&&`, `&>`, `>&`, `<&`, `|&` or
/// `2>&1`, outside comments, here-documents and `$(( ))`. A command that waits for its jobs, or says how to keep
/// them, is not one.
pub fn starts_background_job(command: &str) -> bool {
    let chars: Vec<char> = command.chars().collect();
    let mut scan = Scan { command_position: true, ..Scan::default() };
    let (mut single, mut double, mut comment) = (false, false, false);
    let mut heredoc: Option<(String, bool)> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if comment {
            // The newline that ends a comment is a newline like any other: a here-document begins after it.
            if c != '\n' {
                i += 1;
                continue;
            }
            comment = false;
        }
        if single {
            single = c != '\'';
            i += 1;
            continue;
        }
        if double {
            if c == '\\' {
                i += 1;
            } else if c == '"' {
                double = false;
            }
            i += 1;
            continue;
        }
        let after = chars.get(i + 1).copied().unwrap_or(' ');
        match c {
            '\\' => {
                scan.quoted = true;
                i += 1;
            }
            '\'' => {
                scan.quoted = true;
                single = true;
            }
            '"' => {
                scan.quoted = true;
                double = true;
            }
            '#' if scan.word.is_empty() => comment = true,
            '$' if after == '(' && chars.get(i + 2) == Some(&'(') => {
                i = skip_arithmetic(&chars, i + 3);
                continue;
            }
            '<' if after == '<' && chars.get(i + 2) != Some(&'<') => {
                scan.end_word();
                let (delimiter, dash, next) = read_heredoc_delimiter(&chars, i + 2);
                heredoc = Some((delimiter, dash));
                i = next;
                continue;
            }
            '\n' => {
                scan.separator();
                if let Some((delimiter, dash)) = heredoc.take() {
                    i = skip_heredoc_body(&chars, i + 1, &delimiter, dash);
                    continue;
                }
            }
            '&' => {
                let before = if i > 0 { chars[i - 1] } else { ' ' };
                let operator = matches!(before, '&' | '>' | '<' | '|') || matches!(after, '&' | '>');
                if !operator {
                    scan.found = true;
                }
                scan.separator();
            }
            // `(( flags & 4 ))`: an arithmetic command, where `&` is a bitwise operator. `((sleep 30) &)` is two
            // subshells, one inside the other.
            '(' if scan.command_position && after == '(' && is_arithmetic_command(&chars, i + 2) => {
                i = skip_arithmetic(&chars, i + 2);
                scan.command_position = false;
                continue;
            }
            ';' | '|' | '(' | ')' | '{' | '}' => scan.separator(),
            c if c.is_whitespace() => scan.end_word(),
            c => scan.word.push(c),
        }
        i += 1;
    }
    scan.end_word();
    scan.found && !scan.handled
}

/// The index after the quoted or escaped text that starts at `i` (`'...'`, `"..."` with its backslash escapes, or a
/// backslash and the character it escapes), or `None` when `chars[i]` starts none. An unclosed quote runs to the end.
fn after_quoted(chars: &[char], i: usize) -> Option<usize> {
    match chars[i] {
        '\\' => Some((i + 2).min(chars.len())),
        '\'' => Some(chars[i + 1..].iter().position(|c| *c == '\'').map_or(chars.len(), |end| i + 1 + end + 1)),
        '"' => {
            let mut j = i + 1;
            while j < chars.len() {
                match chars[j] {
                    '\\' => j += 2,
                    '"' => return Some(j + 1),
                    _ => j += 1,
                }
            }
            Some(chars.len())
        }
        _ => None,
    }
}

/// Whether the `((` that ended before `from` opens an arithmetic command: its first `)` outside any inner
/// parentheses and any quotes is followed by another `)`. Otherwise it is a subshell inside a subshell.
fn is_arithmetic_command(chars: &[char], from: usize) -> bool {
    let mut depth = 0usize;
    let mut i = from;
    while i < chars.len() {
        if let Some(next) = after_quoted(chars, i) {
            i = next;
            continue;
        }
        match chars[i] {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ')' => return chars.get(i + 1) == Some(&')'),
            _ => {}
        }
        i += 1;
    }
    true
}

/// The index after the `))` that closes an arithmetic expansion whose `$((` ended before `from`; a `)` inside quotes
/// does not close it.
fn skip_arithmetic(chars: &[char], from: usize) -> usize {
    let mut depth = 0usize;
    let mut i = from;
    while i < chars.len() {
        if let Some(next) = after_quoted(chars, i) {
            i = next;
            continue;
        }
        match chars[i] {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ')' if chars.get(i + 1) == Some(&')') => return i + 2,
            _ => {}
        }
        i += 1;
    }
    chars.len()
}

/// The delimiter after `<<` (with `-`, tabs may precede the closing line), and the index after it.
fn read_heredoc_delimiter(chars: &[char], from: usize) -> (String, bool, usize) {
    let mut i = from;
    let dash = chars.get(i) == Some(&'-');
    if dash {
        i += 1;
    }
    while chars.get(i).is_some_and(|c| *c == ' ' || *c == '\t') {
        i += 1;
    }
    let mut delimiter = String::new();
    while let Some(&c) = chars.get(i) {
        if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | ')' | '<' | '>') {
            break;
        }
        if !matches!(c, '\'' | '"' | '\\') {
            delimiter.push(c);
        }
        i += 1;
    }
    (delimiter, dash, i)
}

/// The index of the line after the one that closes a here-document, or the end of the command.
fn skip_heredoc_body(chars: &[char], from: usize, delimiter: &str, dash: bool) -> usize {
    let mut start = from;
    while start < chars.len() {
        let end = chars[start..].iter().position(|c| *c == '\n').map_or(chars.len(), |p| start + p);
        let line: String = chars[start..end].iter().collect();
        let line = if dash { line.trim_start_matches('\t') } else { line.as_str() };
        if line == delimiter {
            return (end + 1).min(chars.len());
        }
        start = end + 1;
    }
    chars.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_started_with_an_ampersand_is_one() {
        for command in [
            "curl -O https://example.com/big.iso &",
            "curl -O https://example.com/big.iso & echo started",
            "(./server --port 8080 &) ; echo up",
            "cd out && long-task > log.txt 2>&1 &",
            "a & b &\nc",
            "{ vm-start & }",
        ] {
            assert!(starts_background_job(command), "{command}");
        }
    }

    #[test]
    fn an_ampersand_needs_no_space_after_it() {
        assert!(starts_background_job("sleep 10&echo started"));
        assert!(starts_background_job("a &b"));
        assert!(starts_background_job("echo done && ./server &"));
    }

    #[test]
    fn the_other_uses_of_an_ampersand_are_not() {
        for command in [
            "a && b",
            "a && b && c",
            "cmd 2>&1",
            "cmd > out.log 2>&1 | tee x",
            "cmd &> all.log",
            "cmd |& less",
            "echo 'a & b'",
            "echo \"a & b\"",
            "echo a\\&b",
            "# a & b\necho hi",
            "curl 'https://x.test/?a=1&b=2'",
            "echo '&amp;'",
            "cmd <&3",
            "",
        ] {
            assert!(!starts_background_job(command), "{command}");
        }
    }

    #[test]
    fn a_command_that_waits_for_or_keeps_its_jobs_is_not() {
        for command in ["a & b & wait", "nohup ./server &", "setsid ./server &", "./server & disown", "FOO=1 nohup ./server &", "if true; then job & wait; fi"] {
            assert!(!starts_background_job(command), "{command}");
        }
    }

    #[test]
    fn a_file_or_an_argument_called_wait_is_not_a_command_that_waits() {
        assert!(starts_background_job("rewait-service &"));
        assert!(starts_background_job("./server > /tmp/wait.log 2>&1 &"));
        assert!(starts_background_job("./server & echo wait"));
    }

    #[test]
    fn here_documents_and_arithmetic_are_skipped() {
        assert!(!starts_background_job("cat <<EOF\nfish & chips\n<p>a &amp; b</p>\nEOF\necho done"));
        assert!(!starts_background_job("cat <<'EOF' > page.html\nR&D & more\nEOF"));
        assert!(!starts_background_job("cat <<-EOF\n\tx & y\n\tEOF\n"));
        assert!(!starts_background_job("echo $(( flags & 4 ))"));
        // A job after the here-document counts.
        assert!(starts_background_job("cat <<EOF\nx\nEOF\n./server &"));
    }

    #[test]
    fn a_comment_ends_at_its_newline_like_any_other_line() {
        // A here-document declared before a comment still starts after the comment's line.
        assert!(!starts_background_job("cat <<EOF # write documentation\nfish & chips\nEOF"));
        // The command position resets there, so a wait on the next line counts.
        assert!(!starts_background_job("sleep 1 & echo started # log\nwait"));
        assert!(starts_background_job("echo hi # note\n./server &"));
    }

    #[test]
    fn an_arithmetic_command_is_not_a_job() {
        assert!(!starts_background_job("(( flags & 4 )) && echo set"));
        assert!(!starts_background_job("if (( a & 1 )); then echo odd; fi"));
        assert!(starts_background_job("(( n++ )); ./server &"));
        // A subshell is not arithmetic.
        assert!(starts_background_job("( ./server & )"));
        // Nor are two subshells, one inside the other.
        assert!(starts_background_job("((sleep 30) &)"));
        assert!(starts_background_job("((./server &); echo up)"));
        assert!(!starts_background_job("(( (a + 1) & 1 ))"));
    }

    #[test]
    fn a_parenthesis_inside_quotes_does_not_close_an_arithmetic_command() {
        assert!(!starts_background_job("(( values[\")\"] & 1 ))"));
        assert!(!starts_background_job("(( values[')'] & 1 )) && echo set"));
        assert!(!starts_background_job("(( values[\"a\\\")\"] & 1 ))"));
        assert!(!starts_background_job("(( x \\) & 1 ))"));
        assert!(!starts_background_job("echo $(( values[\")\"] & 1 ))"));
        // The quotes do not hide a real job after the command, or a subshell that merely holds a quoted string.
        assert!(starts_background_job("(( values[\")\"] & 1 )); ./server &"));
        assert!(starts_background_job("((echo \")\") &)"));
        assert!(starts_background_job("((sleep 30; echo ')') &)"));
    }

    #[test]
    fn the_hint_is_for_a_call_that_was_not_made_in_the_background() {
        assert_eq!(for_call("download &", false), BACKGROUND_JOB_HINT);
        assert_eq!(for_call("download &", true), "");
        assert_eq!(for_call("a && b", false), "");
        assert!(BACKGROUND_JOB_HINT.contains("run_in_background"));
    }
}
