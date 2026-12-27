// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Starting the terminal's owner, and what is left of what it started (`hold.rs`).
//!
//! A pseudoconsole has no end of output while it is open, so what still runs is read from a job object that holds the
//! owner and everything started from it. A program with a window of its own counts too: that costs only this small
//! process, and Windows doesn't say which console another program is attached to.

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, InitializeProcThreadAttributeList, OpenProcess,
    QueryFullProcessImageNameW, TerminateProcess, UpdateProcThreadAttribute, WaitForMultipleObjects,
    WaitForSingleObject, DETACHED_PROCESS, EXTENDED_STARTUPINFO_PRESENT, INFINITE, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTF_USESTDHANDLES,
    STARTUPINFOEXW,
};

/// The most handles one wait takes (`MAXIMUM_WAIT_OBJECTS`).
const WAIT_MAX: usize = 64;

pub(super) struct Owner {
    pub(super) to: File,
    pub(super) from: File,
    pub(super) process: Process,
}

pub(super) struct Process(OwnedHandle);

impl Process {
    pub(super) fn wait(&self, at_most: Duration) {
        // SAFETY: waits on a process handle this value owns.
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), at_most.as_millis() as u32) };
    }
}

/// A pipe's reading and writing end. No child inherits either.
fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write): (HANDLE, HANDLE) = (null_mut(), null_mut());
    // SAFETY: both out-pointers are valid; on success each handle is new and owned by nobody else.
    unsafe {
        if CreatePipe(&mut read, &mut write, null(), 0) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((OwnedHandle::from_raw_handle(read), OwnedHandle::from_raw_handle(write)))
    }
}

/// Starts the owner with its two pipes and no other handle of this process: one it got by inheritance, such as the pipe the
/// CLI reads, would stay open for as long as the owner does, and the CLI would wait for it.
pub(super) fn start() -> io::Result<Owner> {
    let program = std::env::current_exe()?;
    let (its_in, to) = pipe()?;
    let (from, its_out) = pipe()?;
    let given = [its_in.as_raw_handle(), its_out.as_raw_handle()];
    let name: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
    let mut line: Vec<u16> = "agentmux-bashwrap hold".encode_utf16().chain([0]).collect();
    // SAFETY: every pointer is to a value that lives until the call it is passed to returns, the attribute list lives until
    // it is deleted after the start, and the two handles of the new process are owned here and nowhere else.
    unsafe {
        for handle in given {
            if SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        let mut size = 0usize;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        let mut room = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list = room.as_mut_ptr().cast::<c_void>();
        if InitializeProcThreadAttributeList(list, 1, 0, &mut size) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut startup: STARTUPINFOEXW = zeroed();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = given[0];
        startup.StartupInfo.hStdOutput = given[1];
        startup.lpAttributeList = list;
        let mut new: PROCESS_INFORMATION = zeroed();
        let handles = given.as_ptr().cast::<c_void>();
        let attribute = PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize;
        let started = UpdateProcThreadAttribute(list, 0, attribute, handles, size_of::<[HANDLE; 2]>(), null_mut(), null()) != 0
            && CreateProcessW(
                name.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                1,
                // No console at all: it needs none, and a hidden one would be one more process for every call.
                DETACHED_PROCESS | EXTENDED_STARTUPINFO_PRESENT,
                null(),
                null(),
                &startup.StartupInfo,
                &mut new,
            ) != 0;
        let error = io::Error::last_os_error();
        DeleteProcThreadAttributeList(list);
        if !started {
            return Err(error);
        }
        drop(OwnedHandle::from_raw_handle(new.hThread));
        Ok(Owner { to: File::from(to), from: File::from(from), process: Process(OwnedHandle::from_raw_handle(new.hProcess)) })
    }
}

/// The job with this process and all it starts. It is inside the agent's own: whatever ends or holds the agent's processes
/// still does.
static JOB: OnceLock<Job> = OnceLock::new();

struct Job {
    handle: OwnedHandle,
    /// What runs is being ended, so it is not let go any more. Held while the job's limit is set, which more than one
    /// thread does.
    ending: Mutex<bool>,
}

impl Job {
    /// A job whose processes end when its only handle closes.
    fn new() -> io::Result<Self> {
        // SAFETY: a new handle, owned here and nowhere else.
        let handle = unsafe {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            OwnedHandle::from_raw_handle(job)
        };
        ends_with_this_process(&handle, true)?;
        Ok(Self { handle, ending: Mutex::new(false) })
    }

    /// Its processes no longer end with this one, unless they are being ended.
    fn let_go(&self) -> io::Result<()> {
        let ending = self.ending.lock().unwrap_or_else(|e| e.into_inner());
        if *ending { Ok(()) } else { ends_with_this_process(&self.handle, false) }
    }

    /// Its processes end with this one, whether they had been let go or not, and that stays so.
    fn end(&self) -> io::Result<()> {
        let mut ending = self.ending.lock().unwrap_or_else(|e| e.into_inner());
        *ending = true;
        ends_with_this_process(&self.handle, true)
    }
}

/// From here on, what this process starts is counted by [`something_is_left`], and ends when this process does. A stop
/// ends a call's processes from the first one down, and Windows finds the next ones by the process that started them: a
/// shell's own jobs, whose starter is gone, are not found that way, and went on. This process is, and takes them with it.
pub(super) fn watch_what_is_started() -> io::Result<()> {
    let job = Job::new()?;
    // SAFETY: a plain call on an open handle.
    if unsafe { AssignProcessToJobObject(job.handle.as_raw_handle(), GetCurrentProcess()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _ = JOB.set(job);
    Ok(())
}

/// Ends this process at once. An ordinary exit ends the other threads and then has the libraries clean up, which can wait for
/// ever for a lock one of those threads held: the process stays, its job never closes, and what is in the job runs on.
pub(super) fn end(code: u32) -> ! {
    // SAFETY: ends this very process; nothing of it runs after this.
    unsafe { TerminateProcess(GetCurrentProcess(), code) };
    std::process::abort()
}

/// Sets whether the processes in `job` end when its only handle closes, which is when this process ends.
fn ends_with_this_process(job: &OwnedHandle, it_does: bool) -> io::Result<()> {
    // SAFETY: an open handle, and a structure of the size given.
    let set = unsafe {
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        limits.BasicLimitInformation.LimitFlags = if it_does { JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE } else { 0 };
        let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size)
    };
    if set == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The command has ended by itself, or the agent no longer waits for it: what this process started no longer ends with it,
/// only with the terminal or the agent. Does nothing once [`end_what_runs`] was called.
pub(super) fn let_go_of_what_runs() {
    if let Some(Err(e)) = JOB.get().map(Job::let_go) {
        tracing::warn!(target: "bashwrap", error = %e, "what the command started ends with the terminal's owner");
    }
}

/// The command is being ended: all that this process started ends with it, for good.
pub(super) fn end_what_runs() {
    if let Some(Err(e)) = JOB.get().map(Job::end) {
        tracing::warn!(target: "bashwrap", error = %e, "what the command started may go on without the terminal's owner");
    }
}

/// The processes in the job, by id.
fn members(job: &OwnedHandle) -> Vec<u32> {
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

/// The processes started from this one that are still running, but for the hosts of their consoles.
fn left() -> Vec<OwnedHandle> {
    let Some(job) = JOB.get() else { return Vec::new() };
    let own = std::process::id();
    members(&job.handle).into_iter().filter(|pid| *pid != own).filter_map(open).filter(|process| !is_console_host(process)).collect()
}

fn open(pid: u32) -> Option<OwnedHandle> {
    // SAFETY: a new handle, owned by the value returned; a process that is gone gives none.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        (!process.is_null()).then(|| OwnedHandle::from_raw_handle(process))
    }
}

fn is_console_host(process: &OwnedHandle) -> bool {
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    // SAFETY: the buffer has `length` characters.
    let read = unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut length) };
    let path = String::from_utf16_lossy(&path[..if read == 0 { 0 } else { length as usize }]).to_ascii_lowercase();
    path.ends_with("\\conhost.exe") || path.ends_with("\\openconsole.exe")
}

/// Waits until all of `processes` (the first [`WAIT_MAX`] of them) have ended, or `milliseconds` have passed.
fn wait_for(processes: &[OwnedHandle], milliseconds: u32) {
    let handles: Vec<HANDLE> = processes.iter().take(WAIT_MAX).map(|p| p.as_raw_handle()).collect();
    // SAFETY: open handles, between one and WAIT_MAX of them.
    unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 1, milliseconds) };
}

/// Whether something this process started is still running once what is `ending` anyway had its time.
pub(super) fn something_is_left(ending: Duration) -> bool {
    let processes = left();
    if processes.is_empty() || ending.is_zero() {
        return !processes.is_empty();
    }
    wait_for(&processes, ending.as_millis() as u32);
    !left().is_empty()
}

pub(super) fn wait_until_nothing_is_left() {
    loop {
        let processes = left();
        if processes.is_empty() {
            return;
        }
        wait_for(&processes, INFINITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ends_with_its_owner(job: &Job) -> bool {
        // SAFETY: an open handle, and a structure of the size given.
        let limits = unsafe {
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
            let handle = job.handle.as_raw_handle();
            let read = QueryInformationJobObject(handle, JobObjectExtendedLimitInformation, (&raw mut limits).cast(), size, null_mut());
            assert_ne!(read, 0);
            limits
        };
        limits.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE != 0
    }

    /// The thread that ends a stopped call, the one that sees its command end just then, and the one that lets go of a call
    /// in the background: in whatever order they come, what runs ends with its owner.
    #[test]
    fn what_is_being_ended_is_not_let_go_again() {
        let job = Job::new().unwrap();
        assert!(ends_with_its_owner(&job));
        job.end().unwrap();
        job.let_go().unwrap();
        assert!(ends_with_its_owner(&job), "let go after the call was stopped");

        let job = Job::new().unwrap();
        job.let_go().unwrap();
        assert!(!ends_with_its_owner(&job));
        job.end().unwrap();
        assert!(ends_with_its_owner(&job), "let go before the call was stopped");
    }
}
