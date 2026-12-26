// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Startup gate for a packaged install whose bundled frontend is missing.
//!
//! An upgrade that stopped partway (or an interrupted frontend swap) can leave the installed binaries with no
//! `frontend/index.html` beside them. Starting the host then shows the install-broken page in every window, and the
//! supervisor can keep respawning it. The launcher refuses to start the host, tells the person how to repair the
//! install (naming the staged installer when one is left in `data/updates`), and exits non-zero.

use std::path::{Path, PathBuf};

/// Where the host reads its frontend: `<host exe dir>/frontend/index.html`.
fn frontend_index(real_exe: &Path) -> Option<PathBuf> {
    Some(real_exe.parent()?.join("frontend").join("index.html"))
}

/// The missing frontend path when the packaged install cannot serve a window; `None` when it is present or when this
/// is a source-tree dev build (which loads the Vite dev server instead).
pub(crate) fn missing_frontend(real_exe: &Path, is_dev: bool) -> Option<PathBuf> {
    if is_dev {
        return None;
    }
    let index = frontend_index(real_exe)?;
    (!index.exists()).then_some(index)
}

/// The newest staged update installer left under `<data_dir>/updates/` (`AgentMux-<version>-x64-setup.exe`), so a
/// repair message can name the file the person can run again instead of pointing at nothing.
pub(crate) fn repair_installer(data_dir: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<(crate::old_versions::Version, PathBuf)> = Vec::new();
    collect_staged_installers(&data_dir.join("updates"), &mut candidates);
    // An upgrade stages the installer in the data folder of the version performing the upgrade, so when the new
    // launcher starts with no frontend the installer is still under the previous version's data folder. Search the
    // same channel's versions the way old_versions::prune_installers locates them.
    if data_dir.file_name().and_then(|n| n.to_str()) == Some("data") {
        if let Some(versions_root) = data_dir.parent().and_then(|v| v.parent()) {
            if versions_root.file_name().and_then(|n| n.to_str()) == Some("versions") {
                if let Ok(entries) = std::fs::read_dir(versions_root) {
                    for entry in entries.filter_map(|e| e.ok()) {
                        if entry.file_type().is_ok_and(|t| t.is_dir()) {
                            collect_staged_installers(&entry.path().join("data").join("updates"), &mut candidates);
                        }
                    }
                }
            }
        }
    }
    candidates
        .into_iter()
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
        .map(|(_, path)| path)
}

/// Add every staged `AgentMux-<version>-x64-setup.exe` under `updates/<version>/` to `candidates`.
fn collect_staged_installers(updates: &Path, candidates: &mut Vec<(crate::old_versions::Version, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(updates) else { return };
    for entry in entries.filter_map(|e| e.ok()) {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(files) = std::fs::read_dir(entry.path()) else { continue };
        for file in files.filter_map(|e| e.ok()) {
            if !file.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let name = file.file_name().to_string_lossy().to_string();
            let Some(version) = name
                .strip_prefix("AgentMux-")
                .and_then(|rest| rest.strip_suffix("-x64-setup.exe"))
                .and_then(crate::old_versions::parse_version)
            else {
                continue;
            };
            candidates.push((version, file.path()));
        }
    }
}

/// The repair message shown when a file of the install is missing. Names the missing file and, when a staged installer
/// is present, the installer to run again.
pub(crate) fn repair_message(missing: &Path, installer: Option<&Path>) -> String {
    let mut body = format!(
        "AgentMux cannot start because one of its files is missing:\n\n    {}\n\n\
         The installation is incomplete (for example, an upgrade that stopped partway).\n\n",
        missing.display()
    );
    match installer {
        Some(path) => body.push_str(&format!(
            "Run the AgentMux installer again to repair it:\n\n    {}\n\nOr download the installer and reinstall AgentMux.",
            path.display()
        )),
        None => body.push_str("Reinstall AgentMux by running the installer again."),
    }
    body
}

const HOST_START_TITLE: &str = "AgentMux — couldn't start";
#[cfg(not(target_os = "linux"))]
const HOST_START_BODY: &str = "AgentMux's window program could not be started. Antivirus software may be \
blocking it: check there, or run the AgentMux installer again.";
#[cfg(target_os = "linux")]
const HOST_START_BODY: &str = "AgentMux's window program could not be started. Start AgentMux again; if this keeps \
happening, install it again.";

/// The window program would not start.
pub(crate) fn host_start_failed() {
    eprintln!("Failed to launch AgentMux.");
    show_start_failure(HOST_START_TITLE, HOST_START_BODY);
}

/// The window program is not there: end the launcher, saying how to repair a packaged install.
pub(crate) fn refuse_missing_program(real_exe: &Path, exe_dir: &Path, runtime_dir: &Path, version: &str) -> ! {
    crate::logging::log(&format!("FATAL: CEF binary not found at {}", real_exe.display()));
    // A packaged install says what is missing and how to repair it: nothing printed here is seen.
    if let Some(code) = check_before_start(real_exe, exe_dir, version) {
        std::process::exit(code);
    }
    eprintln!("AgentMux runtime not found in: {}\nMake sure the runtime/ folder is intact.", runtime_dir.display());
    std::process::exit(1);
}

/// A start that failed, said where a desktop launch can see it. The macOS and Linux start window is taken down first, or
/// it covers the box (the Windows box takes its own down).
pub(crate) fn show_start_failure(title: &str, body: &str) {
    dismiss_start_window();
    show_repair_notice(title, &plain(body));
}

/// What a box shows of a failure: the system's words without its error number, which the log keeps.
fn plain(body: &str) -> String {
    const OPEN: &str = " (os error ";
    let mut parts = body.split(OPEN);
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        match part.split_once(')') {
            Some((number, after)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit() || b == b'-') => out.push_str(after),
            _ => {
                out.push_str(OPEN);
                out.push_str(part);
            }
        }
    }
    out
}

/// End a start that cannot go on, saying why and where the log is: nothing printed is seen from a desktop launch.
pub(crate) fn end_the_start(code: i32, what: &str) -> ! {
    eprintln!("{what}");
    crate::logging::log(&format!("FATAL: {what}"));
    show_start_failure("AgentMux couldn't start", &format!("{what}{}", crate::logging::log_note()));
    std::process::exit(code);
}

/// Take the macOS and Linux start window down: after a failed start nothing else will, while a box is up.
pub(crate) fn dismiss_start_window() {
    #[cfg(not(target_os = "windows"))]
    if let Some(ready) = std::env::var_os("AGENTMUX_SPLASH_READY_FILE") {
        let _ = std::fs::write(ready, b"");
    }
}

/// Show the repair notice where a desktop launch can see it: a native dialog (Windows MessageBoxW, macOS
/// osascript alert, Linux zenity/kdialog or a notification), falling back to standard error when none is available.
fn show_repair_notice(title: &str, body: &str) {
    #[cfg(target_os = "windows")]
    {
        crate::show_fatal_dialog(title, body);
    }
    #[cfg(target_os = "macos")]
    {
        let shown = std::process::Command::new("/usr/bin/osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display alert (item 1 of argv) message (item 2 of argv) as critical buttons {\"OK\"} default button \"OK\"",
                "-e",
                "end run",
            ])
            .arg(title)
            .arg(body)
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|out| out.status.success());
        if !shown {
            eprintln!("{title}\n\n{body}");
        }
    }
    #[cfg(target_os = "linux")]
    {
        let zenity_title = format!("--title={title}");
        let zenity_text = format!("--text={}", crate::upgrade_linux::pango_escape(body));
        let dialogs: [(&str, Vec<&str>); 2] = [
            ("zenity", vec!["--error", &zenity_title, &zenity_text, "--width=460"]),
            ("kdialog", vec!["--title", title, "--error", body]),
        ];
        for (program, args) in dialogs {
            let mut cmd = std::process::Command::new(program);
            cmd.args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
            match cmd.output() {
                // A program that could not draw the box (no display) exits with an error too: try the next way.
                Ok(out) => match crate::quit_ask::linux_answer(out.status.code(), &String::from_utf8_lossy(&out.stderr)) {
                    Some(_) => return,
                    None => crate::logging::log(&format!("{program} did not show \"{title}\" ({})", out.status)),
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => break,
            }
        }
        let notified = std::process::Command::new("notify-send")
            .args(["--app-name=AgentMux", "--urgency=critical", "--icon=dialog-error", title, body])
            .stdin(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !notified {
            eprintln!("{title}\n\n{body}");
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = title;
        eprintln!("{body}");
    }
}

/// The first file a packaged install needs that is not there: the window program, then the page's files.
fn missing_install_file(real_exe: &Path, dev: bool) -> Option<PathBuf> {
    if !dev && !real_exe.is_file() {
        return Some(real_exe.to_path_buf());
    }
    missing_frontend(real_exe, dev)
}

/// Check the packaged install before the supervisor spawns srv and the host. Returns the launcher's exit code when the
/// install is incomplete and starting the host must not happen.
pub(crate) fn check_before_start(real_exe: &Path, exe_dir: &Path, version: &str) -> Option<i32> {
    let missing = missing_install_file(real_exe, agentmux_common::is_dev_self())?;
    let data_dir = crate::data_dir::resolve_paths(exe_dir, version).ok().map(|p| p.data_dir);
    let installer = data_dir.as_deref().and_then(repair_installer);
    let body = repair_message(&missing, installer.as_deref());
    crate::logging::log(&format!(
        "FATAL: a file of the install is missing: {} — refusing to start",
        missing.display()
    ));
    if let Some(path) = installer.as_deref() {
        crate::logging::log(&format!("repair: run the staged installer again: {}", path.display()));
    }
    show_repair_notice("AgentMux — install incomplete", &body);
    Some(1)
}

/// For Linux tests of what a desktop launch shows: a test runs itself again in a process of its own, with stand-ins for
/// `zenity`, `kdialog` and `notify-send` that write down what they are asked to show.
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod box_probe {
    use std::os::unix::fs::PermissionsExt;

    /// Whether this is that second process, the one that does the thing.
    pub(crate) fn inside() -> bool {
        std::env::var_os("AGENTMUX_TEST_SHOW_NOTICE").is_some()
    }

    /// Runs `test` (`concat!(module_path!(), "::name")`) with `envs`. What the boxes were asked to show, and whether the
    /// start window was told to close.
    pub(crate) fn shown_by(test: &str, envs: &[(&str, &std::path::Path)]) -> (String, bool) {
        let dir = tempfile::tempdir().unwrap();
        for name in ["zenity", "kdialog", "notify-send"] {
            let path = dir.path().join(name);
            std::fs::write(&path, "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$(dirname \"$0\")/shown\"\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let ready = dir.path().join("ready");
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([test.split_once("::").unwrap().1, "--exact"])
            .env("AGENTMUX_TEST_SHOW_NOTICE", "1")
            .env("AGENTMUX_SPLASH_READY_FILE", &ready)
            // What it says is logged under the home folder: not the real one.
            .env("HOME", dir.path())
            .env("PATH", format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap_or_default()))
            .envs(envs.iter().copied())
            .status()
            .unwrap();
        (std::fs::read_to_string(dir.path().join("shown")).unwrap_or_default(), ready.exists())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_box_leaves_out_the_systems_error_number() {
        assert_eq!(super::plain("Error: Permission denied (os error 13)\n\nLog"), "Error: Permission denied\n\nLog");
        assert_eq!(super::plain("a (os error 111) b (os error 5)"), "a b");
        assert_eq!(super::plain("kept (os error unknown) and (os error "), "kept (os error unknown) and (os error ");
    }

    /// Shows a box in a process of its own, with programs that stand in for `zenity`, `kdialog` and `notify-send`, and
    /// says whether the notification was sent. `dialog` is what each of the two dialog programs runs.
    #[cfg(target_os = "linux")]
    fn notified_when_the_dialogs(test: &str, dialog: &str) -> bool {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        for (name, script) in [("zenity", dialog), ("kdialog", dialog), ("notify-send", "touch \"$(dirname \"$0\")/notified\"")] {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let tests = module_path!().split_once("::").unwrap().1;
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([format!("{tests}::{test}").as_str(), "--exact"])
            .env("AGENTMUX_TEST_SHOW_NOTICE", "1")
            .env("PATH", format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap_or_default()))
            .status()
            .unwrap();
        assert!(status.success());
        dir.path().join("notified").exists()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_dialog_that_cannot_open_the_display_leaves_the_notification_to_say_it() {
        if std::env::var_os("AGENTMUX_TEST_SHOW_NOTICE").is_some() {
            show_repair_notice("title", "body");
            return;
        }
        let name = "a_dialog_that_cannot_open_the_display_leaves_the_notification_to_say_it";
        assert!(notified_when_the_dialogs(name, "echo 'cannot open display: ' >&2; exit 1"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_box_the_person_closed_is_not_said_again() {
        if std::env::var_os("AGENTMUX_TEST_SHOW_NOTICE").is_some() {
            show_repair_notice("title", "body");
            return;
        }
        assert!(!notified_when_the_dialogs("a_box_the_person_closed_is_not_said_again", "exit 1"));
    }

    use super::*;

    #[test]
    fn antivirus_is_not_blamed_on_linux_for_the_window_program() {
        assert_eq!(HOST_START_BODY.contains("Antivirus"), !cfg!(target_os = "linux"));
    }

    fn fake_install(root: &Path, with_frontend: bool) -> PathBuf {
        let runtime = root.join("runtime");
        std::fs::create_dir_all(&runtime).unwrap();
        if with_frontend {
            std::fs::create_dir_all(runtime.join("frontend")).unwrap();
            std::fs::write(runtime.join("frontend").join("index.html"), b"<html>").unwrap();
        }
        runtime.join("agentmux-1.2.3.exe")
    }

    #[test]
    fn a_packaged_install_without_index_html_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let real_exe = fake_install(dir.path(), false);
        let missing = missing_frontend(&real_exe, false).expect("missing frontend is detected");
        assert_eq!(missing, dir.path().join("runtime").join("frontend").join("index.html"));
    }

    #[test]
    fn an_install_without_its_window_program_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let real_exe = fake_install(dir.path(), true);
        assert_eq!(missing_install_file(&real_exe, false), Some(real_exe.clone()), "a blocked or removed program");
        std::fs::write(&real_exe, b"program").unwrap();
        assert_eq!(missing_install_file(&real_exe, false), None);
        assert_eq!(missing_install_file(&dir.path().join("not-built-yet"), true), None, "a dev checkout");
    }

    #[test]
    fn a_complete_install_and_a_dev_checkout_pass_the_gate() {
        let dir = tempfile::tempdir().unwrap();
        let real_exe = fake_install(dir.path(), true);
        assert_eq!(missing_frontend(&real_exe, false), None);
        let dev = fake_install(&dir.path().join("dev"), false);
        assert_eq!(missing_frontend(&dev, true), None, "dev builds load the Vite dev server");
    }

    #[test]
    fn the_newest_staged_installer_is_found_for_the_repair_message() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        for (version, name) in [
            ("0.60.9", "AgentMux-0.60.9-x64-setup.exe"),
            ("0.60.10", "AgentMux-0.60.10-x64-setup.exe"),
            ("0.59.0", "setup.exe"),
        ] {
            let folder = data.join("updates").join(version);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(name), b"stub").unwrap();
        }
        let found = repair_installer(&data).expect("staged installer");
        assert_eq!(found, data.join("updates").join("0.60.10").join("AgentMux-0.60.10-x64-setup.exe"));
        assert_eq!(repair_installer(&dir.path().join("empty")), None);
    }

    #[test]
    fn the_repair_installer_is_found_in_a_previous_versions_data_folder() {
        let root = tempfile::tempdir().unwrap();
        let channel = root.path().join("channels").join("stable");
        let old_data = channel.join("versions").join("0.60.84").join("data");
        let installer = old_data
            .join("updates")
            .join("0.60.85")
            .join("AgentMux-0.60.85-x64-setup.exe");
        std::fs::create_dir_all(installer.parent().unwrap()).unwrap();
        std::fs::write(&installer, b"stub").unwrap();
        let new_data = channel.join("versions").join("0.60.85").join("data");
        std::fs::create_dir_all(&new_data).unwrap();
        assert_eq!(repair_installer(&new_data), Some(installer));
    }

    #[test]
    fn the_repair_message_names_the_missing_file_and_the_installer_when_there_is_one() {
        let missing = Path::new(r"C:\install\runtime\frontend\index.html");
        let installer = Path::new(r"C:\data\updates\0.60.10\AgentMux-0.60.10-x64-setup.exe");
        let with_installer = repair_message(missing, Some(installer));
        assert!(with_installer.contains(r"C:\install\runtime\frontend\index.html"), "{with_installer}");
        assert!(with_installer.contains(r"C:\data\updates\0.60.10\AgentMux-0.60.10-x64-setup.exe"), "{with_installer}");
        let without = repair_message(missing, None);
        assert!(without.contains(r"C:\install\runtime\frontend\index.html"), "{without}");
        assert!(without.contains("Reinstall AgentMux"), "{without}");
    }
}
