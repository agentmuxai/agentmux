// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether handing a file to the system's default app would run it, so `fs.open` can ask the person first.
//! By name: what the system runs from a double-click (on Windows, `PATHEXT` and the script hosts). On macOS and
//! Linux also by the file itself: a regular file with an executable bit, whatever it is called.

use std::path::Path;

/// Windows: programs, scripts and the files a script host or launcher runs, besides what `PATHEXT` says.
const WINDOWS: &[&str] = &[
    "exe", "msi", "com", "scr", "bat", "cmd", "ps1", "ps1xml", "psm1", "lnk", "appx", "msix", "appref-ms", "application", "settingcontent-ms", "url",
    "reg", "jar", "msc", "cpl", "pif", "scf", "hta", "vbs", "vbe", "js", "jse", "wsf", "wsh", "py", "pyw", "msp", "appinstaller", "diagcab",
];
const MACOS: &[&str] = &["app", "pkg", "command", "tool", "terminal", "workflow", "jar"];
const LINUX: &[&str] = &["desktop", "run", "appimage", "jar"];

fn listed_in_pathext(extension: &str) -> bool {
    std::env::var("PATHEXT").is_ok_and(|list| list.split(';').any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(extension)))
}

fn named_to_run(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase) else { return false };
    let extension = extension.as_str();
    if cfg!(windows) {
        WINDOWS.contains(&extension) || listed_in_pathext(extension)
    } else if cfg!(target_os = "macos") {
        MACOS.contains(&extension)
    } else {
        LINUX.contains(&extension)
    }
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(_path: &Path) -> bool {
    false
}

/// Whether opening `raw` with the system's default app would run it: the path as given and, through a link, the
/// file it leads to. A path that can't be resolved says no, and the open then fails on its own.
pub fn runs_when_opened(raw: &str) -> bool {
    let Ok(path) = super::resolve_request_path(raw) else { return false };
    let real = std::fs::canonicalize(&path).ok();
    std::iter::once(path.as_path()).chain(real.as_deref()).any(|p| named_to_run(p) || executable(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(dir: &Path, name: &str) -> String {
        let path = dir.join(name);
        std::fs::write(&path, "x").unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn a_document_does_not_run_and_a_program_of_this_system_does() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!runs_when_opened(&made(dir.path(), "notes.txt")));
        assert!(!runs_when_opened(&made(dir.path(), "README")));
        let program = if cfg!(windows) {
            "setup.HTA"
        } else if cfg!(target_os = "macos") {
            "setup.command"
        } else {
            "setup.AppImage"
        };
        assert!(runs_when_opened(&made(dir.path(), program)), "{program}");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_with_the_executable_bit_runs_whatever_it_is_called_and_through_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let tool = made(dir.path(), "tool-without-extension");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(runs_when_opened(&tool));
        let link = dir.path().join("notes.txt");
        std::os::unix::fs::symlink(&tool, &link).unwrap();
        assert!(runs_when_opened(&link.to_string_lossy()));
        // A folder has the bit and is only browsed.
        assert!(!runs_when_opened(&dir.path().to_string_lossy()));
    }
}
