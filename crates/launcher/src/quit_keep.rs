// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the end of a run leaves running (`agentmux_common::left_running`). The launcher's job holds everything
//! AgentMux started, so closing it ends all of that. Before it is closed here, the person's own programs are found,
//! everything else is ended, and only then is the job's kill-on-close taken off.
//!
//! Every doubt ends everything, as closing the job alone did: a job that can't be read, a process that won't end, a
//! limit that can't be lifted. A launcher that is killed never gets here, and Windows closes the job.

use std::collections::HashSet;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use agentmux_common::left_running::{kept_of, read, Left, KEEP_JOB_ENV, LIST_ENV};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
};
use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

use crate::job_object::JobHandle;

/// The most times what is left in the job is ended again before giving up and ending everything.
const ROUNDS: usize = 30;
/// How long what was told to end is given before the job is read again.
const ROUND_WAIT: Duration = Duration::from_millis(100);

/// The job the host puts what it starts for the person in. Made once; its handle is held until the launcher ends.
struct KeepJob {
    handle: usize,
    name: String,
}

fn keep_job() -> Option<&'static KeepJob> {
    static KEEP: OnceLock<Option<KeepJob>> = OnceLock::new();
    KEEP.get_or_init(|| {
        let stamp = agentmux_common::time::now_ms();
        let name = format!("AgentMux.keep.{}.{stamp}", std::process::id());
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: a null-terminated name and default security. The job has no limits: it only says who is in it.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), wide.as_ptr()) };
        (!job.is_null()).then(|| KeepJob { handle: job as usize, name })
    })
    .as_ref()
}

/// Where srv writes what it leaves running: one file for each run of the launcher.
fn list_path() -> PathBuf {
    std::env::temp_dir().join(format!("agentmux-left-{}.json", std::process::id()))
}

/// Tells the host or srv, through `cmd`'s environment, which job to start the person's programs in.
pub(crate) fn name_job(cmd: &mut tokio::process::Command) {
    if let Some(keep) = keep_job() {
        cmd.env(KEEP_JOB_ENV, &keep.name);
    }
}

/// Tells srv, through `cmd`'s environment, where to write what it leaves running.
pub(crate) fn name_list(cmd: &mut tokio::process::Command) {
    static CLEARED: std::sync::Once = std::sync::Once::new();
    // A file left by an earlier launcher that had this one's id. A respawned srv keeps this run's.
    CLEARED.call_once(|| drop(std::fs::remove_file(list_path())));
    cmd.env(LIST_ENV, list_path());
}

/// Closes the launcher's job at the end of a run. The person's programs are let go first; the rest ends.
pub(crate) fn close(job: Option<JobHandle>) {
    if let Some(job) = &job {
        let listed = read(&list_path());
        match leave(job.0, keep_job().map(|k| k.handle as HANDLE), &listed) {
            Ok(0) => {}
            Ok(left) => crate::logging::log(&format!("left {left} of the person's processes running")),
            Err(e) => crate::logging::log(&format!("WARN: ending everything, the person's programs too: {e}")),
        }
    }
    drop(job);
    let _ = std::fs::remove_file(list_path());
}

/// Ends everything in `job` but what `keep` holds, what `listed` names, and what those started; then lifts `job`'s
/// limits so that closing it ends nothing. Returns how many were left. With nothing to leave, `job` is not touched.
fn leave(job: HANDLE, keep: Option<HANDLE>, listed: &[Left]) -> Result<usize, String> {
    for _ in 0..ROUNDS {
        let members = pids(job)?;
        let table = agentmux_procstats::recent_parents(Duration::ZERO).map_err(|e| format!("no process table: {e}"))?;
        let mut roots: HashSet<u32> = match keep {
            Some(keep) => pids(keep)?.into_iter().collect(),
            None => HashSet::new(),
        };
        roots.extend(listed.iter().filter(|l| table.get(&l.pid).is_some_and(|&(_, started)| started == l.started)).map(|l| l.pid));
        let kept = kept_of(&members, &roots, &table);
        if kept.is_empty() {
            return Ok(0);
        }
        let rest: Vec<u32> = members.into_iter().filter(|pid| !kept.contains(pid)).collect();
        if rest.is_empty() {
            lift_limits(job)?;
            return Ok(kept.len());
        }
        for pid in rest {
            end(pid);
        }
        std::thread::sleep(ROUND_WAIT);
    }
    Err("something in the job would not end".to_string())
}

fn end(pid: u32) {
    // SAFETY: the handle is closed here; a pid that has gone just fails to open.
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !process.is_null() {
            TerminateProcess(process, 1);
            CloseHandle(process);
        }
    }
}

/// The processes in `job` and in the jobs under it.
fn pids(job: HANDLE) -> Result<Vec<u32>, String> {
    let header = size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
    let mut slots = 512usize;
    for _ in 0..4 {
        // `usize` words: the header's two u32 counts, then the list.
        let words = header / size_of::<usize>() + slots;
        let mut buf: Vec<usize> = vec![0; words];
        // SAFETY: the buffer is as long as said.
        let ok = unsafe {
            QueryInformationJobObject(job, JobObjectBasicProcessIdList, buf.as_mut_ptr().cast(), (words * size_of::<usize>()) as u32, std::ptr::null_mut())
        };
        // SAFETY: `buf` is at least a header long and suitably aligned.
        let list = unsafe { &*(buf.as_ptr() as *const JOBOBJECT_BASIC_PROCESS_ID_LIST) };
        let (assigned, listed) = (list.NumberOfAssignedProcesses as usize, list.NumberOfProcessIdsInList as usize);
        if assigned > listed {
            slots = assigned + 32;
            continue;
        }
        if ok == 0 {
            return Err(format!("the job can't be read: {}", std::io::Error::last_os_error()));
        }
        let first = list.ProcessIdList.as_ptr();
        // SAFETY: `listed` entries were written.
        return Ok((0..listed.min(slots)).map(|i| unsafe { *first.add(i) } as u32).filter(|p| *p != 0).collect());
    }
    Err("the job kept growing".to_string())
}

fn lift_limits(job: HANDLE) -> Result<(), String> {
    // SAFETY: a zeroed limit struct is one with no limit set, and the size passed is its own.
    let ok = unsafe {
        let none: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &none as *const _ as *const _, size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32)
    };
    (ok != 0).then_some(()).ok_or_else(|| format!("the job's limits stay: {}", std::io::Error::last_os_error()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

    /// A program that starts a second one a second later and waits for it: the second is born in whatever jobs the
    /// first was put in meanwhile.
    fn program(address: &str) -> std::process::Child {
        use agentmux_common::win32::NoWindow;
        std::process::Command::new("cmd")
            .args(["/c", &format!("ping -n 2 127.0.0.1 >nul & ping -n 60 {address} >nul")])
            .no_window()
            .spawn()
            .expect("spawn cmd")
    }

    fn put(job: HANDLE, child: &std::process::Child) {
        // SAFETY: both handles are live.
        assert_ne!(unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as _) }, 0, "assign");
    }

    /// `pid` and its children that are in `job`. A hidden `cmd`'s console host is its child but is in no job.
    fn running(job: HANDLE, pid: u32) -> Vec<agentmux_procstats::ProcKey> {
        let members = pids(job).expect("the job");
        let all = agentmux_procstats::snapshot().expect("processes");
        all.iter().filter(|p| (p.pid == pid || p.ppid == Some(pid)) && members.contains(&p.pid)).map(|p| p.key()).collect()
    }

    #[test]
    fn a_quit_ends_ours_and_leaves_the_persons() {
        let job = JobHandle(crate::job_object::create_job_object().expect("a job"));
        let keep = keep_job().expect("the keep job").handle as HANDLE;
        let mut ours = program("127.0.0.71");
        let mut browser = program("127.0.0.72");
        let mut editor = program("127.0.0.73");
        for child in [&ours, &browser, &editor] {
            put(job.0, child);
        }
        put(keep, &browser);
        std::thread::sleep(Duration::from_secs(3));
        let listed = [agentmux_procstats::key_of(editor.id()).expect("the editor runs")];
        let listed = [Left { pid: listed[0].pid, started: listed[0].start_key }];
        let (our_tree, browser_tree, editor_tree) = (running(job.0, ours.id()), running(job.0, browser.id()), running(job.0, editor.id()));
        assert_eq!((our_tree.len() >= 2, browser_tree.len() >= 2, editor_tree.len() >= 2), (true, true, true), "each has its child");

        let left = leave(job.0, Some(keep), &listed).expect("leave");
        drop(job);
        std::thread::sleep(Duration::from_millis(500));

        let alive = |tree: &[agentmux_procstats::ProcKey]| tree.iter().filter(|k| agentmux_procstats::is_running(**k)).count();
        let found = (alive(&our_tree), alive(&browser_tree), alive(&editor_tree));
        for key in browser_tree.iter().chain(&editor_tree) {
            end(key.pid);
        }
        for child in [&mut ours, &mut browser, &mut editor] {
            let _ = child.wait();
        }
        assert_eq!(found, (0, browser_tree.len(), editor_tree.len()));
        assert!(left >= browser_tree.len() + editor_tree.len());
    }
}
