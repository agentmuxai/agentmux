// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which terminal program `cli_login` opens for a login window on Linux.

/// The arguments that make a terminal program run `sh -c <command>` (the caller adds the command), by the
/// program's file name. foot, kitty and `xdg-terminal-exec` take the program to run with no flag,
/// gnome-terminal wants `--`, wezterm wants `start --`; the rest (alacritty, ghostty, konsole, xterm and the
/// `x-terminal-emulator` alternatives) take `-e`, which is also the usual convention for an unknown one.
fn terminal_args(program: &str) -> Vec<&'static str> {
    let name = program.rsplit('/').next().unwrap_or(program);
    match name {
        "xdg-terminal-exec" | "foot" | "footclient" | "kitty" => vec!["sh", "-c"],
        "gnome-terminal" => vec!["--", "sh", "-c"],
        "wezterm" => vec!["start", "--", "sh", "-c"],
        _ => vec!["-e", "sh", "-c"],
    }
}

/// The terminal programs to try for a login window on Linux, in order, each with its arguments. No emulator is
/// guaranteed present, so the list runs from what a desktop says is its own to the old defaults:
/// `xdg-terminal-exec` (Omarchy, and any desktop following that standard) and the `TERMINAL` variable first,
/// then the common emulators, then the Debian and GNOME ones.
#[cfg(any(target_os = "linux", test))]
pub(super) fn linux_terminal_candidates(terminal_env: Option<&str>) -> Vec<(String, Vec<&'static str>)> {
    let mut programs: Vec<String> = vec!["xdg-terminal-exec".into()];
    // `TERMINAL` names one program (a path or a bare name), not a command line with arguments.
    if let Some(t) = terminal_env.map(str::trim).filter(|t| !t.is_empty() && !t.contains(char::is_whitespace)) {
        programs.push(t.to_string());
    }
    programs.extend(
        ["foot", "alacritty", "ghostty", "kitty", "x-terminal-emulator", "gnome-terminal", "konsole", "xterm"]
            .map(String::from),
    );
    programs
        .into_iter()
        .map(|p| {
            let args = terminal_args(&p);
            (p, args)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::linux_terminal_candidates;

    fn names(env: Option<&str>) -> Vec<String> {
        linux_terminal_candidates(env).into_iter().map(|(b, _)| b).collect()
    }

    fn args_of(env: Option<&str>, program: &str) -> Vec<&'static str> {
        linux_terminal_candidates(env).into_iter().find(|(x, _)| x == program).unwrap().1
    }

    #[test]
    fn omarchys_launcher_and_foot_are_tried_before_the_old_defaults() {
        let n = names(None);
        let at = |b: &str| n.iter().position(|x| x == b).unwrap();
        assert_eq!(n[0], "xdg-terminal-exec");
        assert!(at("foot") < at("x-terminal-emulator"));
        assert!(at("alacritty") < at("gnome-terminal"));
        assert_eq!(n.last().unwrap(), "xterm");
    }

    #[test]
    fn the_terminal_variable_comes_right_after_the_launcher_when_it_names_one_program() {
        assert_eq!(names(Some("/usr/bin/wezterm"))[1], "/usr/bin/wezterm");
        assert_eq!(names(Some("  kitty  "))[1], "kitty");
        for none in [None, Some(""), Some("   "), Some("foot --server")] {
            assert_eq!(names(none)[1], "foot", "{none:?}");
        }
    }

    #[test]
    fn each_terminal_gets_the_arguments_that_run_a_shell_command() {
        for bare in ["xdg-terminal-exec", "foot", "kitty"] {
            assert_eq!(args_of(None, bare), ["sh", "-c"], "{bare}");
        }
        assert_eq!(args_of(None, "alacritty"), ["-e", "sh", "-c"]);
        assert_eq!(args_of(None, "gnome-terminal"), ["--", "sh", "-c"]);
    }

    #[test]
    fn the_terminal_variable_gets_the_arguments_of_the_program_it_names() {
        assert_eq!(args_of(Some("/usr/bin/kitty"), "/usr/bin/kitty"), ["sh", "-c"]);
        assert_eq!(args_of(Some("wezterm"), "wezterm"), ["start", "--", "sh", "-c"]);
        assert_eq!(args_of(Some("/opt/bin/footclient"), "/opt/bin/footclient"), ["sh", "-c"]);
        assert_eq!(args_of(Some("someterm"), "someterm"), ["-e", "sh", "-c"]);
    }
}
