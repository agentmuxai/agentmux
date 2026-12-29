// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What outlives a terminal the person opened, on Windows: the programs with windows that were started from it (an editor,
//! a word processor), and whatever those started. Everything else in the pane's tree, the shell and the console programs,
//! ends with the pane. macOS and Linux keep the same programs because a terminal is not held there at all.
//!
//! A program has windows when its executable is built as one (the GUI subsystem) or it shows a window of its own, which
//! is how a script or a Java program with a window counts. A console's window is the console's, not the program's.
//!
//! Only the rule and the reading of an executable's header are here; the job is in `windows.rs`.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};

use super::TrackedProcess;

/// The programs that only host a console for others.
const CONSOLE_HOSTS: [&str; 2] = ["conhost", "openconsole"];

/// What is known of one process of the tree.
pub struct Looks {
    /// Whether the executable is built for windows. `None`: it couldn't be read.
    pub gui: Option<bool>,
    /// Whether it shows a window that isn't a console's.
    pub window: bool,
}

/// Which of `members` are left running: every program with windows and everything it started. A program whose executable
/// can't be read is left too: ending it could lose what the person has not saved.
pub fn programs_with_windows(members: &[TrackedProcess], looks: impl Fn(&TrackedProcess) -> Looks) -> HashSet<u32> {
    let mut kept: HashSet<u32> = members
        .iter()
        .filter(|p| !CONSOLE_HOSTS.contains(&p.image().as_str()))
        .filter(|p| {
            let Looks { gui, window } = looks(p);
            window || gui != Some(false)
        })
        .map(|p| p.pid)
        .collect();
    loop {
        let started: Vec<u32> = members
            .iter()
            .filter(|p| !kept.contains(&p.pid) && p.parent_pid.is_some_and(|parent| kept.contains(&parent)))
            .map(|p| p.pid)
            .collect();
        if started.is_empty() {
            return kept;
        }
        kept.extend(started);
    }
}

/// Whether the Windows executable read from `file` is built for windows (`Some(true)`) or for a console (`Some(false)`).
/// `None` for anything else.
pub fn is_gui_executable(file: &mut (impl Read + Seek)) -> Option<bool> {
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos).ok()?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let at = u32::from_le_bytes(dos[60..64].try_into().ok()?);
    file.seek(SeekFrom::Start(u64::from(at))).ok()?;
    // The signature (4 bytes), the file header (20), then the optional header, whose subsystem is at 68 in both widths.
    let mut header = [0u8; 4 + 20 + 68 + 2];
    file.read_exact(&mut header).ok()?;
    if &header[..4] != b"PE\0\0" {
        return None;
    }
    match u16::from_le_bytes([header[92], header[93]]) {
        2 => Some(true),
        3 => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, parent: Option<u32>, command: &str) -> TrackedProcess {
        TrackedProcess { pid, command: command.to_string(), rss_bytes: 0, started_at_ms: 0, parent_pid: parent, exe: String::new() }
    }

    fn kept(members: &[TrackedProcess], gui: &[&str], windows: &[u32]) -> Vec<u32> {
        let mut kept: Vec<u32> = programs_with_windows(members, |p| Looks {
            gui: Some(gui.contains(&p.image().as_str())),
            window: windows.contains(&p.pid),
        })
        .into_iter()
        .collect();
        kept.sort();
        kept
    }

    #[test]
    fn an_editor_and_what_it_started_stay_and_the_shell_and_its_commands_end() {
        let members = [
            proc(10, None, r"C:\Windows\System32\cmd.exe"),
            proc(11, Some(10), r"C:\tools\node.exe"),
            proc(20, Some(10), r"C:\apps\Code.exe"),
            proc(21, Some(20), r"C:\apps\Code.exe"),
            // The editor's own terminal and what runs in it.
            proc(22, Some(21), r"C:\Windows\System32\cmd.exe"),
            proc(23, Some(22), r"C:\tools\cargo.exe"),
            proc(30, Some(11), r"C:\Windows\System32\PING.EXE"),
        ];
        assert_eq!(kept(&members, &["code"], &[]), [20, 21, 22, 23]);
    }

    #[test]
    fn a_program_whose_launcher_has_gone_stays() {
        // `code .`: the command that started the editor has ended, so its parent is not among the members.
        let members = [proc(10, None, "cmd.exe"), proc(20, Some(99), "Code.exe")];
        assert_eq!(kept(&members, &["code"], &[]), [20]);
    }

    #[test]
    fn a_console_program_that_shows_a_window_stays_and_a_console_host_never_does() {
        let members = [
            proc(10, None, "pwsh.exe"),
            proc(20, Some(10), "python.exe"),
            proc(30, Some(10), r"C:\Windows\System32\conhost.exe"),
        ];
        assert_eq!(kept(&members, &["conhost"], &[20, 30]), [20]);
    }

    #[test]
    fn a_program_that_cannot_be_read_stays() {
        let members = [proc(10, None, "")];
        let kept = programs_with_windows(&members, |_| Looks { gui: None, window: false });
        assert!(kept.contains(&10));
    }

    fn executable(subsystem: u16) -> Vec<u8> {
        let mut bytes = vec![0u8; 0x200];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60..64].copy_from_slice(&0x80u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x80 + 92..0x80 + 94].copy_from_slice(&subsystem.to_le_bytes());
        bytes
    }

    #[test]
    fn the_header_says_whether_a_program_is_built_for_windows() {
        let read = |bytes: Vec<u8>| is_gui_executable(&mut std::io::Cursor::new(bytes));
        assert_eq!(read(executable(2)), Some(true));
        assert_eq!(read(executable(3)), Some(false));
        assert_eq!(read(executable(1)), None);
        assert_eq!(read(b"#!/bin/sh".to_vec()), None);
        assert_eq!(read(executable(2)[..0x90].to_vec()), None, "cut short");
    }
}
