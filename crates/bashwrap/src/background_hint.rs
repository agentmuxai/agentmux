// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A job started with `&` ends with the Bash call that started it: only a call made with the tool's
//! `run_in_background` keeps running. A model that does not know loses a download or a server and finds out
//! later, with nothing in the output to say why. This module spots a command that starts such a job, so the
//! call's output can say what happened and what to do.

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

/// Words whose presence means the command deals with its job itself, so a hint would be wrong or noise: `wait`
/// ends the job before the call does; `nohup`, `setsid` and `disown` are the model's own attempt to keep it.
const OWN_HANDLING: &[&str] = &["wait", "nohup", "setsid", "disown"];

/// Whether `command` starts a job with `&`: a lone `&` that is not part of `&&`, `&>`, `>&`, `<&`, `|&` or
/// `2>&1`, outside quotes and comments. A command that waits for its jobs, or says how to keep them, is not one.
pub fn starts_background_job(command: &str) -> bool {
    let chars: Vec<char> = command.chars().collect();
    let mut found = false;
    let mut word = String::new();
    let mut handled = false;
    let (mut single, mut double, mut comment) = (false, false, false);
    let mut i = 0;
    let end_word = |word: &mut String, handled: &mut bool| {
        if OWN_HANDLING.contains(&word.as_str()) {
            *handled = true;
        }
        word.clear();
    };
    while i < chars.len() {
        let c = chars[i];
        if comment {
            if c == '\n' {
                comment = false;
            }
            i += 1;
            continue;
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
        match c {
            '\\' => {
                end_word(&mut word, &mut handled);
                i += 1;
            }
            '\'' => {
                end_word(&mut word, &mut handled);
                single = true;
            }
            '"' => {
                end_word(&mut word, &mut handled);
                double = true;
            }
            '#' if word.is_empty() => comment = true,
            '&' => {
                end_word(&mut word, &mut handled);
                let before = if i > 0 { chars[i - 1] } else { ' ' };
                let after = chars.get(i + 1).copied().unwrap_or(' ');
                let operator = matches!(before, '&' | '>' | '<' | '|') || matches!(after, '&' | '>');
                let ends_job = after.is_whitespace() || matches!(after, ';' | ')' | '}');
                if !operator && ends_job {
                    found = true;
                }
            }
            c if c.is_alphanumeric() || c == '_' || c == '-' => word.push(c),
            _ => end_word(&mut word, &mut handled),
        }
        i += 1;
    }
    end_word(&mut word, &mut handled);
    found && !handled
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
        for command in ["a & b & wait", "nohup ./server &", "setsid ./server &", "./server & disown"] {
            assert!(!starts_background_job(command), "{command}");
        }
        // The word, not any word that holds it.
        assert!(starts_background_job("rewait-service &"));
    }

    #[test]
    fn the_hint_is_for_a_call_that_was_not_made_in_the_background() {
        assert_eq!(for_call("download &", false), BACKGROUND_JOB_HINT);
        assert_eq!(for_call("download &", true), "");
        assert_eq!(for_call("a && b", false), "");
        assert!(BACKGROUND_JOB_HINT.contains("run_in_background"));
    }
}
