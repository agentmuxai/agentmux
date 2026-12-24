// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How this AgentMux was installed, and which release file upgrades it
//! (`docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md` §4.2).
//!
//! Read from where the running srv binary is, so nothing has to be passed
//! down from the launcher:
//! - Windows portable: srv is in `<folder>/runtime/`, beside
//!   `agentmux-portable.marker`, and `<folder>/agentmux.exe` is the launcher.
//!   `setup.exe` installs the same `runtime/` (marker included), so a folder
//!   with Inno Setup's uninstaller (`unins000.exe`) is a `setup.exe` install;
//! - Microsoft Store: under `WindowsApps`; the Store updates it;
//! - Windows `setup.exe`: any other Windows install;
//! - macOS: inside an `.app` (srv runs nested in it, so the app is the
//!   outermost one); it can only be upgraded in place from a folder the user
//!   can write, not from the mounted `.dmg` or an App-Translocated copy;
//! - Linux: an AppImage (`$APPIMAGE`), a portable folder (the marker), or a
//!   `.deb`/`.rpm` (under `/usr` or `/opt`; dpkg's own file list says which
//!   package manager owns it, and the packages' install helper says whether it can
//!   upgrade itself: `docs/specs/SPEC_LINUX_PACKAGE_UPGRADE_AND_REPOSITORY_2026_10_24.md`).

use std::path::{Path, PathBuf};

const PORTABLE_MARKER: &str = "agentmux-portable.marker";

/// What a `.deb` or `.rpm` ships to install its own updates as root, through
/// polkit (`scripts/agentmux-install-update.sh`).
pub const PACKAGE_HELPER: &str = "/opt/agentmux/bin/agentmux-install-update";

/// dpkg's list of the files the package `agentmux` installed.
const DPKG_FILE_LIST: &str = "/var/lib/dpkg/info/agentmux.list";

/// pacman's database of installed packages: one `<name>-<version>-<release>` folder each, holding a `files` list.
const PACMAN_LOCAL_DB: &str = "/var/lib/pacman/local";

/// The package manager that owns a Linux package install, which is what upgrades it (not the distribution's name).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    Dpkg,
    Rpm,
    Pacman,
}

/// How this AgentMux was installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
    /// A Windows portable folder; `root` holds `agentmux.exe`.
    WindowsPortable { root: PathBuf },
    WindowsSetup,
    WindowsStore,
    /// A macOS app: `app` is the outermost `.app` srv runs inside, and
    /// `blocked` says why it can't be replaced in place (if it can't).
    MacApp { app: PathBuf, blocked: Option<String> },
    LinuxAppImage,
    /// A Linux portable: the release tarball's `AgentMux/` folder, which holds
    /// `agentmux.sh` above `usr/bin/` (or an older folder with the marker).
    LinuxPortable { root: PathBuf },
    /// A `.deb`, `.rpm` or Arch package install: `manager` is the package manager that owns the files.
    LinuxPackage { manager: PackageManager },
    /// AgentMux Headless from the install command: `<base>/<version>/bin/` with a `current` link in `base`, in the
    /// person's own folders (`docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md` §6.1).
    HeadlessUser { base: PathBuf, manager: HeadlessManager },
    /// The same layout under `%ProgramFiles%` (the Windows service): only an administrator writes it.
    HeadlessService { base: PathBuf },
    /// A headless server in a container: the image is the version.
    Container,
    /// A headless server anywhere else (a package, a `cargo run`, a build tree).
    HeadlessOther,
    Unknown,
}

/// How a Headless install is started, which is how the upgrade restarts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadlessManager {
    Systemd,
    Launchd,
    /// The Windows logon task.
    Task,
    /// Started by hand (`agentmux start`): no service definition was found.
    Direct,
}

impl InstallKind {
    /// The name the UI sees.
    pub fn label(&self) -> &'static str {
        match self {
            Self::HeadlessUser { .. } => "headless-user",
            Self::HeadlessService { .. } => "headless-service",
            Self::Container => "container",
            Self::HeadlessOther => "headless-other",
            Self::WindowsPortable { .. } => "windows-portable",
            Self::WindowsSetup => "windows-setup",
            Self::WindowsStore => "windows-store",
            Self::MacApp { .. } => "macos-app",
            Self::LinuxAppImage => "linux-appimage",
            Self::LinuxPortable { .. } => "linux-portable",
            Self::LinuxPackage { .. } => "linux-package",
            Self::Unknown => "unknown",
        }
    }

    /// Whether AgentMux can download and stage this kind's upgrade itself.
    /// The others still open the release page (or the Store).
    pub fn can_download(&self) -> bool {
        self.can_download_with(Path::new(PACKAGE_HELPER).is_file())
    }

    /// [`Self::can_download`], given whether the package's install helper
    /// ([`PACKAGE_HELPER`]) is there: a `.deb` or `.rpm` from before it shipped
    /// can't install an update itself, and keeps the release page.
    pub fn can_download_with(&self, package_helper: bool) -> bool {
        match self {
            Self::MacApp { blocked, .. } => blocked.is_none(),
            Self::LinuxPackage { .. } => package_helper,
            // srv stages the Headless package beside the running version (`update::download`).
            Self::HeadlessUser { .. } => true,
            _ => matches!(
                self,
                Self::WindowsPortable { .. } | Self::WindowsSetup | Self::LinuxPortable { .. } | Self::LinuxAppImage
            ),
        }
    }

    /// Why this install could upgrade itself but can't here (a macOS app that can't be replaced in place), when it
    /// can't: shown beside the button that opens the download page instead.
    pub fn blocked_reason(&self) -> Option<&str> {
        match self {
            Self::MacApp { blocked, .. } => blocked.as_deref(),
            Self::HeadlessService { .. } => Some(
                "it runs as a Windows service, which only an administrator can upgrade: run `agentmux update` in an administrator terminal",
            ),
            Self::Container => Some("it runs in a container, so the image is the version: pull the new image and recreate the container"),
            Self::HeadlessOther => Some("it isn't in the folder the install command makes, so it can't replace itself: run the install command again"),
            _ => None,
        }
    }

    /// The release file that upgrades this kind to `version` on `arch`
    /// (`std::env::consts::ARCH`), as `.github/workflows/build-*.yml` name them.
    pub fn asset_name(&self, version: &str, arch: &str) -> Option<String> {
        self.asset_name_on(version, std::env::consts::OS, arch)
    }

    /// [`Self::asset_name`] for the operating system `os` (`std::env::consts::OS`), so a test can pin it.
    pub fn asset_name_on(&self, version: &str, os: &str, arch: &str) -> Option<String> {
        if matches!(self, Self::HeadlessUser { .. } | Self::HeadlessService { .. }) {
            return headless_package(version, os, arch);
        }
        let x64 = arch == "x86_64";
        match self {
            Self::WindowsPortable { .. } if x64 => Some(format!("agentmux-{version}-x64-portable.7z")),
            Self::WindowsSetup if x64 => Some(format!("AgentMux-{version}-x64-setup.exe")),
            Self::MacApp { .. } if arch == "aarch64" => Some(format!("AgentMux_{version}_arm64.dmg")),
            Self::LinuxAppImage if x64 => Some(format!("AgentMux_{version}_amd64.AppImage")),
            Self::LinuxPortable { .. } if x64 => Some(format!("AgentMux_{version}_amd64-portable.tar.xz")),
            Self::LinuxPackage { manager: PackageManager::Dpkg } if x64 => Some(format!("AgentMux_{version}_amd64.deb")),
            Self::LinuxPackage { manager: PackageManager::Rpm } if x64 => Some(format!("AgentMux-{version}-1.x86_64.rpm")),
            Self::LinuxPackage { manager: PackageManager::Pacman } if x64 => Some(format!("agentmux-{version}-1-x86_64.pkg.tar.zst")),
            _ => None,
        }
    }
}

/// The Headless package for this system as the install command names it (`agentmux-headless-<v>-<os>-<arch>`): `.tar.gz`
/// on Linux and macOS (`x64` or `arm64`), and `-windows-x64.zip`, the only Windows package.
fn headless_package(version: &str, os: &str, arch: &str) -> Option<String> {
    let arch = match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return None,
    };
    match os {
        "linux" | "macos" => Some(format!("agentmux-headless-{version}-{os}-{arch}.tar.gz")),
        "windows" if arch == "x64" => Some(format!("agentmux-headless-{version}-windows-x64.zip")),
        _ => None,
    }
}

/// The folder the install command made (`~/.agentmux/headless`, or `%LOCALAPPDATA%\AgentMux\Headless`; `Headless` or
/// `Headless-<channel>` under `%ProgramFiles%\AgentMux` for the Windows service), found from where srv is:
/// `<base>/<version>/bin/agentmux-srv` beside `bin/agentmux` and `web/index.html`, with a `current` link (on Windows a
/// junction) in `<base>`. `None` for a program anywhere else, so nothing is moved that the command did not make.
/// The same shape `agentmux uninstall` finds (`agentmux_cli::uninstall::install_of`).
pub(crate) fn headless_base_of(exe: &Path, os: &str) -> Option<PathBuf> {
    let bin = exe.parent()?;
    if bin.file_name()? != "bin" {
        return None;
    }
    let version_dir = bin.parent()?;
    let program = if os == "windows" { "agentmux.exe" } else { "agentmux" };
    if !bin.join(program).is_file() || !version_dir.join("web").join("index.html").is_file() {
        return None;
    }
    let base = version_dir.parent()?;
    let (name, above) = (base.file_name()?.to_str()?, base.parent()?.file_name()?.to_str()?);
    let layout = if os == "windows" {
        above.eq_ignore_ascii_case("AgentMux") && (name.eq_ignore_ascii_case("Headless") || name.to_ascii_lowercase().starts_with("headless-"))
    } else {
        matches!(name, "headless" | "server") && above == ".agentmux"
    };
    (layout && base.join("current").symlink_metadata().is_ok()).then(|| base.to_path_buf())
}

/// Whether `base` is the Windows service's folder, under `%ProgramFiles%` (`Program Files` or `Program Files (x86)`),
/// where only an administrator writes.
fn is_program_files(base: &Path) -> bool {
    base.to_string_lossy().replace('\\', "/").to_ascii_lowercase().contains("/program files")
}

/// The default channel's name in a service definition (`agentmux_cli::DEFAULT_CHANNEL`).
const HEADLESS_CHANNEL: &str = "headless";

/// How the Headless install of `channel` for the person at `home` is started: by the service definition `agentmux setup`
/// wrote (`agentmux_cli::service::file_path`), else by hand.
fn headless_manager(os: &str, home: &Path, channel: &str) -> HeadlessManager {
    let plain = channel == HEADLESS_CHANNEL;
    let (manager, file) = match os {
        "linux" => {
            let unit = if plain { "agentmux.service".to_string() } else { format!("agentmux-{channel}.service") };
            (HeadlessManager::Systemd, home.join(".config").join("systemd").join("user").join(unit))
        }
        "macos" => {
            let label = if plain { "ai.agentmux.server".to_string() } else { format!("ai.agentmux.server.{channel}") };
            (HeadlessManager::Launchd, home.join("Library").join("LaunchAgents").join(format!("{label}.plist")))
        }
        "windows" => {
            let task = if plain { "AgentMux Headless".to_string() } else { format!("AgentMux Headless ({channel})") };
            (HeadlessManager::Task, home.join(".agentmux").join("headless-tasks").join(format!("{task}.xml")))
        }
        _ => return HeadlessManager::Direct,
    };
    if file.is_file() { manager } else { HeadlessManager::Direct }
}

/// Whether this headless srv runs in a container: the hint in the environment, or the runtime's own marker at the root of
/// a Linux file system.
fn in_container(os: &str, hint: bool, marker: impl Fn(&str) -> bool) -> bool {
    hint || (os == "linux" && ["/.dockerenv", "/run/.containerenv"].iter().any(|m| marker(m)))
}

/// The kind for a headless srv at `exe`: an install made by the install command (a service under `%ProgramFiles%`
/// or the person's own), else a container, else some other place. The install command's layout comes first: the
/// Headless package in a container (a test harness, a distribution box) still moves its own `current` link.
fn detect_headless(exe: &Path, os: &str, home: &Path, channel: &str, container: bool) -> InstallKind {
    match headless_base_of(exe, os) {
        Some(base) if os == "windows" && is_program_files(&base) => InstallKind::HeadlessService { base },
        Some(base) => InstallKind::HeadlessUser { manager: headless_manager(os, home, channel), base },
        None if container => InstallKind::Container,
        None => InstallKind::HeadlessOther,
    }
}

/// Whether `dir` holds Inno Setup's uninstaller (`unins000.exe`, or
/// `unins001.exe`… when one was already there): a `setup.exe` install.
pub fn has_uninstaller(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.filter_map(|e| e.ok()).any(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("unins") && name.ends_with(".exe")
        })
    })
}

/// The folder of a `setup.exe` install that holds `dir`, srv's own folder: `{app}\runtime\<version>\` (one folder per
/// version) or `{app}\runtime\` (an install from before that), with the uninstaller and the root launcher in `{app}`.
fn setup_app_of(dir: Option<&Path>) -> Option<PathBuf> {
    let parent = dir?.parent()?;
    let up = |app: &Path| has_uninstaller(app) && app.join("agentmux.exe").is_file();
    if up(parent) {
        return Some(parent.to_path_buf());
    }
    // One level deeper only through a folder named `runtime`, so no other layout is taken for a setup install.
    let grand = parent.parent()?;
    (parent.file_name().is_some_and(|n| n == "runtime") && up(grand)).then(|| grand.to_path_buf())
}

/// The kind for an srv binary at `exe` on `os` (`std::env::consts::OS`).
fn detect_at(exe: &Path, os: &str, appimage: bool, package_manager: PackageManager) -> InstallKind {
    let dir = exe.parent();
    let portable_root = dir
        .filter(|d| d.join(PORTABLE_MARKER).is_file())
        .and_then(|d| d.parent())
        .map(Path::to_path_buf);
    let text = exe.to_string_lossy().replace('\\', "/");
    match os {
        "windows" => {
            if text.to_ascii_lowercase().contains("/windowsapps/") {
                InstallKind::WindowsStore
            } else if let Some(root) =
                portable_root.filter(|r| r.join("agentmux.exe").is_file() && !has_uninstaller(r))
            {
                InstallKind::WindowsPortable { root }
            } else if setup_app_of(dir).is_some() {
                // srv is in `{app}\runtime\<version>\` (or, in an install from before that layout, `{app}\runtime\`);
                // the launcher checks the same uninstaller.
                InstallKind::WindowsSetup
            } else {
                InstallKind::Unknown
            }
        }
        "macos" if text.contains(".app/Contents/") => mac_app(exe),
        // The release tarball: `AgentMux/agentmux.sh` above srv's `usr/bin/`.
        "linux" if dir.is_some_and(|d| d.ends_with("usr/bin")) && linux_portable_root(exe).is_some() => {
            InstallKind::LinuxPortable { root: linux_portable_root(exe).unwrap_or_default() }
        }
        "linux" if appimage => InstallKind::LinuxAppImage,
        "linux" => match portable_root {
            Some(root) => InstallKind::LinuxPortable { root },
            None if text.starts_with("/usr/") || text.starts_with("/opt/") => InstallKind::LinuxPackage { manager: package_manager },
            None => InstallKind::Unknown,
        },
        _ => InstallKind::Unknown,
    }
}

/// The `.app` srv at `exe` belongs to, by the bundle layout: srv runs in a
/// helper app nested in `AgentMux.app/Contents/Helpers/`
/// (`runtime_mode::app_bundle_of`).
pub fn outermost_app(exe: &Path) -> Option<PathBuf> {
    agentmux_common::runtime_mode::app_bundle_of(exe)
}

/// Why `app` can't be replaced in place, if it can't. `read_only` is whether
/// its volume is mounted read-only (a `.dmg` it was run straight from);
/// `parent_writable` whether the user can write the folder that holds it.
fn replace_blocker(app: &Path, read_only: bool, parent_writable: bool) -> Option<String> {
    if read_only {
        return Some(format!("{} is on a read-only volume (run from the .dmg?); drag it to Applications first", app.display()));
    }
    // Gatekeeper's App Translocation runs a quarantined app from a random
    // read-only mount, so what's replaced there would not be the real app.
    if app.to_string_lossy().contains("/AppTranslocation/") {
        return Some(format!("{} is App-Translocated; move it to Applications and open it from there", app.display()));
    }
    if !parent_writable {
        return Some(format!("the folder holding {} isn't writable by this user", app.display()));
    }
    None
}

/// Whether the volume holding `path` is mounted read-only.
// `MNT_RDONLY` is BSD's (macOS included), not Linux's; only macOS asks.
#[cfg(target_os = "macos")]
fn on_read_only_volume(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return true };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a NUL-terminated path and `st` a zeroed statfs the call fills.
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return true;
    }
    (st.f_flags as u64) & (libc::MNT_RDONLY as u64) != 0
}

#[cfg(not(target_os = "macos"))]
fn on_read_only_volume(_: &Path) -> bool {
    false
}

/// Whether this user can create and remove entries in `dir`.
#[cfg(unix)]
fn writable_dir(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(dir.as_os_str().as_bytes())
        // SAFETY: `c` is a NUL-terminated path.
        .is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) } == 0)
}

#[cfg(not(unix))]
fn writable_dir(_: &Path) -> bool {
    true
}

/// The macOS app srv at `exe` runs in, and whether it can be replaced in place.
fn mac_app(exe: &Path) -> InstallKind {
    let app = outermost_app(exe).unwrap_or_else(|| exe.to_path_buf());
    let parent = app.parent().unwrap_or(&app);
    // Whoever else can rename entries beside the app could swap a checked
    // bundle during the launcher's swap; the launcher refuses the same.
    let blocked = replace_blocker(&app, on_read_only_volume(&app), writable_dir(parent))
        .or_else(|| agentmux_common::runtime_mode::folder_others_can_change(parent).map(|who| format!("{who}; drag AgentMux to Applications first")))
        // The launcher refuses the same: the old app goes to the Trash, and moving a folder takes write access to it.
        .or_else(|| (app.is_dir() && !writable_dir(&app)).then(|| format!("{} was installed by another account, so this user can't move it", app.display())));
    if let Some(reason) = &blocked {
        tracing::info!(app = %app.display(), "update: this AgentMux can't upgrade itself in place: {reason}");
    }
    InstallKind::MacApp { app, blocked }
}

/// The Linux portable folder above srv at `exe` (`AgentMux/usr/bin/srv`):
/// the one holding `agentmux.sh`.
pub fn linux_portable_root(exe: &Path) -> Option<PathBuf> {
    let root = exe.parent()?.parent()?.parent()?;
    root.join("agentmux.sh").is_file().then(|| root.to_path_buf())
}

/// Whether dpkg installed the file at `exe`, by its file list for the package
/// `agentmux`. The package manager that owns the install is what upgrades it,
/// not the distribution's name: an rpm can sit on a Debian system and the reverse.
fn owned_by_dpkg(exe: &Path, file_list: &Path) -> bool {
    std::fs::read_to_string(file_list).is_ok_and(|list| list.lines().any(|l| Path::new(l) == exe))
}

/// Whether pacman installed the file at `exe`: a package `agentmux` in `local_db` whose `files` list (paths relative to `/`,
/// under a `%FILES%` heading) names it.
fn owned_by_pacman(exe: &Path, local_db: &Path) -> bool {
    let Ok(rel) = exe.strip_prefix("/") else { return false };
    let Ok(entries) = std::fs::read_dir(local_db) else { return false };
    entries.filter_map(|e| e.ok()).any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        // `agentmux-<version>-<release>`: the version starts with a digit, so `agentmux-bin-...` is another package.
        let is_ours = name.strip_prefix("agentmux-").is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
        is_ours && std::fs::read_to_string(e.path().join("files")).is_ok_and(|list| list.lines().any(|l| Path::new(l) == rel))
    })
}

/// The package manager that owns the install at `exe`: dpkg or pacman by their own file lists, else an `.rpm`.
fn package_manager_of(exe: &Path, dpkg_list: &Path, pacman_db: &Path) -> PackageManager {
    if owned_by_dpkg(exe, dpkg_list) {
        PackageManager::Dpkg
    } else if owned_by_pacman(exe, pacman_db) {
        PackageManager::Pacman
    } else {
        PackageManager::Rpm
    }
}

/// How the running AgentMux was installed.
pub fn detect() -> InstallKind {
    let Ok(exe) = std::env::current_exe() else { return InstallKind::Unknown };
    // A server that is not the desktop's has its own kinds; the desktop's srv never is.
    if agentmux_common::server_kind::caps().version_install_kind != agentmux_common::server_kind::InstallLabels::Desktop {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
        let hint = std::env::var_os("AGENTMUX_CONTAINER").is_some_and(|v| !v.is_empty());
        let container = in_container(std::env::consts::OS, hint, |m| Path::new(m).exists());
        return detect_headless(&exe, std::env::consts::OS, &home, &crate::backend::reactive::registry::local_channel_id(), container);
    }
    detect_at(
        &exe,
        std::env::consts::OS,
        agentmux_common::runtime_mode::running_appimage(&exe).is_some(),
        package_manager_of(&exe, Path::new(DPKG_FILE_LIST), Path::new(PACMAN_LOCAL_DB)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn portable(root: &Path) -> PathBuf {
        let runtime = root.join("runtime");
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::write(runtime.join(PORTABLE_MARKER), b"").unwrap();
        std::fs::write(root.join("agentmux.exe"), b"").unwrap();
        runtime.join("agentmux-srv-0.59.26-windows.x64.exe")
    }

    #[test]
    fn windows_installs_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("agentmux-0.59.26-x64-portable");
        let exe = portable(&root);
        assert_eq!(detect_at(&exe, "windows", false, PackageManager::Rpm), InstallKind::WindowsPortable { root });
        let store = Path::new(r"C:\Program Files\WindowsApps\AgentMux.AgentMux_0.59.26.0_x64__vqr1k32tkfk4y\runtime\srv.exe");
        assert_eq!(detect_at(store, "windows", false, PackageManager::Rpm), InstallKind::WindowsStore);
        // Neither a portable nor an install with the uninstaller: not one
        // AgentMux knows how to upgrade (the launcher would refuse it).
        let other = Path::new(r"C:\Users\u\AppData\Local\Programs\AgentMux\runtime\srv.exe");
        assert_eq!(detect_at(other, "windows", false, PackageManager::Rpm), InstallKind::Unknown);
        // setup.exe ships the portable's runtime/, marker and all: its
        // uninstaller is what tells the two apart.
        let installed = dir.path().join("Programs/AgentMux");
        let exe = portable(&installed);
        std::fs::write(installed.join("unins000.exe"), b"").unwrap();
        assert_eq!(detect_at(&exe, "windows", false, PackageManager::Rpm), InstallKind::WindowsSetup);
        // One folder per version: srv is in `runtime/<version>/`, with the marker beside it.
        let versioned = dir.path().join("Programs/AgentMuxVersioned");
        std::fs::create_dir_all(versioned.join("runtime").join("0.60.88")).unwrap();
        std::fs::write(versioned.join("runtime").join("0.60.88").join(PORTABLE_MARKER), b"").unwrap();
        std::fs::write(versioned.join("agentmux.exe"), b"").unwrap();
        let exe = versioned.join("runtime").join("0.60.88").join("agentmux-srv-0.60.88-windows.x64.exe");
        assert_eq!(detect_at(&exe, "windows", false, PackageManager::Rpm), InstallKind::Unknown, "no uninstaller: not an install");
        std::fs::write(versioned.join("unins000.exe"), b"").unwrap();
        assert_eq!(detect_at(&exe, "windows", false, PackageManager::Rpm), InstallKind::WindowsSetup);
        // A folder that is not `runtime` between srv and the install is not taken for one.
        let odd = dir.path().join("Programs/AgentMuxOdd");
        std::fs::create_dir_all(odd.join("elsewhere").join("0.60.88")).unwrap();
        std::fs::write(odd.join("agentmux.exe"), b"").unwrap();
        std::fs::write(odd.join("unins000.exe"), b"").unwrap();
        let exe = odd.join("elsewhere").join("0.60.88").join("agentmux-srv-0.60.88-windows.x64.exe");
        assert_eq!(detect_at(&exe, "windows", false, PackageManager::Rpm), InstallKind::Unknown);
    }

    #[test]
    fn mac_and_linux_installs_are_told_apart() {
        let app = Path::new("/Applications/AgentMux.app/Contents/Helpers/AgentMux Server.app/Contents/MacOS/srv");
        assert!(matches!(detect_at(app, "macos", false, PackageManager::Rpm), InstallKind::MacApp { app, .. } if app == Path::new("/Applications/AgentMux.app")));
        let bin = Path::new("/tmp/.mount_AgentM/usr/bin/agentmux-srv");
        assert_eq!(detect_at(bin, "linux", true, PackageManager::Dpkg), InstallKind::LinuxAppImage);
        let deb = Path::new("/opt/AgentMux/agentmux-srv");
        assert_eq!(detect_at(deb, "linux", false, PackageManager::Dpkg), InstallKind::LinuxPackage { manager: PackageManager::Dpkg });
        let dir = tempfile::tempdir().unwrap();
        let exe = portable(dir.path());
        assert_eq!(detect_at(&exe, "linux", false, PackageManager::Rpm), InstallKind::LinuxPortable { root: dir.path().to_path_buf() });
        // The release tarball: `AgentMux/agentmux.sh` above `usr/bin/`, no
        // marker. It wins over an `APPIMAGE` a pane passed down.
        let tarball = tempfile::tempdir().unwrap();
        let root = tarball.path().join("AgentMux");
        std::fs::create_dir_all(root.join("usr/bin")).unwrap();
        std::fs::write(root.join("agentmux.sh"), b"").unwrap();
        let srv = root.join("usr/bin/agentmux-srv-0.59.30-linux.x64");
        for appimage in [false, true] {
            assert_eq!(detect_at(&srv, "linux", appimage, PackageManager::Dpkg), InstallKind::LinuxPortable { root: root.clone() });
        }
        assert!(InstallKind::LinuxPortable { root }.can_download() && InstallKind::LinuxAppImage.can_download());
    }

    #[test]
    fn a_package_downloads_only_with_the_install_helper() {
        let deb = InstallKind::LinuxPackage { manager: PackageManager::Dpkg };
        assert!(deb.can_download_with(true));
        assert!(!deb.can_download_with(false), "a package from before the helper shipped keeps the release page");
        assert!(InstallKind::LinuxPackage { manager: PackageManager::Rpm }.can_download_with(true));
        assert!(InstallKind::LinuxAppImage.can_download_with(false), "the other kinds don't look for it");
    }

    #[test]
    fn dpkg_owns_what_its_file_list_names() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("agentmux.list");
        std::fs::write(&list, "/.\n/opt\n/opt/agentmux/bin/agentmux-srv-0.60.1-linux.x64\n/usr/bin/agentmux\n").unwrap();
        assert!(owned_by_dpkg(Path::new("/opt/agentmux/bin/agentmux-srv-0.60.1-linux.x64"), &list));
        // Another version's file, or no list at all (an rpm install, or no dpkg).
        assert!(!owned_by_dpkg(Path::new("/opt/agentmux/bin/agentmux-srv-0.60.0-linux.x64"), &list));
        assert!(!owned_by_dpkg(Path::new("/opt/agentmux/bin/agentmux-srv-0.60.1-linux.x64"), &dir.path().join("missing")));
    }

    /// pacman's `local/agentmux-<version>-<release>/files`: headings, then paths relative to `/`.
    fn pacman_package(db: &Path, folder: &str, files: &str) {
        std::fs::create_dir_all(db.join(folder)).unwrap();
        std::fs::write(db.join(folder).join("files"), files).unwrap();
    }

    #[test]
    fn pacman_owns_what_the_agentmux_package_lists() {
        let dir = tempfile::tempdir().unwrap();
        let srv = Path::new("/opt/agentmux/bin/agentmux-srv-0.60.1-linux.x64");
        assert!(!owned_by_pacman(srv, &dir.path().join("missing")), "no pacman: nothing is owned");
        assert!(!owned_by_pacman(srv, dir.path()), "an empty database owns nothing");
        // Another package that happens to list the path is not this package.
        pacman_package(dir.path(), "agentmux-bin-0.60.1-1", "%FILES%\nopt/agentmux/bin/agentmux-srv-0.60.1-linux.x64\n");
        assert!(!owned_by_pacman(srv, dir.path()), "agentmux-bin is a different package name");
        pacman_package(dir.path(), "agentmux-0.60.1-1", "%FILES%\nopt/\nopt/agentmux/\nopt/agentmux/bin/agentmux-srv-0.60.1-linux.x64\nusr/bin/agentmux\n");
        assert!(owned_by_pacman(srv, dir.path()));
        assert!(!owned_by_pacman(Path::new("/opt/agentmux/bin/agentmux-srv-0.60.0-linux.x64"), dir.path()), "another version's file");
    }

    #[test]
    fn the_package_manager_is_the_one_whose_list_names_the_file_and_an_rpm_otherwise() {
        let dir = tempfile::tempdir().unwrap();
        let srv = Path::new("/opt/agentmux/bin/agentmux-srv-0.60.1-linux.x64");
        let dpkg = dir.path().join("agentmux.list");
        let db = dir.path().join("local");
        // An Arch install is never offered an `.rpm`.
        assert_eq!(package_manager_of(srv, &dpkg, &db), PackageManager::Rpm, "neither list: the rpm fallback, as before");
        pacman_package(&db, "agentmux-0.60.1-1", "%FILES%\nopt/agentmux/bin/agentmux-srv-0.60.1-linux.x64\n");
        assert_eq!(package_manager_of(srv, &dpkg, &db), PackageManager::Pacman);
        std::fs::write(&dpkg, "/opt/agentmux/bin/agentmux-srv-0.60.1-linux.x64\n").unwrap();
        assert_eq!(package_manager_of(srv, &dpkg, &db), PackageManager::Dpkg, "dpkg's own list wins");
        assert_eq!(
            detect_at(srv, "linux", false, PackageManager::Pacman),
            InstallKind::LinuxPackage { manager: PackageManager::Pacman }
        );
    }

    #[test]
    fn each_kind_names_the_release_file_ci_publishes() {
        let p = InstallKind::WindowsPortable { root: PathBuf::new() };
        assert_eq!(p.asset_name("0.59.27", "x86_64").as_deref(), Some("agentmux-0.59.27-x64-portable.7z"));
        assert_eq!(p.asset_name("0.59.27", "aarch64"), None);
        assert_eq!(InstallKind::MacApp { app: PathBuf::new(), blocked: None }.asset_name("0.59.27", "aarch64").as_deref(), Some("AgentMux_0.59.27_arm64.dmg"));
        assert_eq!(InstallKind::WindowsStore.asset_name("0.59.27", "x86_64"), None);
        assert_eq!(
            InstallKind::LinuxPackage { manager: PackageManager::Rpm }.asset_name("0.59.27", "x86_64").as_deref(),
            Some("AgentMux-0.59.27-1.x86_64.rpm")
        );
        assert_eq!(
            InstallKind::LinuxPackage { manager: PackageManager::Pacman }.asset_name("0.59.27", "x86_64").as_deref(),
            Some("agentmux-0.59.27-1-x86_64.pkg.tar.zst")
        );
        assert_eq!(InstallKind::LinuxPackage { manager: PackageManager::Pacman }.asset_name("0.59.27", "aarch64"), None);
        assert!(p.can_download());
        assert!(InstallKind::WindowsSetup.can_download());
        assert!(!InstallKind::WindowsStore.can_download());
    }

    /// A Headless install laid out like the package: `<root>/<version>/{bin/agentmux,bin/agentmux-srv,web/index.html}` and a
    /// `current` entry in `<root>`; returns the path of srv.
    fn headless_install(root: &Path, program: &str, srv: &str) -> PathBuf {
        let version = root.join("0.60.54");
        std::fs::create_dir_all(version.join("bin")).unwrap();
        std::fs::create_dir_all(version.join("web")).unwrap();
        std::fs::write(version.join("bin").join(program), b"").unwrap();
        std::fs::write(version.join("bin").join(srv), b"").unwrap();
        std::fs::write(version.join("web").join("index.html"), b"").unwrap();
        // A plain file stands for the link: only its presence is asked.
        std::fs::write(root.join("current"), b"").unwrap();
        version.join("bin").join(srv)
    }

    #[test]
    fn the_install_commands_folder_is_a_headless_user_install_and_its_manager_is_read_from_the_definition() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".agentmux").join("headless");
        let exe = headless_install(&root, "agentmux", "agentmux-srv");
        let direct = detect_headless(&exe, "linux", home.path(), "headless", false);
        assert_eq!(direct, InstallKind::HeadlessUser { base: root.clone(), manager: HeadlessManager::Direct });
        // The unit `agentmux setup --service` writes, for the default channel and for another.
        let units = home.path().join(".config").join("systemd").join("user");
        std::fs::create_dir_all(&units).unwrap();
        std::fs::write(units.join("agentmux.service"), b"").unwrap();
        assert_eq!(detect_headless(&exe, "linux", home.path(), "headless", false), InstallKind::HeadlessUser { base: root.clone(), manager: HeadlessManager::Systemd });
        assert_eq!(detect_headless(&exe, "linux", home.path(), "work", false), InstallKind::HeadlessUser { base: root.clone(), manager: HeadlessManager::Direct });
        std::fs::write(units.join("agentmux-work.service"), b"").unwrap();
        assert!(matches!(detect_headless(&exe, "linux", home.path(), "work", false), InstallKind::HeadlessUser { manager: HeadlessManager::Systemd, .. }));
        // macOS reads the plist, never the unit.
        let agents = home.path().join("Library").join("LaunchAgents");
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(agents.join("ai.agentmux.server.plist"), b"").unwrap();
        assert!(matches!(detect_headless(&exe, "macos", home.path(), "headless", false), InstallKind::HeadlessUser { manager: HeadlessManager::Launchd, .. }));
        // The kind is what the UI shows: a user install downloads and has nothing blocking it.
        let kind = detect_headless(&exe, "linux", home.path(), "headless", false);
        assert_eq!(kind.label(), "headless-user");
        assert!(kind.can_download() && kind.blocked_reason().is_none());
    }

    #[test]
    fn a_headless_program_must_sit_in_the_package_layout_under_a_named_folder() {
        let home = tempfile::tempdir().unwrap();
        // Right shape, wrong folder name: not the install command's.
        let elsewhere = home.path().join("tools").join("agentmux");
        let exe = headless_install(&elsewhere, "agentmux", "agentmux-srv");
        assert_eq!(detect_headless(&exe, "linux", home.path(), "headless", false), InstallKind::HeadlessOther);
        // The right folder without `current` (an unpacked copy), or without the web files.
        let root = home.path().join(".agentmux").join("headless");
        let exe = headless_install(&root, "agentmux", "agentmux-srv");
        std::fs::remove_file(root.join("current")).unwrap();
        assert_eq!(detect_headless(&exe, "linux", home.path(), "headless", false), InstallKind::HeadlessOther);
        std::fs::write(root.join("current"), b"").unwrap();
        std::fs::remove_file(root.join("0.60.54").join("web").join("index.html")).unwrap();
        assert_eq!(detect_headless(&exe, "linux", home.path(), "headless", false), InstallKind::HeadlessOther);
        // A desktop-shaped path is no Headless install.
        let desktop = Path::new("/opt/AgentMux/agentmux-srv");
        assert_eq!(detect_headless(desktop, "linux", home.path(), "headless", false), InstallKind::HeadlessOther);
    }

    #[test]
    fn the_windows_service_folder_is_told_from_the_persons_own() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("AppData").join("Local").join("AgentMux").join("Headless");
        let exe = headless_install(&own, "agentmux.exe", "agentmux-srv.exe");
        assert!(matches!(detect_headless(&exe, "windows", dir.path(), "headless", false), InstallKind::HeadlessUser { manager: HeadlessManager::Direct, .. }));
        let service = dir.path().join("Program Files").join("AgentMux").join("Headless");
        let exe = headless_install(&service, "agentmux.exe", "agentmux-srv.exe");
        let kind = detect_headless(&exe, "windows", dir.path(), "headless", false);
        assert_eq!(kind, InstallKind::HeadlessService { base: service });
        assert_eq!(kind.label(), "headless-service");
        assert!(!kind.can_download());
        assert!(kind.blocked_reason().unwrap().contains("administrator"));
        // A channel's service folder is `Headless-<channel>`.
        let other = dir.path().join("Program Files (x86)").join("AgentMux").join("Headless-work");
        let exe = headless_install(&other, "agentmux.exe", "agentmux-srv.exe");
        assert!(matches!(detect_headless(&exe, "windows", dir.path(), "work", false), InstallKind::HeadlessService { .. }));
    }

    #[test]
    fn a_headless_server_outside_the_layout_is_a_container_or_another_place_and_says_what_to_do() {
        let home = tempfile::tempdir().unwrap();
        let image = Path::new("/usr/local/bin/agentmux-srv");
        let container = detect_headless(image, "linux", home.path(), "headless", true);
        assert_eq!((container.clone(), container.label()), (InstallKind::Container, "container"));
        assert!(container.blocked_reason().unwrap().contains("pull the new image"));
        let other = detect_headless(image, "linux", home.path(), "headless", false);
        assert!(other.blocked_reason().unwrap().contains("install command"));
        assert!(!container.can_download() && !other.can_download());
        // The package layout wins over a container: the harness's install moves its own `current` link.
        let root = home.path().join(".agentmux").join("headless");
        let exe = headless_install(&root, "agentmux", "agentmux-srv");
        assert!(matches!(detect_headless(&exe, "linux", home.path(), "headless", true), InstallKind::HeadlessUser { .. }));
    }

    #[test]
    fn a_container_is_the_hint_or_the_runtimes_marker_on_linux() {
        assert!(in_container("linux", true, |_| false));
        assert!(in_container("linux", false, |m| m == "/.dockerenv"));
        assert!(in_container("linux", false, |m| m == "/run/.containerenv"));
        assert!(!in_container("linux", false, |_| false));
        // The markers are Linux's; another system's `/.dockerenv` means nothing.
        assert!(!in_container("macos", false, |_| true));
    }

    #[test]
    fn the_headless_package_is_the_one_the_manifest_names_for_this_system() {
        let user = InstallKind::HeadlessUser { base: PathBuf::new(), manager: HeadlessManager::Direct };
        let service = InstallKind::HeadlessService { base: PathBuf::new() };
        for kind in [&user, &service] {
            assert_eq!(kind.asset_name_on("0.60.55", "linux", "x86_64").as_deref(), Some("agentmux-headless-0.60.55-linux-x64.tar.gz"));
            assert_eq!(kind.asset_name_on("0.60.55", "linux", "aarch64").as_deref(), Some("agentmux-headless-0.60.55-linux-arm64.tar.gz"));
            assert_eq!(kind.asset_name_on("0.60.55", "macos", "aarch64").as_deref(), Some("agentmux-headless-0.60.55-macos-arm64.tar.gz"));
            assert_eq!(kind.asset_name_on("0.60.55", "windows", "x86_64").as_deref(), Some("agentmux-headless-0.60.55-windows-x64.zip"));
            // No Windows arm64 package, and no package for an architecture the install command does not know.
            assert_eq!(kind.asset_name_on("0.60.55", "windows", "aarch64"), None);
            assert_eq!(kind.asset_name_on("0.60.55", "linux", "riscv64"), None);
        }
        // The kinds that never upgrade in the app name no file; the desktop's kinds are unchanged.
        assert_eq!(InstallKind::Container.asset_name_on("0.60.55", "linux", "x86_64"), None);
        assert_eq!(InstallKind::HeadlessOther.asset_name_on("0.60.55", "linux", "x86_64"), None);
        assert_eq!(InstallKind::WindowsSetup.asset_name_on("0.60.55", "windows", "x86_64").as_deref(), Some("AgentMux-0.60.55-x64-setup.exe"));
    }

    const NESTED: &str = "AgentMux.app/Contents/Helpers/AgentMux Server.app/Contents/MacOS/srv";

    #[test]
    fn the_outermost_app_is_the_one_replaced() {
        let exe = Path::new("/Applications").join(NESTED);
        assert_eq!(outermost_app(&exe), Some(PathBuf::from("/Applications/AgentMux.app")));
        // A volume or folder name with spaces, or `.app` inside a name, is no matter.
        let dmg = Path::new("/Volumes/AgentMux 3").join(NESTED);
        assert_eq!(outermost_app(&dmg), Some(PathBuf::from("/Volumes/AgentMux 3/AgentMux.app")));
        let nested_in_app = Path::new("/Users/u/Foo.app/Resources").join(NESTED);
        // A folder around the install that only ends in .app is never replaced.
        assert_eq!(outermost_app(&nested_in_app), Some(PathBuf::from("/Users/u/Foo.app/Resources/AgentMux.app")));
        assert_eq!(outermost_app(Path::new("/usr/local/bin/srv")), None);
        // `.app` only counts at the end of a name.
        assert_eq!(outermost_app(Path::new("/x/my.application/srv")), None);
    }

    #[test]
    fn an_app_is_replaced_in_place_only_where_that_can_work() {
        let app = Path::new("/Applications/AgentMux.app");
        assert_eq!(replace_blocker(app, false, true), None);
        // Run straight from the mounted .dmg.
        let dmg = replace_blocker(Path::new("/Volumes/AgentMux 3/AgentMux.app"), true, true).unwrap();
        assert!(dmg.contains("read-only volume"), "{dmg}");
        let translocated = Path::new("/private/var/folders/ab/xyz/T/AppTranslocation/1234-5678/d/AgentMux.app");
        assert!(replace_blocker(translocated, false, true).unwrap().contains("App-Translocated"));
        assert!(replace_blocker(app, false, false).unwrap().contains("isn't writable"));
        // Each reason alone is enough, and the read-only one is reported first.
        assert!(replace_blocker(translocated, true, false).unwrap().contains("read-only"));
    }

    #[test]
    fn a_mac_app_downloads_only_when_it_can_be_replaced() {
        let kind = |blocked: Option<&str>| InstallKind::MacApp { app: PathBuf::from("/Applications/AgentMux.app"), blocked: blocked.map(String::from) };
        assert!(kind(None).can_download());
        assert!(!kind(Some("read-only")).can_download());
        assert_eq!(kind(None).label(), "macos-app");
    }

    #[cfg(unix)]
    #[test]
    fn the_filesystem_checks_follow_the_real_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        // `tempdir()` makes the folder 0777 & !umask: group-writable under a umask of 002 (charlie's), and
        // an app beside a folder its group can change is refused on purpose. Set the mode, not the umask's.
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(writable_dir(dir.path()));
        assert!(!on_read_only_volume(dir.path()));
        // A bundle laid out like the release's, in a folder the user can write.
        let exe = dir.path().join(NESTED);
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        let kind = detect_at(&exe, "macos", false, PackageManager::Rpm);
        assert_eq!(kind, InstallKind::MacApp { app: dir.path().join("AgentMux.app"), blocked: None });
        assert!(kind.can_download());
        // The same bundle in a folder the user can't write (root ignores modes).
        let locked = dir.path().join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        let in_locked = locked.join(NESTED);
        let blocked = detect_at(&in_locked, "macos", false, PackageManager::Rpm);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } != 0 {
            assert!(!blocked.can_download(), "{blocked:?}");
        }
        assert!(!writable_dir(&dir.path().join("missing")));
        // The app itself installed by another account, in a folder this user can write: it can't be moved to the Trash.
        let app = dir.path().join("AgentMux.app");
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o555)).unwrap();
        let other = detect_at(&exe, "macos", false, PackageManager::Rpm);
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } != 0 {
            assert!(!other.can_download(), "{other:?}");
        }
    }
}
