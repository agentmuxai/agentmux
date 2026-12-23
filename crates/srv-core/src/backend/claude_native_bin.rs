// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Claude Code's native program inside an npm install, and the npm 12 script policy that decides whether it
//! gets there. Split from `cli_install` (which owns where a CLI is installed and the install routine).
//!
//! The `@anthropic-ai/claude-code` wrapper package ships a few-hundred-byte placeholder as `bin/claude.exe` and
//! relies on its postinstall to swap in the real program from a platform package. npm 12 skips dependency
//! install scripts unless the project lists them under `allowScripts`, so the install used to "succeed" with a
//! CLI that could not start. [`write_allow_scripts`] lets the script run; [`put_native_binary_in_place`] is the
//! backstop that does the swap itself, and [`has_native_stub`] is how the rest of the code tells.

use std::path::{Path, PathBuf};

/// The most a placeholder can weigh. The real program is hundreds of megabytes; the placeholder is a
/// few hundred bytes of script.
const NATIVE_STUB_MAX_BYTES: u64 = 4096;

/// What `npm install` leaves as Claude Code's `claude` command: the wrapper package's `bin/claude.exe`.
pub(crate) fn claude_wrapper_bin(dir: &Path) -> PathBuf {
    claude_scope_dir(dir).join("claude-code").join("bin").join("claude.exe")
}

pub(crate) fn claude_scope_dir(dir: &Path) -> PathBuf {
    dir.join("node_modules").join("@anthropic-ai")
}

/// Whether `dir` holds Claude Code's wrapper package with its placeholder still in place of the native
/// program. The package's own postinstall swaps the program in, and npm skips it under `--ignore-scripts`
/// (a setting some environments set outside our control); the shim then runs the placeholder, which
/// prints "claude native binary not installed" and exits 1. A wrapper package whose program was removed since (an
/// antivirus) cannot start either, so it counts too. False for every other provider and for a folder with no
/// wrapper package.
pub fn has_native_stub(dir: &Path) -> bool {
    match std::fs::metadata(claude_wrapper_bin(dir)) {
        Ok(m) => m.is_file() && m.len() < NATIVE_STUB_MAX_BYTES,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound && claude_scope_dir(dir).join("claude-code").join("package.json").is_file(),
    }
}

/// The platform packages that can hold the native program for a machine, best first: the one for its
/// operating system and processor, and on Linux the other C library's as a second choice (a machine
/// whose library the package's own check misjudged). Empty for a platform the packages do not cover.
/// `os` and `arch` are `std::env::consts` values.
pub(crate) fn native_package_names(os: &str, arch: &str, musl_first: bool) -> Vec<String> {
    let os = match os {
        "linux" => "linux",
        "macos" => "darwin",
        "windows" => "win32",
        _ => return Vec::new(),
    };
    let arch = match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return Vec::new(),
    };
    let base = format!("claude-code-{os}-{arch}");
    if os != "linux" {
        return vec![base];
    }
    let musl = format!("{base}-musl");
    if musl_first { vec![musl, base] } else { vec![base, musl] }
}

/// Whether this Linux machine's C library is musl (Alpine): its loader is `/lib/ld-musl-<arch>.so.1`.
fn host_is_musl() -> bool {
    cfg!(target_os = "linux")
        && std::fs::read_dir("/lib")
            .is_ok_and(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("ld-musl-")))
}

/// Put the native program in place of the placeholder: link (or, across disks, copy) the file from the
/// platform package npm installed beside the wrapper over `bin/claude.exe`, which is what the postinstall
/// does. Built beside the placeholder and renamed over it, so a failure part-way leaves the placeholder.
/// `Ok(false)` when no platform package is installed (npm skipped the optional dependency).
pub fn put_native_binary_in_place(dir: &Path) -> std::io::Result<bool> {
    let file = if cfg!(windows) { "claude.exe" } else { "claude" };
    let scope = claude_scope_dir(dir);
    let names = native_package_names(std::env::consts::OS, std::env::consts::ARCH, host_is_musl());
    let Some(src) = names.iter().map(|n| scope.join(n).join(file)).find(|p| p.is_file()) else {
        return Ok(false);
    };
    let dest = claude_wrapper_bin(dir);
    let tmp = dest.with_file_name("claude.exe.agentmux-new");
    let _ = std::fs::remove_file(&tmp);
    if std::fs::hard_link(&src, &tmp).is_err() {
        if let Err(e) = std::fs::copy(&src, &tmp) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(true)
}

/// Make sure an install folder does not lead to the placeholder: when it still does, put the native program in
/// place (see [`put_native_binary_in_place`]). The message is for the person when the program cannot be placed.
/// For the install paths that do not go through `cli_install::install_pinned_cli`.
pub fn finish_native_install(dir: &Path) -> Result<(), String> {
    if !has_native_stub(dir) {
        return Ok(());
    }
    match put_native_binary_in_place(dir) {
        Ok(true) => {
            tracing::warn!(dir = %dir.display(), "npm left Claude Code's placeholder in place (its postinstall did not run); put the native program in place from its platform package");
            Ok(())
        }
        Ok(false) => Err(format!(
            "the Claude CLI installed at {} has no native program: npm skipped its platform package (optional dependencies off?)",
            dir.display()
        )),
        Err(e) => Err(format!("cannot put the Claude CLI's native program in place at {}: {e}", dir.display())),
    }
}

/// The package a `name@version` spec names (`@scope/name@1.2.3` -> `@scope/name`; a bare name is itself).
pub(crate) fn spec_package_name(spec: &str) -> &str {
    match spec.rfind('@') {
        Some(i) if i > 0 => &spec[..i],
        _ => spec,
    }
}

/// npm 12 skips the install scripts of every dependency the project does not list under `allowScripts` in its
/// `package.json` (and says so only in a warning), and refuses the `--allow-scripts` flag for a project install.
/// Claude Code's postinstall is what puts its native program in place of a placeholder, so without it the
/// install "succeeds" and the CLI cannot start. List the packages being installed, which are the ones AgentMux
/// chose to run, in the install folder's `package.json`, keeping whatever else that file holds. npm before 12
/// ignores the field.
pub fn write_allow_scripts(dir: &Path, package: &str) -> std::io::Result<()> {
    let path = dir.join("package.json");
    let mut manifest = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    let allow = manifest
        .as_object_mut()
        .expect("an object")
        .entry("allowScripts")
        .or_insert_with(|| serde_json::json!({}));
    if !allow.is_object() {
        *allow = serde_json::json!({});
    }
    for name in package.split_whitespace().map(spec_package_name) {
        allow
            .as_object_mut()
            .expect("an object")
            .entry(name.to_string())
            .or_insert(serde_json::Value::Bool(true));
    }
    std::fs::write(&path, serde_json::to_vec_pretty(&manifest).map_err(std::io::Error::other)?)
}

#[cfg(test)]
/// `<dir>/node_modules/@anthropic-ai/...` as npm leaves it when the wrapper's postinstall did not run: the
/// placeholder in the wrapper, the real program in this machine's platform package (when `with_platform`).
pub(crate) fn write_wrapper_with_stub(dir: &Path, with_platform: bool) -> Option<PathBuf> {
    let wrapper = claude_wrapper_bin(dir);
    std::fs::create_dir_all(wrapper.parent().unwrap()).unwrap();
    std::fs::write(&wrapper, "echo 'Error: claude native binary not installed.' >&2\nexit 1\n").unwrap();
    if !with_platform {
        return None;
    }
    let name = native_package_names(std::env::consts::OS, std::env::consts::ARCH, false).into_iter().next()?;
    let file = if cfg!(windows) { "claude.exe" } else { "claude" };
    let src = claude_scope_dir(dir).join(name).join(file);
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    std::fs::write(&src, vec![7u8; 8192]).unwrap();
    Some(src)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_platform_package_names_follow_the_wrapper_packages() {
        let names = |os, arch, musl| native_package_names(os, arch, musl);
        assert_eq!(names("linux", "x86_64", false), ["claude-code-linux-x64", "claude-code-linux-x64-musl"]);
        assert_eq!(names("linux", "x86_64", true), ["claude-code-linux-x64-musl", "claude-code-linux-x64"]);
        assert_eq!(names("linux", "aarch64", false), ["claude-code-linux-arm64", "claude-code-linux-arm64-musl"]);
        assert_eq!(names("macos", "aarch64", false), ["claude-code-darwin-arm64"]);
        assert_eq!(names("macos", "x86_64", true), ["claude-code-darwin-x64"]);
        assert_eq!(names("windows", "x86_64", false), ["claude-code-win32-x64"]);
        assert!(names("freebsd", "x86_64", false).is_empty());
        assert!(names("linux", "riscv64", false).is_empty());
    }

    #[test]
    fn a_small_wrapper_program_is_the_placeholder_and_a_big_one_or_none_is_not() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!has_native_stub(tmp.path()), "no wrapper package at all");
        write_wrapper_with_stub(tmp.path(), false);
        assert!(has_native_stub(tmp.path()));
        std::fs::write(claude_wrapper_bin(tmp.path()), vec![0u8; 100_000]).unwrap();
        assert!(!has_native_stub(tmp.path()), "the native program is far bigger than the placeholder");
    }

    #[test]
    fn a_wrapper_package_whose_program_was_removed_cannot_start_either() {
        let tmp = tempfile::tempdir().unwrap();
        let wrapper = claude_scope_dir(tmp.path()).join("claude-code");
        std::fs::create_dir_all(wrapper.join("bin")).unwrap();
        std::fs::write(wrapper.join("package.json"), "{}").unwrap();
        assert!(has_native_stub(tmp.path()), "no program behind the shim");
        assert!(finish_native_install(tmp.path()).is_err(), "nothing to put there: the install fails");
    }

    #[test]
    fn the_native_program_goes_over_the_placeholder_and_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let Some(src) = write_wrapper_with_stub(tmp.path(), true) else { return };
        assert!(put_native_binary_in_place(tmp.path()).unwrap());
        let dest = claude_wrapper_bin(tmp.path());
        assert!(!has_native_stub(tmp.path()));
        assert_eq!(std::fs::read(&dest).unwrap(), std::fs::read(&src).unwrap());
        assert!(!dest.with_file_name("claude.exe.agentmux-new").exists(), "no temporary left behind");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&dest).unwrap().permissions().mode() & 0o111, 0o111, "executable");
        }
    }

    #[test]
    fn finishing_an_install_places_the_program_or_says_why_not() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(finish_native_install(tmp.path()).is_ok(), "nothing to do without the wrapper package");
        let Some(_) = write_wrapper_with_stub(tmp.path(), true) else { return };
        assert!(finish_native_install(tmp.path()).is_ok());
        assert!(!has_native_stub(tmp.path()));
        let bare = tempfile::tempdir().unwrap();
        write_wrapper_with_stub(bare.path(), false);
        let err = finish_native_install(bare.path()).unwrap_err();
        assert!(err.contains("no native program"), "{err}");
    }

    #[test]
    fn without_a_platform_package_the_placeholder_stays_and_nothing_is_claimed() {
        let tmp = tempfile::tempdir().unwrap();
        write_wrapper_with_stub(tmp.path(), false);
        assert!(!put_native_binary_in_place(tmp.path()).unwrap());
        assert!(has_native_stub(tmp.path()));
    }

    #[test]
    fn the_package_a_spec_names_is_found_for_scoped_and_bare_names() {
        assert_eq!(spec_package_name("@anthropic-ai/claude-code@2.1.321"), "@anthropic-ai/claude-code");
        assert_eq!(spec_package_name("@openai/codex"), "@openai/codex");
        assert_eq!(spec_package_name("pi-acp@0.1.0"), "pi-acp");
        assert_eq!(spec_package_name("left-pad"), "left-pad");
    }

    #[test]
    fn the_install_folder_allows_the_scripts_of_the_packages_it_installs() {
        let tmp = tempfile::tempdir().unwrap();
        write_allow_scripts(tmp.path(), "@anthropic-ai/claude-code@2.1.321 pi-acp@0.1.0").unwrap();
        let read = || -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(tmp.path().join("package.json")).unwrap()).unwrap()
        };
        assert_eq!(read()["allowScripts"], serde_json::json!({"@anthropic-ai/claude-code": true, "pi-acp": true}));
        // Run again, and over a package.json npm wrote earlier: nothing else in it is lost, a denial stays.
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"dependencies":{"x":"^1"},"allowScripts":{"pi-acp":false}}"#,
        )
        .unwrap();
        write_allow_scripts(tmp.path(), "@anthropic-ai/claude-code@2.1.321 pi-acp@0.1.0").unwrap();
        assert_eq!(read()["dependencies"], serde_json::json!({"x": "^1"}));
        assert_eq!(read()["allowScripts"]["pi-acp"], serde_json::json!(false));
        assert_eq!(read()["allowScripts"]["@anthropic-ai/claude-code"], serde_json::json!(true));
        // A package.json that is not an object is replaced rather than failing the install.
        std::fs::write(tmp.path().join("package.json"), "[1,2]").unwrap();
        write_allow_scripts(tmp.path(), "a@1").unwrap();
        assert_eq!(read()["allowScripts"], serde_json::json!({"a": true}));
    }
}
