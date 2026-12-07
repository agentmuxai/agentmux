// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A graphics setup that crashes the window process should cost one bad start, not every start.
//!
//! The launcher already restarts a window process that crashes the same way twice without graphics
//! acceleration (`--disable-gpu`). On a setup where the GPU process cannot allocate its scanout buffers (a
//! virtual GPU such as vmwgfx under Wayland) that happened on EVERY start: two crashes, then the window.
//! Two changes here:
//!
//! - **Early:** the Chromium log says why the GPU process failed (`Cannot create bo ...`, "GPU process isn't
//!   usable"). A crash with one of those lines written since this window process was started goes straight to
//!   the no-acceleration restart, without spending the first crash on a second identical start.
//! - **Remembered:** a no-acceleration window process that stays up [`PROVEN_AFTER`] shows that turning the GPU
//!   off fixed it, so that is written down for this graphics setup and the next starts go straight to it. The
//!   record is keyed on what can change the answer (AgentMux version, kernel, the DRM driver, the Mesa
//!   libraries) and expires, so an update of any of them tries the GPU once more. `AGENTMUX_GPU_RETRY=1`
//!   ignores the record for one start.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// How long a no-acceleration window process must stay up before the setup is written down.
pub const PROVEN_AFTER: Duration = Duration::from_secs(30);

/// A record older than this is ignored: drivers get fixed without any file we can see changing.
const RECORD_TTL_MS: u64 = 14 * 24 * 60 * 60 * 1000;

const FILE_NAME: &str = "gpu-safe-mode.json";

/// The most of the Chromium log read when looking for the GPU failure.
const LOG_READ_CAP: u64 = 512 * 1024;

/// Lines Chromium writes when the GPU process cannot work on this setup. Not "Failed to create ... Vulkan": that
/// one is written on every start of a healthy setup too.
const GPU_FAILURE_LINES: &[&str] = &[
    "Cannot create bo with format",
    "GPU process isn't usable",
    "GPU process exited unexpectedly",
    "Exiting GPU process due to errors during initialization",
];

/// What is written down: the graphics setup the window process could not run on with acceleration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub key: String,
    pub at_ms: u64,
}

/// Whether a record means "start without acceleration" for the setup `key` at `now_ms`.
pub fn applies(record: Option<&Record>, key: &str, now_ms: u64, retry: bool) -> bool {
    !retry && record.is_some_and(|r| r.key == key && now_ms.saturating_sub(r.at_ms) < RECORD_TTL_MS)
}

/// The setup's key from the facts that can change whether the GPU works: stable across starts, different when
/// any part differs.
pub fn key_of(parts: &[String]) -> String {
    format!("{:016x}", crate::hash::fnv1a_64(parts.join("\u{1f}").as_bytes()))
}

/// Whether Chromium's log text says the GPU process failed.
pub fn gpu_failure_in(text: &str) -> bool {
    GPU_FAILURE_LINES.iter().any(|l| text.contains(l))
}

/// The part of the file from `offset` on, at most [`LOG_READ_CAP`] bytes, as text.
fn read_from(path: &Path, offset: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else { return String::new() };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let start = offset.min(len).max(len.saturating_sub(LOG_READ_CAP));
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_ok() {
        let _ = file.take(LOG_READ_CAP).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn load(config_dir: &Path) -> Option<Record> {
    serde_json::from_slice(&std::fs::read(config_dir.join(FILE_NAME)).ok()?).ok()
}

fn store(config_dir: &Path, record: &Record) {
    let _ = std::fs::create_dir_all(config_dir);
    if let Ok(bytes) = serde_json::to_vec(record) {
        let _ = std::fs::write(config_dir.join(FILE_NAME), bytes);
    }
}

/// Where the window process's Chromium logs are (the GPU process writes `chrome_debug.log` in the cache folder,
/// the window process `cef-debug.log` in the logs folder), and where in each the current window process began.
static LOG_PATHS: OnceLock<[PathBuf; 2]> = OnceLock::new();
static LOG_MARKS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static CONFIG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Tell this module where the files are. Called once, before the first window process is started.
fn init(cef_cache_dir: &Path, logs_dir: &Path, config_dir: &Path) {
    let _ = LOG_PATHS.set([cef_cache_dir.join("chrome_debug.log"), logs_dir.join("cef-debug.log")]);
    let _ = CONFIG_DIR.set(config_dir.to_path_buf());
}

/// A window process is about to be started: what Chromium writes from now on is its.
pub fn note_host_spawn() {
    for (path, mark) in LOG_PATHS.get().into_iter().flatten().zip(&LOG_MARKS) {
        mark.store(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0), Ordering::Relaxed);
    }
}

/// The window process that just crashed left a GPU failure in the Chromium log.
pub fn gpu_failed_since_spawn() -> bool {
    LOG_PATHS.get().into_iter().flatten().zip(&LOG_MARKS).any(|(path, mark)| gpu_failure_in(&read_from(path, mark.load(Ordering::Relaxed))))
}

/// Whether the first window process should start without acceleration: this setup was written down.
pub fn start_degraded(cef_cache_dir: &Path, logs_dir: &Path, config_dir: &Path) -> bool {
    if !cfg!(target_os = "linux") {
        return false; // the log watch and the record are Linux only: nothing is initialised elsewhere
    }
    init(cef_cache_dir, logs_dir, config_dir);
    let (Some(dir), Some(key)) = (CONFIG_DIR.get(), setup_key()) else { return false };
    let retry = std::env::var("AGENTMUX_GPU_RETRY").is_ok_and(|v| !v.is_empty() && v != "0");
    let remembered = applies(load(dir).as_ref(), &key, agentmux_common::time::now_ms_u64(), retry);
    if remembered {
        crate::log("gpu: starting without graphics acceleration: this computer's graphics setup crashed the window with it before (AGENTMUX_GPU_RETRY=1 tries it once)");
    }
    remembered
}

/// A window process `pid` was relaunched after a crash; when that relaunch is `degraded` (without acceleration)
/// and the process is still up after [`PROVEN_AFTER`], write the setup down. Needs a running Tokio runtime.
pub fn remember_if_it_stays_up(degraded: bool, pid: Option<u32>) {
    let (true, Some(pid), Some(dir)) = (degraded, pid, CONFIG_DIR.get()) else { return };
    let dir = dir.clone();
    tokio::spawn(async move {
        tokio::time::sleep(PROVEN_AFTER).await;
        // SAFETY: signal 0 only asks whether the process exists.
        if unsafe { libc::kill(pid as libc::pid_t, 0) } != 0 {
            return;
        }
        if let Some(key) = setup_key() {
            store(&dir, &Record { key, at_ms: agentmux_common::time::now_ms_u64() });
            crate::log("gpu: the window ran 30 s without graphics acceleration after crashing with it; later starts begin without it until this computer's graphics setup or AgentMux changes (AGENTMUX_GPU_RETRY=1 tries it once)");
        }
    });
}

/// One entry per render node: the driver and the PCI vendor and device ids, sorted. The driver alone stays the same when a
/// GPU is swapped for another model on the same driver, which would keep an old safe-mode record alive on the new card.
#[cfg(target_os = "linux")]
fn drm_identities(drm_dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(drm_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("renderD"))
        .filter_map(|e| {
            let device = e.path().join("device");
            let driver = std::fs::read_link(device.join("driver")).ok()?.file_name()?.to_string_lossy().into_owned();
            let id = |name: &str| std::fs::read_to_string(device.join(name)).unwrap_or_default().trim().to_string();
            Some(format!("{driver}:{}:{}", id("vendor"), id("device")))
        })
        .collect();
    found.sort();
    found
}

/// What can change whether the GPU works on this computer, as one key. `None` where this is not tracked.
#[cfg(target_os = "linux")]
pub fn setup_key() -> Option<String> {
    let mut parts = vec![env!("CARGO_PKG_VERSION").to_string()];
    parts.push(std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default().trim().to_string());
    parts.extend(drm_identities(Path::new("/sys/class/drm")));
    for dir in ["/usr/lib64", "/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu", "/usr/lib", "/lib64", "/lib/x86_64-linux-gnu"] {
        for lib in ["libgbm.so.1", "libEGL_mesa.so.0", "libEGL.so.1"] {
            let Ok(real) = std::fs::canonicalize(Path::new(dir).join(lib)) else { continue };
            let Ok(meta) = std::fs::metadata(&real) else { continue };
            // Name and size, not age: age moves with the clock. Mesa puts its version in `libgallium-<version>.so`.
            parts.push(format!("{}:{}", real.display(), meta.len()));
        }
        if let Ok(entries) = std::fs::read_dir(dir) {
            let mut gallium: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("libgallium-")).collect();
            gallium.sort();
            parts.extend(gallium);
        }
    }
    Some(key_of(&parts))
}

#[cfg(not(target_os = "linux"))]
pub fn setup_key() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(key: &str, at_ms: u64) -> Record {
        Record { key: key.to_string(), at_ms }
    }

    #[test]
    fn a_record_applies_to_the_same_setup_until_it_expires_and_never_when_a_retry_is_asked() {
        let day = 24 * 60 * 60 * 1000;
        let r = record("abc", 1_000);
        assert!(applies(Some(&r), "abc", 1_000 + day, false));
        assert!(!applies(Some(&r), "abc", 1_000 + 15 * day, false), "expired");
        assert!(!applies(Some(&r), "xyz", 1_000 + day, false), "another setup");
        assert!(!applies(Some(&r), "abc", 1_000 + day, true), "retry asked");
        assert!(!applies(None, "abc", 1_000, false));
    }

    #[test]
    fn the_key_changes_with_any_part_and_not_between_calls() {
        let a = key_of(&["0.60.56".into(), "7.2.15".into(), "vmwgfx".into()]);
        assert_eq!(a, key_of(&["0.60.56".into(), "7.2.15".into(), "vmwgfx".into()]));
        assert_ne!(a, key_of(&["0.60.57".into(), "7.2.15".into(), "vmwgfx".into()]));
        assert_ne!(a, key_of(&["0.60.56".into(), "7.2.16".into(), "vmwgfx".into()]));
        assert_ne!(a, key_of(&["0.60.56".into(), "7.2.15".into()]));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_gpu_swapped_for_another_model_on_the_same_driver_changes_the_identity() {
        let identity = |device_id: &str| {
            let dir = tempfile::tempdir().unwrap();
            let device = dir.path().join("renderD128/device");
            std::fs::create_dir_all(&device).unwrap();
            std::os::unix::fs::symlink("../../../bus/pci/drivers/amdgpu", device.join("driver")).unwrap();
            std::fs::write(device.join("vendor"), "0x1002\n").unwrap();
            std::fs::write(device.join("device"), format!("{device_id}\n")).unwrap();
            std::fs::create_dir_all(dir.path().join("card0")).unwrap();
            drm_identities(dir.path())
        };
        assert_eq!(identity("0x73bf"), vec!["amdgpu:0x1002:0x73bf".to_string()], "card0 is not a render node");
        assert_eq!(identity("0x73bf"), identity("0x73bf"), "stable between calls");
        assert_ne!(key_of(&identity("0x73bf")), key_of(&identity("0x744c")));
    }

    #[test]
    fn only_the_gpu_failure_lines_count_not_the_vulkan_noise_every_start_writes() {
        assert!(gpu_failure_in("[1:1:1204/185557:ERROR:ui/ozone/platform/wayland/gpu/gbm_pixmap_wayland.cc:104] Cannot create bo with format=RGBA_8888"));
        assert!(gpu_failure_in("FATAL: GPU process isn't usable. Goodbye."));
        assert!(!gpu_failure_in("ERROR:gpu/vulkan/vulkan_instance.cc:213] vkCreateInstance() failed: -9\nERROR:media/gpu/vaapi/vaapi_wrapper.cc:1796] vaInitialize failed"));
    }

    #[test]
    fn only_what_was_written_after_the_offset_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chrome_debug.log");
        std::fs::write(&path, "old: Cannot create bo with format\n").unwrap();
        let mark = std::fs::metadata(&path).unwrap().len();
        assert!(!gpu_failure_in(&read_from(&path, mark)), "an earlier run's line is not this one's");
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all_for_test(b"new line\n");
        assert!(!gpu_failure_in(&read_from(&path, mark)));
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all_for_test(b"Cannot create bo with format=RGBA_8888\n");
        assert!(gpu_failure_in(&read_from(&path, mark)));
        assert_eq!(read_from(&dir.path().join("missing"), 0), "");
    }

    #[test]
    fn a_record_is_written_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), None);
        store(&dir.path().join("config"), &record("k", 5));
        assert_eq!(load(&dir.path().join("config")), Some(record("k", 5)));
    }

    trait AppendForTest {
        fn write_all_for_test(&mut self, bytes: &[u8]);
    }
    impl AppendForTest for std::fs::File {
        fn write_all_for_test(&mut self, bytes: &[u8]) {
            use std::io::Write;
            self.write_all(bytes).unwrap();
        }
    }
}
