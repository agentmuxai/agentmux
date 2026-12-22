// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Facts about a process that decide who may be given the key: which process it is (id and creation time), who created
//! it, whether it has not yet run, and when it has gone.

use crate::handle::Owned;
use agentmux_common::keysvc::registry::Identity;
use windows_sys::Win32::Foundation::{FILETIME, WAIT_TIMEOUT};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, Thread32First, Thread32Next,
    PROCESSENTRY32W, TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, OpenThread, ResumeThread, SuspendThread, WaitForSingleObject,
    INFINITE, PROCESS_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
};

/// Which process `process` is, by its id and the time it was created.
pub fn identity(pid: u32, process: &Owned) -> Option<Identity> {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the four times are live for the call, and `process` is open.
    if unsafe { GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) } == 0
    {
        return None;
    }
    Some(Identity {
        pid,
        started: (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
    })
}

/// The identity of process `pid`, if it can be opened for a query.
pub fn identity_of_pid(pid: u32) -> Option<Identity> {
    // SAFETY: a query-only open by id; the handle is closed by `Owned`.
    let process = Owned::valid(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    identity(pid, &process)
}

/// Waits until `process` has exited.
pub fn wait_for_exit(process: &Owned) {
    // SAFETY: the handle is open and was opened with the right to wait.
    while unsafe { WaitForSingleObject(process.0, INFINITE) } == WAIT_TIMEOUT {}
}

fn snapshot(kind: u32) -> Option<Owned> {
    // SAFETY: takes a snapshot of the system's processes or threads; the handle is closed by `Owned`.
    Owned::valid(unsafe { CreateToolhelp32Snapshot(kind, 0) })
}

/// The id of the process that created `pid`.
pub fn parent_pid(pid: u32) -> Option<u32> {
    let all = snapshot(TH32CS_SNAPPROCESS)?;
    // SAFETY: an all-zero entry with its size set is what the calls ask for.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: `entry` is live for the calls and `all` is a process snapshot.
    let mut more = unsafe { Process32FirstW(all.0, &mut entry) } != 0;
    while more {
        if entry.th32ProcessID == pid {
            return Some(entry.th32ParentProcessID);
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(all.0, &mut entry) } != 0;
    }
    None
}

/// Whether `pid` has not yet run: it has one thread and that thread is suspended. A thread is suspended when asking to
/// suspend it again says its count was already above zero; the extra suspend is undone at once.
pub fn is_suspended(pid: u32) -> bool {
    let Some(all) = snapshot(TH32CS_SNAPTHREAD) else {
        return false;
    };
    // SAFETY: an all-zero entry with its size set is what the calls ask for.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
    let mut threads = Vec::new();
    // SAFETY: `entry` is live for the calls and `all` is a thread snapshot.
    let mut more = unsafe { Thread32First(all.0, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            threads.push(entry.th32ThreadID);
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(all.0, &mut entry) } != 0;
    }
    let [thread] = threads[..] else { return false };
    // SAFETY: opens the one thread to suspend and resume it; the handle is closed by `Owned`.
    let Some(thread) = Owned::valid(unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, thread) }) else {
        return false;
    };
    // SAFETY: the thread is open with the right to suspend and resume it.
    let before = unsafe { SuspendThread(thread.0) };
    if before == u32::MAX {
        return false;
    }
    // SAFETY: undoes the suspend just made.
    unsafe { ResumeThread(thread.0) };
    before >= 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;

    const CREATE_SUSPENDED: u32 = 0x4;

    fn cmd() -> String {
        format!(
            "{}\\System32\\cmd.exe",
            std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())
        )
    }

    #[test]
    fn a_process_has_an_identity_and_a_parent_and_is_not_suspended() {
        let me = std::process::id();
        let a = identity_of_pid(me).expect("this process has an identity");
        assert_eq!(a, identity_of_pid(me).unwrap());
        assert_ne!(a.started, 0);
        assert!(parent_pid(me).is_some());
        assert!(!is_suspended(me));
        assert_eq!(parent_pid(u32::MAX - 3), None);
    }

    #[test]
    fn a_child_started_suspended_is_suspended_until_it_is_resumed_and_its_parent_is_this_process() {
        let mut child = std::process::Command::new(cmd())
            .args(["/c", "exit"])
            .creation_flags(CREATE_SUSPENDED)
            .spawn()
            .unwrap();
        assert_eq!(parent_pid(child.id()), Some(std::process::id()));
        assert!(is_suspended(child.id()));
        assert!(is_suspended(child.id()), "asking does not change it");
        child.kill().unwrap();
        let _ = child.wait();
    }
}
