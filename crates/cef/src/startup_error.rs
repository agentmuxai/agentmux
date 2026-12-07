// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Linux: tell the person the window process could not start, when the web frontend cannot (the host itself failed).

/// How a failure notice reaches the person, in the order tried: a dialog (zenity, kdialog), then a desktop notification
/// (`notify-send`, which a minimal Wayland desktop such as Omarchy has when it has no dialog tool), then standard error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    Dialog,
    Notification,
    StderrOnly,
}

/// The log the host writes when it cannot start, as the person is told of it.
pub(crate) const HOST_LOG: &str = "~/.agentmux/logs/cef-debug.log";

/// The title and body of the notice for a host that could not start. The log path is in the title: a notification
/// shell may cut the body short (Omarchy's does, after the first line), and the path is what the person needs.
#[cfg(target_os = "linux")]
pub(crate) fn host_failure_text(exit_code: i32) -> (String, String) {
    (
        format!("AgentMux could not start: see {HOST_LOG}"),
        format!("CEF init failed, code {exit_code}. A sandbox, userns or AppArmor error: see docs/linux.md."),
    )
}

/// The arguments of `notify-send`. The hint makes a later notice replace an earlier one that is still shown, so a
/// launcher that restarts the host does not stack one notice per restart.
#[cfg(target_os = "linux")]
fn notification_args<'a>(title: &'a str, body: &'a str) -> Vec<&'a str> {
    vec!["--app-name=AgentMux", "--urgency=critical", "--icon=dialog-error", "--hint=string:x-canonical-private-synchronous:agentmux-startup-failed", title, body]
}

/// Show `body` under `title` and say how. Never blocks on a notification; a dialog waits for the person.
#[cfg(target_os = "linux")]
pub(crate) fn show(title: &str, body: &str) -> Shown {
    use std::process::Command;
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
        let shown = show("title", "body");
        match saved {
            Some(p) => std::env::set_var("PATH", p),
            None => std::env::remove_var("PATH"),
        }
        assert_eq!(shown, Shown::StderrOnly);
    }
    #[test]
    fn the_log_path_is_in_the_title_and_a_later_notice_replaces_an_earlier_one() {
        let (title, body) = host_failure_text(1);
        assert!(title.contains(HOST_LOG), "{title}");
        assert!(body.contains("code 1") && !body.contains('\n'), "{body}");
        let args = notification_args(&title, &body);
        assert!(args.iter().any(|a| a.starts_with("--hint=string:x-canonical-private-synchronous:")), "{args:?}");
        assert_eq!(&args[args.len() - 2..], [title.as_str(), body.as_str()]);
    }
}
