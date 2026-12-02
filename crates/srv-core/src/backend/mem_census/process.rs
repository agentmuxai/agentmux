// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the operating system says about this process: memory, threads, handles.

/// This process's own figures. A field the platform does not give is `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct ProcessFigures {
    /// Resident memory: the working set on Windows.
    pub resident_bytes: u64,
    /// Private committed memory. Windows only: elsewhere the same call answers with the size of the
    /// address space, which says nothing about use.
    pub private_bytes: Option<u64>,
    pub threads: Option<u32>,
    /// Open handles on Windows, open file descriptors on Linux.
    pub handles: Option<u32>,
}

/// Read them now. One targeted process refresh, and on Windows one process snapshot for the thread
/// count: a few milliseconds, for a caller that runs every few minutes.
pub fn own() -> ProcessFigures {
    let pid = sysinfo::Pid::from(std::process::id() as usize);
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::Some(&[pid]),
        false,
        sysinfo::ProcessRefreshKind::nothing().with_memory(),
    );
    let (resident, committed) = sys.process(pid).map(|p| (p.memory(), p.virtual_memory())).unwrap_or((0, 0));
    ProcessFigures {
        resident_bytes: resident,
        private_bytes: cfg!(target_os = "windows").then_some(committed),
        threads: thread_count(),
        handles: handle_count(),
    }
}

#[cfg(target_os = "windows")]
fn handle_count() -> Option<u32> {
    crate::backend::sysinfo::process_handle_count(std::process::id())
}

#[cfg(target_os = "linux")]
fn handle_count() -> Option<u32> {
    std::fs::read_dir("/proc/self/fd").ok().map(|entries| entries.count() as u32)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn handle_count() -> Option<u32> {
    None
}

#[cfg(target_os = "windows")]
fn thread_count() -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    let me = std::process::id();
    // SAFETY: the snapshot handle is checked before use and closed on every path; the entry is
    // zeroed with its size set before the first call, as the API requires.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut threads = None;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            if entry.th32ProcessID == me {
                threads = Some(entry.cntThreads);
                break;
            }
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        threads
    }
}

#[cfg(target_os = "linux")]
fn thread_count() -> Option<u32> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| line.strip_prefix("Threads:"))?.trim().parse().ok()
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn thread_count() -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_has_memory_and_where_the_platform_says_so_threads_and_handles() {
        let figures = own();
        assert!(figures.resident_bytes > 0, "{figures:?}");
        assert_eq!(figures.private_bytes.is_some(), cfg!(target_os = "windows"));
        if cfg!(any(target_os = "windows", target_os = "linux")) {
            assert!(figures.threads.is_some_and(|n| n >= 1), "{figures:?}");
            assert!(figures.handles.is_some_and(|n| n >= 1), "{figures:?}");
        }
    }
}
