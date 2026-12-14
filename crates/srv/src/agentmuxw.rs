// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmuxw`: what the Windows logon task runs. A program of the console subsystem that a task starts at sign-in puts
//! a console window on the person's screen; this one is of the graphical subsystem, so it never has one, and what it
//! does is start `agentmux --channel <channel> run` beside it with no window and wait for it, so the task is running
//! as long as the server is. It takes `--channel <name>` and nothing else, runs only the `agentmux.exe` in its own
//! folder, and is built in this repository and shipped in the package (it is never fetched).

#![cfg_attr(windows, windows_subsystem = "windows")]

/// `--channel <name>` and nothing else: the arguments to pass on, or `None` for any other.
#[cfg(any(windows, test))]
fn channel_args(args: &[std::ffi::OsString]) -> Option<Vec<std::ffi::OsString>> {
    match args {
        [] => Some(Vec::new()),
        [flag, name] if flag == "--channel" && !name.is_empty() && !name.to_string_lossy().starts_with('-') => Some(args.to_vec()),
        _ => None,
    }
}

/// One web address and nothing else: a program that opens a browser was run in place of one (`BROWSER` of a sign-in on a headless
/// server names this program, so that no browser opens on the server's own desktop).
#[cfg(any(windows, test))]
fn is_web_address(args: &[std::ffi::OsString]) -> bool {
    matches!(args, [url] if url.to_str().is_some_and(|u| u.starts_with("https://") || u.starts_with("http://")))
}

#[cfg(windows)]
fn main() {
    use agentmux_common::win32::NoWindow;
    use std::process::Stdio;
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if is_web_address(&args) {
        std::process::exit(0);
    }
    let Some(pass_on) = channel_args(&args) else { std::process::exit(2) };
    let Some(agentmux) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("agentmux.exe"))).filter(|p| p.is_file()) else {
        std::process::exit(3)
    };
    let status = std::process::Command::new(agentmux).args(&pass_on).arg("run").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).no_window().status();
    std::process::exit(match status {
        Ok(s) => s.code().unwrap_or(1),
        Err(_) => 3,
    });
}

#[cfg(not(windows))]
fn main() {
    eprintln!("agentmuxw is the Windows logon task's program; use `agentmux` here");
    std::process::exit(2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn os(parts: &[&str]) -> Vec<OsString> {
        parts.iter().map(OsString::from).collect()
    }

    #[test]
    fn a_lone_web_address_is_taken_for_a_browser_run_and_nothing_else_is() {
        assert!(is_web_address(&os(&["https://example.com/auth?a=1&b=2"])));
        assert!(is_web_address(&os(&["http://127.0.0.1:1455/x"])));
        for other in [&[][..], &["--channel", "headless"], &["https://a.test", "https://b.test"], &["run"], &["file:///c:/x"], &["ftp://a.test"]] {
            assert!(!is_web_address(&os(other)), "{other:?}");
        }
    }

    #[test]
    fn only_a_channel_is_passed_on() {
        assert_eq!(channel_args(&os(&[])), Some(Vec::new()));
        assert_eq!(channel_args(&os(&["--channel", "headless"])), Some(os(&["--channel", "headless"])));
        for refused in [&["run"][..], &["--channel"], &["--channel", ""], &["--channel", "--srv-bin"], &["--channel", "a", "stop"], &["--srv-bin", "x.exe"], &["stop"]] {
            assert_eq!(channel_args(&os(refused)), None, "{refused:?}");
        }
    }
}
