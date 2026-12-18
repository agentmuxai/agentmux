// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tell the person the window process could not start, when the web frontend cannot (the host itself failed, or the
// installed frontend files are missing).

/// Title and body of the notice for a packed host whose bundled frontend is missing.
pub(crate) fn install_incomplete_text(missing: &std::path::Path) -> (String, String) {
    (
        "AgentMux — install incomplete".to_string(),
        format!(
            "AgentMux cannot start because its frontend files are missing:\n\n    {}\n\n\
             The installation is incomplete (for example, an upgrade that stopped partway).\n\n\
             Reinstall AgentMux by running the installer again.",
            missing.display()
        ),
    )
}

/// Tell the person that the installed frontend files are missing. Windows shows a native message box; Linux uses the
/// existing dialog/notification path (one per burst); elsewhere it goes to standard error (the log has it too).
#[cfg(target_os = "windows")]
pub(crate) fn show_install_incomplete(missing: &std::path::Path, _log_dir: &std::path::Path) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let (title, body) = install_incomplete_text(missing);
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let body_w: Vec<u16> = body.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: null parent HWND with valid NUL-terminated wide strings.
    unsafe {
        MessageBoxW(std::ptr::null_mut(), body_w.as_ptr(), title_w.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn show_install_incomplete(missing: &std::path::Path, log_dir: &std::path::Path) {
    let (title, body) = install_incomplete_text(missing);
    let _ = show(&title, &body, log_dir);
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(crate) fn show_install_incomplete(missing: &std::path::Path, _log_dir: &std::path::Path) {
    let (title, body) = install_incomplete_text(missing);
    eprintln!("{title}\n\n{body}");
}

/// Startup gate for the host: a packaged host whose runtime directory has no `frontend/index.html` refuses to start,
/// shows the repair notice and exits 1 instead of opening the per-window "install broken" page. Source-tree dev
/// builds (which load the Vite dev server) pass.
pub(crate) fn install_frontend_gate(is_dev: bool, log_dir: &std::path::Path) {
    if is_dev || agentmux_common::is_dev_self() {
        return;
    }
    let Some(missing) = crate::commands::window::missing_frontend_index() else { return };
    tracing::error!("frontend assets missing at {} — refusing to start the host", missing.display());
    show_install_incomplete(&missing, log_dir);
    std::process::exit(1);
}

/// How a failure notice reaches the person, in the order tried: a dialog (zenity, kdialog), then a desktop notification
/// (`notify-send`, which a minimal Wayland desktop such as Omarchy has when it has no dialog tool), then standard error.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    Dialog,
    Notification,
    StderrOnly,
    /// A notice was shown a moment ago (the launcher restarts the host in a burst): this one went to standard error only.
    Repeat,
}

/// A failure shows one notice per burst of restarts: a second one within this time goes to standard error only.
#[cfg(target_os = "linux")]
const NOTICE_QUIET: std::time::Duration = std::time::Duration::from_secs(120);
#[cfg(target_os = "linux")]
const NOTICE_STAMP: &str = "startup-failure-notice.stamp";

/// The title and body of the notice for a host that could not start. The folder of the host's own logs is in the title
/// (it is where the host wrote, whatever the install): a notification shell may cut the body short (Omarchy's does,
/// after the first line), and the folder is what the person needs.
#[cfg(target_os = "linux")]
pub(crate) fn host_failure_text(exit_code: i32, log_dir: &std::path::Path) -> (String, String) {
    (
        format!("AgentMux could not start: see {}", log_dir.display()),
        format!("CEF init failed, code {exit_code}. A sandbox, userns or AppArmor error: see docs/linux.md."),
    )
}

/// Whether a notice is due: none was shown under `NOTICE_QUIET` ago, by the stamp left in the log folder. A notification
/// shell that ignores the replace hint (Omarchy's mako) would otherwise stack one notice per restart.
#[cfg(target_os = "linux")]
fn notice_due(log_dir: &std::path::Path, now: std::time::SystemTime) -> bool {
    let shown_at = std::fs::metadata(log_dir.join(NOTICE_STAMP)).and_then(|m| m.modified());
    match shown_at.ok().and_then(|t| now.duration_since(t).ok()) {
        Some(age) => age >= NOTICE_QUIET,
        None => true,
    }
}

/// The arguments of `notify-send`. The hint makes a later notice replace an earlier one that is still shown, on a
/// shell that honours it.
#[cfg(target_os = "linux")]
fn notification_args<'a>(title: &'a str, body: &'a str) -> Vec<&'a str> {
    vec!["--app-name=AgentMux", "--urgency=critical", "--icon=dialog-error", "--hint=string:x-canonical-private-synchronous:agentmux-startup-failed", title, body]
}

/// Show `body` under `title` and say how. Never blocks on a notification; a dialog waits for the person. A burst of
/// failures (the launcher's restarts) shows one: `log_dir` holds the stamp that tells.
#[cfg(target_os = "linux")]
pub(crate) fn show(title: &str, body: &str, log_dir: &std::path::Path) -> Shown {
    use std::process::Command;
    if !notice_due(log_dir, std::time::SystemTime::now()) {
        eprintln!("{title}\n\n{body}");
        return Shown::Repeat;
    }
    let stamp = log_dir.join(NOTICE_STAMP);
    let _ = std::fs::write(&stamp, b"");
    let dialog = Command::new("zenity")
        .args(["--error", "--title", title, "--text", body])
        .status()
        .map(|s| s.success() || s.code() == Some(1)) // zenity --error exits 1 on plain dismiss
        .unwrap_or(false)
        || Command::new("kdialog").args(["--title", title, "--error", body]).status().map(|s| s.success()).unwrap_or(false);
    if dialog {
        return Shown::Dialog;
    }
    let notified = Command::new("notify-send")
        .args(notification_args(title, body))
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if notified {
        return Shown::Notification;
    }
    eprintln!("{title}\n\n{body}");
    Shown::StderrOnly
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn with_no_dialog_tool_and_no_notifier_the_text_goes_to_standard_error() {
        // An empty PATH finds none of the tools.
        let dir = tempfile::tempdir().unwrap();
        let saved = std::env::var_os("PATH");
        std::env::set_var("PATH", dir.path());
        let shown = show("title", "body", dir.path());
        let again = show("title", "body", dir.path());
        match saved {
            Some(p) => std::env::set_var("PATH", p),
            None => std::env::remove_var("PATH"),
        }
        assert_eq!(shown, Shown::StderrOnly);
        assert_eq!(again, Shown::Repeat, "the second failure of a burst shows nothing new");
    }
    #[test]
    fn the_log_folder_is_in_the_title_and_a_later_notice_replaces_an_earlier_one() {
        let dir = std::path::Path::new("/home/x/.agentmux/logs");
        let (title, body) = host_failure_text(1, dir);
        assert!(title.contains("/home/x/.agentmux/logs"), "{title}");
        assert!(body.contains("code 1") && !body.contains('\n'), "{body}");
        let args = notification_args(&title, &body);
        assert!(args.iter().any(|a| a.starts_with("--hint=string:x-canonical-private-synchronous:")), "{args:?}");
        assert_eq!(&args[args.len() - 2..], [title.as_str(), body.as_str()]);
    }
    #[test]
    fn a_notice_is_due_only_when_none_was_shown_in_the_last_two_minutes() {
        use std::time::{Duration, SystemTime};
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        assert!(notice_due(dir.path(), now), "no stamp yet");
        std::fs::write(dir.path().join(NOTICE_STAMP), b"").unwrap();
        assert!(!notice_due(dir.path(), now + Duration::from_secs(5)), "a restart seconds later");
        assert!(notice_due(dir.path(), now + Duration::from_secs(121)), "a later failure");
        assert!(notice_due(dir.path(), now - Duration::from_secs(60)), "a stamp from the future (clock moved) never silences");
    }
}
