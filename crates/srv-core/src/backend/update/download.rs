// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Downloading and staging a newer release
//! (`docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md` §4, phase 3a).
//!
//! Only what the update check found: the release file for this install
//! (`update::install`), from `github.com/agentmuxai/agentmux/releases`, which
//! must match the SHA-256 GitHub lists for it. Nothing here names a URL or a
//! file of its own, and nothing is installed: a Windows portable release is
//! unpacked into a new folder next to the running one, ready for the launcher
//! to start (phase 3b); a `setup.exe` install's installer is kept, verified,
//! in this version's `updates/<version>/`, for the launcher to run (phase 3d);
//! a Linux portable's tarball is unpacked into `AgentMux-<version>` next to the
//! running folder, and an AppImage's next version is put beside it, executable
//! (phase 3e). Progress and the result go out as the `app:updatestatus` event
//! (`update::check`).
//!
//! The download is kept in `updates/<version>/` in this version's data folder
//! (`AGENTMUX_DATA_HOME`, `channels/<ch>/versions/<v>/data`) while it runs and
//! deleted once unpacked. Its file and the unpacking folder carry this
//! process' id, so two AgentMux instances downloading the same release never
//! write over each other; whichever stages the folder first, the other uses.
//! On Windows srv decodes the release's `.7z` itself (`update::unpack`,
//! refusing `..`, absolute and drive paths): Windows 10's own `tar.exe` is
//! libarchive without LZMA, so it can't read the release's LZMA2 + BCJ2 archive
//! (`docs/specs/SPEC_UPDATE_UNPACK_7Z_IN_RUST_2026_10_19.md`). On Linux it is
//! the system's `tar` (with `xz` for the `.tar.xz`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::backend::update::check::{self, AppUpdateStatus, DownloadStatus, ReleaseAsset};
use crate::backend::update::install::InstallKind;
use crate::backend::update::signature::file_names;

/// Release files come only from here (`browser_download_url`).
pub(crate) const RELEASE_DOWNLOAD_PREFIX: &str = crate::backend::update::release_urls::DOWNLOAD;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// No answer, or no bytes, for this long ends the download.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Unpacking takes seconds; this only stops a hung `tar`.
const UNPACK_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// A download file or unpacking folder untouched this long was left by a
/// run that was cut short (a crash, a quit): a live run writes continuously.
const ABANDONED_AFTER: Duration = Duration::from_secs(60 * 60);

static RUNNING: AtomicBool = AtomicBool::new(false);

/// Hashes and counts a download as it arrives.
struct Received {
    hasher: Sha256,
    bytes: u64,
    expected: u64,
}

impl Received {
    fn new(expected: u64) -> Self {
        Self { hasher: Sha256::new(), bytes: 0, expected }
    }

    fn push(&mut self, chunk: &[u8]) -> Result<(), String> {
        self.bytes += chunk.len() as u64;
        if self.bytes > self.expected {
            return Err("the download is larger than GitHub lists it".into());
        }
        self.hasher.update(chunk);
        Ok(())
    }

    /// Whether what arrived is exactly the file GitHub lists.
    fn finish(self, sha256: &str) -> Result<(), String> {
        if self.bytes != self.expected {
            return Err(format!("the download stopped at {} of {} bytes", self.bytes, self.expected));
        }
        if !hex::encode(self.hasher.finalize()).eq_ignore_ascii_case(sha256) {
            return Err("the download doesn't match the checksum GitHub lists for it".into());
        }
        Ok(())
    }
}

/// What a download leaves ready: a portable's new folder, or an installer.
enum Staged<'a> {
    None,
    Folder(&'a Path),
    Installer(&'a Path),
}

/// Record where the download of `version` stands; `false` when that release
/// is no longer the one on offer (`check::set_download`).
fn set(version: &str, state: &str, received: u64, total: u64, error: Option<String>, staged: Staged) -> bool {
    let (folder, installer) = match staged {
        Staged::None => (None, None),
        Staged::Folder(f) => (Some(f), None),
        Staged::Installer(i) => (None, Some(i)),
    };
    check::set_download(Some(DownloadStatus {
        version: version.to_string(),
        state: state.to_string(),
        received,
        total,
        error,
        folder: folder.map(|f| f.display().to_string()),
        installer: installer.map(|i| i.display().to_string()),
        waiting_for: 0,
        waiting_on: Vec::new(),
        stopping: Vec::new(),
        not_confirmed_at: None,
        not_confirmed: None,
        ready_at: (state == "ready").then(agentmux_common::time::now_secs_u64),
    }))
}

/// What a download stages, by install.
enum Job {
    /// A new portable folder beside `root`'s.
    Portable(PathBuf),
    /// A `setup.exe` installer (a macOS `.dmg`, a Linux `.deb` or `.rpm`) in `updates/<version>/`.
    Installer,
    /// The next AppImage beside this one.
    AppImage(PathBuf),
    /// A Headless version folder beside the running one, in the install's `base`.
    Headless(PathBuf),
    /// A Windows service's next version, as the release made it (the package and its signed files), in the person's own
    /// folder: the service's installed program unpacks and checks it where only administrators write.
    HeadlessService,
}

/// Start downloading the release the update check found (the user's Download,
/// through the host).
/// Returns at once with the status; progress follows as events.
pub fn start() -> Result<AppUpdateStatus, String> {
    start_job(false)
}

/// [`start`] for a Windows service install, which the page and the server never download for: this is the person's own command
/// (`agentmux update`), staging the release in the person's own folder, from which `agentmux service update` installs it.
pub fn start_for_service() -> Result<AppUpdateStatus, String> {
    start_job(true)
}

/// Where a Windows service's next version is staged: the person's own folder, since the service's program folder is not theirs.
pub(crate) fn service_staging_dir() -> PathBuf {
    updates_root().join(agentmux_common::headless_upgrade::SERVICE_STAGING_DIR)
}

fn start_job(for_service: bool) -> Result<AppUpdateStatus, String> {
    let status = check::current_status();
    let (Some(version), Some(asset)) = (status.latest.clone(), status.asset.clone()) else {
        return Err("no newer release is known yet".into());
    };
    // The one rule, again here: an offer can be stale (a release pulled, a channel changed, a
    // staged status read again later), and a downgrade is a person's explicit rollback, which
    // this updater does not do (task #49105).
    if !check::is_newer(&version, &status.current) {
        tracing::info!(
            offered = %version,
            running = %status.current,
            "update: {version} is not newer than {}; not downloading it",
            status.current
        );
        return Err(format!("{version} isn't newer than {}; there is nothing to download", status.current));
    }
    // Older than the release upgrades from: the same reason the check gives, naming the version to install first.
    if let (true, Some(floor)) = (status.state == "available", status.install_first.as_deref()) {
        return Err(check::install_first_message(&status.current, &version, floor));
    }
    if status.state != "available" || (!status.can_download && !for_service) {
        return Err("AgentMux can't download this release itself; use the release page".into());
    }
    // A portable's new folder goes beside the running one; a setup.exe
    // install's installer is kept as is; an AppImage's next one goes beside it.
    let job = match check::install_kind() {
        InstallKind::HeadlessService { .. } if for_service => Job::HeadlessService,
        _ if for_service => return Err("this is not a Windows service install".into()),
        InstallKind::WindowsPortable { root } | InstallKind::LinuxPortable { root } => Job::Portable(root),
        InstallKind::HeadlessUser { base, .. } => Job::Headless(base),
        // A macOS app's .dmg is staged like a setup.exe installer; the
        // launcher mounts it and swaps the app after the quit.
        // A `.deb`/`.rpm` is staged like a setup.exe installer too; the launcher asks
        // for permission with polkit, and its helper installs it.
        InstallKind::WindowsSetup | InstallKind::MacApp { blocked: None, .. } | InstallKind::LinuxPackage { .. } => Job::Installer,
        InstallKind::LinuxAppImage => match std::env::current_exe()
            .ok()
            .and_then(|exe| agentmux_common::runtime_mode::running_appimage(&exe))
        {
            Some(appimage) => Job::AppImage(appimage),
            None => return Err("can't tell which AppImage this AgentMux runs from; use the release page".into()),
        },
        _ => return Err("AgentMux can't download this release itself; use the release page".into()),
    };
    if let Some(d) = &status.download {
        let staged = d.folder.as_deref().is_some_and(|f| is_staged_portable(Path::new(f), &version) || is_staged_headless(Path::new(f), &version))
            || d.installer.as_deref().is_some_and(|i| is_staged_installer(Path::new(i), &asset));
        if d.version == version && matches!(d.state.as_str(), "ready" | "waiting" | "restarting") && staged {
            return Ok(status);
        }
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Ok(status);
    }
    // A check that found a newer release since `status` was read wins: start
    // nothing for this one (the user downloads the newer one instead).
    if !set(&version, "downloading", 0, asset.size, None, Staged::None) {
        RUNNING.store(false, Ordering::SeqCst);
        return Err(format!("a newer release than {version} was found just now; download that one"));
    }
    let running = status.current.clone();
    tokio::spawn(async move {
        // Step 3 of signed checksums: nothing is downloaded unless the release's
        // signed manifest verifies and agrees (an unsigned release from before
        // signing is the one exception). `docs/specs/SPEC_SIGNED_UPDATE_CHECKSUMS_2026_10_25.md` §7.
        if let Err(message) = crate::backend::update::signature::gate(&running, &version, &asset).await {
            RUNNING.store(false, Ordering::SeqCst);
            tracing::warn!(error = %message, "update: not downloading {version}");
            set(&version, "failed", 0, asset.size, Some(message), Staged::None);
            return;
        }
        let result = match &job {
            Job::Portable(root) => run(&asset, &version, root).await.map(|f| (f, true)),
            Job::Installer => run_installer(&asset, &version).await.map(|i| (i, false)),
            Job::AppImage(appimage) => run_appimage(&asset, &version, appimage).await.map(|i| (i, false)),
            Job::Headless(base) => run_headless(&asset, &version, base).await.map(|f| (f, true)),
            Job::HeadlessService => run_headless_service(&asset, &version).await.map(|f| (f, true)),
        };
        RUNNING.store(false, Ordering::SeqCst);
        match result {
            Ok((path, folder)) => {
                tracing::info!(path = %path.display(), "update: {version} is ready");
                let staged = if folder { Staged::Folder(&path) } else { Staged::Installer(&path) };
                // An upgrade to this version that began and did not finish says so beside it (Headless).
                set(&version, "ready", asset.size, asset.size, crate::backend::update::handover::note_for(&version), staged);
            }
            Err(e) => {
                tracing::warn!(error = %e, "update: downloading {version} failed");
                set(&version, "failed", 0, asset.size, Some(e), Staged::None);
            }
        }
    });
    Ok(check::current_status())
}

/// `updates/` in this version's data folder: `AGENTMUX_DATA_DIR`, the very
/// folder the launcher checks a staged installer against
/// (`crates/launcher/src/upgrade_restart.rs`), not a root of srv's own.
pub(crate) fn updates_root() -> PathBuf {
    agentmux_common::DataPaths::from_env()
        .map(|p| p.data_dir)
        .unwrap_or_else(crate::backend::base::get_mux_data_dir)
        .join("updates")
}

async fn run(asset: &ReleaseAsset, version: &str, root: &Path) -> Result<PathBuf, String> {
    let updates = updates_root();
    remove_abandoned_downloads(&updates).await;
    let dir = updates.join(version);
    tokio::fs::create_dir_all(&dir).await.map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let file = dir.join(format!("{}-{}", std::process::id(), asset.name));
    if let Err(e) = download(asset, &file, version).await {
        let _ = tokio::fs::remove_file(&file).await;
        return Err(e);
    }
    set(version, "unpacking", asset.size, asset.size, None, Staged::None);
    // The new folder keeps this AgentMux's data channel, a local build's too.
    let channel = crate::backend::reactive::registry::local_channel_id();
    // Next to the running folder, so it's where the user expects; under the
    // channel's own `updates/` when that folder's parent can't be written.
    let instance_dir = agentmux_common::DataPaths::from_env().map(|p| p.instance_dir);
    let fallback = fallback_parent(instance_dir.as_deref(), version, &dir);
    let beside = beside_parent(root, instance_dir.as_deref());
    let mut last = String::new();
    for parent in [beside, Some(fallback)].into_iter().flatten() {
        match unpack_portable(&file, version, &parent, &channel).await {
            Ok(folder) => {
                let _ = tokio::fs::remove_file(&file).await;
                return Ok(folder);
            }
            Err(e) => {
                tracing::info!(error = %e, parent = %parent.display(), "update: couldn't unpack here");
                last = e;
            }
        }
    }
    // Nothing more can be done with it; a later download fetches it again.
    let _ = tokio::fs::remove_file(&file).await;
    Err(last)
}

/// Where a portable is unpacked, or an AppImage put, when the running
/// folder's parent can't take it: `<channel>/updates/<version>/`, outside every version's data folder.
/// Under this version's `data/updates/` the new version would run from inside
/// the old one's data, so removing an old version would remove the running
/// one, and each later update would nest one level deeper. `dir` (this
/// version's `updates/<version>/`) only when the channel isn't known. The
/// launcher accepts a portable here (`upgrade_linux::check_target` on Linux;
/// any folder on Windows). Like a portable beside the running one, it is the
/// user's to remove: it may be the version they run.
fn fallback_parent(instance_dir: Option<&Path>, version: &str, dir: &Path) -> PathBuf {
    instance_dir.map(|d| d.join("updates").join(version)).unwrap_or_else(|| dir.to_path_buf())
}

/// The folder beside the running `install` (a portable's folder or an
/// AppImage) to put the next version in, unless that folder is inside the
/// channel's own tree: then the running version was itself put in a fallback
/// (`updates/<v>/` of the channel or of an old version's data), and staging
/// beside it would nest the new version under the old one's folder.
fn beside_parent(install: &Path, instance_dir: Option<&Path>) -> Option<PathBuf> {
    install.parent().filter(|p| !instance_dir.is_some_and(|d| p.starts_with(d))).map(Path::to_path_buf)
}

/// `rename`, tried again for a few seconds while Windows refuses it: a folder
/// just unpacked is often still open to antivirus scanning its new files, and
/// the move fails with "Access is denied" until the scan lets go.
async fn rename_when_free(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut wait = Duration::from_millis(250);
    let mut waited = Duration::ZERO;
    loop {
        match tokio::fs::rename(from, to).await {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && waited < RENAME_PATIENCE => {
                tokio::time::sleep(wait).await;
                waited += wait;
                wait = (wait * 2).min(Duration::from_secs(2));
            }
            other => return other,
        }
    }
}

/// How long [`rename_when_free`] keeps trying.
const RENAME_PATIENCE: Duration = Duration::from_secs(10);

/// The installer's name in `updates/<version>/` once verified: the release's.
pub(crate) fn installer_path(dir: &Path, asset: &ReleaseAsset) -> PathBuf {
    dir.join(&asset.name)
}

/// `name`, or with `-n` before its extension for n > 1
/// (`AgentMux_0.59.30_amd64-2.AppImage`): a copy beside one that isn't ours.
fn release_file_variant(name: &str, n: u32) -> String {
    match (n, name.rsplit_once('.')) {
        (1, _) => name.to_string(),
        (_, Some((stem, ext))) => format!("{stem}-{n}.{ext}"),
        (_, None) => format!("{name}-{n}"),
    }
}

/// Whether `path` is that release's installer (or AppImage), whole.
pub(crate) fn is_staged_installer(path: &Path, asset: &ReleaseAsset) -> bool {
    path.file_name().is_some_and(|n| (1..100).any(|i| n.to_string_lossy() == release_file_variant(&asset.name, i)))
        && std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == asset.size)
}

/// Whether the file at `path` hashes to the release's digest. A file found
/// already in place is only reused if it does: the name and size alone say
/// nothing about who wrote it.
fn has_release_digest(path: &Path, asset: &ReleaseAsset) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).is_ok() && hex::encode(hasher.finalize()).eq_ignore_ascii_case(&asset.sha256)
}

/// [`is_staged_installer`], and whole by its digest too; off the async threads.
async fn is_verified_installer(path: &Path, asset: &ReleaseAsset) -> bool {
    if !is_staged_installer(path, asset) {
        return false;
    }
    let (path, asset) = (path.to_path_buf(), asset.clone());
    tokio::task::spawn_blocking(move || has_release_digest(&path, &asset)).await.unwrap_or(false)
}

/// Download a `setup.exe` install's installer into `updates/<version>/`,
/// verified, under the release's own name: what the launcher runs.
async fn run_installer(asset: &ReleaseAsset, version: &str) -> Result<PathBuf, String> {
    let updates = updates_root();
    remove_abandoned_downloads(&updates).await;
    fetch_file(asset, version, &updates.join(version), None).await
}

/// Put the next AppImage beside this one, or in the channel's
/// `updates/<version>/` ([`fallback_parent`]) when that folder can't be
/// written; executable, with this AgentMux's channel recorded beside it, so
/// the new version opens this one's data.
async fn run_appimage(asset: &ReleaseAsset, version: &str, appimage: &Path) -> Result<PathBuf, String> {
    let updates = updates_root();
    remove_abandoned_downloads(&updates).await;
    let paths = agentmux_common::DataPaths::from_env();
    let channel = upgrade_channel(paths.as_ref().map(|p| p.channel.as_str()), std::env::var("AGENTMUX_CHANNEL").ok().as_deref());
    let instance_dir = paths.map(|p| p.instance_dir);
    let fallback = fallback_parent(instance_dir.as_deref(), version, &updates.join(version));
    // A download cut short in the fallback leaves its `<pid>-` file there.
    if let Some(root) = fallback.parent().filter(|r| *r != updates) {
        remove_abandoned_downloads(root).await;
    }
    let beside = beside_parent(appimage, instance_dir.as_deref());
    let mut last = String::new();
    for dir in [beside, Some(fallback)].into_iter().flatten() {
        match fetch_file(asset, version, &dir, Some(&channel)).await {
            Ok(file) => return Ok(file),
            Err(e) => {
                tracing::info!(error = %e, dir = %dir.display(), "update: couldn't put the AppImage here");
                last = e;
            }
        }
    }
    Err(last)
}

/// The data channel an in-app upgrade carries to the new AppImage: the one this instance resolved for its own
/// data (`resolved`, from the paths the launcher gave it), else `AGENTMUX_CHANNEL`, and `stable` only when
/// neither says. The upgrade keeps the channel of the build that downloaded it (#47873).
fn upgrade_channel(resolved: Option<&str>, env: Option<&str>) -> String {
    resolved.or(env).filter(|c| !c.is_empty()).unwrap_or("stable").to_string()
}

/// Keep the channel of the AppImage at `file` where a move can't lose it (`agentmux_common::appimage_record`),
/// as well as beside it. Best effort: the record beside the file is what the next start reads first.
fn keep_channel_with_account(file: &Path, channel: &str) {
    if let Some(record) = agentmux_common::appimage_record::record_path() {
        let _ = agentmux_common::appimage_record::remember(&record, file, channel);
    }
}

/// The data channel recorded beside the AppImage at `file`, if any.
fn appimage_channel(file: &Path) -> Option<String> {
    let record = agentmux_common::runtime_mode::appimage_channel_file(file);
    std::fs::read_to_string(record).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// An AppImage at `file`: executable, its channel recorded beside it.
fn finish_appimage(file: &Path, channel: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("can't make {} executable: {e}", file.display()))?;
    }
    let record = agentmux_common::runtime_mode::appimage_channel_file(file);
    std::fs::write(&record, format!("{channel}\n")).map_err(|e| format!("can't write {}: {e}", record.display()))
}

/// Download the release file into `dir` under the release's own name,
/// verified. With `appimage_channel` it is an AppImage: made executable with
/// that channel recorded beside it, and never one recorded for another channel
/// (a copy `…-2.AppImage` is made beside it instead).
async fn fetch_file(asset: &ReleaseAsset, version: &str, dir: &Path, appimage_channel_of: Option<&str>) -> Result<PathBuf, String> {
    tokio::fs::create_dir_all(dir).await.map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let ours = |p: &Path| appimage_channel_of.is_none_or(|ch| appimage_channel(p).is_none_or(|c| c == ch));
    let target = (1..100)
        .map(|n| dir.join(release_file_variant(&asset.name, n)))
        .find(|p| !p.exists() || ours(p))
        .unwrap_or_else(|| installer_path(dir, asset));
    let finish = |file: PathBuf| match appimage_channel_of {
        Some(channel) => finish_appimage(&file, channel).map(|()| {
            keep_channel_with_account(&file, channel);
            file
        }),
        None => Ok(file),
    };
    // Downloaded before, or by another AgentMux meanwhile.
    if is_verified_installer(&target, asset).await {
        return finish(target);
    }
    let file = dir.join(format!("{}-{}", std::process::id(), asset.name));
    if let Err(e) = download(asset, &file, version).await {
        let _ = tokio::fs::remove_file(&file).await;
        return Err(e);
    }
    match tokio::fs::rename(&file, &target).await {
        Ok(()) => finish(target),
        Err(_) if is_verified_installer(&target, asset).await => {
            let _ = tokio::fs::remove_file(&file).await;
            finish(target)
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&file).await;
            Err(format!("can't put the release file in place: {e}"))
        }
    }
}

async fn download(asset: &ReleaseAsset, dest: &Path, version: &str) -> Result<(), String> {
    if !asset.url.starts_with(RELEASE_DOWNLOAD_PREFIX) {
        return Err("the release file isn't on AgentMux's GitHub releases".into());
    }
    let client = crate::http_client::builder()
        .user_agent(format!("AgentMux/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = tokio::time::timeout(STALL_TIMEOUT, client.get(&asset.url).send())
        .await
        .map_err(|_| "GitHub didn't answer".to_string())?
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("download failed: {e}"))?;
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = async {
        let mut out = tokio::fs::File::create(&part).await.map_err(|e| e.to_string())?;
        let mut received = Received::new(asset.size);
        let mut shown = u64::MAX;
        loop {
            let chunk = tokio::time::timeout(STALL_TIMEOUT, resp.chunk())
                .await
                .map_err(|_| "the download stalled".to_string())?
                .map_err(|e| format!("download failed: {e}"))?;
            let Some(chunk) = chunk else { break };
            received.push(&chunk)?;
            out.write_all(&chunk).await.map_err(|e| e.to_string())?;
            let percent = received.bytes * 100 / asset.size.max(1);
            if percent != shown {
                shown = percent;
                set(version, "downloading", received.bytes, asset.size, None, Staged::None);
            }
        }
        out.flush().await.map_err(|e| e.to_string())?;
        drop(out);
        received.finish(&asset.sha256)?;
        tokio::fs::rename(&part, dest).await.map_err(|e| e.to_string())
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    result
}

/// The programs of a Headless version folder.
pub(crate) fn headless_programs() -> (&'static str, &'static str) {
    if cfg!(windows) { ("agentmux.exe", "agentmux-srv.exe") } else { ("agentmux", "agentmux-srv") }
}

/// Whether `dir` is a whole AgentMux Headless `version` folder, as the package lays it out: both programs, the web UI and
/// the `VERSION` file naming it.
pub(crate) fn is_staged_headless(dir: &Path, version: &str) -> bool {
    let (cli, srv) = headless_programs();
    dir.join("bin").join(cli).is_file()
        && dir.join("bin").join(srv).is_file()
        && dir.join("web").join("index.html").is_file()
        && std::fs::read_to_string(dir.join("VERSION")).is_ok_and(|v| v.trim() == version)
}

/// Unpack a Headless package into `dest`, off the async threads, and stop it if it takes too long.
async fn unpack_headless_into(file: &Path, dest: &Path) -> Result<(), String> {
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let (file, dest, stopper) = (file.to_path_buf(), dest.to_path_buf(), stop.clone());
    let mut run = tokio::task::spawn_blocking(move || crate::backend::update::unpack::unpack_headless(&file, &dest, &stopper));
    match tokio::time::timeout(UNPACK_TIMEOUT, &mut run).await {
        // The blocking thread can't be cancelled: tell it to stop and wait until it has, so nothing writes into the staging
        // folder after it is removed.
        Err(_) => {
            stop.store(true, Ordering::Relaxed);
            let _ = run.await;
            Err("unpacking took more than 10 minutes and was stopped".to_string())
        }
        Ok(Err(e)) => Err(format!("unpacking stopped unexpectedly: {e}")),
        Ok(Ok(unpacked)) => unpacked,
    }
}

/// Run the unpacked program once, as `version --json`, and check it says it is `version`: a program that will not start,
/// or is another version than the package claims, is refused while the running one is untouched (spec §6.2 step 2).
async fn smoke_test_headless(dir: &Path, version: &str) -> Result<(), String> {
    use agentmux_common::win32::NoWindow;
    let mut cmd = tokio::process::Command::new(dir.join("bin").join(headless_programs().0));
    // The program needs nothing of this instance: none of its AGENTMUX_* variables.
    crate::backend::pane_env::sanitize_external_command(&mut cmd);
    let run = cmd
        .args(["version", "--json"])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .no_window()
        .output();
    let out = match tokio::time::timeout(Duration::from_secs(30), run).await {
        Err(_) => return Err("the new program did not answer `version` in 30 seconds".to_string()),
        Ok(Err(e)) => return Err(format!("the new program will not start: {e}")),
        Ok(Ok(o)) => o,
    };
    if !out.status.success() {
        return Err(format!("the new program will not start (`version` ended with {})", out.status));
    }
    let said = serde_json::from_slice::<serde_json::Value>(&out.stdout).ok().and_then(|v| v["version"].as_str().map(str::to_string));
    if said.as_deref() == Some(version) {
        Ok(())
    } else {
        Err(format!("the new program says it is {}, not {version}", said.as_deref().unwrap_or("nothing")))
    }
}

/// Unpack a downloaded Headless package into `<base>/<version>`: into `<version>.new` first, checked there (the layout and
/// the program's own `version`), then renamed, so a failed or interrupted stage leaves only a `.new` folder that the next
/// attempt removes (spec §6.2 step 1).
async fn install_headless_package(file: &Path, base: &Path, version: &str) -> Result<PathBuf, String> {
    let target = base.join(version);
    let staging = base.join(format!("{version}.new"));
    let _ = tokio::fs::remove_dir_all(&staging).await;
    tokio::fs::create_dir_all(&staging).await.map_err(|e| format!("can't write to {}: {e}", base.display()))?;
    let checked = match unpack_headless_into(file, &staging).await {
        Err(e) => Err(e),
        Ok(()) if !is_staged_headless(&staging, version) => Err(format!("what was unpacked isn't an AgentMux Headless {version} package")),
        Ok(()) => smoke_test_headless(&staging, version).await,
    };
    if let Err(e) = checked {
        let _ = tokio::fs::remove_dir_all(&staging).await;
        return Err(e);
    }
    // A folder of this name that is not a whole one (an install command that was cut short) is replaced, as the install
    // command replaces it; one that `current` leads to is never touched.
    if tokio::fs::symlink_metadata(&target).await.is_ok() {
        if std::fs::read_link(base.join("current")).ok().and_then(|t| t.file_name().map(|n| n == version)).unwrap_or(false) {
            let _ = tokio::fs::remove_dir_all(&staging).await;
            return Err(format!("{} is where `current` leads, and it is not a whole {version}", target.display()));
        }
        let _ = tokio::fs::remove_dir_all(&target).await;
    }
    if let Err(e) = rename_when_free(&staging, &target).await {
        let _ = tokio::fs::remove_dir_all(&staging).await;
        return Err(format!("can't move the unpacked folder into place: {e}"));
    }
    Ok(target)
}

/// Download the Headless package into `updates/<version>/`, verified, and stage it as `<base>/<version>`.
async fn run_headless(asset: &ReleaseAsset, version: &str, base: &Path) -> Result<PathBuf, String> {
    let target = base.join(version);
    // Staged before (an interrupted upgrade, or the install command): used as it is.
    if is_staged_headless(&target, version) {
        return Ok(target);
    }
    let updates = updates_root();
    remove_abandoned_downloads(&updates).await;
    let dir = updates.join(version);
    tokio::fs::create_dir_all(&dir).await.map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let file = dir.join(format!("{}-{}", std::process::id(), asset.name));
    if let Err(e) = download(asset, &file, version).await {
        let _ = tokio::fs::remove_file(&file).await;
        return Err(e);
    }
    set(version, "unpacking", asset.size, asset.size, None, Staged::None);
    let staged = install_headless_package(&file, base, version).await;
    let _ = tokio::fs::remove_file(&file).await;
    staged
}

/// The folder a Windows service's release is staged in: the package under the name the release gives it, and the release's
/// signed files, nothing else. What the person's folder holds is a hint: the service's installed program copies these files
/// where only administrators write, and checks the copy.
async fn run_headless_service(asset: &ReleaseAsset, version: &str) -> Result<PathBuf, String> {
    let signed = crate::backend::update::signature::signed_files(version, asset).await?;
    let (root, dir) = (service_staging_dir(), service_staging_dir().join(version));
    let _ = tokio::fs::remove_dir_all(&root).await;
    tokio::fs::create_dir_all(&dir).await.map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let (envelope, signatures, manifest) = file_names(version);
    let written = async {
        tokio::fs::write(dir.join(envelope), &signed.envelope).await.map_err(|e| e.to_string())?;
        tokio::fs::write(dir.join(signatures), signed.signatures.as_bytes()).await.map_err(|e| e.to_string())?;
        tokio::fs::write(dir.join(manifest), &signed.manifest).await.map_err(|e| e.to_string())?;
        download(asset, &dir.join(&asset.name), version).await
    }
    .await;
    if let Err(e) = written {
        let _ = tokio::fs::remove_dir_all(&dir).await;
        return Err(e);
    }
    Ok(dir)
}

/// Whether `dir` holds a staged Windows service release of `version`: the three signed files and the package.
pub(crate) fn is_staged_service_release(dir: &Path, version: &str) -> bool {
    let (envelope, signatures, manifest) = file_names(version);
    let named = [&envelope, &signatures, &manifest].iter().all(|n| dir.join(n).is_file());
    named && std::fs::read_dir(dir).is_ok_and(|d| d.filter_map(Result::ok).count() == 4)
}

/// Whether `dir` is an unpacked AgentMux `version` portable: on Windows the
/// release's folder (`agentmux.exe`, `runtime/` with the marker and that
/// version's host); on Linux the tarball's `AgentMux/` (`agentmux.sh`, that
/// version's srv in `usr/bin/`, and `usr/share/agentmux/VERSION` saying so).
pub(crate) fn is_staged_portable(dir: &Path, version: &str) -> bool {
    if cfg!(windows) {
        dir.join("agentmux.exe").is_file()
            && dir.join("runtime").join("agentmux-portable.marker").is_file()
            && dir.join("runtime").join(format!("agentmux-{version}.exe")).is_file()
    } else {
        dir.join("agentmux.sh").is_file()
            && dir.join("usr/bin").join(format!("agentmux-srv-{version}-linux.x64")).is_file()
            && std::fs::read_to_string(dir.join("usr/share/agentmux/VERSION")).is_ok_and(|v| v.trim() == version)
    }
}

/// A staged portable of `version` at `dir`, laid out as this platform's
/// release is (tests).
#[cfg(test)]
pub(crate) fn fake_portable(dir: &Path, version: &str) {
    if cfg!(windows) {
        std::fs::create_dir_all(dir.join("runtime")).unwrap();
        std::fs::write(dir.join("agentmux.exe"), b"").unwrap();
        std::fs::write(dir.join("runtime/agentmux-portable.marker"), b"").unwrap();
        std::fs::write(dir.join(format!("runtime/agentmux-{version}.exe")), b"").unwrap();
    } else {
        std::fs::create_dir_all(dir.join("usr/bin")).unwrap();
        std::fs::create_dir_all(dir.join("usr/share/agentmux")).unwrap();
        std::fs::write(dir.join("agentmux.sh"), b"").unwrap();
        std::fs::write(dir.join(format!("usr/bin/agentmux-srv-{version}-linux.x64")), b"").unwrap();
        std::fs::write(dir.join("usr/share/agentmux/VERSION"), format!("{version}
")).unwrap();
    }
}

/// The folder a release's portable is unpacked into, beside the running one.
fn portable_folder_name(version: &str) -> String {
    if cfg!(windows) {
        format!("agentmux-{version}-x64-portable")
    } else {
        format!("AgentMux-{version}")
    }
}

/// Where in what `tar` unpacked into `partial` the portable is: the Windows
/// archive holds the folder's contents, the Linux tarball an `AgentMux/` folder.
fn unpacked_root(partial: &Path) -> PathBuf {
    if cfg!(windows) {
        partial.to_path_buf()
    } else {
        partial.join("AgentMux")
    }
}

/// `parent/name`, or `name-2`, `name-3`… when that is taken by something else.
fn free_folder(parent: &Path, name: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let candidate = if n == 1 { parent.join(name) } else { parent.join(format!("{name}-{n}")) };
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Unpacking folders an earlier, interrupted run left behind (an hour old:
/// never one another AgentMux is still filling).
async fn remove_stale_partials(parent: &Path, name: &str) {
    let prefix = format!(".{name}.");
    let Ok(mut entries) = tokio::fs::read_dir(parent).await else { return };
    while let Ok(Some(e)) = entries.next_entry().await {
        let file_name = e.file_name().to_string_lossy().into_owned();
        if file_name.starts_with(&prefix) && file_name.ends_with(".partial") && abandoned(&e).await {
            let _ = tokio::fs::remove_dir_all(e.path()).await;
        }
    }
}

async fn abandoned(e: &tokio::fs::DirEntry) -> bool {
    e.metadata()
        .await
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > ABANDONED_AFTER)
}

/// Download files (each run's `<pid>-<file>` and its `.part`) left in
/// `updates/<version>/` by runs that were cut short. Only those: a verified
/// installer waiting there for its restart is kept, and so are folders (a
/// release staged there when its portable's folder couldn't be written;
/// unpacking folders are `remove_stale_partials`' job).
async fn remove_abandoned_downloads(updates: &Path) {
    let pid_prefixed = |name: &str| name.split_once('-').is_some_and(|(pid, _)| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()));
    let Ok(mut versions) = tokio::fs::read_dir(updates).await else { return };
    while let Ok(Some(v)) = versions.next_entry().await {
        let Ok(mut files) = tokio::fs::read_dir(v.path()).await else { continue };
        while let Ok(Some(f)) = files.next_entry().await {
            let named = pid_prefixed(&f.file_name().to_string_lossy());
            if named && f.file_type().await.is_ok_and(|t| t.is_file()) && abandoned(&f).await {
                let _ = tokio::fs::remove_file(f.path()).await;
            }
        }
    }
}

/// The system `tar`, for the Linux `.tar.xz` (Windows doesn't use it: `unpack_into`).
fn tar_exe() -> PathBuf {
    PathBuf::from("tar")
}

/// Whether the staged portable `folder` may be used by the AgentMux on
/// `channel`: it records no channel yet, or that one. A folder another
/// AgentMux staged for a different channel isn't reused; a copy is made beside it.
fn for_channel(folder: &Path, channel: &str) -> bool {
    agentmux_common::runtime_mode::recorded_channel_in(folder).is_none_or(|c| c == channel)
}

/// Record `channel` in the portable `folder`: the data the new version opens.
/// In `runtime/` on Windows, at the top on Linux, where its binaries look
/// (`runtime_mode::recorded_channel_in`).
fn record_channel(folder: &Path, channel: &str) -> Result<(), String> {
    let at = if cfg!(windows) { folder.join("runtime") } else { folder.to_path_buf() };
    let file = at.join(agentmux_common::runtime_mode::RECORDED_CHANNEL_FILE);
    std::fs::write(&file, format!("{channel}\n")).map_err(|e| format!("can't write {}: {e}", file.display()))
}

/// Unpack the downloaded release `file` into the staging folder `partial`. On
/// Windows the `.7z` is decoded in srv (`update::unpack`): Windows 10's own
/// `tar.exe` has no LZMA. Elsewhere the `.tar.xz` goes through the system `tar`.
async fn unpack_into(file: &Path, partial: &Path) -> Result<(), String> {
    if cfg!(windows) {
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let (file, partial, stopper) = (file.to_path_buf(), partial.to_path_buf(), stop.clone());
        let mut run = tokio::task::spawn_blocking(move || crate::backend::update::unpack::unpack_7z(&file, &partial, &stopper));
        return match tokio::time::timeout(UNPACK_TIMEOUT, &mut run).await {
            // The blocking thread can't be cancelled: tell it to stop, and wait
            // until it has, so nothing writes into the staging folder after it is
            // removed or reused by a retry (QTest on #5124).
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                let _ = run.await;
                Err("unpacking took more than 10 minutes and was stopped".to_string())
            }
            Ok(Err(e)) => Err(format!("unpacking stopped unexpectedly: {e}")),
            Ok(Ok(unpacked)) => unpacked,
        };
    }
    use agentmux_common::win32::NoWindow;
    let mut tar = tokio::process::Command::new(tar_exe());
    // tar needs nothing of this instance: none of its AGENTMUX_* variables.
    crate::backend::pane_env::sanitize_external_command(&mut tar);
    let run = tar
        .arg("-xf")
        .arg(file)
        .arg("-C")
        .arg(partial)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .no_window()
        .output();
    match tokio::time::timeout(UNPACK_TIMEOUT, run).await {
        Err(_) => Err("unpacking took more than 10 minutes and was stopped".to_string()),
        Ok(Err(e)) => Err(format!("couldn't run tar to unpack it: {e}")),
        Ok(Ok(o)) if !o.status.success() => {
            let why = String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("").to_string();
            Err(format!("tar couldn't unpack it ({why}); is `xz` installed?"))
        }
        Ok(Ok(_)) => Ok(()),
    }
}

/// Unpack the release into `parent`, recording `channel` in it.
async fn unpack_portable(file: &Path, version: &str, parent: &Path, channel: &str) -> Result<PathBuf, String> {
    let name = portable_folder_name(version);
    let fits = |dir: &Path| is_staged_portable(dir, version) && for_channel(dir, channel);
    // Staged by an earlier download that was then interrupted.
    if fits(&parent.join(&name)) {
        record_channel(&parent.join(&name), channel)?;
        return Ok(parent.join(&name));
    }
    remove_stale_partials(parent, &name).await;
    let partial = parent.join(format!(".{name}.{}.partial", std::process::id()));
    let _ = tokio::fs::remove_dir_all(&partial).await;
    tokio::fs::create_dir_all(&partial).await.map_err(|e| format!("can't write to {}: {e}", parent.display()))?;
    let checked = match unpack_into(file, &partial).await {
        Err(e) => Err(e),
        Ok(()) if !is_staged_portable(&unpacked_root(&partial), version) => {
            Err(format!("what was unpacked isn't an AgentMux {version} portable"))
        }
        Ok(()) => record_channel(&unpacked_root(&partial), channel),
    };
    let canonical = parent.join(&name);
    let result = match checked {
        Err(e) => Err(e),
        // Another AgentMux on this channel staged the same release while this
        // one unpacked: use it rather than make a copy beside it.
        Ok(()) if fits(&canonical) => record_channel(&canonical, channel).map(|()| canonical),
        Ok(()) => {
            let target = free_folder(parent, &name);
            match rename_when_free(&unpacked_root(&partial), &target).await {
                Ok(()) => Ok(target),
                // The other one's move won the race.
                Err(_) if fits(&canonical) => record_channel(&canonical, channel).map(|()| canonical),
                Err(e) => Err(format!("can't move the unpacked folder into place: {e}")),
            }
        }
    };
    // Whatever wasn't moved into place.
    let _ = tokio::fs::remove_dir_all(&partial).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Headless folder as the package lays it out, with a `VERSION`; its `agentmux` is `program` (unix only, a script).
    fn headless_folder(dir: &Path, version: &str, program: Option<&str>) {
        let (cli, srv) = headless_programs();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("web")).unwrap();
        std::fs::write(dir.join("bin").join(cli), program.unwrap_or("")).unwrap();
        std::fs::write(dir.join("bin").join(srv), b"").unwrap();
        std::fs::write(dir.join("web").join("index.html"), b"<html>").unwrap();
        std::fs::write(dir.join("VERSION"), format!("{version}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.join("bin").join(cli), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn a_headless_folder_is_whole_only_with_both_programs_the_web_ui_and_its_version() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_staged_headless(&dir.path().join("none"), "0.60.55"));
        headless_folder(dir.path(), "0.60.55", None);
        assert!(is_staged_headless(dir.path(), "0.60.55"));
        assert!(!is_staged_headless(dir.path(), "0.60.56"), "another version's folder is not this one");
        std::fs::remove_file(dir.path().join("web").join("index.html")).unwrap();
        assert!(!is_staged_headless(dir.path(), "0.60.55"));
    }

    #[cfg(unix)]
    mod headless_staging {
        use super::*;

        const GOOD: &str = "#!/bin/sh\necho '{\"version\":\"0.60.55\"}'\n";

        /// The package as `.tar.gz`: one top folder holding the folder `headless_folder` makes.
        fn package(dir: &Path, version: &str, program: &str) -> PathBuf {
            let src = dir.join("pkg").join(format!("agentmux-headless-{version}-linux-x64"));
            headless_folder(&src, version, Some(program));
            let archive = dir.join("pkg.tar.gz");
            let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(std::fs::File::create(&archive).unwrap(), flate2::Compression::fast()));
            builder.append_dir_all(format!("agentmux-headless-{version}-linux-x64"), &src).unwrap();
            builder.into_inner().unwrap().finish().unwrap();
            archive
        }

        #[tokio::test]
        async fn a_good_package_is_staged_beside_the_running_version_and_its_program_ran_once() {
            let dir = tempfile::tempdir().unwrap();
            let base = dir.path().join("headless");
            std::fs::create_dir_all(&base).unwrap();
            let archive = package(dir.path(), "0.60.55", GOOD);
            let staged = install_headless_package(&archive, &base, "0.60.55").await.unwrap();
            assert_eq!(staged, base.join("0.60.55"));
            assert!(is_staged_headless(&staged, "0.60.55"));
            assert!(!base.join("0.60.55.new").exists(), "the staging folder is gone");
        }

        #[tokio::test]
        async fn a_program_that_will_not_start_or_says_another_version_is_refused_and_nothing_is_left() {
            let dir = tempfile::tempdir().unwrap();
            let base = dir.path().join("headless");
            std::fs::create_dir_all(&base).unwrap();
            for (program, words) in [
                ("#!/bin/sh\nexit 3\n", "will not start"),
                ("#!/bin/sh\necho '{\"version\":\"0.60.54\"}'\n", "says it is 0.60.54"),
                ("#!/bin/sh\necho nonsense\n", "says it is nothing"),
            ] {
                let archive = package(dir.path(), "0.60.55", program);
                let err = install_headless_package(&archive, &base, "0.60.55").await.unwrap_err();
                assert!(err.contains(words), "{err}");
                assert_eq!(std::fs::read_dir(&base).unwrap().count(), 0, "nothing is left in the install folder: {err}");
                std::fs::remove_dir_all(dir.path().join("pkg")).unwrap();
            }
        }

        #[tokio::test]
        async fn a_package_that_names_another_version_than_its_folder_is_refused() {
            let dir = tempfile::tempdir().unwrap();
            let base = dir.path().join("headless");
            std::fs::create_dir_all(&base).unwrap();
            let archive = package(dir.path(), "0.60.54", GOOD);
            let err = install_headless_package(&archive, &base, "0.60.55").await.unwrap_err();
            assert!(err.contains("isn't an AgentMux Headless 0.60.55 package"), "{err}");
            assert!(!base.join("0.60.55").exists());
        }

        #[tokio::test]
        async fn a_broken_folder_of_the_name_is_replaced_but_the_one_current_leads_to_is_not() {
            let dir = tempfile::tempdir().unwrap();
            let base = dir.path().join("headless");
            std::fs::create_dir_all(base.join("0.60.55")).unwrap();
            std::fs::write(base.join("0.60.55").join("half"), b"x").unwrap();
            let archive = package(dir.path(), "0.60.55", GOOD);
            let staged = install_headless_package(&archive, &base, "0.60.55").await.unwrap();
            assert!(is_staged_headless(&staged, "0.60.55") && !staged.join("half").exists());
            // `current` leads to a folder of that name which is not whole: refused, and left as it is.
            std::fs::remove_dir_all(base.join("0.60.55")).unwrap();
            std::fs::create_dir_all(base.join("0.60.55")).unwrap();
            std::os::unix::fs::symlink(base.join("0.60.55"), base.join("current")).unwrap();
            let err = install_headless_package(&archive, &base, "0.60.55").await.unwrap_err();
            assert!(err.contains("where `current` leads"), "{err}");
            assert!(base.join("0.60.55").is_dir());
        }
    }

    #[test]
    fn the_fallback_unpacks_outside_every_versions_data_folder() {
        let channel = Path::new("/home/u/.agentmux/channels/local-main");
        let own = channel.join("versions").join("0.59.30").join("data").join("updates").join("0.59.34");
        let parent = fallback_parent(Some(channel), "0.59.34", &own);
        assert_eq!(parent, channel.join("updates").join("0.59.34"));
        assert!(!parent.starts_with(channel.join("versions")));
        // Without the channel, this version's own updates/ as before.
        assert_eq!(fallback_parent(None, "0.59.34", &own), own);
    }

    #[test]
    fn a_version_running_from_a_fallback_is_not_staged_beside() {
        let channel = Path::new("/home/u/.agentmux/channels/local-main");
        let desktop = Path::new("/home/u/Desktop/AgentMux-0.59.34");
        assert_eq!(beside_parent(desktop, Some(channel)).as_deref(), Some(Path::new("/home/u/Desktop")));
        // Put in the channel's fallback, or in an old version's data/updates/.
        let in_channel = channel.join("updates/0.59.34/AgentMux-0.59.34");
        let in_old_data = channel.join("versions/0.59.30/data/updates/0.59.34/AgentMux-0.59.34");
        assert_eq!(beside_parent(&in_channel, Some(channel)), None);
        assert_eq!(beside_parent(&in_old_data, Some(channel)), None);
        assert!(beside_parent(&in_channel, None).is_some());
    }

    #[tokio::test]
    async fn a_rename_that_works_is_done_at_once_and_a_missing_source_fails_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::create_dir(&from).unwrap();
        rename_when_free(&from, &to).await.unwrap();
        assert!(to.is_dir() && !from.exists());
        // Not "Access is denied": no waiting.
        let started = std::time::Instant::now();
        assert!(rename_when_free(&dir.path().join("missing"), &dir.path().join("c")).await.is_err());
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    /// A file held open without delete sharing blocks moving its folder, as
    /// a scanner's handle does; the move goes through once it is closed.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_rename_refused_while_a_file_inside_is_open_goes_through_once_it_closes() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("unpacked"), dir.path().join("agentmux-portable"));
        std::fs::create_dir(&from).unwrap();
        std::fs::write(from.join("agentmux.exe"), b"x").unwrap();
        // FILE_SHARE_READ only: no FILE_SHARE_DELETE.
        let held = std::fs::OpenOptions::new().read(true).share_mode(0x1).open(from.join("agentmux.exe")).unwrap();
        assert_eq!(std::fs::rename(&from, &to).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            drop(held);
        });
        rename_when_free(&from, &to).await.unwrap();
        release.await.unwrap();
        assert!(to.join("agentmux.exe").is_file());
    }

    #[test]
    fn an_installer_found_in_place_is_reused_only_if_it_hashes_right() {
        let dir = tempfile::tempdir().unwrap();
        let data = b"agentmux installer bytes";
        let asset = ReleaseAsset {
            name: "AgentMux-0.59.27-x64-setup.exe".into(),
            size: data.len() as u64,
            url: String::new(),
            sha256: hex::encode(Sha256::digest(data)),
        };
        let path = dir.path().join(&asset.name);
        std::fs::write(&path, data).unwrap();
        assert!(is_staged_installer(&path, &asset) && has_release_digest(&path, &asset));
        // The same name and size, other bytes.
        std::fs::write(&path, b"agentmux installer BYTES").unwrap();
        assert!(is_staged_installer(&path, &asset) && !has_release_digest(&path, &asset));
        assert!(!has_release_digest(&dir.path().join("missing.exe"), &asset));
    }

    #[test]
    fn only_the_exact_file_github_lists_is_accepted() {
        let data = b"agentmux release bytes";
        let sha = hex::encode(Sha256::digest(data));
        let mut r = Received::new(data.len() as u64);
        r.push(&data[..5]).unwrap();
        r.push(&data[5..]).unwrap();
        r.finish(&sha.to_uppercase()).unwrap();

        let mut short = Received::new(data.len() as u64 + 1);
        short.push(data).unwrap();
        assert!(short.finish(&sha).unwrap_err().contains("stopped at"));

        let mut long = Received::new(4);
        assert!(long.push(data).unwrap_err().contains("larger"));

        let mut other = Received::new(data.len() as u64);
        other.push(b"agentmux release bytez").unwrap();
        assert!(other.finish(&sha).unwrap_err().contains("checksum"));
    }


    #[tokio::test]
    async fn downloads_left_by_an_interrupted_run_are_removed_and_folders_kept() {
        let updates = tempfile::tempdir().unwrap();
        let dir = updates.path().join("0.59.27");
        std::fs::create_dir_all(dir.join("agentmux-0.59.27-x64-portable")).unwrap();
        // A verified installer waits here for its restart, however long.
        let installer = dir.join("AgentMux-0.59.27-x64-setup.exe");
        std::fs::write(&installer, b"x").unwrap();
        let age = |p: &Path, secs: u64| {
            let t = std::time::SystemTime::now() - Duration::from_secs(secs);
            std::fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap();
        };
        let old = dir.join("4242-agentmux-0.59.27-x64-portable.7z.part");
        let live = dir.join("777-agentmux-0.59.27-x64-portable.7z.part");
        std::fs::write(&old, b"x").unwrap();
        std::fs::write(&live, b"x").unwrap();
        age(&old, 2 * 60 * 60);
        age(&live, 5);
        age(&installer, 2 * 60 * 60);
        remove_abandoned_downloads(updates.path()).await;
        assert!(!old.exists());
        assert!(live.exists());
        assert!(installer.exists());
        assert!(dir.join("agentmux-0.59.27-x64-portable").is_dir());
    }

    #[test]
    fn a_staged_folder_must_be_that_version_and_never_overwrites_another() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("agentmux-0.59.27-x64-portable");
        fake_portable(&folder, "0.59.27");
        assert!(is_staged_portable(&folder, "0.59.27"));
        assert!(!is_staged_portable(&folder, "0.59.28"));
        assert_eq!(free_folder(dir.path(), "agentmux-0.59.27-x64-portable"), dir.path().join("agentmux-0.59.27-x64-portable-2"));
        assert_eq!(free_folder(dir.path(), "other"), dir.path().join("other"));
    }

    /// The real thing, against a published release (125 MB; run by hand):
    /// `cargo test -p agentmux-srv-core --lib -- --ignored real_portable_release`.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore]
    async fn real_portable_release_downloads_verifies_and_unpacks() {
        let name = "agentmux-0.59.27-x64-portable.7z";
        let asset = ReleaseAsset {
            name: name.into(),
            size: 124_705_866,
            url: format!("{RELEASE_DOWNLOAD_PREFIX}v0.59.27/{name}"),
            sha256: "db750e1689752519ad21b730436f783493c63b59ad734677a433e413c9b47f2a".into(),
        };
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(name);
        download(&asset, &file, "0.59.27").await.unwrap();
        let folder = unpack_portable(&file, "0.59.27", dir.path(), "stable").await.unwrap();
        assert!(is_staged_portable(&folder, "0.59.27"));
        // One wrong byte of checksum and the download is refused and removed.
        let wrong = ReleaseAsset { sha256: "0".repeat(64), ..asset };
        let err = download(&wrong, &dir.path().join("again.7z"), "0.59.27").await.unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        assert!(!dir.path().join("again.7z.part").exists());
    }

    /// The release's `.7z` (a fixture with its LZMA2 + BCJ2 coders, see
    /// `update::unpack`) is decoded and the folder lands in place. A zip used to
    /// stand in for it here, which Windows' tar.exe reads, and hid that it
    /// can't read the real thing.
    #[cfg(windows)]
    #[tokio::test]
    async fn unpacks_the_release_7z_and_checks_what_came_out() {
        let dir = tempfile::tempdir().unwrap();
        let archive = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src/backend/testdata/update-portable-0.59.27.7z"));
        let parent = dir.path().join("apps");
        std::fs::create_dir_all(&parent).unwrap();
        let local = "local-main-b28b7a-f62415cd";
        let folder = unpack_portable(&archive, "0.59.27", &parent, local).await.unwrap();
        assert_eq!(folder, parent.join("agentmux-0.59.27-x64-portable"));
        assert!(is_staged_portable(&folder, "0.59.27"));
        // It opens this AgentMux's data, a local build's channel included.
        assert_eq!(agentmux_common::runtime_mode::recorded_channel_in(&folder).as_deref(), Some(local));
        let leftovers = || std::fs::read_dir(&parent).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with('.')).count();
        assert_eq!(leftovers(), 0);
        // Asked again, the staged folder is reused.
        assert_eq!(unpack_portable(&archive, "0.59.27", &parent, local).await.unwrap(), folder);
        // Not by an AgentMux on another channel: it gets a copy of its own.
        let other = unpack_portable(&archive, "0.59.27", &parent, "stable").await.unwrap();
        assert_eq!(other, parent.join("agentmux-0.59.27-x64-portable-2"));
        assert_eq!(agentmux_common::runtime_mode::recorded_channel_in(&other).as_deref(), Some("stable"));
        assert_eq!(agentmux_common::runtime_mode::recorded_channel_in(&folder).as_deref(), Some(local));
        // An archive of another version is refused and leaves nothing.
        let err = unpack_portable(&archive, "0.59.28", &parent, local).await.unwrap_err();
        assert!(err.contains("isn't an AgentMux 0.59.28 portable"), "{err}");
        assert_eq!(leftovers(), 0);
        assert!(!parent.join("agentmux-0.59.28-x64-portable").exists());
    }

    #[test]
    fn a_copy_beside_a_release_file_keeps_its_extension() {
        assert_eq!(release_file_variant("AgentMux_0.59.30_amd64.AppImage", 1), "AgentMux_0.59.30_amd64.AppImage");
        assert_eq!(release_file_variant("AgentMux_0.59.30_amd64.AppImage", 2), "AgentMux_0.59.30_amd64-2.AppImage");
        let dir = tempfile::tempdir().unwrap();
        let asset = ReleaseAsset { name: "AgentMux_0.59.30_amd64.AppImage".into(), size: 3, url: String::new(), sha256: String::new() };
        let copy = dir.path().join("AgentMux_0.59.30_amd64-2.AppImage");
        std::fs::write(&copy, b"abc").unwrap();
        assert!(is_staged_installer(&copy, &asset));
        let other = dir.path().join("AgentMux_0.59.31_amd64.AppImage");
        std::fs::write(&other, b"abc").unwrap();
        assert!(!is_staged_installer(&other, &asset));
    }

    #[test]
    fn an_appimage_is_made_executable_with_its_channel_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("AgentMux_0.59.30_amd64.AppImage");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(appimage_channel(&file), None);
        finish_appimage(&file, "local-main-b28b7a-f62415cd").unwrap();
        assert_eq!(appimage_channel(&file).as_deref(), Some("local-main-b28b7a-f62415cd"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o755);
        }
    }

    #[test]
    fn an_in_app_upgrade_keeps_the_channel_of_the_build_that_downloaded_it() {
        // The channel the instance resolved for its own data wins, whatever the environment says.
        assert_eq!(upgrade_channel(Some("local-main-b28b7a-f62415cd"), None), "local-main-b28b7a-f62415cd");
        assert_eq!(upgrade_channel(Some("local-main-b28b7a-f62415cd"), Some("stable")), "local-main-b28b7a-f62415cd");
        assert_eq!(upgrade_channel(None, Some("local-main-b28b7a-f62415cd")), "local-main-b28b7a-f62415cd");
        // `stable` only when nothing says otherwise (a stable instance, or no channel known at all).
        assert_eq!(upgrade_channel(Some("stable"), None), "stable");
        assert_eq!(upgrade_channel(None, None), "stable");
        assert_eq!(upgrade_channel(Some(""), Some("")), "stable");
    }

    #[test]
    fn an_upgraded_appimage_is_remembered_so_that_moving_it_does_not_lose_its_channel() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join("shared").join(agentmux_common::appimage_record::RECORD_FILE);
        let file = dir.path().join("AgentMux_0.60.30_amd64.AppImage");
        std::fs::write(&file, b"x").unwrap();
        finish_appimage(&file, "local-main-b28b7a-f62415cd").unwrap();
        agentmux_common::appimage_record::remember(&record, &file, "local-main-b28b7a-f62415cd").unwrap();
        // The file moves and is renamed; the record beside it stays behind.
        let moved = dir.path().join("Applications").join("AgentMux_0.60.30_amd64_9f8e7d.AppImage");
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
        std::fs::rename(&file, &moved).unwrap();
        assert_eq!(appimage_channel(&moved), None);
        let found = agentmux_common::appimage_record::lookup(&record, &moved).unwrap();
        assert_eq!(found.channel, "local-main-b28b7a-f62415cd");
    }

    /// The system `tar` unpacks a release-shaped tarball (`AgentMux/` with
    /// `agentmux.sh` above `usr/bin/`) into `AgentMux-<v>` beside the running
    /// folder, recording the channel at its top.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn unpacks_a_linux_tarball_beside_the_running_folder() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let top = src.join("AgentMux");
        std::fs::create_dir_all(top.join("usr/bin")).unwrap();
        std::fs::create_dir_all(top.join("usr/share/agentmux")).unwrap();
        std::fs::write(top.join("agentmux.sh"), b"#!/bin/sh
").unwrap();
        std::fs::write(top.join("usr/bin/agentmux-srv-0.59.30-linux.x64"), b"").unwrap();
        std::fs::write(top.join("usr/share/agentmux/VERSION"), b"0.59.30
").unwrap();
        let archive = dir.path().join("AgentMux_0.59.30_amd64-portable.tar.xz");
        let made = std::process::Command::new(tar_exe()).arg("-cJf").arg(&archive).arg("-C").arg(&src).arg("AgentMux").status().unwrap();
        assert!(made.success());
        let parent = dir.path().join("apps");
        std::fs::create_dir_all(&parent).unwrap();
        let local = "local-main-b28b7a-f62415cd";
        let folder = unpack_portable(&archive, "0.59.30", &parent, local).await.unwrap();
        assert_eq!(folder, parent.join("AgentMux-0.59.30"));
        assert!(is_staged_portable(&folder, "0.59.30"));
        assert_eq!(agentmux_common::runtime_mode::recorded_channel_in(&folder.join("usr/bin")).as_deref(), Some(local));
        let err = unpack_portable(&archive, "0.59.31", &parent, local).await.unwrap_err();
        assert!(err.contains("isn't an AgentMux 0.59.31 portable"), "{err}");
    }

}
