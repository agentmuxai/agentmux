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
    let updates = data_dir.join("updates");
    let entries = std::fs::read_dir(&updates).ok()?;
    let mut candidates: Vec<(crate::old_versions::Version, PathBuf)> = Vec::new();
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
    candidates
        .into_iter()
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
        .map(|(_, path)| path)
}

/// The repair message shown when the bundled frontend is missing. Names the missing file and, when a staged installer
/// is present, the installer to run again.
pub(crate) fn repair_message(missing: &Path, installer: Option<&Path>) -> String {
    let mut body = format!(
        "AgentMux cannot start because its frontend files are missing:\n\n    {}\n\n\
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

/// Check the packaged install before the supervisor spawns srv and the host. Returns the launcher's exit code when the
/// install is incomplete and starting the host must not happen.
pub(crate) fn check_before_start(real_exe: &Path, exe_dir: &Path, version: &str) -> Option<i32> {
    let missing = missing_frontend(real_exe, agentmux_common::is_dev_self())?;
    let data_dir = crate::data_dir::resolve_paths(exe_dir, version).ok().map(|p| p.data_dir);
    let installer = data_dir.as_deref().and_then(repair_installer);
    let body = repair_message(&missing, installer.as_deref());
    crate::logging::log(&format!(
        "FATAL: frontend assets missing at {} — refusing to start the host",
        missing.display()
    ));
    if let Some(path) = installer.as_deref() {
        crate::logging::log(&format!("repair: run the staged installer again: {}", path.display()));
    }
    crate::show_fatal_dialog("AgentMux — install incomplete", &body);
    Some(1)
}

#[cfg(test)]
mod tests {
    use super::*;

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
