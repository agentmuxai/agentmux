// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading a Windows Scheduled Task's definition with every letter intact.
//!
//! Redirected, `schtasks /Query /XML` writes in the console's OEM code page, which turns a letter outside that page into
//! `?` for good: a task that runs a program under such a profile folder then names a file that is not there. Run after
//! `chcp 65001` in a hidden console of its own, it writes UTF-8.

use std::process::Command;

use crate::win32::NoWindow;

/// Characters `cmd` would act on in a task's name. The product's task names hold none of them.
const CMD_ACTS_ON: [char; 8] = ['"', '%', '!', '^', '&', '|', '<', '>'];

/// The program and its arguments that print task `name`'s XML, under the Windows folder `windows`. Every program is
/// named by its full path: `cmd` would otherwise look in the current folder first. A name `cmd` would act on is asked for
/// without it, in the console's code page.
fn query_xml_argv(windows: &str, name: &str) -> Vec<String> {
    let system32 = format!(r"{}\System32", windows.trim_end_matches('\\'));
    let query = [
        format!(r"{system32}\schtasks.exe"),
        "/Query".into(),
        "/TN".into(),
        name.to_string(),
        "/XML".into(),
    ];
    if name.contains(CMD_ACTS_ON) {
        return query.to_vec();
    }
    let utf8 = [
        format!(r"{system32}\cmd.exe"),
        "/d".into(),
        "/c".into(),
        format!(r"{system32}\chcp.com"),
        "65001".into(),
        ">nul".into(),
        "&".into(),
    ];
    utf8.into_iter().chain(query).collect()
}

/// A command that prints task `name`'s XML as UTF-8 and opens no window. It fails as `schtasks` does when there is no
/// such task.
pub fn query_xml_command(name: &str) -> Command {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let argv = query_xml_argv(&windows, name);
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).no_window();
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tasks_xml_is_asked_for_in_utf8_by_full_paths() {
        assert_eq!(
            query_xml_argv(r"C:\Windows", "AgentMux Headless"),
            [
                r"C:\Windows\System32\cmd.exe",
                "/d",
                "/c",
                r"C:\Windows\System32\chcp.com",
                "65001",
                ">nul",
                "&",
                r"C:\Windows\System32\schtasks.exe",
                "/Query",
                "/TN",
                "AgentMux Headless",
                "/XML"
            ]
        );
    }

    #[test]
    fn a_name_cmd_would_act_on_is_never_handed_to_cmd() {
        assert_eq!(
            query_xml_argv(r"C:\Windows\", "AgentMux (a&calc)"),
            [
                r"C:\Windows\System32\schtasks.exe",
                "/Query",
                "/TN",
                "AgentMux (a&calc)",
                "/XML"
            ]
        );
    }
}
