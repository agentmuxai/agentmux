// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's programs that go on after AgentMux quits, on Windows. Everything AgentMux starts is in the launcher's
//! job, which ends with it. Two things of the person's are in that job too and are to stay: what AgentMux started for
//! them at their click (the browser for a link), and the programs with windows started from their own terminals.
//!
//! The first is put in a second job as it starts ([`spawn_kept`]). srv writes the second down as it leaves them
//! ([`add`]). At a quit the launcher ends everything else in its job and lets these go. A launcher that is killed still
//! ends all of it.

use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Names the job a program is put in to be left running. The launcher sets it for the host, and for srv, which takes it
/// out of its environment as it starts ([`hold_job_name`]).
pub const KEEP_JOB_ENV: &str = "AGENTMUX_KEEP_JOB";
/// Names the file srv writes the programs it left to. The launcher sets it for srv, which takes it out of its
/// environment so that no agent or terminal inherits it.
pub const LIST_ENV: &str = "AGENTMUX_LEFT_RUNNING_FILE";

/// One process left running: its id and when it started, so that a later process given the same id is not taken for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Left {
    pub pid: u32,
    pub started: u64,
}

/// What the list at `path` holds. Empty when there is none or it can't be read.
pub fn read(path: &Path) -> Vec<Left> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Adds `new` to the list at `path`, dropping every entry that no longer runs. The file is replaced whole.
pub fn add(path: &Path, new: &[Left], running: impl Fn(Left) -> bool) -> std::io::Result<()> {
    let mut all = read(path);
    all.extend_from_slice(new);
    all.sort_unstable();
    all.dedup();
    all.retain(|l| running(*l));
    let next = path.with_extension("next");
    std::fs::write(&next, serde_json::to_vec(&all)?)?;
    std::fs::rename(&next, path)
}

/// Of the processes of a job, those that are one of `roots` or were started by one of them, at any remove. `table` says
/// who started each process and when it started; a parent that started after its child is another process that was
/// given its id, and is not followed.
pub fn kept_of(members: &[u32], roots: &HashSet<u32>, table: &HashMap<u32, (Option<u32>, u64)>) -> HashSet<u32> {
    let mut kept: HashSet<u32> = members.iter().copied().filter(|pid| roots.contains(pid)).collect();
    loop {
        let more: Vec<u32> = members
            .iter()
            .copied()
            .filter(|pid| !kept.contains(pid))
            .filter(|pid| {
                let Some(&(Some(parent), started)) = table.get(pid) else { return false };
                kept.contains(&parent) && table.get(&parent).is_some_and(|&(_, p)| p <= started)
            })
            .collect();
        if more.is_empty() {
            return kept;
        }
        kept.extend(more);
    }
}

/// The job's name where it is no longer in the environment ([`hold_job_name`]).
static HELD: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Takes the job's name out of this process's environment, so that what it starts from then on doesn't inherit it,
/// and keeps it for [`spawn_kept`]. For srv, before it starts an agent or a terminal.
pub fn hold_job_name() {
    if let Ok(name) = std::env::var(KEEP_JOB_ENV) {
        std::env::remove_var(KEEP_JOB_ENV);
        let _ = HELD.set(name);
    }
}

#[cfg(windows)]
fn job_name() -> Option<String> {
    HELD.get().cloned().or_else(|| std::env::var(KEEP_JOB_ENV).ok())
}

/// Starts `command` so that it, and all it starts, go on after AgentMux quits. Started as it is where there is no job
/// for that (any system but Windows, or a process no launcher started). Either way it starts in the person's home folder:
/// what outlives AgentMux must not hold the folder AgentMux runs from, which an update or an uninstall removes. Where
/// that folder can't be reached it starts where this process is, so that it starts at all.
pub fn spawn_kept(command: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    command.env_remove(KEEP_JOB_ENV);
    if let Some(home) = crate::home::dir().filter(|home| home.is_dir()) {
        command.current_dir(home);
    }
    #[cfg(windows)]
    if let Some(job) = job_name().and_then(|name| open_job(&name)) {
        return spawn_in(command, job);
    }
    command.spawn()
}

/// The job named `name`, to put processes in. Closed when the handle is dropped.
#[cfg(windows)]
fn open_job(name: &str) -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::OpenJobObjectW;
    /// The access right that lets a process be assigned to a job.
    const JOB_OBJECT_ASSIGN_PROCESS: u32 = 0x0001;
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    // SAFETY: a null-terminated name; the handle returned is ours to close.
    let job = unsafe { OpenJobObjectW(JOB_OBJECT_ASSIGN_PROCESS, 0, wide.as_ptr()) };
    if job.is_null() {
        tracing::warn!(error = %std::io::Error::last_os_error(), "the job for what stays after a quit could not be opened");
        return None;
    }
    // SAFETY: a fresh handle nothing else owns.
    Some(unsafe { OwnedHandle::from_raw_handle(job as _) })
}

/// Starts `command` suspended, puts it in `job`, then lets it run, so nothing it starts is left out. A console program
/// gets no window; `command`'s other creation flags are replaced.
#[cfg(windows)]
fn spawn_in(command: &mut std::process::Command, job: std::os::windows::io::OwnedHandle) -> std::io::Result<std::process::Child> {
    use std::os::windows::io::AsRawHandle as _;
    use std::os::windows::process::CommandExt as _;
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
    let flags = crate::win32::CREATE_SUSPENDED | crate::win32::CREATE_NO_WINDOW;
    let mut child = command.creation_flags(flags).spawn()?;
    // SAFETY: both handles are live.
    if unsafe { AssignProcessToJobObject(job.as_raw_handle() as _, child.as_raw_handle() as _) } == 0 {
        tracing::warn!(error = %std::io::Error::last_os_error(), "a program that should stay after a quit will end with it");
    }
    if let Err(e) = crate::win32::resume_main_thread(child.id()) {
        let _ = child.kill();
        return Err(std::io::Error::other(e));
    }
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(pid: u32) -> Left {
        Left { pid, started: u64::from(pid) * 10 }
    }

    #[test]
    fn the_list_adds_up_and_drops_what_has_ended() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("left.json");
        assert!(read(&path).is_empty());
        add(&path, &[left(1), left(2)], |_| true).unwrap();
        add(&path, &[left(2), left(3)], |l| l.pid != 1).unwrap();
        assert_eq!(read(&path), [left(2), left(3)]);
    }

    /// srv holds the name instead of leaving it in its environment; what it starts for the person still goes in the job.
    #[cfg(windows)]
    #[test]
    fn a_held_job_name_leaves_the_environment_and_still_takes_what_is_started() {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::System::JobObjects::{CreateJobObjectW, IsProcessInJob};
        let name = format!("AgentMux.keep.test.{}", std::process::id());
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: a null-terminated name and default security.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), wide.as_ptr()) };
        assert!(!job.is_null());
        std::env::set_var(KEEP_JOB_ENV, &name);
        hold_job_name();
        assert!(std::env::var_os(KEEP_JOB_ENV).is_none(), "nothing srv starts inherits it");

        let mut command = std::process::Command::new("ping");
        command.args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null());
        let mut child = spawn_kept(&mut command).expect("spawn ping");
        let mut inside = 0;
        // SAFETY: both handles are live.
        let asked = unsafe { IsProcessInJob(child.as_raw_handle() as _, job, &mut inside) };
        let _ = child.kill();
        let _ = child.wait();
        // SAFETY: closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(job) };
        assert_eq!((asked != 0, inside != 0), (true, true));
    }

    #[test]
    fn what_a_kept_program_started_is_kept_and_nothing_else() {
        // 10 is ours and started 20, a kept program, which started 30 and 31. 40 says its parent is 20 but started
        // before it: 20's id belonged to another process then. 50's parent has gone.
        let table: HashMap<u32, (Option<u32>, u64)> = [
            (10, (None, 1)),
            (20, (Some(10), 5)),
            (30, (Some(20), 6)),
            (31, (Some(30), 7)),
            (40, (Some(20), 2)),
            (50, (Some(99), 8)),
        ]
        .into_iter()
        .collect();
        let members = [10, 20, 30, 31, 40, 50];
        let kept = kept_of(&members, &[20, 77].into_iter().collect(), &table);
        assert_eq!(kept, [20, 30, 31].into_iter().collect());
        assert!(kept_of(&members, &HashSet::new(), &table).is_empty());
    }
}
