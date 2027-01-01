// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmuxw`: what the Windows logon task runs. A program of the console subsystem that a task starts at sign-in puts
//! a console window on the person's screen; this one is of the graphical subsystem, so it never has one, and what it
//! does is start `agentmux --channel <channel> [--home <folder>] run` beside it with no window and wait for it, so the
//! task is running as long as the server is. It takes `--channel <name>` and an optional `--home <folder>`, in either
//! order, and nothing else; runs only the `agentmux.exe` in its own folder; and is built in this repository and
//! shipped in the package (it is never fetched).

#![cfg_attr(windows, windows_subsystem = "windows")]

/// `--channel <name>` and optionally `--home <folder>` (at most one of each, either order): the arguments to pass on,
/// or `None` for any other. The logon task written by `agentmux setup --service` passes both when the server keeps
/// its data in a folder of its own (`--home`).
#[cfg(any(windows, test))]
fn logon_args(args: &[std::ffi::OsString]) -> Option<Vec<std::ffi::OsString>> {
    let mut out = Vec::new();
    let mut seen_channel = false;
    let mut seen_home = false;
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].to_str()?;
        let value = args.get(i + 1)?;
        if value.is_empty() || value.to_string_lossy().starts_with('-') {
            return None;
        }
        match flag {
            "--channel" if !seen_channel => seen_channel = true,
            "--home" if !seen_home => seen_home = true,
            _ => return None,
        }
        out.push(args[i].clone());
        out.push(value.clone());
        i += 2;
    }
    Some(out)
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
    let Some(pass_on) = logon_args(&args) else { std::process::exit(2) };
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
    fn a_channel_and_an_optional_home_are_passed_on() {
        assert_eq!(logon_args(&os(&[])), Some(Vec::new()));
        assert_eq!(logon_args(&os(&["--channel", "headless"])), Some(os(&["--channel", "headless"])));
        assert_eq!(
            logon_args(&os(&["--channel", "work", "--home", r"D:\am data"])),
            Some(os(&["--channel", "work", "--home", r"D:\am data"]))
        );
        assert_eq!(
            logon_args(&os(&["--home", r"D:\am data", "--channel", "work"])),
            Some(os(&["--home", r"D:\am data", "--channel", "work"]))
        );
        assert_eq!(logon_args(&os(&["--home", "/d/am"])), Some(os(&["--home", "/d/am"])));
        for refused in [
            &["run"][..],
            &["--channel"],
            &["--channel", ""],
            &["--channel", "--srv-bin"],
            &["--channel", "a", "stop"],
            &["--srv-bin", "x.exe"],
            &["stop"],
            &["--home"],
            &["--home", ""],
            &["--home", "--channel"],
            &["--channel", "a", "--channel", "b"],
            &["--home", "/a", "--home", "/b"],
            &["--channel", "a", "--srv-bin", "x.exe"],
            &["--channel", "a", "run"],
        ] {
            assert_eq!(logon_args(&os(refused)), None, "{refused:?}");
        }
    }
}

// This test binary must hold this checkout's code, not another clone's from
// a shared target directory (`agentmux_common::checkout`).
#[cfg(test)]
agentmux_common::checkout_guard!();
