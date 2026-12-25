// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `agentmux-srv migrate --prepare` a start waits for. A first start of a new version can take many minutes here, so
//! two things are done for as long as it runs: a stop of the service ends it, and everything it started, before the
//! service says it has stopped; and the service says that the data is moving, in a file that an administrator who
//! approved an update can read whoever they are (`winsvc_apply` watches it).

use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How often the data is looked at while it is prepared.
pub(crate) const BEAT: Duration = Duration::from_secs(5);
/// How often the process is looked at.
const POLL: Duration = Duration::from_millis(200);

/// How the preparation ended.
#[derive(Debug)]
pub(crate) enum Ran {
    Ended(ExitStatus),
    /// A stop ended it, or had been asked for before it began.
    Stopped,
}

/// A preparation that can be ended from another thread.
pub(crate) struct Preparing {
    stop: AtomicBool,
    running: Mutex<bool>,
    over: Condvar,
}

/// The one a start of this process waits for.
pub(crate) static PREPARING: Preparing = Preparing::new();

impl Preparing {
    pub(crate) const fn new() -> Self {
        Self { stop: AtomicBool::new(false), running: Mutex::new(false), over: Condvar::new() }
    }

    /// Has a stop been asked for?
    pub(crate) fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn lock(&self) -> MutexGuard<'_, bool> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Run `cmd` to its end, or until [`Preparing::end`]. `beat` is called at the start and about every `every` after.
    pub(crate) fn run(&self, cmd: &mut Command, every: Duration, mut beat: impl FnMut()) -> std::io::Result<Ran> {
        {
            let mut running = self.lock();
            if self.stopping() {
                return Ok(Ran::Stopped);
            }
            *running = true;
        }
        let ran = cmd.spawn().and_then(|child| self.wait_for(child, every, &mut beat));
        *self.lock() = false;
        self.over.notify_all();
        ran
    }

    fn wait_for(&self, mut child: Child, every: Duration, beat: &mut impl FnMut()) -> std::io::Result<Ran> {
        // What it starts ends with it, and it ends with this process however this process ends. Dropped before the
        // caller is told that it is over.
        #[cfg(windows)]
        let _tree = tree::Tree::of(&child);
        beat();
        let mut last = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(Ran::Ended(status));
            }
            if self.stopping() {
                let _ = child.kill();
                child.wait()?;
                return Ok(Ran::Stopped);
            }
            if last.elapsed() >= every {
                beat();
                last = Instant::now();
            }
            std::thread::sleep(POLL);
        }
    }

    /// Ask the one that runs to end, and wait for that. Nothing starts after this. `false` when it still runs after `wait`.
    #[cfg_attr(not(windows), allow(dead_code))] // only the Windows service is told to stop while it prepares
    pub(crate) fn end(&self, wait: Duration) -> bool {
        self.stop.store(true, Ordering::SeqCst);
        let (running, _) = self.over.wait_timeout_while(self.lock(), wait, |running| *running).unwrap_or_else(|e| e.into_inner());
        !*running
    }
}

/// A mark of the folders written while the data is prepared: the sizes and change times of their files. Taken by the
/// service's own account, which can open every one of them: an account that cannot sees a size that lags, or nothing.
/// `but` is the progress file itself, which must not count as progress.
fn data_mark(data: &[PathBuf], but: &Path) -> u64 {
    let mut mark = 0u64;
    let mut folders = data.to_vec();
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path == but {
                continue;
            }
            // Asked by path: on Windows the folder's own entry for a file being written lags behind it.
            let Ok(meta) = std::fs::symlink_metadata(&path).or_else(|_| entry.metadata()) else { continue };
            if meta.is_dir() {
                folders.push(path);
                continue;
            }
            let changed = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
            mark = mark.wrapping_add(meta.len()).wrapping_add(changed).wrapping_add(1);
        }
    }
    mark
}

/// The progress of a preparation, as a count in a file that grows each time the data is seen to have changed.
pub(crate) struct Progress {
    data: Vec<PathBuf>,
    file: PathBuf,
    last: Option<u64>,
    count: u64,
}

impl Progress {
    /// `data` is every folder the preparation writes in: the version's own, and where the shared stores are backed up.
    pub(crate) fn new(data: Vec<PathBuf>, file: PathBuf) -> Self {
        Self { data, file, last: None, count: 0 }
    }

    pub(crate) fn beat(&mut self) {
        let mark = data_mark(&self.data, &self.file);
        if self.last.replace(mark) == Some(mark) {
            return;
        }
        self.count += 1;
        // Not being able to say it costs a slow first start its longer wait, never the start.
        if let Err(e) = write_for_administrators(&self.file, &self.count.to_string()) {
            eprintln!("agentmux: cannot write {}: {e}", self.file.display());
        }
    }
}

/// Write `text` to `file`, which the administrators of the computer may read. On Windows the file is given its own
/// access list when it is made (the folder's lets no one else in); later writes keep it.
fn write_for_administrators(file: &Path, text: &str) -> Result<(), String> {
    #[cfg(windows)]
    if !file.exists() {
        use agentmux_common::owner_only;
        std::fs::write(file, b"").map_err(|e| e.to_string())?;
        let user = owner_only::user_sid().ok_or_else(|| "cannot find your Windows account".to_string())?;
        owner_only::apply_sddl(file, &format!("{}(A;;FR;;;BA)", owner_only::private_sddl(&user, false)))?;
    }
    std::fs::write(file, text).map_err(|e| e.to_string())
}

/// The Windows job that holds the preparation and whatever it starts.
#[cfg(windows)]
mod tree {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// Closing it ends every process in it.
    pub(super) struct Tree(HANDLE);

    impl Tree {
        /// `None` when Windows gives no job: the process itself is still ended by its handle.
        pub(super) fn of(child: &std::process::Child) -> Option<Tree> {
            // SAFETY: plain Win32 calls on a handle this function owns and a child handle that outlives them.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let tree = Tree(job);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let set = SetInformationJobObject(
                    tree.0,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const std::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                (set != 0 && AssignProcessToJobObject(tree.0, child.as_raw_handle() as HANDLE) != 0).then_some(tree)
            }
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            // SAFETY: the handle is the one this value made, closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process that would run for a minute.
    fn a_long_one() -> Command {
        #[cfg(windows)]
        let mut cmd = {
            let mut cmd = Command::new("ping");
            cmd.args(["-n", "60", "127.0.0.1"]);
            cmd
        };
        #[cfg(not(windows))]
        let mut cmd = {
            let mut cmd = Command::new("sleep");
            cmd.arg("60");
            cmd
        };
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
        cmd
    }

    #[test]
    fn a_stop_ends_the_preparation_and_does_not_return_before_it_is_gone() {
        let preparing = Preparing::new();
        let (started, ran) = (std::time::Instant::now(), std::sync::mpsc::channel());
        let (tx, rx) = ran;
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let _ = tx.send(preparing.run(&mut a_long_one(), Duration::from_millis(100), || {}));
            });
            std::thread::sleep(Duration::from_millis(500));
            assert!(preparing.end(Duration::from_secs(20)), "it is over when end returns");
        });
        assert!(matches!(rx.recv().unwrap(), Ok(Ran::Stopped)));
        assert!(started.elapsed() < Duration::from_secs(30), "the process was ended, not waited out");
    }

    #[test]
    fn nothing_is_started_after_a_stop() {
        let preparing = Preparing::new();
        assert!(preparing.end(Duration::from_secs(1)), "nothing runs");
        let ran = preparing.run(&mut Command::new("no such program"), BEAT, || panic!("nothing to watch"));
        assert!(matches!(ran, Ok(Ran::Stopped)));
    }

    /// An administrator who approved an update cannot open anything else of the service's data.
    #[cfg(windows)]
    #[test]
    fn the_progress_file_lets_the_administrators_read_it_and_keeps_that_when_it_is_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("start-progress");
        for text in ["1", "2"] {
            write_for_administrators(&file, text).unwrap();
            let acl = agentmux_common::owner_only::sddl_of(&file).unwrap();
            assert!(acl.contains("D:P") && acl.contains("(A;;FR;;;BA)"), "{acl}");
        }
    }

    #[test]
    fn progress_grows_only_when_the_data_changes_and_its_own_file_does_not_count() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("db")).unwrap();
        let file = dir.path().join("start-progress");
        let read = || std::fs::read_to_string(&file).unwrap();
        let backups = tempfile::tempdir().unwrap();
        let mut progress = Progress::new(vec![dir.path().to_path_buf(), backups.path().to_path_buf()], file.clone());
        progress.beat();
        assert_eq!(read(), "1");
        progress.beat();
        progress.beat();
        assert_eq!(read(), "1", "nothing changed: writing the progress file is not progress");
        std::fs::write(dir.path().join("db").join("filestore.db.copying"), b"one").unwrap();
        progress.beat();
        assert_eq!(read(), "2");
        std::fs::write(dir.path().join("db").join("filestore.db.copying"), b"one and more").unwrap();
        progress.beat();
        assert_eq!(read(), "3");
        std::fs::write(backups.path().join("store.db.copying"), b"one").unwrap();
        progress.beat();
        assert_eq!(read(), "4", "backing up the shared stores is progress");
    }
}
