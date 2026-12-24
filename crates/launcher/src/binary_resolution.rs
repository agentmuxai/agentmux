// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/// The folder this launcher's version runs from. A `setup.exe` install keeps one folder per version, `runtime\<version>\`
/// (`docs/specs/SPEC_RUNTIME_FOLDER_PER_VERSION_2026_12_19.md`): that folder, when it exists, is this version's own, never the
/// newest one found, so a launcher that was running before an upgrade keeps using the folder the upgrade did not touch. Else the
/// flat `runtime\` (a portable folder, or an install made before the per-version layout), else the exe's own folder (the flat
/// dev layout, with no `runtime\`).
pub(crate) fn runtime_dir_for(exe_dir: &std::path::Path, version: &str) -> std::path::PathBuf {
    let rt = exe_dir.join("runtime");
    let versioned = rt.join(version);
    if versioned.is_dir() {
        versioned
    } else if rt.is_dir() {
        rt
    } else {
        exe_dir.to_path_buf()
    }
}

/// Find the CEF host binary in the runtime directory.
/// Tries versioned name first (agentmux-X.Y.Z.exe), then any other
/// agentmux-<digit>... name (an older versioned host), then the old
/// agentmux-cef-X.Y.Z.exe pattern for backwards compat, then plain
/// agentmux-cef.exe (dev mode).
pub(crate) fn find_cef_binary(runtime_dir: &std::path::Path) -> std::path::PathBuf {
    let ext = if cfg!(target_os = "windows") { ".exe" } else { "" };

    let versioned = format!("agentmux-{}{}", env!("CARGO_PKG_VERSION"), ext);
    let versioned_path = runtime_dir.join(&versioned);
    if versioned_path.exists() {
        return versioned_path;
    }

    if let Ok(entries) = std::fs::read_dir(runtime_dir) {
        let prefix = "agentmux-";
        let cef_prefix = "agentmux-cef";
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(prefix)
                // Only a versioned name (agentmux-0.59.9) is a host. Anything
                // else next to the host is a helper or a package script: the
                // .deb and .rpm ship agentmux-install-update in this same
                // directory, and with no digit test it was the one name left
                // after the three exclusions below, so the launcher started
                // it as the window and gave up after three exits (v0.60.3).
                && name[prefix.len()..].starts_with(|c: char| c.is_ascii_digit())
                && !name.starts_with(cef_prefix)
                && !name.starts_with("agentmux-srv")
                // CRITICAL for the flat dev layout (macOS/Linux Phase 1):
                // launcher + host + srv share one dir, so the launcher
                // binary itself matches `agentmux-*`. Without this guard
                // the launcher resolves ITSELF as the host and spawns a
                // recursive launcher fork bomb. On Windows the launcher
                // lives at the root (not in runtime/), so this is a no-op.
                && !name.starts_with("agentmux-launcher")
                && name.ends_with(ext)
            {
                return entry.path();
            }
        }
    }

    let versioned_old = format!("agentmux-cef-{}{}", env!("CARGO_PKG_VERSION"), ext);
    let versioned_old_path = runtime_dir.join(&versioned_old);
    if versioned_old_path.exists() {
        return versioned_old_path;
    }

    runtime_dir.join(format!("agentmux-cef{}", ext))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_folder_is_this_versions_own_then_the_flat_one_then_the_exe_folder() {
        let dir = tempfile::tempdir().unwrap();
        // The flat dev layout: no runtime/ at all.
        assert_eq!(runtime_dir_for(dir.path(), "0.60.88"), dir.path());
        // A portable folder or an install from before the per-version layout: runtime/ with the files in it.
        std::fs::create_dir_all(dir.path().join("runtime")).unwrap();
        assert_eq!(runtime_dir_for(dir.path(), "0.60.88"), dir.path().join("runtime"));
        // The per-version layout: this version's folder, whatever other versions are beside it, newer ones included.
        for v in ["0.60.87", "0.60.88", "0.60.89"] {
            std::fs::create_dir_all(dir.path().join("runtime").join(v)).unwrap();
        }
        assert_eq!(runtime_dir_for(dir.path(), "0.60.88"), dir.path().join("runtime").join("0.60.88"));
        assert_eq!(runtime_dir_for(dir.path(), "0.60.87"), dir.path().join("runtime").join("0.60.87"));
        // A version with no folder falls back to the flat layout, never to a sibling's folder.
        assert_eq!(runtime_dir_for(dir.path(), "0.60.90"), dir.path().join("runtime"));
    }

    #[test]
    fn a_host_in_a_version_folder_is_its_own_versions_host() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("runtime").join(env!("CARGO_PKG_VERSION"));
        std::fs::create_dir_all(&folder).unwrap();
        let ext = if cfg!(target_os = "windows") { ".exe" } else { "" };
        let host = folder.join(format!("agentmux-{}{ext}", env!("CARGO_PKG_VERSION")));
        std::fs::write(&host, b"").unwrap();
        assert_eq!(find_cef_binary(&runtime_dir_for(dir.path(), env!("CARGO_PKG_VERSION"))), host);
    }

    fn touch(dir: &std::path::Path, name: &str) {
        std::fs::write(dir.join(name), b"").unwrap();
    }

    /// The host's name on this platform: Windows falls back to `agentmux-cef.exe`.
    fn host_name() -> String {
        format!("agentmux-cef{}", if cfg!(target_os = "windows") { ".exe" } else { "" })
    }

    /// The installed .deb/.rpm layout: host, launcher, srv and the upgrade
    /// helper side by side. The helper must never be picked as the host.
    #[test]
    fn a_package_helper_next_to_the_host_is_not_the_host() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["agentmux-cef", "agentmux-launcher", "agentmux-install-update", "agentmux-srv-0.60.3-linux.x64"] {
            touch(dir.path(), n);
        }
        assert_eq!(find_cef_binary(dir.path()), dir.path().join(host_name()));
    }

    #[test]
    fn any_agentmux_helper_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["agentmux-cef", "agentmux-bashwrap", "agentmux-mcp", "agentmux-install-update"] {
            touch(dir.path(), n);
        }
        assert_eq!(find_cef_binary(dir.path()), dir.path().join(host_name()));
    }

    #[test]
    fn an_older_versioned_host_is_still_found() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["agentmux-launcher", "agentmux-0.50.1", "agentmux-install-update"] {
            touch(dir.path(), n);
        }
        let ext = if cfg!(target_os = "windows") { ".exe" } else { "" };
        let want = format!("agentmux-0.50.1{ext}");
        // On Windows the name needs the extension to match the scan.
        if ext == ".exe" {
            touch(dir.path(), &want);
        }
        assert_eq!(find_cef_binary(dir.path()), dir.path().join(want));
    }

    #[test]
    fn the_exact_versioned_name_wins() {
        let dir = tempfile::tempdir().unwrap();
        let ext = if cfg!(target_os = "windows") { ".exe" } else { "" };
        let exact = format!("agentmux-{}{ext}", env!("CARGO_PKG_VERSION"));
        for n in [exact.as_str(), "agentmux-0.50.1", "agentmux-cef"] {
            touch(dir.path(), n);
        }
        assert_eq!(find_cef_binary(dir.path()), dir.path().join(exact));
    }
}
