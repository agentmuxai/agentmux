// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Upgrade & restart" (`docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md`
//! §4.1, phases 3b, 3c and 3d): restart a Windows portable into the newer
//! release srv downloaded, verified and unpacked next to it, run the newer
//! release's installer on a `setup.exe` install, or replace a macOS
//! `AgentMux.app` from the release's `.dmg` (`upgrade_macos`;
//! `backend/update/download.rs`).
//!
//! srv asks with an `AGENTMUXSRV-UPGRADE` line on its stderr
//! (`agentmux_common::srv_stderr`); the reader in `srv_spawner` hands it here.
//! The supervisor then:
//! 1. checks what srv names again ([`staged`]): an AgentMux portable of
//!    exactly that version, newer than this one, beside a portable; or that
//!    version's installer, with the release's digest, in this version's own
//!    `updates/<v>/`, on a `setup.exe` install;
//! 2. goes ahead when srv marks the request confirmed (the restart was decided
//!    in the app: the user's own click or turn, or an approved request's in-app
//!    countdown with no veto); a request without the mark, from an older srv, is
//!    asked with a native dialog ([`confirm`]), which no page or agent tool in
//!    AgentMux can click;
//! 3. quits the host the way the tray's Quit does, which closes the windows and
//!    saves the session;
//! 4. after srv has stopped (so the new version copies complete data,
//!    `srv/src/migrations/carry_forward.rs`), starts the new launcher, or a
//!    hidden PowerShell that waits for this launcher to be gone, runs the
//!    installer silently and starts AgentMux again ([`relaunch`]), and exits.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use agentmux_common::srv_stderr::{UpgradeRequest, UpgradeTarget};
use tokio::sync::mpsc;

use crate::upgrade_script::installer_script;

/// A confirmed restart that hasn't happened within this long (the host
/// never quit) no longer restarts into the new version on a later quit.
pub const CONFIRMED_FOR: Duration = Duration::from_secs(5 * 60);

static REQUESTS: Mutex<Option<mpsc::UnboundedSender<UpgradeRequest>>> = Mutex::new(None);
/// A Yes counts only this long after its dialog opened (the dialog itself
/// can't time out). Shorter than srv's wait (`RESTART_GRACE`, 3 minutes in
/// `srv/src/backend/update/restart.rs`), so by the time the panel says the
/// restart didn't happen, no open dialog can still start one.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(150);

/// The latest request asked about: only its dialog's Yes counts.
static LATEST_ASK: AtomicU64 = AtomicU64::new(0);
/// The thread showing the open dialog, 0 when none (Windows).
static DIALOG_THREAD: AtomicU32 = AtomicU32::new(0);

const DIALOG_TITLE: &str = "Upgrade AgentMux";

/// The supervisor's end of srv's upgrade requests. One per process: it lasts
/// across srv respawns, since the reader of each new srv sends here too.
pub fn requests() -> mpsc::UnboundedReceiver<UpgradeRequest> {
    let (tx, rx) = mpsc::unbounded_channel();
    *REQUESTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    rx
}

/// From the srv stderr reader.
pub fn forward(req: UpgradeRequest) {
    if let Some(tx) = REQUESTS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = tx.send(req);
    }
}

/// `major.minor.patch`, or `None`.
fn version_core(v: &str) -> Option<(u64, u64, u64)> {
    let core = v.trim().trim_start_matches('v').split(['+', '-']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Whether `dir` holds Inno Setup's uninstaller (`unins000.exe`, …): a
/// `setup.exe` install.
pub(crate) fn has_uninstaller(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.filter_map(|e| e.ok()).any(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("unins") && name.ends_with(".exe")
        })
    })
}

/// A portable folder. `setup.exe` installs the same `runtime/`, marker and
/// all, so a folder with Inno Setup's uninstaller isn't one.
fn is_portable(folder: &Path) -> bool {
    folder.join("runtime").join("agentmux-portable.marker").is_file() && !has_uninstaller(folder)
}

/// What a confirmed upgrade restarts into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Staged {
    /// A portable's new folder: start its launcher.
    Launcher(PathBuf),
    /// A `setup.exe` install: run this installer, then start `own_dir`
    /// again. The installer keeps the install's own mode (all users or the
    /// current one): Inno Setup's default `UsePreviousPrivileges` reads it
    /// from the previous install, which the folder alone can't tell.
    /// `sha256` is the release's digest, checked again as it runs. `version`
    /// is the release, for the "Updating to <version>" window that is on
    /// screen while the installer runs ([`crate::updating_window`]).
    /// `record_dir` is where a failed hand-off leaves its record for the next start (`agentmux_common::desktop_upgrade`).
    Installer { installer: PathBuf, sha256: String, own_dir: PathBuf, version: String, record_dir: PathBuf },
    /// A macOS `.app`: replace it from the release's `.dmg` once this
    /// launcher has exited (`upgrade_macos`).
    MacDmg(crate::upgrade_macos::MacUpgrade),
    /// A Linux `.deb` or `.rpm` install: the password was asked for and the
    /// install helper is waiting for this launcher to quit
    /// ([`crate::upgrade_package`]). Nothing is started after this exits: the
    /// helper installs and its waiter starts AgentMux.
    #[cfg(target_os = "linux")]
    Package(crate::upgrade_package::PackageUpgrade),
}

impl std::fmt::Display for Staged {
    /// The path the user would recognise: the new launcher, or the installer.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Staged::Launcher(launcher) => write!(f, "{}", launcher.display()),
            Staged::Installer { installer, .. } => write!(f, "{}", installer.display()),
            Staged::MacDmg(up) => write!(f, "{}", up.dmg.display()),
            #[cfg(target_os = "linux")]
            Staged::Package(up) => write!(f, "{}", up.installer.display()),
        }
    }
}

/// 64 lowercase hex digits: all that is ever put in the script.
pub(crate) fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The file's SHA-256 in lowercase hex, or `None` if it can't be read.
pub(crate) fn file_sha256(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path).ok()?, &mut hasher).ok()?;
    Some(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// What to restart into, if `req` names a newer release than `own_version`
/// that fits this install (in `own_dir`, with its data in `data_dir` and its
/// channel in `channel_dir`): a portable of exactly that version beside a
/// portable (or, on Linux, where srv unpacked it, `upgrade_linux`), or that version's
/// installer in this version's own `updates/<v>/` on a `setup.exe` install.
pub fn staged(req: &UpgradeRequest, own_dir: &Path, data_dir: &Path, channel_dir: &Path, own_version: &str) -> Result<Staged, String> {
    match (version_core(&req.version), version_core(own_version)) {
        (Some(new), Some(own)) if new > own => {}
        _ => return Err(format!("{} isn't newer than {own_version}", req.version)),
    }
    match &req.target {
        // macOS: the release's `.dmg`, which replaces this `.app` (`upgrade_macos`).
        UpgradeTarget::Installer { installer, sha256 } if cfg!(target_os = "macos") => {
            crate::upgrade_macos::check_dmg(installer, sha256, &req.version, own_dir, data_dir, channel_dir).map(Staged::MacDmg)
        }
        // Linux `.deb`/`.rpm`: the package, installed by its helper (`upgrade_package`).
        UpgradeTarget::Installer { installer, sha256 } if cfg!(target_os = "linux") => {
            check_package(installer, sha256, &req.version, own_dir, data_dir)
        }
        UpgradeTarget::Launcher(launcher) if cfg!(target_os = "macos") => {
            Err(format!("{} isn't how a macOS install upgrades (it takes the release's .dmg)", launcher.display()))
        }
        // Linux: a portable's `agentmux.sh`, or an AppImage (`upgrade_linux`).
        UpgradeTarget::Launcher(launcher) if !cfg!(windows) => {
            let own_appimage = std::env::current_exe()
                .ok()
                .and_then(|exe| agentmux_common::runtime_mode::running_appimage(&exe));
            let own_root = crate::upgrade_linux::portable_root(own_dir);
            crate::upgrade_linux::check_target(launcher, &req.version, own_root.as_deref(), own_appimage.as_deref(), data_dir, channel_dir)?;
            Ok(Staged::Launcher(launcher.clone()))
        }
        UpgradeTarget::Launcher(launcher) => {
            let named_right = launcher.file_name().is_some_and(|n| n.eq_ignore_ascii_case("agentmux.exe"));
            if !launcher.is_absolute() || !named_right || !launcher.is_file() {
                return Err(format!("{} isn't an AgentMux launcher", launcher.display()));
            }
            let folder = launcher.parent().ok_or("the launcher has no folder")?;
            if !is_portable(own_dir) {
                return Err("this AgentMux isn't a portable install".into());
            }
            if !is_portable(folder) || !folder.join("runtime").join(format!("agentmux-{}.exe", req.version)).is_file() {
                return Err(format!("{} isn't an AgentMux {} portable", folder.display(), req.version));
            }
            if folder == own_dir {
                return Err("that is the running AgentMux".into());
            }
            Ok(Staged::Launcher(launcher.clone()))
        }
        UpgradeTarget::Installer { installer, sha256 } => {
            if !crate::updating_window::valid_version(&req.version) {
                return Err(format!("{} isn't a valid release version", req.version));
            }
            let name = format!("AgentMux-{}-x64-setup.exe", req.version);
            let named_right = installer.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name.as_str()));
            let in_updates = installer.parent() == Some(data_dir.join("updates").join(&req.version).as_path());
            if !installer.is_absolute() || !named_right || !in_updates || !installer.is_file() {
                return Err(format!("{} isn't the AgentMux {} installer AgentMux downloaded", installer.display(), req.version));
            }
            if !has_uninstaller(own_dir) || !own_dir.join("agentmux.exe").is_file() {
                return Err("this AgentMux isn't a setup.exe install".into());
            }
            // Before asking: a file changed since srv checked it fails here,
            // with a reason. The check that binds is the script's
            // ([`installer_script`]), on the file as it runs.
            if !is_sha256_hex(sha256) || file_sha256(installer).as_deref() != Some(sha256.as_str()) {
                return Err(format!("{} isn't the AgentMux {} release; download it again", installer.display(), req.version));
            }
            Ok(Staged::Installer {
                installer: installer.clone(),
                sha256: sha256.clone(),
                own_dir: own_dir.to_path_buf(),
                version: req.version.clone(),
                record_dir: agentmux_common::desktop_upgrade::record_dir(channel_dir),
            })
        }
    }
}

#[cfg(target_os = "linux")]
fn check_package(installer: &Path, sha256: &str, version: &str, own_dir: &Path, data_dir: &Path) -> Result<Staged, String> {
    let bin = Path::new(crate::upgrade_package::INSTALL_BIN);
    // A system update already installed it, or a newer one: restarting is all that is left to do.
    if system_has(version, own_dir, bin) {
        return Ok(Staged::Launcher(crate::upgrade_package::START_COMMAND.into()));
    }
    crate::upgrade_package::check(installer, sha256, version, own_dir, data_dir, bin).map(Staged::Package)
}

/// Whether a system update has put `version`, or a newer one, in place of the running package.
#[cfg(target_os = "linux")]
fn system_has(version: &str, own_dir: &Path, bin_dir: &Path) -> bool {
    agentmux_common::srv_binary::replaced_by(own_dir, bin_dir).is_some_and(|installed| version_core(&installed) >= version_core(version))
}

#[cfg(not(target_os = "linux"))]
fn check_package(_: &Path, _: &str, _: &str, _: &Path, _: &Path) -> Result<Staged, String> {
    Err("this AgentMux doesn't install .deb, .rpm or Arch packages".into())
}

/// Restart as srv asked, on a thread of its own. When the restart is `confirmed` (srv's line says so: the user's
/// own click or turn, or an approved request whose in-app countdown ran out with no veto) nothing more is asked:
/// no native dialog, so a computer nobody sits at restarts. The staged file was checked again before this
/// ([`staged`]), and on a `.deb` or `.rpm` install the OS's own permission prompt still stands: that one is the
/// system's, not a question of ours. A request that does not say it is confirmed is asked about, and `on_yes`
/// is called only for an
/// explicit Yes that still counts ([`answer_counts`]): one given within
/// [`ANSWER_WITHIN`], to the latest request. One dialog at a time: a newer
/// request closes the open one, and a dialog closes itself (as No) once its
/// time is up. A Yes that slips past either is told it expired.
/// `stopping` lists what agents left running that the restart stops
/// ([`stopping_note`]); the dialog names it. `host_pid` is the host's process
/// id: on Windows the dialog sits over the host's window, so it comes up in
/// front of the person instead of waiting on the taskbar.
pub fn ask_then(
    version: String,
    staged: Staged,
    stopping: Vec<String>,
    data_dir: PathBuf,
    host_pid: Option<u32>,
    confirmed: bool,
    on_yes: impl FnOnce(Staged) + Send + 'static,
) {
    let ask = LATEST_ASK.fetch_add(1, Ordering::SeqCst) + 1;
    dismiss(DIALOG_THREAD.load(Ordering::SeqCst));
    std::thread::spawn(move || {
        let opened = Instant::now();
        if confirmed {
            let ok = confirmed_go(&staged);
            let outcome = confirmed_outcome(ok, opened.elapsed());
            crate::log(&outcome.log_line(opened.elapsed()));
            if outcome == DialogOutcome::Confirmed {
                on_yes(staged);
            } else if let Some(why) = outcome.declined() {
                write_declined(&data_dir, &version, why);
            }
            return;
        }
        let thread = current_thread();
        DIALOG_THREAD.store(thread, Ordering::SeqCst);
        // Set by the timer below just before it closes the dialog: a close by time is told from a No by it.
        let timed_out = std::sync::Arc::new(AtomicBool::new(false));
        let timer_closed = timed_out.clone();
        std::thread::spawn(move || {
            std::thread::sleep(ANSWER_WITHIN);
            if DIALOG_THREAD.load(Ordering::SeqCst) == thread {
                timer_closed.store(true, Ordering::SeqCst);
                dismiss(thread);
            }
        });
        let yes = confirm(&version, &staged, &stopping, host_pid);
        let _ = DIALOG_THREAD.compare_exchange(thread, 0, Ordering::SeqCst, Ordering::SeqCst);
        let latest = LATEST_ASK.load(Ordering::SeqCst);
        let waited = opened.elapsed();
        let outcome = dialog_outcome(yes, timed_out.load(Ordering::SeqCst), ask, latest, waited);
        crate::log(&outcome.log_line(waited));
        match outcome {
            DialogOutcome::Yes => on_yes(staged),
            // A newer request closed this one: that request's own answer is still to come.
            DialogOutcome::Superseded | DialogOutcome::Confirmed => {}
            DialogOutcome::No | DialogOutcome::TimedOut | DialogOutcome::TooLate => {
                // Not when the question was an older one: only the latest is waited for.
                if ask == latest {
                    if let Some(why) = outcome.declined() {
                        write_declined(&data_dir, &version, why);
                    }
                }
                if outcome == DialogOutcome::TooLate {
                    crate::show_fatal_dialog(
                        "AgentMux upgrade",
                        "This upgrade request expired, so AgentMux didn't restart.\n\nStart it again from the version panel.",
                    );
                }
            }
        }
    });
}

/// How the restart question ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialogOutcome {
    /// An explicit Yes that still counts.
    Yes,
    /// The user answered No.
    No,
    /// Nobody answered: the dialog closed itself after [`ANSWER_WITHIN`], which counts as a No.
    TimedOut,
    /// A Yes that came too late, or to an older request: ignored.
    TooLate,
    /// A newer request closed this dialog.
    Superseded,
    /// srv said the restart is decided, so nothing was asked (and nothing more was needed).
    Confirmed,
}

/// Whether to go on with a restart srv says is decided: always, except on a `.deb` or `.rpm` install, where the OS's
/// own permission prompt for the install is asked here and may be refused or go unanswered.
#[cfg(target_os = "linux")]
fn confirmed_go(staged: &Staged) -> bool {
    match staged {
        Staged::Package(up) => crate::upgrade_package::authorize(up, std::process::id(), ANSWER_WITHIN),
        _ => true,
    }
}

#[cfg(not(target_os = "linux"))]
fn confirmed_go(_staged: &Staged) -> bool {
    true
}

/// How a decided restart went: on, or (the permission prompt of a package install said no, or was not answered within
/// [`ANSWER_WITHIN`]) not.
fn confirmed_outcome(go: bool, waited: Duration) -> DialogOutcome {
    match (go, waited >= ANSWER_WITHIN) {
        (true, _) => DialogOutcome::Confirmed,
        (false, true) => DialogOutcome::TimedOut,
        (false, false) => DialogOutcome::No,
    }
}

/// What became of the question: `yes` is the dialog's answer, `timed_out` that the timer closed it,
/// `ask` this request's number and `latest` the newest one's, `waited` how long it was open.
fn dialog_outcome(yes: bool, timed_out: bool, ask: u64, latest: u64, waited: Duration) -> DialogOutcome {
    match (yes, timed_out) {
        (true, _) if answer_counts(ask, latest, waited) => DialogOutcome::Yes,
        (true, _) => DialogOutcome::TooLate,
        (false, _) if ask != latest => DialogOutcome::Superseded,
        (false, true) => DialogOutcome::TimedOut,
        (false, false) => DialogOutcome::No,
    }
}

impl DialogOutcome {
    /// The launcher log's line for it: every outcome says so, with how long the dialog was open.
    fn log_line(self, waited: Duration) -> String {
        let s = waited.as_secs();
        match self {
            DialogOutcome::Yes => format!("upgrade: the dialog was answered Yes after {s}s"),
            DialogOutcome::No => format!("upgrade: the dialog was answered No after {s}s"),
            DialogOutcome::TimedOut => format!("upgrade: nobody answered the dialog within {s}s; it closed itself, which counts as No"),
            DialogOutcome::TooLate => format!("upgrade: a Yes {s}s after asking, or to an older request, was ignored"),
            DialogOutcome::Superseded => format!("upgrade: a newer request closed the dialog after {s}s"),
            DialogOutcome::Confirmed => format!("upgrade: the restart is already confirmed (the user's own click or turn, or an approved request's countdown); no dialog, going on after {s}s"),
        }
    }

    /// What srv is told when this ends the question without a restart.
    fn declined(self) -> Option<agentmux_common::srv_stderr::Declined> {
        use agentmux_common::srv_stderr::Declined;
        match self {
            DialogOutcome::No => Some(Declined::No),
            DialogOutcome::TimedOut => Some(Declined::TimedOut),
            DialogOutcome::TooLate => Some(Declined::TooLate),
            DialogOutcome::Yes | DialogOutcome::Superseded | DialogOutcome::Confirmed => None,
        }
    }
}

/// Tell srv the restart it asked for won't happen, and why
/// ([`agentmux_common::srv_stderr::UPGRADE_DECLINED_FILE`]): it is waiting on
/// this launcher and would otherwise say "Restarting" for minutes after a No.
fn write_declined(data_dir: &Path, version: &str, why: agentmux_common::srv_stderr::Declined) {
    let dir = data_dir.join("updates");
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(agentmux_common::srv_stderr::UPGRADE_DECLINED_FILE);
    if let Err(e) = std::fs::write(&file, agentmux_common::srv_stderr::declined_text(version, why)) {
        crate::log(&format!("upgrade: couldn't leave {} for srv: {e}", file.display()));
    }
}

/// Whether a Yes to request `ask`, given `waited` after its dialog opened,
/// still counts when `latest` is the newest request.
fn answer_counts(ask: u64, latest: u64, waited: Duration) -> bool {
    ask == latest && waited < ANSWER_WITHIN
}

#[cfg(target_os = "windows")]
fn current_thread() -> u32 {
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

/// Off Windows, an id of its own for each dialog, so a superseded dialog's
/// timer never closes a newer one.
#[cfg(not(target_os = "windows"))]
fn current_thread() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    NEXT.fetch_add(1, Ordering::SeqCst)
}

/// Close the dialog shown on `thread` by clicking its No button.
#[cfg(target_os = "windows")]
fn dismiss(thread: u32) {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumThreadWindows, GetDlgItem, GetWindowTextW, SendMessageW, BM_CLICK, IDNO,
    };
    unsafe extern "system" fn click_no(hwnd: HWND, _: LPARAM) -> BOOL {
        let mut title = [0u16; 64];
        let len = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32).max(0) as usize;
        if String::from_utf16_lossy(&title[..len]) == DIALOG_TITLE {
            let no = GetDlgItem(hwnd, IDNO);
            if !no.is_null() {
                SendMessageW(no, BM_CLICK, 0, 0);
            }
            return 0;
        }
        1
    }
    if thread != 0 {
        unsafe { EnumThreadWindows(thread, Some(click_no), 0) };
    }
}

/// Close the open dialog; the callers check `thread` is its.
#[cfg(target_os = "linux")]
fn dismiss(thread: u32) {
    if thread != 0 {
        crate::upgrade_linux::dismiss();
        crate::upgrade_package::dismiss();
    }
}

#[cfg(target_os = "macos")]
fn dismiss(thread: u32) {
    if thread != 0 {
        crate::upgrade_macos::dismiss();
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn dismiss(_thread: u32) {}

/// The question for a restart into the new version at `from`.
#[cfg_attr(not(any(target_os = "windows", target_os = "linux", target_os = "macos")), allow(dead_code))]
fn restart_question(version: &str, from: &Path, stopping: &[String]) -> String {
    format!(
        "Restart AgentMux to upgrade to {version}?\n\n\
         Every window closes and every agent stops, then AgentMux {version} opens \
         from:\n{}\n\nYour tabs come back and agents resume their conversations.{}",
        from.display(),
        stopping_paragraph(stopping)
    )
}

/// The list srv leaves beside the staged update (`updates/stopping.txt` in
/// this version's data folder; srv's `update::restart`) of what agents left
/// running and what runs in terminals that the restart stops. One
/// written more than 15 minutes ago is from an earlier attempt and ignored.
/// It holds command lines, so it is removed here, shown or not.
pub fn stopping_note(data_dir: &Path) -> Vec<String> {
    let path = data_dir.join("updates").join("stopping.txt");
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(15 * 60));
    let text = if fresh { std::fs::read_to_string(&path).unwrap_or_default() } else { String::new() };
    let _ = std::fs::remove_file(&path);
    let mut lines: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| l.chars().take(160).collect()).collect();
    let more = lines.len().saturating_sub(8);
    if more > 0 {
        lines.truncate(8);
        lines.push(format!("and {more} more"));
    }
    lines
}

/// The dialog's paragraph naming what the restart stops, or nothing.
fn stopping_paragraph(stopping: &[String]) -> String {
    if stopping.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = stopping.iter().map(|l| format!("- {l}")).collect();
    format!(
        "\n\nThis also stops what still runs; an agent is told afterwards what it lost:\n{}",
        lines.join("\n")
    )
}

#[cfg(target_os = "windows")]
fn confirm(version: &str, staged: &Staged, stopping: &[String], host_pid: Option<u32>) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
    };
    let body = match staged {
        Staged::Launcher(launcher) => restart_question(version, launcher.parent().unwrap_or(launcher), stopping),
        Staged::Installer { .. } => format!(
            "Restart AgentMux to upgrade to {version}?\n\n\
             Every window closes and every agent stops, then the AgentMux {version} installer \
             runs (Windows may ask for permission, if AgentMux is installed for all users) \
             and AgentMux opens again.\n\nYour tabs come back and agents resume their conversations.{}",
            stopping_paragraph(stopping)
        ),
        Staged::MacDmg(up) => crate::upgrade_macos::question(up, &stopping_paragraph(stopping)),
    };
    let wide = |s: &str| std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let (title, body) = (wide(DIALOG_TITLE), wide(&body));
    // Over the host's window, so it comes up in front (upgrade_window.rs). Nothing a page or an
    // agent can reach answers it: it is a window of this process, answered by the person.
    let owner = host_pid.and_then(crate::upgrade_window::host_window);
    crate::log(&format!("upgrade: asking over {}", owner.map_or("no window".to_string(), |h| format!("host window {h:#x}"))));
    let answer = unsafe {
        MessageBoxW(
            owner.map_or(std::ptr::null_mut(), |h| h as _),
            body.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST,
        )
    };
    answer == IDYES
}

/// Linux: zenity or kdialog (`upgrade_linux::confirm`). Shows the AppImage,
/// or the portable's folder. For a `.deb` or `.rpm`, a Yes is followed by the
/// desktop's password prompt (`upgrade_package::authorize`), and counts only
/// once the install helper has accepted the file and is waiting for this
/// launcher to quit.
#[cfg(target_os = "linux")]
fn confirm(version: &str, staged: &Staged, stopping: &[String], _host_pid: Option<u32>) -> bool {
    let asked = Instant::now();
    let shown = match staged {
        Staged::Launcher(p) if p.file_name().is_some_and(|n| n == "agentmux.sh") => p.parent().unwrap_or(p),
        Staged::Launcher(p) | Staged::Installer { installer: p, .. } => p.as_path(),
        Staged::MacDmg(up) => up.dmg.as_path(),
        Staged::Package(up) => {
            let question = crate::upgrade_package::question(up, &stopping_paragraph(stopping));
            if !crate::upgrade_linux::confirm(DIALOG_TITLE, &question) {
                return false;
            }
            // The answer counts for ANSWER_WITHIN from the question: leave the password prompt the rest.
            let within = ANSWER_WITHIN.saturating_sub(asked.elapsed() + Duration::from_secs(5));
            return crate::upgrade_package::authorize(up, std::process::id(), within);
        }
    };
    crate::upgrade_linux::confirm(DIALOG_TITLE, &restart_question(version, shown, stopping))
}

/// macOS: a native dialog through `osascript` (`upgrade_macos::confirm`).
#[cfg(target_os = "macos")]
fn confirm(version: &str, staged: &Staged, stopping: &[String], _host_pid: Option<u32>) -> bool {
    let body = match staged {
        Staged::MacDmg(up) => crate::upgrade_macos::question(up, &stopping_paragraph(stopping)),
        Staged::Launcher(p) | Staged::Installer { installer: p, .. } => restart_question(version, p, stopping),
    };
    crate::upgrade_macos::confirm(DIALOG_TITLE, &body)
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn confirm(_version: &str, _staged: &Staged, _stopping: &[String], _host_pid: Option<u32>) -> bool {
    false
}

/// Whether a restart confirmed at `at` still stands.
pub fn still_confirmed(at: Instant) -> bool {
    at.elapsed() < CONFIRMED_FOR
}

/// `path` as a PowerShell single-quoted string: nothing in it is expanded
/// (no `$`, no `%VAR%`). Every character PowerShell takes as a single quote
/// is written twice: `'` and the typographic ones (U+2018 to U+201B), which
/// a user name can hold.
pub(crate) fn ps_quote(path: &Path) -> String {
    let mut out = String::from("'");
    for c in path.display().to_string().chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// Where a setup hand-off writes its structured result (`key=value` lines).
pub(crate) fn handoff_result_path(handoff_dir: &Path) -> PathBuf {
    handoff_dir.join("result.txt")
}

/// `-EncodedCommand`'s form of `script` (base64 of UTF-16LE): the paths in
/// it reach PowerShell as they are, through no shell's parsing.
pub(crate) fn encoded_command(script: &str) -> String {
    use base64::Engine;
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(utf16)
}

/// Windows PowerShell by its full path, never whatever is first on `PATH`.
pub(crate) fn powershell_exe() -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe")
}

/// The variables that say WHICH data the launcher uses: the root, the config
/// folder and the channel. The restart keeps them: an instance a person pointed
/// at a root of its own (a test, a second profile) must come back on that root,
/// not on the machine's real channel, which the next version would then migrate.
const KEPT_ENV: [&str; 4] = ["AGENTMUX_HOME_OVERRIDE", "AGENTMUX_DATA_HOME", "AGENTMUX_CONFIG_HOME", "AGENTMUX_CHANNEL"];

/// The variables of `vars` the restart strips: `AGENTMUX` would make the next
/// launcher think it was started from a pane, and the other `AGENTMUX_*` this
/// launcher (or a parent) set (background service, tray) would override the next
/// one's settings. [`KEPT_ENV`] stays.
fn env_to_strip(vars: impl IntoIterator<Item = std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    vars.into_iter()
        .filter(|key| {
            let k = key.to_string_lossy();
            (k == "AGENTMUX" || k.starts_with("AGENTMUX_")) && !KEPT_ENV.contains(&k.as_ref())
        })
        .collect()
}

/// What a process started to bring AgentMux back up gets for an environment:
/// `vars` (this process's), less what the next version must not inherit
/// ([`env_to_strip`], [`crate::upgrade_linux::NOT_INHERITED`]), and on Unix
/// AppImageLauncher off.
pub(crate) fn restart_env(cmd: &mut std::process::Command, vars: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>) {
    let inherited: Vec<_> = vars.into_iter().collect();
    // What the child starts with is this process's environment, less the
    // stripped; setting the given variables first makes that explicit.
    cmd.envs(inherited.iter().map(|(k, v)| (k, v)));
    for key in env_to_strip(inherited.iter().map(|(k, _)| k.clone())) {
        cmd.env_remove(key);
    }
    #[cfg(unix)]
    {
        for key in crate::upgrade_linux::NOT_INHERITED {
            cmd.env_remove(key);
        }
        let (key, value) = crate::upgrade_linux::APPIMAGELAUNCHER_OFF;
        cmd.env(key, value);
    }
}

/// Restart into `staged`, detached, without this AgentMux's own environment
/// except where it keeps its data ([`KEPT_ENV`]).
///
/// On macOS the swap script gets that environment and starts the new app with
/// `open`, which passed it on when tried on macOS 27. Other macOS versions have
/// not been tried.
///
/// On Linux a portable or an AppImage that ends at once is an error too: it can't run here.
pub fn relaunch(staged: &Staged) -> std::io::Result<()> {
    relaunch_with_env(staged, std::env::vars_os())
}

/// [`relaunch`] with the environment it was started in given, so a test can say
/// what the old launcher had without changing this process's.
fn relaunch_with_env(staged: &Staged, inherited: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>) -> std::io::Result<()> {
    use agentmux_common::win32::NoWindow;
    let mut cmd = match staged {
        Staged::Launcher(launcher) => {
            let mut c = std::process::Command::new(launcher);
            if let Some(folder) = launcher.parent() {
                c.current_dir(folder);
            }
            c
        }
        // The swap runs after this launcher exits; it opens the new app itself.
        Staged::MacDmg(up) => crate::upgrade_macos::apply_command(up, std::process::id()),
        Staged::Installer { installer, sha256, own_dir, version, record_dir } => {
            let handoff_dir = crate::updating_window::dir();
            let mut c = std::process::Command::new(powershell_exe());
            c.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand"])
                .arg(encoded_command(&installer_script(installer, sha256, own_dir, version, &handoff_dir, record_dir, std::process::id())));
            c
        }
        // Already running: the install helper's waiter, started when the user agreed, starts AgentMux.
        #[cfg(target_os = "linux")]
        Staged::Package(_) => return Ok(()),
    };
    restart_env(&mut cmd, inherited);
    // From inside a user service (started with `systemd-run`, or a unit file), the new version would still be in the
    // service's cgroup, and systemd ends that when this launcher leaves: the next version died with the old one. So
    // it starts in a scope of its own; if that can't start, it starts as before.
    #[cfg(target_os = "linux")]
    if matches!(staged, Staged::Launcher(_)) {
        if let Some(unit) = std::fs::read_to_string("/proc/self/cgroup").ok().and_then(|t| crate::upgrade_linux::user_service_of(&t)) {
            use std::os::unix::process::CommandExt;
            let id = format!("{}-{}", agentmux_common::time::now_secs_u64(), std::process::id());
            let mut scoped = crate::upgrade_linux::in_own_scope(&cmd, &id);
            scoped.process_group(0).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            // `systemd-run` is a process of its own: it starts, and then fails to make the scope (no user bus, a name
            // taken) with a non-zero exit. A scope it made becomes the next version itself, which keeps running.
            match scoped.spawn() {
                Ok(mut child) => match crate::upgrade_linux::exited_early(&mut child, crate::upgrade_linux::WATCH) {
                    Some(status) if !status.success() => {
                        // In a scope it did make, the next version may have started a part of itself before it failed.
                        crate::upgrade_linux::end_what_it_started(&child);
                        crate::log(&format!("upgrade: no scope of its own for the next version (systemd-run ended with {status}); starting it in the service {unit}"))
                    }
                    _ => {
                        crate::log(&format!("upgrade: this AgentMux runs in the service {unit}: the next version starts in a scope of its own"));
                        return Ok(());
                    }
                },
                Err(e) => crate::log(&format!("upgrade: no scope of its own for the next version ({e}); starting it in the service {unit}")),
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own process group: it outlives this launcher, and a signal to
        // this one's group never reaches it.
        cmd.process_group(0);
    }
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .no_window()
        .spawn()?;
    #[cfg(target_os = "linux")]
    if matches!(staged, Staged::Launcher(_)) {
        crate::upgrade_linux::keeps_running(&mut child)?;
    }
    // A `setup.exe` install: nothing of AgentMux is on screen while the script waits for this launcher to be
    // gone and runs the installer, so a window says which version is coming. The upgrade doesn't depend on it.
    #[cfg(windows)]
    if let Staged::Installer { version, .. } = staged {
        let handoff = crate::updating_window::dir();
        crate::log(&format!(
            "upgrade: hand-off script pid {} started by launcher pid {} for v{} (log {}, result {})",
            child.id(),
            std::process::id(),
            version,
            handoff.join("setup.log").display(),
            handoff_result_path(&handoff).display()
        ));
        if let Err(e) = crate::updating_window::start(version, child.id(), &handoff) {
            crate::log(&format!("upgrade: no updating window ({e}); the upgrade goes on without it"));
        }
    }
    // A macOS `.dmg` install: the same gap, from this launcher's exit to the swap script opening the new app, with
    // a window from a clone of this app (the app itself is about to be replaced).
    #[cfg(target_os = "macos")]
    if let Staged::MacDmg(up) = staged {
        if let Err(e) = crate::updating_window::start(&up.version, child.id(), &up.app, &crate::updating_window::dir()) {
            crate::log(&format!("upgrade: no updating window ({e}); the upgrade goes on without it"));
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = child;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg_attr(not(windows), allow(dead_code))]
    fn portable(dir: &Path, version: &str) -> PathBuf {
        std::fs::create_dir_all(dir.join("runtime")).unwrap();
        std::fs::write(dir.join("runtime/agentmux-portable.marker"), b"").unwrap();
        std::fs::write(dir.join(format!("runtime/agentmux-{version}.exe")), b"").unwrap();
        std::fs::write(dir.join("agentmux.exe"), b"").unwrap();
        dir.join("agentmux.exe")
    }

    #[cfg(windows)]
    fn req(version: &str, launcher: &Path) -> UpgradeRequest {
        UpgradeRequest { version: version.into(), target: UpgradeTarget::Launcher(launcher.to_path_buf()), confirmed: false }
    }

    #[test]
    fn a_restart_keeps_where_the_data_is_and_strips_the_rest() {
        let os = |s: &str| std::ffi::OsString::from(s);
        let vars = [
            "AGENTMUX_HOME_OVERRIDE",
            "AGENTMUX_DATA_HOME",
            "AGENTMUX_CONFIG_HOME",
            "AGENTMUX_CHANNEL",
            "AGENTMUX",
            "AGENTMUX_BACKGROUND_SERVICE",
            "AGENTMUX_TRAY",
            "AGENTMUX_DATA_DIR",
            "AGENTMUX_INSTANCE_DIR",
            "PATH",
            "AGENTMUXED",
        ];
        let stripped: Vec<String> =
            env_to_strip(vars.iter().map(|v| os(v))).iter().map(|k| k.to_string_lossy().into_owned()).collect();
        assert_eq!(
            stripped,
            ["AGENTMUX", "AGENTMUX_BACKGROUND_SERVICE", "AGENTMUX_TRAY", "AGENTMUX_DATA_DIR", "AGENTMUX_INSTANCE_DIR"],
        );
    }

    // An instance run on a root of its own comes back on that root: the next
    // launcher really receives the root variables and not the stripped ones.
    #[test]
    fn an_isolated_launcher_restarts_into_the_same_root() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("env.txt");
        let (script, body) = if cfg!(windows) {
            (
                dir.path().join("agentmux.cmd"),
                format!(
                    "@echo off
(echo ROOT=%AGENTMUX_HOME_OVERRIDE%& echo DATA=%AGENTMUX_DATA_HOME%& echo PROBE=%AGENTMUX_QTEST_PROBE%) > \"{}\"
",
                    out.display()
                ),
            )
        } else {
            (
                dir.path().join("agentmux.sh"),
                format!(
                    "#!/bin/sh
echo \"ROOT=$AGENTMUX_HOME_OVERRIDE\" > '{0}'
echo \"DATA=$AGENTMUX_DATA_HOME\" >> '{0}'
echo \"PROBE=$AGENTMUX_QTEST_PROBE\" >> '{0}'
",
                    out.display()
                ),
            )
        };
        std::fs::write(&script, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        // The old launcher had a root of its own, plus a variable the restart
        // must strip.
        let os = |s: &str| std::ffi::OsString::from(s);
        let old = [
            (os("AGENTMUX_HOME_OVERRIDE"), os("/iso/root")),
            (os("AGENTMUX_DATA_HOME"), os("/iso/data")),
            (os("AGENTMUX_QTEST_PROBE"), os("1")),
        ];
        relaunch_with_env(&Staged::Launcher(script), old).unwrap();
        let mut seen = String::new();
        for _ in 0..100 {
            seen = std::fs::read_to_string(&out).unwrap_or_default();
            if seen.lines().count() >= 3 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(seen.contains("ROOT=/iso/root"), "{seen}");
        assert!(seen.contains("DATA=/iso/data"), "{seen}");
        assert!(!seen.contains("PROBE=1"), "{seen}");
    }

    /// SHA-256 of the empty file, which the tests' installers are.
    const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn setup_req(version: &str, installer: &Path) -> UpgradeRequest {
        let target = UpgradeTarget::Installer { installer: installer.to_path_buf(), sha256: EMPTY_SHA256.into() };
        UpgradeRequest { version: version.into(), target, confirmed: false }
    }

    // A Windows portable; Linux's targets are `upgrade_linux`'s tests.
    #[cfg(windows)]
    #[test]
    fn only_a_newer_portable_beside_a_portable_is_restarted_into() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let own = root.path().join("agentmux-0.59.26-x64-portable");
        portable(&own, "0.59.26");
        let new = portable(&root.path().join("agentmux-0.59.27-x64-portable"), "0.59.27");
        assert_eq!(staged(&req("0.59.27", &new), &own, &data, &data, "0.59.26").unwrap(), Staged::Launcher(new.clone()));

        // Not newer, or not the version it claims.
        assert!(staged(&req("0.59.27", &new), &own, &data, &data, "0.59.27").is_err());
        assert!(staged(&req("0.59.28", &new), &own, &data, &data, "0.59.26").is_err());
        // Not a launcher, or not absolute.
        let other = root.path().join("agentmux-0.59.27-x64-portable/runtime/agentmux-0.59.27.exe");
        assert!(staged(&req("0.59.27", &other), &own, &data, &data, "0.59.26").is_err());
        assert!(staged(&req("0.59.27", Path::new("agentmux.exe")), &own, &data, &data, "0.59.26").is_err());
        // This AgentMux isn't a portable, including a setup.exe install,
        // which has the portable's runtime/ and marker too.
        let installed = root.path().join("Programs/AgentMux");
        portable(&installed, "0.59.26");
        std::fs::write(installed.join("unins000.exe"), b"").unwrap();
        assert!(staged(&req("0.59.27", &new), &installed, &data, &data, "0.59.26").is_err());
    }

    // On macOS an installer is the release's .dmg (upgrade_macos's tests), on
    // Linux the .deb or .rpm (upgrade_package's).
    #[cfg(windows)]
    #[test]
    fn only_that_versions_installer_in_this_versions_updates_runs_on_a_setup_install() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let own = root.path().join("Programs/AgentMux");
        portable(&own, "0.59.26");
        std::fs::write(own.join("unins000.exe"), b"").unwrap();
        let updates = data.join("updates/0.59.27");
        std::fs::create_dir_all(&updates).unwrap();
        let installer = updates.join("AgentMux-0.59.27-x64-setup.exe");
        std::fs::write(&installer, b"").unwrap();
        let Staged::Installer { installer: got, sha256, own_dir, version, record_dir } =
            staged(&setup_req("0.59.27", &installer), &own, &data, &data, "0.59.26").unwrap()
        else {
            panic!("expected the installer")
        };
        assert_eq!((got, sha256.as_str(), own_dir, version.as_str()), (installer.clone(), EMPTY_SHA256, own.clone(), "0.59.27"));
        // The failure record goes to the channel's own `upgrade/` folder (`channel_dir` is `data` here), never the temp folder.
        assert_eq!(record_dir, data.join("upgrade"));

        // Changed since srv checked it, or no proper digest to check against.
        std::fs::write(&installer, b"not the release").unwrap();
        let err = staged(&setup_req("0.59.27", &installer), &own, &data, &data, "0.59.26").unwrap_err();
        assert!(err.contains("download it again"), "{err}");
        std::fs::write(&installer, b"").unwrap();
        let mut upper = setup_req("0.59.27", &installer);
        upper.target = UpgradeTarget::Installer { installer: installer.clone(), sha256: EMPTY_SHA256.to_uppercase() };
        assert!(staged(&upper, &own, &data, &data, "0.59.26").is_err());

        // Not that version's name, not in this version's updates, or older.
        let renamed = updates.join("setup.exe");
        std::fs::write(&renamed, b"").unwrap();
        assert!(staged(&setup_req("0.59.27", &renamed), &own, &data, &data, "0.59.26").is_err());
        let elsewhere = root.path().join("AgentMux-0.59.27-x64-setup.exe");
        std::fs::write(&elsewhere, b"").unwrap();
        assert!(staged(&setup_req("0.59.27", &elsewhere), &own, &data, &data, "0.59.26").is_err());
        assert!(staged(&setup_req("0.59.27", &installer), &own, &data, &data, "0.59.27").is_err());
        // A portable never runs an installer.
        let portable_dir = root.path().join("agentmux-0.59.26-x64-portable");
        portable(&portable_dir, "0.59.26");
        assert!(staged(&setup_req("0.59.27", &installer), &portable_dir, &data, &data, "0.59.26").is_err());
        // Versions that reach the hand-off script must be plain release versions.
        let bad = setup_req("0.59.28-$(calc)", &installer);
        let err = staged(&bad, &own, &data, &data, "0.59.26").unwrap_err();
        assert!(err.contains("valid release version"), "{err}");
    }

    #[cfg(target_os = "linux")]
    #[cfg(target_os = "linux")]
    #[test]
    fn a_version_the_system_already_installed_only_needs_a_restart() {
        use agentmux_common::srv_binary::{versioned_name, VERSION};
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path();
        std::fs::write(bin.join(versioned_name("agentmux-srv", "").replace(VERSION, "999.0.0")), "").unwrap();
        assert!(system_has("999.0.0", bin, bin));
        assert!(system_has("998.0.0", bin, bin), "older than what is installed");
        assert!(!system_has("999.0.1", bin, bin), "newer: the package still has to be installed");
    }

    #[test]
    fn a_package_is_only_installed_over_the_package_install() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let updates = data.join("updates/0.59.27");
        std::fs::create_dir_all(&updates).unwrap();
        let installer = updates.join("AgentMux_0.59.27_amd64.deb");
        std::fs::write(&installer, b"").unwrap();
        // This launcher isn't in /opt/agentmux/bin (a portable, an AppImage, a dev build).
        let err = staged(&setup_req("0.59.27", &installer), root.path(), &data, &data, "0.59.26").unwrap_err();
        assert!(err.contains("isn't a .deb, .rpm or Arch package install"), "{err}");
        // Not newer: refused before anything else.
        assert!(staged(&setup_req("0.59.27", &installer), root.path(), &data, &data, "0.59.27").is_err());
    }

    #[test]
    fn the_script_reaches_powershell_as_utf16_base64() {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD.decode(encoded_command("Start-Process 'é'")).unwrap();
        let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16(&units).unwrap(), "Start-Process 'é'");
    }

    #[test]
    fn a_late_or_superseded_yes_does_not_count() {
        assert!(answer_counts(3, 3, Duration::from_secs(10)));
        assert!(!answer_counts(3, 3, ANSWER_WITHIN));
        assert!(!answer_counts(2, 3, Duration::from_secs(10)));
        // The dialog must stop counting before srv gives up (3 minutes).
        assert!(ANSWER_WITHIN < Duration::from_secs(3 * 60));
    }

    #[test]
    fn a_confirmation_lapses() {
        assert!(still_confirmed(Instant::now()));
        if let Some(long_ago) = Instant::now().checked_sub(CONFIRMED_FOR + Duration::from_secs(1)) {
            assert!(!still_confirmed(long_ago));
        }
    }

    #[test]
    fn the_dialog_names_what_still_runs() {
        let dir = tempfile::tempdir().unwrap();
        assert!(stopping_note(dir.path()).is_empty(), "no list: nothing to say");
        std::fs::create_dir_all(dir.path().join("updates")).unwrap();
        std::fs::write(
            dir.path().join("updates").join("stopping.txt"),
            "Korp: an AgentMux instance (`task dev`), running 9 h

Naki-2: `node server.js`
",
        )
        .unwrap();
        let note = stopping_note(dir.path());
        assert!(!dir.path().join("updates").join("stopping.txt").exists(), "it holds command lines: gone once read");
        assert_eq!(note, ["Korp: an AgentMux instance (`task dev`), running 9 h", "Naki-2: `node server.js`"]);
        let question = restart_question("0.59.33", Path::new("C:/apps/agentmux-0.59.33"), &note);
        assert!(question.contains("also stops what still runs"), "{question}");
        assert!(question.ends_with("- Naki-2: `node server.js`"), "{question}");
        assert!(!restart_question("0.59.33", Path::new("C:/x"), &[]).contains("also stops"));

        // A long list is cut, and says so: what is left out may be the terminals at its end.
        std::fs::write(dir.path().join("updates").join("stopping.txt"), "Korp: `a`\n".repeat(11)).unwrap();
        let note = stopping_note(dir.path());
        assert_eq!((note.len(), note[8].as_str()), (9, "and 3 more"));
    }

    #[test]
    fn a_confirmed_restart_goes_ahead_with_no_dialog_and_leaves_nothing_for_srv_to_read_as_a_no() {
        let data = tempfile::tempdir().unwrap();
        let launcher = data.path().join("agentmux-0.60.35").join(if cfg!(windows) { "agentmux.exe" } else { "agentmux.sh" });
        let (tx, rx) = std::sync::mpsc::channel();
        ask_then("0.60.35".into(), Staged::Launcher(launcher.clone()), Vec::new(), data.path().to_path_buf(), None, true, move |s| {
            let _ = tx.send(s);
        });
        // The answer is Yes without anyone: it arrives at once (a dialog would wait for a person, and none can be shown here).
        let staged = rx.recv_timeout(Duration::from_secs(10)).expect("a confirmed restart goes ahead without a dialog");
        assert_eq!(staged, Staged::Launcher(launcher));
        assert!(!data.path().join("updates").join(agentmux_common::srv_stderr::UPGRADE_DECLINED_FILE).exists(), "no decline was left");
        // Only an install's own permission prompt can still refuse a decided restart (Linux .deb/.rpm), and when it does the
        // reason is told apart: refused (No) or not answered in time.
        assert_eq!(confirmed_outcome(true, Duration::ZERO), DialogOutcome::Confirmed);
        assert_eq!(confirmed_outcome(true, ANSWER_WITHIN), DialogOutcome::Confirmed);
        assert_eq!(confirmed_outcome(false, Duration::from_secs(3)), DialogOutcome::No);
        assert_eq!(confirmed_outcome(false, ANSWER_WITHIN), DialogOutcome::TimedOut);
    }

    #[test]
    fn a_no_is_left_for_srv_under_the_name_it_reads() {
        let data = tempfile::tempdir().unwrap();
        // The updates folder may not exist yet.
        write_declined(data.path(), "0.59.37", agentmux_common::srv_stderr::Declined::TimedOut);
        let file = data.path().join("updates").join(agentmux_common::srv_stderr::UPGRADE_DECLINED_FILE);
        let text = std::fs::read_to_string(file).unwrap();
        assert_eq!(agentmux_common::srv_stderr::parse_declined(&text), ("0.59.37", Some(agentmux_common::srv_stderr::Declined::TimedOut)));
    }

    #[test]
    fn every_way_the_question_can_end_is_told_apart_and_logged() {
        use agentmux_common::srv_stderr::Declined;
        let quick = Duration::from_secs(2);
        // Yes, within the time, to the latest request.
        assert_eq!(dialog_outcome(true, false, 3, 3, quick), DialogOutcome::Yes);
        // A Yes at or after the time, or to an older request, is ignored.
        assert_eq!(dialog_outcome(true, false, 3, 3, ANSWER_WITHIN), DialogOutcome::TooLate);
        assert_eq!(dialog_outcome(true, false, 2, 3, quick), DialogOutcome::TooLate);
        // No: an answer; a timeout: the timer closed the dialog; both end as a decline, with different reasons.
        assert_eq!(dialog_outcome(false, false, 3, 3, quick), DialogOutcome::No);
        assert_eq!(dialog_outcome(false, true, 3, 3, ANSWER_WITHIN), DialogOutcome::TimedOut);
        // A newer request closed it: neither, and srv is told nothing.
        assert_eq!(dialog_outcome(false, false, 2, 3, quick), DialogOutcome::Superseded);
        assert_eq!(dialog_outcome(false, true, 2, 3, ANSWER_WITHIN), DialogOutcome::Superseded);
        assert_eq!(DialogOutcome::No.declined(), Some(Declined::No));
        assert_eq!(DialogOutcome::TimedOut.declined(), Some(Declined::TimedOut));
        assert_eq!(DialogOutcome::TooLate.declined(), Some(Declined::TooLate));
        assert_eq!((DialogOutcome::Yes.declined(), DialogOutcome::Superseded.declined(), DialogOutcome::Confirmed.declined()), (None, None, None));
        // Every outcome has a line, and the line says how long the dialog was open.
        let lines: Vec<String> =
            [DialogOutcome::Yes, DialogOutcome::No, DialogOutcome::TimedOut, DialogOutcome::TooLate, DialogOutcome::Superseded, DialogOutcome::Confirmed]
                .iter()
                .map(|o| o.log_line(Duration::from_secs(150)))
                .collect();
        assert!(lines.iter().all(|l| l.starts_with("upgrade: ") && l.contains("150s")), "{lines:?}");
        assert_eq!(lines.iter().collect::<std::collections::HashSet<_>>().len(), 6, "each outcome reads differently");
    }
}
