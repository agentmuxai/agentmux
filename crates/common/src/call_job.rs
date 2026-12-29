// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Windows: which processes a call of an agent's started, also the ones whose starter has gone.
//!
//! Windows only says which process started another, and that one may be gone. Git Bash starts each of its own programs
//! through a process that ends at once, so to Windows neither a script nor what it runs belongs to anything. The process
//! that owns a call's terminal (`agentmux-bashwrap hold`) has all that the call started in a job object. The job's name has
//! that process's id in it, so who lists an agent's programs can ask what belongs together ([`members_of`]).
//!
//! The job belongs to this sign-in session, and its name goes when the process that holds it ends.

use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JobObjectBasicProcessIdList, OpenJobObjectW, QueryInformationJobObject, JOBOBJECT_BASIC_PROCESS_ID_LIST,
};

/// `JOB_OBJECT_QUERY`: to read the job, and nothing else.
const QUERY: u32 = 0x0004;

fn name(pid: u32) -> Vec<u16> {
    format!("Local\\agentmux-call-{pid}").encode_utf16().chain([0]).collect()
}

/// A new job that is found by the process `pid`, which should be the caller. One that has the name already is never used:
/// the new job then has no name.
pub fn create(pid: u32) -> io::Result<OwnedHandle> {
    let name = name(pid);
    // SAFETY: the name ends with a zero and lives until the call returns; each handle is new and owned here only.
    unsafe {
        let named = CreateJobObjectW(null(), name.as_ptr());
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        if !named.is_null() {
            let named = OwnedHandle::from_raw_handle(named);
            if !taken {
                return Ok(named);
            }
        }
        let job = CreateJobObjectW(null(), null());
        if job.is_null() { Err(io::Error::last_os_error()) } else { Ok(OwnedHandle::from_raw_handle(job)) }
    }
}

/// The processes of the call whose terminal the process `pid` owns, that one too. `None` when it owns none.
pub fn members_of(pid: u32) -> Option<Vec<u32>> {
    let name = name(pid);
    // SAFETY: as in `create`.
    let job = unsafe {
        let job = OpenJobObjectW(QUERY, 0, name.as_ptr());
        (!job.is_null()).then(|| OwnedHandle::from_raw_handle(job))
    }?;
    Some(members(&job)).filter(|pids| pids.contains(&pid))
}

/// The processes in the job, by id.
pub fn members(job: &OwnedHandle) -> Vec<u32> {
    let mut room = 256usize;
    loop {
        // The list's two counts come first, and take the space of one entry.
        let mut list = vec![0usize; room + 1];
        let size = (list.len() * size_of::<usize>()) as u32;
        // SAFETY: the buffer has `size` bytes and the alignment of the list's entries.
        let read = unsafe {
            QueryInformationJobObject(job.as_raw_handle(), JobObjectBasicProcessIdList, list.as_mut_ptr().cast(), size, null_mut())
        };
        // SAFETY: the buffer starts with the list's header, which the call filled in or left at zero.
        let head = unsafe { &*list.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() };
        let (assigned, listed) = (head.NumberOfAssignedProcesses as usize, head.NumberOfProcessIdsInList as usize);
        if (read == 0 || listed < assigned) && assigned > room {
            room = assigned * 2;
            continue;
        }
        return list[1..].iter().take(listed).map(|pid| *pid as u32).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::NoWindow;
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

    #[test]
    fn a_call_is_found_by_the_process_that_owns_its_terminal() {
        let mut child = std::process::Command::new("cmd").args(["/c", "ping -n 30 127.0.0.1 >nul"]).no_window().spawn().unwrap();
        let pid = child.id();
        assert_eq!(members_of(pid), None, "no job yet");
        let job = create(pid).unwrap();
        assert_eq!(members_of(pid), None, "a job without that process is not its own");
        // SAFETY: two open handles.
        assert_ne!(unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) }, 0);
        assert!(members_of(pid).unwrap().contains(&pid));

        let second = create(pid).unwrap();
        assert!(members(&second).is_empty(), "with the name taken, the job is a new one all the same");
        drop(second);
        assert!(members_of(pid).is_some());

        drop(job);
        assert_eq!(members_of(pid), None, "the name goes with the one who held it");
        let _ = child.kill();
        let _ = child.wait();
    }
}
