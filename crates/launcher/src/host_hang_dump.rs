// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! SPEC_HOST_UI_THREAD_HANG_WATCHDOG_2026_08_14 §1–2 — capture evidence of a
//! wedged host UI thread before anything (a person, usually) kills it.
//!
//! On 2026-08-14 the host's UI thread stopped pumping for ~16 minutes with a
//! window open; it was killed by hand and nothing had captured a stack, so the
//! deadlock's cause is still unknown. A deadlock raises no exception, so the
//! crash handler path can't see it — the dump has to be taken EXTERNALLY by
//! another process (what `procdump -h` does), here the launcher, which already
//! supervises the host and probes its UI thread (`ui_liveness`).
//!
//! Detection + dump only. Automatically killing and respawning a wedged host
//! (spec §1's last step) is a separate decision and not done here.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Dump once the UI thread has missed this many consecutive liveness probes.
/// The probe runs every 60 s (`supervisor/windows.rs`), so this is a UI thread
/// silent for at least ~1–2 minutes. Two, not one: a laptop sleep can cost at
/// most one miss (the first probe after resume is answered).
pub const HOST_HANG_DUMP_MISSES: u32 = 2;

/// Keep at most this many hang dumps; older ones are deleted.
pub const MAX_DUMPS_KEPT: usize = 3;

/// A dump older than this is deleted whenever a dump is written, even when fewer than the newest
/// few are kept: a dump holds thread stacks, which can hold secrets that were in flight, so it is
/// not kept for long. Age is read from the zero-padded seconds in the file's name.
pub const DUMP_MAX_AGE_SECS: u64 = 7 * 24 * 60 * 60;

/// How long a dump waits for another dump of this launcher to finish before it gives up. Under
/// `srv_liveness::WEDGE_DUMP_BUDGET`, so a wedged srv is still killed on time.
pub const DUMP_LOCK_WAIT: Duration = Duration::from_secs(3);

/// Held while a minidump is written. `MiniDumpWriteDump` is documented as unsafe to call from two
/// threads of one process at once, and a host hang dump and a srv wedge dump can be asked for at the
/// same time, so every writer in this module takes this first.
static DUMP_WRITER: Mutex<()> = Mutex::new(());

/// Run `write` once `lock` is free, waiting at most `wait` for it. A dump that cannot get the lock in
/// time is not written (`Err`): the caller carries on, and whoever holds it is writing a dump already.
/// A lock a panicked writer left poisoned is taken all the same: it guards no data.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn with_writer_lock<T>(lock: &Mutex<()>, wait: Duration, write: impl FnOnce() -> T) -> Result<T, String> {
    let deadline = Instant::now() + wait;
    loop {
        match lock.try_lock() {
            Ok(_guard) => return Ok(write()),
            Err(std::sync::TryLockError::Poisoned(p)) => {
                let _guard = p.into_inner();
                return Ok(write());
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return Err(format!("another minidump was still being written after {}s", wait.as_secs_f32()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// One dump per hang episode. Feed it `ui_liveness::consecutive_misses()`
/// after each probe tick; a reply resets the misses to 0, which re-arms it.
#[derive(Default)]
pub struct HangDumpLatch {
    dumped_this_episode: bool,
}

impl HangDumpLatch {
    /// True exactly once per episode, when the misses first reach the threshold.
    pub fn observe(&mut self, consecutive_misses: u32) -> bool {
        if consecutive_misses == 0 {
            self.dumped_this_episode = false;
            return false;
        }
        if consecutive_misses >= HOST_HANG_DUMP_MISSES && !self.dumped_this_episode {
            self.dumped_this_episode = true;
            return true;
        }
        false
    }
}

/// `%LOCALAPPDATA%\CrashDumps\agentmux-host-hang\<instance_key>` — kept
/// apart from crash dumps (a hang dump and a crash dump mean different things
/// to triage), and one folder per instance (`instance_key` = the launcher's
/// data-dir hash) so pruning never deletes another running instance's
/// evidence (ReAgent P2 on #3913).
pub fn dump_dir(instance_key: &str) -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    dump_dir_under(Path::new(&base), instance_key)
}

/// `dump_dir` with an explicit base. `None` for a key that isn't a single
/// plain path component — it is joined onto a path.
pub fn dump_dir_under(base: &Path, instance_key: &str) -> Option<PathBuf> {
    plain_component(instance_key).then(|| base.join("CrashDumps").join("agentmux-host-hang").join(instance_key))
}

/// Sortable by name: zero-padded timestamp first.
pub fn dump_file_name(unix_secs: u64, pid: u32) -> String {
    dump_file_name_with(HOST_FILE_PREFIX, unix_secs, pid)
}

/// File-name prefix of the host's hang dumps.
const HOST_FILE_PREFIX: &str = "agentmux-host-hang-";

/// `<prefix><zero-padded seconds>-pid<pid>.dmp`; the prefix ends with `-`.
fn dump_file_name_with(prefix: &str, unix_secs: u64, pid: u32) -> String {
    format!("{prefix}{unix_secs:012}-pid{pid}.dmp")
}

/// Srv wedge dumps kept per instance.
pub const SRV_WEDGE_DUMPS_KEPT: usize = 3;

/// `%LOCALAPPDATA%\CrashDumps\agentmux-srv-wedge\<instance_key>`: where a wedged srv's dump goes. It is
/// the user's own profile folder, which Windows scopes to that user (and the system and administrators),
/// so another account on the machine cannot read it; a machine-wide folder such as `C:\CrashDumps` is
/// open to every local user, and a dump holds thread stacks that can hold secrets. One folder per
/// instance, as for the host's hang dumps. `None` when there is no `LOCALAPPDATA` or the key is not a
/// single plain path component.
pub fn srv_wedge_dir(instance_key: &str) -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    srv_wedge_dir_under(Path::new(&base), instance_key)
}

/// [`srv_wedge_dir`] with an explicit base.
pub fn srv_wedge_dir_under(base: &Path, instance_key: &str) -> Option<PathBuf> {
    plain_component(instance_key).then(|| base.join("CrashDumps").join("agentmux-srv-wedge").join(instance_key))
}

/// A key that is one plain path component: it is joined onto a path and put in a file name.
fn plain_component(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// File-name prefix of one instance's srv wedge dumps (`agentmuxsrv-wedge-<instance_key>-`), so
/// pruning one instance's dumps never deletes another running instance's. `None` for a key that is
/// not a single plain path component.
pub fn srv_wedge_prefix(instance_key: &str) -> Option<String> {
    plain_component(instance_key).then(|| format!("agentmuxsrv-wedge-{instance_key}-"))
}

/// Delete the dumps with `prefix` in `dir` that are not among the newest `keep` or are older than
/// [`DUMP_MAX_AGE_SECS`]. Best-effort.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn prune_old_dumps_with(dir: &Path, prefix: &str, keep: usize) {
    prune_old_dumps_at(dir, prefix, keep, agentmux_common::time::now_secs_u64());
}

/// The seconds a dump's name carries: `<prefix><zero-padded seconds>-pid<pid>.dmp`.
fn dump_secs(name: &str, prefix: &str) -> Option<u64> {
    name.strip_prefix(prefix)?.split('-').next()?.parse().ok()
}

/// [`prune_old_dumps_with`] at a given time. A file with this prefix whose name carries no readable
/// time is counted for the newest `keep` and never deleted for its age.
fn prune_old_dumps_at(dir: &Path, prefix: &str, keep: usize, now_secs: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut dumps: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix) && n.ends_with(".dmp"))
        })
        .collect();
    dumps.sort();
    let excess = dumps.len().saturating_sub(keep);
    for (i, old) in dumps.into_iter().enumerate() {
        let too_many = i < excess;
        let too_old = old
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| dump_secs(n, prefix))
            .is_some_and(|t| now_secs.saturating_sub(t) > DUMP_MAX_AGE_SECS);
        if too_many || too_old {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// A copy of a process handle with the same rights, for a dump written off the supervisor's
/// thread while the original stays with its `Child`. Close it with [`close_copy`].
#[cfg(target_os = "windows")]
pub fn copy_handle(raw: std::os::windows::io::RawHandle) -> Option<usize> {
    use windows_sys::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut out: HANDLE = std::ptr::null_mut();
    // SAFETY: duplicates a handle this process owns into this process.
    let ok = unsafe { DuplicateHandle(GetCurrentProcess(), raw as HANDLE, GetCurrentProcess(), &mut out, 0, 0, DUPLICATE_SAME_ACCESS) };
    (ok != 0 && !out.is_null()).then_some(out as usize)
}

#[cfg(target_os = "windows")]
pub fn close_copy(handle: usize) {
    // SAFETY: `handle` came from [`copy_handle`] and is closed once.
    unsafe { windows_sys::Win32::Foundation::CloseHandle(handle as windows_sys::Win32::Foundation::HANDLE) };
}

/// What a snapshot of the host keeps for the dump: its memory (cloned), handles with their names,
/// threads and their registers.
#[cfg(target_os = "windows")]
const SNAPSHOT_CAPTURE: u32 = 0x1 | 0x4 | 0x8 | 0x10 | 0x20 | 0x80 | 0x100;

#[cfg(all(target_os = "windows", target_arch = "aarch64"))]
const THREAD_CONTEXT_ALL: u32 = windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_ALL_ARM64;
#[cfg(all(target_os = "windows", not(target_arch = "aarch64")))]
const THREAD_CONTEXT_ALL: u32 = windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_ALL_AMD64;

/// Tells the dump writer its process handle is a snapshot (callback type `IsProcessSnapshotCallback`
/// answers `S_FALSE`).
#[cfg(target_os = "windows")]
unsafe extern "system" fn snapshot_callback(
    _param: *mut core::ffi::c_void,
    input: *const windows_sys::Win32::System::Diagnostics::Debug::MINIDUMP_CALLBACK_INPUT,
    output: *mut windows_sys::Win32::System::Diagnostics::Debug::MINIDUMP_CALLBACK_OUTPUT,
) -> windows_sys::Win32::Foundation::BOOL {
    use windows_sys::Win32::System::Diagnostics::Debug::IsProcessSnapshotCallback;
    // SAFETY: the dump writer passes valid pointers to packed structs; read and write unaligned.
    unsafe {
        let kind = std::ptr::addr_of!((*input).CallbackType).read_unaligned();
        if kind == IsProcessSnapshotCallback as u32 {
            std::ptr::addr_of_mut!((*output).Anonymous.Status).write_unaligned(windows_sys::Win32::Foundation::S_FALSE);
        }
    }
    1
}

/// Write a minidump of process `pid` into `dir` from OUTSIDE the process —
/// works while every thread of the target is blocked. Thread stacks + thread
/// info + handles (for lock/wait analysis) + module lists; not full memory,
/// which keeps it to a few MB and limits what user data it can contain.
///
/// `handle` is a handle to the process with the rights a dump needs (the one `CreateProcess`
/// returned, or a copy of it): the host refuses other processes of the user those rights once it
/// has hardened itself, so the launcher must not open it by pid. The caller keeps ownership of
/// the handle. With `None` the process is opened by pid.
#[cfg(target_os = "windows")]
pub fn write_hang_dump(pid: u32, handle: Option<usize>, dir: &Path) -> Result<PathBuf, String> {
    write_process_dump(pid, handle, dir, HOST_FILE_PREFIX, MAX_DUMPS_KEPT)
}

/// A wedged srv's dump, the same kind as [`write_hang_dump`], named with `prefix`
/// (from [`srv_wedge_prefix`]) and keeping the newest [`SRV_WEDGE_DUMPS_KEPT`].
#[cfg(target_os = "windows")]
pub fn write_srv_wedge_dump(pid: u32, handle: Option<usize>, dir: &Path, prefix: &str) -> Result<PathBuf, String> {
    write_process_dump(pid, handle, dir, prefix, SRV_WEDGE_DUMPS_KEPT)
}

/// One dump at a time in this process: the second waits for the first, for at most [`DUMP_LOCK_WAIT`].
#[cfg(target_os = "windows")]
fn write_process_dump(pid: u32, handle: Option<usize>, dir: &Path, prefix: &str, keep: usize) -> Result<PathBuf, String> {
    with_writer_lock(&DUMP_WRITER, DUMP_LOCK_WAIT, || write_process_dump_locked(pid, handle, dir, prefix, keep))?
}

#[cfg(target_os = "windows")]
fn write_process_dump_locked(pid: u32, handle: Option<usize>, dir: &Path, prefix: &str, keep: usize) -> Result<PathBuf, String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::Debug::{
        MiniDumpWithHandleData, MiniDumpWithThreadInfo, MiniDumpWithUnloadedModules,
        MiniDumpWriteDump, MINIDUMP_CALLBACK_INFORMATION,
    };
    use windows_sys::Win32::System::Diagnostics::ProcessSnapshotting::{PssCaptureSnapshot, PssFreeSnapshot};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
    };

    // Owner-only where the platform has modes (nothing to do on Windows, whose per-user folder is scoped
    // by the profile's access list); the folder itself is made next.
    agentmux_common::data_paths::ensure_owner_only_dir(dir).map_err(|e| format!("make {} private: {e}", dir.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let secs = agentmux_common::time::now_secs_u64();
    let path = dir.join(dump_file_name_with(prefix, secs, pid));
    let file = std::fs::File::create(&path).map_err(|e| format!("create {}: {e}", path.display()))?;

    // SAFETY: OpenProcess/MiniDumpWriteDump/CloseHandle with a handle we own
    // and close on every path; the file handle stays valid for the call
    // because `file` outlives it.
    let ok = unsafe {
        // DUP_HANDLE: MiniDumpWithHandleData silently omits the handle
        // stream without it — and handles are how a deadlock dump shows
        // which mutex/event each thread is waiting on.
        let process = match handle {
            Some(h) => h as windows_sys::Win32::Foundation::HANDLE,
            None => OpenProcess(
                PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_DUP_HANDLE,
                0,
                pid,
            ),
        };
        if process.is_null() {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(format!("OpenProcess({pid}) failed: {}", std::io::Error::last_os_error()));
        }
        let dump_type = MiniDumpWithThreadInfo | MiniDumpWithHandleData | MiniDumpWithUnloadedModules;
        // The dump writer reads the process through its own handle to it, which a hardened process
        // refuses; a snapshot taken through the handle we hold is a copy of the process in our own
        // hands, and that it can dump.
        let mut snapshot: windows_sys::Win32::System::Diagnostics::ProcessSnapshotting::HPSS = std::ptr::null_mut();
        let from_snapshot = handle.is_some()
            && PssCaptureSnapshot(process, SNAPSHOT_CAPTURE, THREAD_CONTEXT_ALL, &mut snapshot) == 0
            && !snapshot.is_null();
        let callbacks = MINIDUMP_CALLBACK_INFORMATION {
            CallbackRoutine: Some(snapshot_callback),
            CallbackParam: std::ptr::null_mut(),
        };
        let ok = MiniDumpWriteDump(
            if from_snapshot { snapshot as _ } else { process },
            pid,
            file.as_raw_handle() as _,
            dump_type,
            std::ptr::null(),
            std::ptr::null(),
            if from_snapshot { &callbacks } else { std::ptr::null() },
        );
        let err = std::io::Error::last_os_error();
        if from_snapshot {
            PssFreeSnapshot(GetCurrentProcess(), snapshot);
        }
        if handle.is_none() {
            CloseHandle(process);
        }
        if ok == 0 {
            Err(err)
        } else {
            Ok(())
        }
    };
    drop(file);
    match ok {
        Ok(()) => {
            prune_old_dumps_with(dir, prefix, keep);
            Ok(path)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            Err(format!("MiniDumpWriteDump({pid}) failed: {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latch_fires_once_per_episode_at_the_threshold() {
        let mut l = HangDumpLatch::default();
        assert!(!l.observe(1), "one miss (e.g. a sleep/resume) is not a hang");
        assert!(l.observe(2), "second consecutive miss → dump");
        assert!(!l.observe(3), "still the same episode — no second dump");
        assert!(!l.observe(9));
    }

    #[test]
    fn latch_rearms_after_the_ui_thread_answers() {
        let mut l = HangDumpLatch::default();
        assert!(l.observe(2));
        assert!(!l.observe(0), "a reply resets misses to 0");
        assert!(!l.observe(1));
        assert!(l.observe(2), "a new hang gets its own dump");
    }

    #[test]
    fn each_instance_gets_its_own_dump_folder() {
        let base = Path::new("base");
        let a = dump_dir_under(base, "0123456789abcdef").unwrap();
        let b = dump_dir_under(base, "fedcba9876543210").unwrap();
        assert_ne!(a, b, "pruning in one must not touch the other");
        assert_eq!(
            a,
            base.join("CrashDumps").join("agentmux-host-hang").join("0123456789abcdef")
        );
    }

    #[test]
    fn a_key_that_is_not_a_plain_component_is_rejected() {
        let base = Path::new("base");
        assert!(dump_dir_under(base, "").is_none());
        assert!(dump_dir_under(base, "..").is_none());
        assert!(dump_dir_under(base, "a/b").is_none());
        assert!(dump_dir_under(base, "a\\b").is_none());
    }

    #[test]
    fn file_names_sort_chronologically() {
        let a = dump_file_name(999, 42);
        let b = dump_file_name(1_000, 7);
        assert!(a < b, "{a} should sort before {b}");
        assert!(a.starts_with("agentmux-host-hang-") && a.ends_with(".dmp"));
    }

    #[test]
    fn prune_keeps_only_the_newest_dumps_and_ignores_other_files() {
        let dir = std::env::temp_dir().join(format!("amux-hang-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for t in 1..=7u64 {
            std::fs::write(dir.join(dump_file_name(t, 1)), b"x").unwrap();
        }
        std::fs::write(dir.join("notes.txt"), b"keep me").unwrap();

        prune_old_dumps_at(&dir, HOST_FILE_PREFIX, 3, 10);

        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            vec![dump_file_name(5, 1), dump_file_name(6, 1), dump_file_name(7, 1), "notes.txt".into()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn srv_wedge_pruning_keeps_three_per_instance_and_leaves_other_files_alone() {
        assert!(srv_wedge_prefix("..").is_none() && srv_wedge_prefix("").is_none());
        let (a, b) = (srv_wedge_prefix("aaaa").unwrap(), srv_wedge_prefix("bbbb").unwrap());
        let dir = std::env::temp_dir().join(format!("amux-srv-wedge-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for t in 1..=5u64 {
            std::fs::write(dir.join(dump_file_name_with(&a, t, 1)), b"x").unwrap();
        }
        std::fs::write(dir.join(dump_file_name_with(&b, 1, 2)), b"x").unwrap();
        std::fs::write(dir.join("agentmuxsrv-1-2.dmp"), b"crash monitor dump").unwrap();
        std::fs::write(dir.join("monitor.sock"), b"s").unwrap();

        prune_old_dumps_at(&dir, &a, SRV_WEDGE_DUMPS_KEPT, 10);

        let mut left: Vec<String> =
            std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        let mut want = vec![
            dump_file_name_with(&a, 3, 1),
            dump_file_name_with(&a, 4, 1),
            dump_file_name_with(&a, 5, 1),
            dump_file_name_with(&b, 1, 2),
            "agentmuxsrv-1-2.dmp".into(),
            "monitor.sock".into(),
        ];
        want.sort();
        assert_eq!(left, want);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn at_most_three_hang_dumps_are_kept() {
        assert_eq!(MAX_DUMPS_KEPT, 3);
        assert_eq!(SRV_WEDGE_DUMPS_KEPT, 3);
    }

    #[test]
    fn a_dump_older_than_a_week_is_deleted_even_when_fewer_than_the_newest_few_are_there() {
        let dir = std::env::temp_dir().join(format!("amux-dump-age-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let now = 10 * DUMP_MAX_AGE_SECS;
        let old = dump_file_name(now - DUMP_MAX_AGE_SECS - 1, 1);
        let edge = dump_file_name(now - DUMP_MAX_AGE_SECS, 2);
        let fresh = dump_file_name(now - 60, 3);
        for n in [&old, &edge, &fresh] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        std::fs::write(dir.join("notes.txt"), b"keep me").unwrap();
        // A file with the prefix whose name has no time in it is not aged out.
        std::fs::write(dir.join("agentmux-host-hang-unreadable.dmp"), b"x").unwrap();

        prune_old_dumps_at(&dir, HOST_FILE_PREFIX, 3, now);

        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        let mut want = vec![edge, fresh, "agentmux-host-hang-unreadable.dmp".into(), "notes.txt".into()];
        want.sort();
        assert_eq!(left, want, "only the dump past its week is gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_srv_wedge_dump_goes_to_the_users_own_folder_one_per_instance() {
        let base = Path::new("base");
        let a = srv_wedge_dir_under(base, "0123456789abcdef").unwrap();
        let b = srv_wedge_dir_under(base, "fedcba9876543210").unwrap();
        assert_ne!(a, b, "pruning in one must not touch the other");
        assert_eq!(a, base.join("CrashDumps").join("agentmux-srv-wedge").join("0123456789abcdef"));
        assert!(srv_wedge_dir_under(base, "").is_none());
        assert!(srv_wedge_dir_under(base, "..").is_none());
        assert!(srv_wedge_dir_under(base, "a/b").is_none());
        assert!(srv_wedge_dir_under(base, "a\\b").is_none());
        // Never the machine-wide folder the crash monitor uses.
        assert!(!a.starts_with(r"C:\CrashDumps"));
    }

    #[test]
    fn the_srv_wedge_dump_folder_follows_the_user_profile_variable() {
        // Under the user's own LOCALAPPDATA when it is set (every Windows user session sets it).
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            let dir = srv_wedge_dir("abc123").unwrap();
            assert!(dir.starts_with(Path::new(&base)), "{}", dir.display());
        }
    }

    #[test]
    fn two_dump_writers_started_together_never_overlap() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let lock = Mutex::new(());
        let inside = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        let wrote = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    with_writer_lock(&lock, Duration::from_secs(10), || {
                        let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                        most.fetch_max(now, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(60));
                        inside.fetch_sub(1, Ordering::SeqCst);
                        wrote.fetch_add(1, Ordering::SeqCst);
                    })
                    .unwrap();
                });
            }
        });
        assert_eq!(wrote.load(Ordering::SeqCst), 4, "every writer got its turn");
        assert_eq!(most.load(Ordering::SeqCst), 1, "never two inside at once");
    }

    #[test]
    fn a_writer_that_cannot_get_the_lock_in_time_gives_up_and_the_holder_is_not_disturbed() {
        let lock = Mutex::new(());
        let held = lock.lock().unwrap();
        let started = Instant::now();
        let r = with_writer_lock(&lock, Duration::from_millis(100), || panic!("must not write while another writes"));
        assert!(r.unwrap_err().contains("another minidump"), "says why");
        assert!(started.elapsed() < Duration::from_secs(5), "it waited about its limit, not forever");
        drop(held);
        assert_eq!(with_writer_lock(&lock, Duration::from_millis(100), || 7).unwrap(), 7, "free again once released");
    }

    #[test]
    fn a_lock_a_panicked_writer_left_poisoned_still_lets_the_next_dump_through() {
        let lock = Mutex::new(());
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _g = lock.lock().unwrap();
            panic!("a writer died holding the lock");
        }));
        assert!(lock.is_poisoned());
        assert_eq!(with_writer_lock(&lock, Duration::from_millis(100), || 1).unwrap(), 1);
    }

    /// The test binary itself as a child that has finished starting and then blocks on its stdin: the dump
    /// of a process still loading (a `cmd` that has just been created) is cut short, and a killed `cmd`
    /// leaves its `ping` running with the test's pipes. Returns the child, the line it printed that starts
    /// with `ready`, and its output, which the caller keeps open until the child has ended.
    #[cfg(target_os = "windows")]
    fn spawn_helper(test: &str, ready: &str) -> (std::process::Child, String, impl Iterator<Item = std::io::Result<String>>) {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--ignored", "--nocapture"])
            .env("AGENTMUX_HD_CHILD", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let line = lines.by_ref().map(|l| l.unwrap()).find(|l| l.starts_with(ready));
        (child, line.unwrap_or_default(), lines)
    }

    /// Real MiniDumpWriteDump against a live child process that is up and waiting.
    #[cfg(target_os = "windows")]
    #[test]
    fn writes_a_readable_dump_of_another_process() {
        let (mut child, ready, _output) = spawn_helper("host_hang_dump::tests::waiting_hang_child", "WAITING");
        assert_eq!(ready, "WAITING", "the child came up");
        let dir = std::env::temp_dir().join(format!("amux-hang-dump-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let result = write_hang_dump(child.id(), None, &dir);
        drop(child.stdin.take());
        let _ = child.wait();

        let path = result.expect("dump written");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..4], b"MDMP", "minidump signature");
        // Stream directory: header u32 NumberOfStreams @8, u32 StreamDirectoryRva @12;
        // each entry is (u32 StreamType, u32 DataSize, u32 Rva).
        let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
        let (n, stream_dir) = (u32_at(8) as usize, u32_at(12) as usize);
        let types: Vec<u32> = (0..n).map(|i| u32_at(stream_dir + 12 * i)).collect();
        const THREAD_LIST: u32 = 3;
        const HANDLE_DATA: u32 = 12;
        assert!(types.contains(&THREAD_LIST), "thread stacks: {types:?}");
        assert!(types.contains(&HANDLE_DATA), "handle data: {types:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Runs only as the child of the previous test: says it is up and waits for its stdin to close.
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "runs as the child of writes_a_readable_dump_of_another_process"]
    fn waiting_hang_child() {
        use std::io::{Read, Write};
        if std::env::var_os("AGENTMUX_HD_CHILD").is_none() {
            return;
        }
        println!("WAITING");
        std::io::stdout().flush().unwrap();
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
    }

    /// Runs only as the child of the next test: hardens itself and waits for its stdin to close.
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "runs as the child of dumps_a_hardened_process_through_the_handle_its_creator_holds"]
    fn hardened_hang_child() {
        use std::io::{Read, Write};
        if std::env::var_os("AGENTMUX_HD_CHILD").is_none() {
            return;
        }
        println!("HARDENED {}", agentmux_common::process_hardening::apply());
        std::io::stdout().flush().unwrap();
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
    }

    /// The host hardens itself, so the launcher cannot open it by pid for a dump; it uses a copy of
    /// the handle `CreateProcess` gave it.
    #[cfg(target_os = "windows")]
    #[test]
    fn dumps_a_hardened_process_through_the_handle_its_creator_holds() {
        use std::os::windows::io::AsRawHandle;
        if agentmux_common::debug_privilege::refusal_cannot_be_observed("dumps_a_hardened_process_through_the_handle_its_creator_holds") {
            return;
        }
        let (mut child, hardened, _output) = spawn_helper("host_hang_dump::tests::hardened_hang_child", "HARDENED ");
        assert_eq!(hardened, "HARDENED true");
        let dir = std::env::temp_dir().join(format!("amux-hang-dump-hardened-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let by_pid = write_hang_dump(child.id(), None, &dir);
        assert!(by_pid.is_err(), "opening a hardened process by pid is refused: {by_pid:?}");

        let copy = copy_handle(child.as_raw_handle()).expect("a copy of the creation handle");
        let by_handle = write_hang_dump(child.id(), Some(copy), &dir);
        close_copy(copy);
        drop(child.stdin.take());
        let _ = child.wait();

        let path = by_handle.unwrap_or_else(|e| panic!("dump written through the held handle: {e}"));
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..4], b"MDMP", "minidump signature");
        // Same streams as the dump taken by pid: thread stacks and the handle table survive the snapshot.
        let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
        let (n, stream_dir) = (u32_at(8) as usize, u32_at(12) as usize);
        let types: Vec<u32> = (0..n).map(|i| u32_at(stream_dir + 12 * i)).collect();
        assert!(types.contains(&3), "thread stacks: {types:?}");
        assert!(types.contains(&12), "handle data: {types:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
