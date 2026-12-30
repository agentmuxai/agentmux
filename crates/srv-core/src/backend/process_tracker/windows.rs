// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
#![cfg(windows)]

//! Windows `TrackerHandle` implementation backed by Job Objects.
//!
//! Flow:
//! 1. `JobObjectTracker::new(block_id)` creates an anonymous job and sets
//!    `KILL_ON_JOB_CLOSE`, so anything in the job dies automatically if
//!    AgentMux itself crashes without calling `kill_tree`.
//! 2. Agent-side tokio spawns go through `registry::spawn_tracked`: the
//!    child starts `CREATE_SUSPENDED`, `assign_process(pid)` puts it in the
//!    job, then it is resumed, so nothing it starts can escape the job.
//!    Every `CreateProcess` descendant inherits the job automatically.
//!    Spawns that can't start suspended (ConPTY, the Codex App Server) are
//!    assigned right after spawn.
//! 3. `list_members` queries the job for its current PID set and
//!    enriches each with command line + RSS via `PROCESS_QUERY_LIMITED_INFORMATION`
//!    + `GetModuleFileNameEx` / `GetProcessMemoryInfo`.
//! 4. `kill_tree` → `TerminateJobObject`: everything in the job dies, and
//!    the job stays open for whatever the block starts next. `Drop` closes
//!    it, which `KILL_ON_JOB_CLOSE` turns into the same kill.

use std::collections::HashSet;
use std::ffi::OsString;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStringExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_BASIC_PROCESS_ID_LIST,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PRIORITY_CLASS,
};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{
    OpenProcess, TerminateProcess, BELOW_NORMAL_PRIORITY_CLASS, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_QUOTA, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible};

use super::{keep, TrackedProcess, TrackerHandle, TrackingConfidence};

pub struct JobObjectTracker {
    block_id: String,
    /// Inner state behind a mutex so a later `kill_tree` call from a
    /// different thread is safe. The HANDLE itself is thread-safe per
    /// Win32 docs, but the Drop impl still needs exclusive access.
    inner: Mutex<Inner>,
}

struct Inner {
    job: HANDLE,
    /// Set by `Drop`, the only place the job handle is closed.
    closed: bool,
}

impl JobObjectTracker {
    pub fn new(block_id: &str) -> Result<Self, String> {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(format!("CreateJobObjectW failed: {}", std::io::Error::last_os_error()));
            }

            // Configure the job:
            //  - KILL_ON_JOB_CLOSE: everything in the job dies if the host
            //    process exits without explicit cleanup. No leaks across
            //    AgentMux crashes.
            //  - BREAKAWAY_OK is NOT set: descendants can't opt out of the
            //    job. (Some CLIs try CREATE_BREAKAWAY_FROM_JOB; we want
            //    those attempts to fail so the child stays tracked.)
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                let err = std::io::Error::last_os_error();
                CloseHandle(job);
                return Err(format!("SetInformationJobObject failed: {err}"));
            }
            let _ = JOB_OBJECT_LIMIT_BREAKAWAY_OK; // referenced for docs

            tracing::info!(
                block_id = %block_id,
                job = ?job,
                "[process-tracker] created Windows Job Object"
            );

            Ok(Self {
                block_id: block_id.to_string(),
                inner: Mutex::new(Inner { job, closed: false }),
            })
        }
    }

    /// Internal assignment primitive — called via the `TrackerHandle`
    /// trait impl below. See the trait doc for semantics + race
    /// window caveat.
    fn assign_process_impl(&self, pid: u32) -> Result<(), String> {
        unsafe {
            // `AssignProcessToJobObject` needs PROCESS_SET_QUOTA (0x0100) and
            // PROCESS_TERMINATE. This used to pass a hand-written `0x0200`
            // labelled "PROCESS_SET_QUOTA" — that is PROCESS_SET_INFORMATION,
            // so every assignment failed with ERROR_ACCESS_DENIED and no agent
            // process was ever tracked (every log back to 0.55.42 shows only
            // "assign_process failed", never "assigned process to job").
            let h_process = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SET_QUOTA,
                0,
                pid,
            );
            if h_process.is_null() {
                return Err(format!("OpenProcess({pid}) failed: {}", std::io::Error::last_os_error()));
            }
            let inner = self.inner.lock().unwrap();
            let ok = AssignProcessToJobObject(inner.job, h_process);
            CloseHandle(h_process);
            if ok == 0 {
                return Err(format!(
                    "AssignProcessToJobObject({pid}) failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            tracing::info!(
                block_id = %self.block_id,
                pid = pid,
                "[process-tracker] assigned process to job"
            );
            Ok(())
        }
    }

    fn query_pids(&self) -> Vec<u32> {
        // The list's length is fixed at the call: start with room for 256 and,
        // if the job holds more, retry with room for all of them.
        let header = size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
        let mut slots = 256usize;
        for _ in 0..4 {
            // `usize` words: the header's two u32 counts, then the PID list.
            let words = header / size_of::<usize>() + slots;
            let mut buf: Vec<usize> = vec![0; words];
            let ok = unsafe {
                QueryInformationJobObject(
                    self.inner.lock().unwrap().job,
                    JobObjectBasicProcessIdList,
                    buf.as_mut_ptr().cast(),
                    (words * size_of::<usize>()) as u32,
                    std::ptr::null_mut(),
                )
            };
            // SAFETY: `buf` is at least a header long and suitably aligned.
            let list = unsafe { &*(buf.as_ptr() as *const JOBOBJECT_BASIC_PROCESS_ID_LIST) };
            let (assigned, listed) = (list.NumberOfAssignedProcesses as usize, list.NumberOfProcessIdsInList as usize);
            if ok == 0 && assigned <= slots {
                return Vec::new();
            }
            if assigned > listed {
                slots = assigned + 16;
                continue;
            }
            let first = list.ProcessIdList.as_ptr();
            return (0..listed.min(slots)).map(|i| unsafe { *first.add(i) } as u32).filter(|p| *p != 0).collect();
        }
        Vec::new()
    }
}

impl TrackerHandle for JobObjectTracker {
    fn assign_process(&self, pid: u32) -> Result<(), String> {
        self.assign_process_impl(pid)
    }

    fn list_members(&self) -> Vec<TrackedProcess> {
        let pids = self.query_pids();
        if pids.is_empty() {
            return Vec::new();
        }
        let parents = query_parent_pids(&pids);
        pids.into_iter()
            .map(|pid| {
                let facts = query_facts(pid);
                let parent_pid = parent_of(parents.as_deref(), pid, facts.created);
                TrackedProcess {
                    pid,
                    command: facts.command,
                    rss_bytes: facts.rss,
                    started_at_ms: 0, // deferred; uses NtQueryInformationProcess — skip for v1
                    parent_pid,
                    exe: String::new(),
                }
            })
            .collect()
    }

    fn member_pids(&self) -> Vec<u32> {
        self.query_pids()
    }

    fn cpu_time_ns(&self) -> Option<u64> {
        let inner = self.inner.lock().unwrap();
        if inner.closed {
            return None;
        }
        // SAFETY: a plain query into a zeroed struct of the size passed.
        unsafe {
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = zeroed();
            let ok = QueryInformationJobObject(
                inner.job,
                JobObjectBasicAccountingInformation,
                &mut info as *mut _ as *mut _,
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                std::ptr::null_mut(),
            );
            // 100 ns units, terminated members included.
            (ok != 0).then(|| (info.TotalUserTime.max(0) as u64 + info.TotalKernelTime.max(0) as u64) * 100)
        }
    }

    fn kill_tree(&self) {
        unsafe {
            let inner = self.inner.lock().unwrap();
            if inner.closed {
                return;
            }
            if TerminateJobObject(inner.job, 1) == 0 {
                tracing::warn!(
                    block_id = %self.block_id,
                    err = %std::io::Error::last_os_error(),
                    "[process-tracker] TerminateJobObject failed"
                );
            } else {
                tracing::info!(block_id = %self.block_id, "[process-tracker] killed job tree");
            }
            // The job stays open: the block may start processes again (a
            // respawned CLI) and they must still be tracked. Drop closes it.
        }
    }

    fn kill_pid(&self, pid: u32) -> bool {
        if !self.query_pids().iter().any(|&p| p == pid) {
            return false;
        }
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if h.is_null() {
                return false;
            }
            let ok = TerminateProcess(h, 1);
            CloseHandle(h);
            ok != 0
        }
    }

    fn leave_programs_with_windows(&self, remembered: &super::ancestry::Ancestry) -> Vec<u32> {
        let mut ended = 0;
        let mut kept = HashSet::new();
        // What is being ended may have started something meanwhile: look again until nothing is left to end.
        for _ in 0..4 {
            let members = self.list_members();
            let windows = pids_showing_a_window();
            let looks = |p: &TrackedProcess| keep::Looks {
                gui: std::fs::File::open(&p.command).ok().and_then(|mut f| keep::is_gui_executable(&mut f)),
                window: windows.contains(&p.pid),
            };
            kept = keep::programs_with_windows(&members, looks, remembered);
            let end: Vec<u32> = members.iter().map(|p| p.pid).filter(|pid| !kept.contains(pid)).collect();
            if end.is_empty() {
                break;
            }
            ended += end.into_iter().filter(|pid| self.kill_pid(*pid)).count();
        }
        if kept.is_empty() {
            return Vec::new(); // Nothing to leave: the drop ends whatever is still there, as for any pane.
        }
        // No limit is left on what stays: not kill-on-close, nor the pane's memory or priority limit.
        let inner = self.inner.lock().unwrap();
        if inner.closed {
            return Vec::new();
        }
        // SAFETY: a zeroed limit struct is one with no limit set.
        let ok = unsafe {
            let none: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            SetInformationJobObject(
                inner.job,
                JobObjectExtendedLimitInformation,
                &none as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            tracing::warn!(block_id = %self.block_id, err = %std::io::Error::last_os_error(), "[process-tracker] could not leave programs running");
            return Vec::new();
        }
        tracing::info!(block_id = %self.block_id, left = kept.len(), ended, "[process-tracker] left programs with windows running");
        kept.into_iter().collect()
    }

    fn set_below_normal_priority(&self, on: bool) -> Result<(), String> {
        // Read-modify-write the job's extended limits so KILL_ON_JOB_CLOSE
        // (set at creation) is preserved.
        unsafe {
            let inner = self.inner.lock().unwrap();
            if inner.closed {
                return Ok(());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            let ok = QueryInformationJobObject(
                inner.job,
                JobObjectExtendedLimitInformation,
                &mut info as *mut _ as *mut _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                std::ptr::null_mut(),
            );
            if ok == 0 {
                return Err(format!("QueryInformationJobObject failed: {}", std::io::Error::last_os_error()));
            }
            let flags = info.BasicLimitInformation.LimitFlags;
            let want = if on {
                flags | JOB_OBJECT_LIMIT_PRIORITY_CLASS
            } else {
                flags & !JOB_OBJECT_LIMIT_PRIORITY_CLASS
            };
            if want == flags && (!on || info.BasicLimitInformation.PriorityClass == BELOW_NORMAL_PRIORITY_CLASS) {
                return Ok(());
            }
            info.BasicLimitInformation.LimitFlags = want;
            if on {
                info.BasicLimitInformation.PriorityClass = BELOW_NORMAL_PRIORITY_CLASS;
            }
            let ok = SetInformationJobObject(
                inner.job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                return Err(format!("SetInformationJobObject failed: {}", std::io::Error::last_os_error()));
            }
            tracing::info!(block_id = %self.block_id, below_normal = on, "[process-tracker] job CPU priority set");
            Ok(())
        }
    }

    fn set_memory_limit(&self, limit_bytes: Option<u64>) -> Result<(), String> {
        // Read-modify-write, like the priority above: KILL_ON_JOB_CLOSE and the
        // priority class stay as they are.
        unsafe {
            let inner = self.inner.lock().unwrap();
            if inner.closed {
                return Ok(());
            }
            let mut info = query_extended_limits(inner.job)?;
            match limit_bytes {
                Some(bytes) => {
                    info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
                    info.JobMemoryLimit = bytes as usize;
                }
                None => {
                    info.BasicLimitInformation.LimitFlags &= !JOB_OBJECT_LIMIT_JOB_MEMORY;
                    info.JobMemoryLimit = 0;
                }
            }
            let ok = SetInformationJobObject(
                inner.job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                return Err(format!("SetInformationJobObject failed: {}", std::io::Error::last_os_error()));
            }
            tracing::info!(block_id = %self.block_id, limit_bytes = ?limit_bytes, "[process-tracker] job memory limit set");
            Ok(())
        }
    }

    fn memory_limit_reached(&self) -> Option<(u64, u64)> {
        let inner = self.inner.lock().unwrap();
        if inner.closed {
            return None;
        }
        let info = unsafe { query_extended_limits(inner.job) }.ok()?;
        if info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_JOB_MEMORY == 0 {
            return None;
        }
        let (peak, limit) = (info.PeakJobMemoryUsed as u64, info.JobMemoryLimit as u64);
        super::memory_limit::reached(peak, limit).then_some((peak, limit))
    }

    fn confidence(&self) -> TrackingConfidence {
        TrackingConfidence::High
    }
}

/// The processes that show a window of their own. A console's window and a pseudo console's (which Windows says the
/// pane's own shell owns) are left out: they say nothing of the program in them.
fn pids_showing_a_window() -> HashSet<u32> {
    unsafe extern "system" fn each(window: HWND, found: LPARAM) -> BOOL {
        if IsWindowVisible(window) != 0 {
            let mut class = [0u16; 32];
            let len = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
            let class = String::from_utf16_lossy(&class[..len]);
            if class != "ConsoleWindowClass" && class != "PseudoConsoleWindow" {
                let mut pid = 0;
                GetWindowThreadProcessId(window, &mut pid);
                // SAFETY: `found` is the set passed to `EnumWindows` below, which calls back on this thread.
                (*(found as *mut HashSet<u32>)).insert(pid);
            }
        }
        1
    }
    let mut found: HashSet<u32> = HashSet::new();
    // SAFETY: the callback is given a pointer to `found`, which outlives the call.
    unsafe { EnumWindows(Some(each), &mut found as *mut _ as LPARAM) };
    found
}

/// The job's current extended limits.
///
/// # Safety
/// `job` must be a valid job handle.
unsafe fn query_extended_limits(job: HANDLE) -> Result<JOBOBJECT_EXTENDED_LIMIT_INFORMATION, String> {
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
    let ok = QueryInformationJobObject(
        job,
        JobObjectExtendedLimitInformation,
        &mut info as *mut _ as *mut _,
        size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        std::ptr::null_mut(),
    );
    if ok == 0 {
        return Err(format!("QueryInformationJobObject failed: {}", std::io::Error::last_os_error()));
    }
    Ok(info)
}

impl Drop for JobObjectTracker {
    fn drop(&mut self) {
        unsafe {
            let inner = self.inner.get_mut().unwrap();
            if !inner.closed && !inner.job.is_null() && inner.job != INVALID_HANDLE_VALUE {
                // KILL_ON_JOB_CLOSE will fire when we close the handle,
                // so we don't need an explicit TerminateJobObject here.
                CloseHandle(inner.job);
                inner.closed = true;
            }
        }
    }
}

// SAFETY: HANDLE is a pointer-sized integer; Windows guarantees all Job
// Object APIs are thread-safe.
unsafe impl Send for JobObjectTracker {}
unsafe impl Sync for JobObjectTracker {}

// ── Helpers ────────────────────────────────────────────────────────────

/// What the tracker reads of one process, through one handle: its executable path (the command
/// line stays "unavailable" for now; WMI could fill it in), working set, and creation time.
struct Facts {
    command: String,
    rss: u64,
    created: Option<u64>,
}

fn query_facts(pid: u32) -> Facts {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetProcessTimes, QueryFullProcessImageNameW};
    let mut facts = Facts { command: String::new(), rss: 0, created: None };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return facts;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 {
            facts.command = OsString::from_wide(&buf[..len as usize]).to_string_lossy().into_owned();
        }
        let mut counters: PROCESS_MEMORY_COUNTERS = zeroed();
        if GetProcessMemoryInfo(h, &mut counters, size_of::<PROCESS_MEMORY_COUNTERS>() as u32) != 0 {
            facts.rss = counters.WorkingSetSize as u64;
        }
        let (mut create, mut exit, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) = zeroed();
        if GetProcessTimes(h, &mut create, &mut exit, &mut kernel, &mut user) != 0 {
            facts.created = Some(((create.dwHighDateTime as u64) << 32) | create.dwLowDateTime as u64);
        }
        CloseHandle(h);
    }
    facts
}

/// The parent recorded for this very process: an entry left by an earlier process that held the
/// PID (its creation time differs) is not used. With no creation time to compare, the entry stands.
fn parent_of(table: Option<&agentmux_procstats::ParentTable>, pid: u32, created: Option<u64>) -> Option<u32> {
    let (parent, key) = *table?.get(&pid)?;
    created.is_none_or(|c| c == key).then_some(parent).flatten()
}

/// How old the process table `list_members` takes parents from may be. `poll_and_emit` lists every
/// tracked block back to back each tick, and the pane sampler reads the same table
/// (`agentmux_procstats::snapshot`), so one read serves both instead of two enumerations of
/// every process on the machine.
const PARENT_SNAPSHOT_MAX_AGE: Duration = Duration::from_secs(1);

/// pid -> (parent, creation time) for every process. A process spawned after the table was read
/// forces a new read rather than getting an unknown parent. `None` when the OS won't say (callers
/// then treat lineage as unknown).
fn query_parent_pids(pids: &[u32]) -> Option<Arc<agentmux_procstats::ParentTable>> {
    let table = agentmux_procstats::recent_parents(PARENT_SNAPSHOT_MAX_AGE).ok()?;
    if pids.iter().all(|p| table.contains_key(p)) {
        return Some(table);
    }
    agentmux_procstats::recent_parents(Duration::ZERO).ok()
}

#[cfg(test)]
mod priority_tests {
    use super::*;
    use windows_sys::Win32::System::Threading::{GetPriorityClass, NORMAL_PRIORITY_CLASS};

    fn priority_of(pid: u32) -> u32 {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            assert!(!h.is_null(), "OpenProcess({pid}) failed");
            let p = GetPriorityClass(h);
            CloseHandle(h);
            p
        }
    }

    fn limit_flags(t: &JobObjectTracker) -> u32 {
        unsafe {
            let inner = t.inner.lock().unwrap();
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            let ok = QueryInformationJobObject(
                inner.job,
                JobObjectExtendedLimitInformation,
                &mut info as *mut _ as *mut _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                std::ptr::null_mut(),
            );
            assert!(ok != 0);
            info.BasicLimitInformation.LimitFlags
        }
    }

    /// A real child in the job runs below normal once the limit is set, and
    /// the job keeps KILL_ON_JOB_CLOSE (set at creation) — the read-modify-write
    /// must not drop it, or an AgentMux crash would leak the agent's tree.
    #[test]
    fn a_process_in_the_job_runs_below_normal_and_kill_on_close_survives() {
        // Ask for NORMAL: a child inherits its parent's priority class, and the
        // test runner itself may be running below normal. An outer job with a
        // priority limit (an agent running these tests inside AgentMux's own
        // job) still caps it, so compare with what the child starts at.
        use std::os::windows::process::CommandExt;
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 30 127.0.0.1 >nul"])
            .creation_flags(NORMAL_PRIORITY_CLASS)
            .spawn()
            .expect("spawn cmd");
        let pid = child.id();
        let baseline = priority_of(pid);
        let t = JobObjectTracker::new("priority-test").unwrap();
        t.assign_process(pid).unwrap();
        assert_eq!(priority_of(pid), baseline, "joining the job alone must not change priority");

        t.set_below_normal_priority(true).unwrap();
        assert_eq!(priority_of(pid), BELOW_NORMAL_PRIORITY_CLASS);
        let flags = limit_flags(&t);
        assert_ne!(flags & JOB_OBJECT_LIMIT_PRIORITY_CLASS, 0);
        assert_ne!(flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, 0, "KILL_ON_JOB_CLOSE must survive");

        // Idempotent.
        t.set_below_normal_priority(true).unwrap();

        // Off lifts the limit (and still keeps KILL_ON_JOB_CLOSE).
        t.set_below_normal_priority(false).unwrap();
        let flags = limit_flags(&t);
        assert_eq!(flags & JOB_OBJECT_LIMIT_PRIORITY_CLASS, 0);
        assert_ne!(flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, 0);

        t.kill_tree();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod list_tests {
    use super::*;

    #[test]
    fn a_parent_is_the_one_recorded_for_the_same_process() {
        let table: agentmux_procstats::ParentTable = [(10, (Some(4), 777)), (11, (None, 5))].into_iter().collect();
        assert_eq!(parent_of(Some(&table), 10, Some(777)), Some(4));
        assert_eq!(parent_of(Some(&table), 10, None), Some(4), "nothing to compare: the entry stands");
        assert_eq!(parent_of(Some(&table), 10, Some(778)), None, "another process held the PID");
        assert_eq!(parent_of(Some(&table), 11, Some(5)), None, "no parent recorded");
        assert_eq!(parent_of(Some(&table), 12, Some(1)), None, "not in the table");
        assert_eq!(parent_of(None, 10, Some(777)), None, "no table");
    }

    #[test]
    fn listing_a_member_reads_its_parent_path_and_memory() {
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 30 127.0.0.1 >nul"])
            .spawn()
            .expect("spawn cmd");
        let t = JobObjectTracker::new("list-members-test").unwrap();
        t.assign_process(child.id()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let members = t.list_members();
        t.kill_tree();
        let _ = child.wait();
        let me = members.iter().find(|m| m.pid == child.id()).expect("the child is listed");
        assert_eq!(me.parent_pid, Some(std::process::id()), "{me:?}");
        assert!(me.command.to_lowercase().ends_with("cmd.exe"), "{me:?}");
        assert!(me.rss_bytes > 0, "{me:?}");
    }
}

#[cfg(test)]
mod memory_limit_tests {
    use super::*;

    fn extended(t: &JobObjectTracker) -> JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        let inner = t.inner.lock().unwrap();
        unsafe { query_extended_limits(inner.job) }.unwrap()
    }

    #[test]
    fn the_memory_limit_is_set_cleared_and_leaves_the_other_limits_alone() {
        let t = JobObjectTracker::new("memory-limit-test").unwrap();
        t.set_below_normal_priority(true).unwrap();

        t.set_memory_limit(Some(512 * 1024 * 1024)).unwrap();
        let info = extended(&t);
        assert_ne!(info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_JOB_MEMORY, 0);
        assert_eq!(info.JobMemoryLimit, 512 * 1024 * 1024);
        assert_ne!(info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, 0, "KILL_ON_JOB_CLOSE must survive");
        assert_ne!(info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_PRIORITY_CLASS, 0, "the CPU priority must survive");

        t.set_memory_limit(None).unwrap();
        let info = extended(&t);
        assert_eq!(info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_JOB_MEMORY, 0);
        assert_ne!(info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, 0);
        assert_ne!(info.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_PRIORITY_CLASS, 0);
        assert_eq!(t.memory_limit_reached(), None, "no limit, nothing reached");
    }

    #[test]
    fn a_job_that_has_used_its_limit_says_so() {
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 30 127.0.0.1 >nul"])
            .spawn()
            .expect("spawn cmd");
        let t = JobObjectTracker::new("memory-limit-reached-test").unwrap();
        t.assign_process(child.id()).unwrap();
        // Far under what any process commits: the job's peak is already past it.
        t.set_memory_limit(Some(64 * 1024)).unwrap();
        let reached = t.memory_limit_reached();
        t.kill_tree();
        let _ = child.wait();
        let (peak, limit) = reached.expect("a process using more than the limit reaches it");
        assert_eq!(limit, 64 * 1024);
        assert!(peak >= limit, "peak {peak}");
    }
}

#[cfg(test)]
mod leave_tests {
    use crate::backend::process_tracker::registry::AgentProcessRegistry;
    use std::os::windows::process::CommandExt as _;
    use std::time::{Duration, Instant};

    /// A terminal's shell that starts a program built for windows and a console program, then is closed: `persons` says
    /// whether the person opened the terminal. Whether each program still runs afterwards.
    fn close_a_terminal(block: &str, persons: bool) -> (bool, bool) {
        let dir = tempfile::TempDir::new().unwrap();
        // `wscript` is built for windows and, running this, shows none: no desktop is needed.
        let script = dir.path().join("stay.vbs");
        std::fs::write(&script, "WScript.Sleep 60000").unwrap();
        let registry = AgentProcessRegistry::new(None);
        // The first ping gives the time to put the shell in the job before it starts anything.
        let line = format!(
            "/C ping -n 2 127.0.0.1 >nul & start \"\" wscript.exe //B \"{}\" & ping -n 60 127.0.0.61 >nul",
            script.display()
        );
        let mut shell = std::process::Command::new("cmd").raw_arg(line).spawn().expect("spawn cmd");
        registry.assign_kind(block, shell.id(), false).expect("assign the shell");
        if persons {
            registry.mark_persons_terminal(block);
        }
        let tracker = registry.ensure_tracker(block);
        let find = |name: &str| tracker.list_members().into_iter().find(|p| p.command.to_ascii_lowercase().ends_with(name));
        let deadline = Instant::now() + Duration::from_secs(20);
        let (window, console) = loop {
            // The second ping is the one that goes on: the first has gone once wscript runs.
            if let (Some(w), Some(c)) = (find("wscript.exe"), find("ping.exe")) {
                break (w.pid, c.pid);
            }
            assert!(Instant::now() < deadline, "the shell's programs did not start");
            std::thread::sleep(Duration::from_millis(100));
        };
        let window = agentmux_procstats::key_of(window).expect("wscript runs");
        let console = agentmux_procstats::key_of(console).expect("ping runs");
        drop(tracker);
        registry.remove(block);
        std::thread::sleep(Duration::from_millis(500));
        let left = (agentmux_procstats::is_running(window), agentmux_procstats::is_running(console));
        if left.0 {
            // SAFETY: the pid was just seen running; the handle is closed here.
            unsafe {
                let h = super::OpenProcess(super::PROCESS_TERMINATE, 0, window.pid);
                if !h.is_null() {
                    super::TerminateProcess(h, 0);
                    super::CloseHandle(h);
                }
            }
        }
        let _ = shell.wait();
        left
    }

    #[test]
    fn closing_the_persons_terminal_leaves_a_program_with_windows_and_ends_a_console_one() {
        assert_eq!(close_a_terminal("persons-terminal", true), (true, false));
    }

    #[test]
    fn closing_any_other_terminal_ends_both() {
        assert_eq!(close_a_terminal("another-terminal", false), (false, false));
    }
}
