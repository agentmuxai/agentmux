// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Windows: which processes run a call that an agent made in the background.
//!
//! An agent that is stopped leaves its background work running, unless that is to end too. Its processes are ended from
//! the CLI down, though, and nothing about a process says that the call it runs is in the background. So the process that
//! runs one says it itself (`agentmux-bashwrap`, [`mark`]), and the stop asks ([`is_marked`]) and leaves that process and
//! everything below it alone.
//!
//! The mark is a named event of this sign-in session, with the process's id in its name. Windows removes it when the
//! process that holds it ends, so it never speaks for a later process with the same id.

use std::io;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::ptr::null;

use windows_sys::Win32::System::Threading::{CreateEventW, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE};

/// Says that a process runs a call in the background, for as long as it is held.
#[must_use]
pub struct Mark(#[allow(dead_code)] OwnedHandle);

fn name(pid: u32) -> Vec<u16> {
    format!("Local\\agentmux-background-call-{pid}").encode_utf16().chain([0]).collect()
}

/// Marks the process `pid`, which should be the caller: the mark must not outlive it.
pub fn mark(pid: u32) -> io::Result<Mark> {
    let name = name(pid);
    // SAFETY: the name ends with a zero and lives until the call returns; on success the handle is new and owned here only.
    unsafe {
        let event = CreateEventW(null(), 1, 0, name.as_ptr());
        if event.is_null() { Err(io::Error::last_os_error()) } else { Ok(Mark(OwnedHandle::from_raw_handle(event))) }
    }
}

/// Whether the process `pid` runs a call in the background.
pub fn is_marked(pid: u32) -> bool {
    let name = name(pid);
    // SAFETY: as in `mark`.
    unsafe {
        let event = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr());
        (!event.is_null()).then(|| OwnedHandle::from_raw_handle(event)).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_marked_for_as_long_as_the_mark_is_held() {
        let me = std::process::id();
        assert!(!is_marked(me));
        let held = mark(me).unwrap();
        assert!(is_marked(me));
        assert!(!is_marked(me + 1), "another process is not");
        drop(held);
        assert!(!is_marked(me));
    }
}
