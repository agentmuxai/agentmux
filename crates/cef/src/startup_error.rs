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
        .args(["--app-name=AgentMux", "--urgency=critical", "--icon=dialog-error", title, body])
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
}
