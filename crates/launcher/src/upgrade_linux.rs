// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Linux side of "Upgrade & restart"
//! (`docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md` §4.2, phase
//! 3e), for `upgrade_restart`: checking what srv names to start (a portable's
//! `AgentMux/agentmux.sh`, or an AppImage), asking the user with `zenity` or
//! `kdialog`, and what the new version must not inherit.

use std::path::{Path, PathBuf};

/// What this version's own start set for its own files, which the new
/// version must not inherit: `agentmux.sh` and AppRun point `LD_LIBRARY_PATH`
/// at this version's `usr/bin` (the new launcher would load this `libcef.so`),
/// and AppRun's `APPIMAGE`… would make it think it is this AppImage. Both set
/// their own again when the new version starts.
#[cfg_attr(windows, allow(dead_code))]
pub const NOT_INHERITED: &[&str] = &["LD_LIBRARY_PATH", "APPIMAGE", "APPDIR", "OWD", "ARGV0"];

/// Set on the new version: AppImageLauncher, when installed, otherwise stops a
/// freshly downloaded AppImage at its "integrate?" window until someone answers.
#[cfg_attr(windows, allow(dead_code))]
pub const APPIMAGELAUNCHER_OFF: (&str, &str) = ("APPIMAGELAUNCHER_DISABLE", "1");

/// The Linux portable folder (`AgentMux/`, holding `agentmux.sh`) the launcher
/// in `exe_dir` (its `usr/bin/`) belongs to.
pub fn portable_root(exe_dir: &Path) -> Option<PathBuf> {
    if !exe_dir.ends_with("usr/bin") {
        return None;
    }
    let root = exe_dir.parent()?.parent()?;
    root.join("agentmux.sh").is_file().then(|| root.to_path_buf())
}

/// Whether `name` is the release's AppImage for `version`
/// (`AgentMux_<v>_amd64.AppImage`), or the copy srv makes beside one recorded
/// for another channel (`AgentMux_<v>_amd64-2.AppImage`).
fn is_appimage_name(name: &str, version: &str) -> bool {
    name.strip_prefix(&format!("AgentMux_{version}_amd64"))
        .and_then(|rest| rest.strip_suffix(".AppImage"))
        .is_some_and(|n| n.is_empty() || n.strip_prefix('-').is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())))
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Check the new version srv names at `target` against this install. This
/// install is a portable in `own_root`, or the AppImage `own_appimage`; the
/// new version, of `version`, is where srv puts it: beside this one, or in
/// `updates/<v>/` of the channel (`channel_dir`) or of this version's
/// `data_dir`.
/// - A portable: `agentmux.sh` of a folder whose `usr/share/agentmux/VERSION`
///   says `version` and which holds that version's srv.
/// - An AppImage: that version's release file, executable.
pub fn check_target(
    target: &Path,
    version: &str,
    own_root: Option<&Path>,
    own_appimage: Option<&Path>,
    data_dir: &Path,
    channel_dir: &Path,
) -> Result<(), String> {
    if !target.is_absolute() || !target.is_file() {
        return Err(format!("{} isn't an AgentMux {version}", target.display()));
    }
    let dir = target.parent().ok_or("the new version has no folder")?;
    let updates = [data_dir, channel_dir].map(|d| d.join("updates").join(version));
    let in_updates = |d: Option<&Path>| d.is_some_and(|d| updates.iter().any(|u| u == d));
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name == "agentmux.sh" {
        let own = own_root.ok_or("this AgentMux isn't a Linux portable")?;
        let says = std::fs::read_to_string(dir.join("usr/share/agentmux/VERSION")).unwrap_or_default();
        if says.trim() != version || !dir.join("usr/bin").join(format!("agentmux-srv-{version}-linux.x64")).is_file() {
            return Err(format!("{} isn't an AgentMux {version} portable", dir.display()));
        }
        if dir == own {
            return Err("that is the running AgentMux".into());
        }
        if dir.parent() != own.parent() && !in_updates(dir.parent()) {
            return Err(format!("{} isn't where AgentMux put the new version", dir.display()));
        }
        return Ok(());
    }
    let own = own_appimage.ok_or("this AgentMux isn't an AppImage")?;
    if !is_appimage_name(&name, version) || !is_executable(target) {
        return Err(format!("{} isn't the AgentMux {version} AppImage", target.display()));
    }
    if target == own {
        return Err("that is the running AgentMux".into());
    }
    if Some(dir) != own.parent() && !in_updates(Some(dir)) {
        return Err(format!("{} isn't where AgentMux put the new version", target.display()));
    }
    Ok(())
}

/// `text` for zenity's `--text`, which reads Pango markup: a path's `&`, `<`
/// or `>` shown as they are.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn pango_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The dialog's process while it is open (0 when none).
#[cfg(target_os = "linux")]
static DIALOG_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Ask the user `body` in a native dialog, `zenity` (GNOME and most desktops)
/// or else `kdialog` (KDE): a separate program no page or agent in AgentMux
/// can click. `true` only for an explicit "Upgrade & restart". With neither
/// installed, nothing restarts: the new version is staged, and the user can
/// start it.
#[cfg(target_os = "linux")]
pub fn confirm(title: &str, body: &str) -> bool {
    confirm_labelled(title, body, "Upgrade & restart")
}

/// [`confirm`] with its own name for the Yes button (the other is "Not now").
#[cfg(target_os = "linux")]
pub fn confirm_labelled(title: &str, body: &str, yes: &str) -> bool {
    ask_labelled(title, body, yes) == Some(true)
}

/// [`confirm_labelled`], telling a "no" (`Some(false)`) from a question nobody saw (`None`): no dialog program, or one
/// that could not show it.
#[cfg(target_os = "linux")]
pub fn ask_labelled(title: &str, body: &str, yes: &str) -> Option<bool> {
    use std::sync::atomic::Ordering;
    let markup = pango_escape(body);
    let zenity_title = format!("--title={title}");
    let zenity_text = format!("--text={markup}");
    let zenity_ok = format!("--ok-label={yes}");
    let dialogs: [(&str, Vec<&str>); 2] = [
        ("zenity", vec!["--question", &zenity_title, &zenity_text, &zenity_ok, "--cancel-label=Not now", "--width=460"]),
        ("kdialog", vec!["--title", title, "--yes-label", yes, "--no-label", "Not now", "--yesno", body]),
    ];
    for (program, args) in dialogs {
        let mut cmd = std::process::Command::new(program);
        cmd.args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
        // Not this version's libraries: they could break the dialog's own.
        for key in NOT_INHERITED {
            cmd.env_remove(key);
        }
        cmd.stderr(std::process::Stdio::piped());
        match cmd.spawn() {
            Ok(child) => {
                let pid = child.id();
                DIALOG_PID.store(pid, Ordering::SeqCst);
                let answer = child
                    .wait_with_output()
                    .ok()
                    .and_then(|out| crate::quit_ask::linux_answer(out.status.code(), &String::from_utf8_lossy(&out.stderr)));
                // Only if it's still ours: a newer dialog may have opened
                // after this one was closed.
                let _ = DIALOG_PID.compare_exchange(pid, 0, Ordering::SeqCst, Ordering::SeqCst);
                return answer;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                crate::log(&format!("upgrade: couldn't open {program} to ask: {e}"));
                return None;
            }
        }
    }
    crate::log("upgrade: neither zenity nor kdialog is installed to ask with; the new version is staged, start it yourself");
    None
}

/// Tell the user `body` in a native dialog (`zenity` or `kdialog`), and wait for
/// the OK; with neither installed, it only goes to the log.
#[cfg(target_os = "linux")]
pub fn notify(title: &str, body: &str) {
    crate::log(&format!("{title}: {body}"));
    let zenity_title = format!("--title={title}");
    let zenity_text = format!("--text={}", pango_escape(body));
    let dialogs: [(&str, Vec<&str>); 2] = [
        ("zenity", vec!["--info", &zenity_title, &zenity_text, "--width=460"]),
        ("kdialog", vec!["--title", title, "--msgbox", body]),
    ];
    for (program, args) in dialogs {
        let mut cmd = std::process::Command::new(program);
        cmd.args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
        for key in NOT_INHERITED {
            cmd.env_remove(key);
        }
        match cmd.status() {
            Ok(_) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return,
        }
    }
}

/// Close the open dialog (as "Not now").
#[cfg(target_os = "linux")]
pub fn dismiss() {
    let pid = DIALOG_PID.swap(0, std::sync::atomic::Ordering::SeqCst);
    if pid != 0 {
        // SAFETY: signals the dialog this launcher started and still waits on.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    }
}

/// The user service (`foo.service` under `user@N.service`) a process lives in, from its `/proc/<pid>/cgroup`
/// text; `None` for a desktop app scope, a login session, or a system service. systemd ends every process of a
/// service when the service stops, so a version started from inside one is ended with it: the unit has to be
/// left, not just the process group. The deepest `.service` or `.scope` part names the unit (a service may
/// have sub-groups of its own, a scope never sits under a service).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn user_service_of(cgroup: &str) -> Option<String> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    if !path.split('/').any(|p| p.starts_with("user@") && p.ends_with(".service")) {
        return None;
    }
    let unit = path.rsplit('/').find(|p| p.ends_with(".service") || p.ends_with(".scope"))?;
    (unit.ends_with(".service") && !unit.starts_with("user@")).then(|| unit.to_string())
}

/// `cmd` run in a scope of its own (`systemd-run --user --scope`): it keeps the environment and the
/// working folder it was given, and systemd-run replaces itself with the program once the scope exists.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn in_own_scope(cmd: &std::process::Command, unit_id: &str) -> std::process::Command {
    let mut run = std::process::Command::new("systemd-run");
    run.args(["--user", "--scope", "--collect", "--quiet"]).arg(format!("--unit=agentmux-start-{unit_id}")).arg("--").arg(cmd.get_program()).args(cmd.get_args());
    for (key, value) in cmd.get_envs() {
        match value {
            Some(v) => run.env(key, v),
            None => run.env_remove(key),
        };
    }
    if let Some(dir) = cmd.get_current_dir() {
        run.current_dir(dir);
    }
    run
}

/// How `child` ended if it did within `window`, polled every 25 ms; `None` while it still runs.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn exited_early(child: &mut std::process::Child, window: std::time::Duration) -> Option<std::process::ExitStatus> {
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if start.elapsed() < window => std::thread::sleep(std::time::Duration::from_millis(25)),
            _ => return None,
        }
    }
}

/// How long the old version watches the new one it started: a program that can't run here ends within it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) const WATCH: std::time::Duration = std::time::Duration::from_secs(3);

/// An error when the new version `child` failed within [`WATCH`]. What it started ends with it, so that nothing of it runs
/// beside the version that starts again. One that ended well gave the launch to an AgentMux of its version that runs already.
#[cfg(target_os = "linux")]
pub(crate) fn keeps_running(child: &mut std::process::Child) -> std::io::Result<()> {
    let Some(status) = exited_early(child, WATCH).filter(|status| !status.success()) else { return Ok(()) };
    end_what_it_started(child);
    Err(std::io::Error::other(format!("it ended as soon as it started ({status})")))
}

/// Ends what is left of a start that failed: the process group that `child` was started as the leader of.
#[cfg(target_os = "linux")]
pub(crate) fn end_what_it_started(child: &std::process::Child) {
    // SAFETY: a signal to a process group; there may be nothing left in it.
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
}

/// The new version at `new` did not start, because of `why`: start this one (its launcher is in `exe_dir`) again and leave the
/// reason for its version panel (`agentmux_common::desktop_upgrade`). `false` when it can't be started either.
#[cfg(target_os = "linux")]
pub(crate) fn start_this_version_again(new: &Path, why: &std::io::Error, exe_dir: &Path, instance_dir: &Path) -> bool {
    let appimage = std::env::current_exe().ok().and_then(|exe| agentmux_common::runtime_mode::running_appimage(&exe));
    let own = appimage.or_else(|| portable_root(exe_dir).map(|root| root.join("agentmux.sh")));
    own.is_some_and(|own| go_back_to(&own, new, why, instance_dir))
}

#[cfg(target_os = "linux")]
fn go_back_to(own: &Path, new: &Path, why: &std::io::Error, instance_dir: &Path) -> bool {
    use agentmux_common::desktop_upgrade::{self, Record, Starting};
    let record = Record {
        outcome: agentmux_common::headless_upgrade::Outcome::Failed,
        from: env!("CARGO_PKG_VERSION").into(),
        to: version_of(new).unwrap_or_default(),
        finished_unix: agentmux_common::time::now_secs_u64(),
        reason: format!("the new version could not be started: {why}"),
        starting: Starting::Old,
    };
    if let Err(e) = desktop_upgrade::write(instance_dir, &record) {
        crate::log(&format!("upgrade: couldn't leave the reason for the next start: {e}"));
    }
    match crate::upgrade_restart::relaunch(&crate::upgrade_restart::Staged::Launcher(own.to_path_buf())) {
        Ok(()) => crate::log(&format!("upgrade: started this version again ({})", own.display())),
        Err(e) => {
            crate::log(&format!("upgrade: couldn't start this version again ({}): {e}", own.display()));
            desktop_upgrade::clear(instance_dir);
            return false;
        }
    }
    true
}

/// The version of the portable or AppImage started by `launcher`, as [`check_target`] checked it.
#[cfg(target_os = "linux")]
fn version_of(launcher: &Path) -> Option<String> {
    let name = launcher.file_name()?.to_str()?;
    if name == "agentmux.sh" {
        return std::fs::read_to_string(launcher.parent()?.join("usr/share/agentmux/VERSION")).ok().map(|v| v.trim().to_string());
    }
    name.strip_prefix("AgentMux_")?.split_once("_amd64").map(|(version, _)| version.to_string())
}

#[cfg(test)]
mod tests {
    /// A portable whose `agentmux.sh` runs `body`.
    #[cfg(target_os = "linux")]
    fn portable_that(root: &Path, version: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(root.join("usr/share/agentmux")).unwrap();
        std::fs::write(root.join("usr/share/agentmux/VERSION"), version).unwrap();
        let script = root.join("agentmux.sh");
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn after_a_new_version_that_ends_at_once_only_the_old_one_runs_and_its_start_says_why() {
        use crate::upgrade_restart::{relaunch, Staged};
        let dir = tempfile::tempdir().unwrap();
        let seen = |name: &str| dir.path().join(name);
        let alive = |file: &Path| {
            let pid: i32 = std::fs::read_to_string(file).unwrap().trim().parse().unwrap();
            // A process that was killed and not yet collected is not running.
            std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| !stat.contains(") Z "))
        };
        // The new version starts a part of itself and then fails.
        let part = seen("part");
        let new = portable_that(&seen("AgentMux-0.99.1"), "0.99.1", &format!("sleep 30 & echo $! > '{}'\nexit 127", part.display()));
        let old = portable_that(&seen("AgentMux"), env!("CARGO_PKG_VERSION"), &format!("echo $$ > '{}'\nexec sleep 5", seen("old").display()));

        let why = relaunch(&Staged::Launcher(new.clone())).expect_err("it can't run here");
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!alive(&part), "nothing of the new version is left when the old one starts");
        assert!(super::go_back_to(&old, &new, &why, dir.path()));
        assert!(alive(&seen("old")));

        let record = agentmux_common::desktop_upgrade::read(dir.path()).expect("the reason, for the version panel");
        assert_eq!((record.from.as_str(), record.to.as_str()), (env!("CARGO_PKG_VERSION"), "0.99.1"));
        assert_eq!(record.reason, "the new version could not be started: it ended as soon as it started (exit status: 127)");

        // The old one can't start either: nothing says it runs again.
        let broken = portable_that(&seen("broken"), "0.1.0", "exit 1");
        assert!(!super::go_back_to(&broken, &new, &why, dir.path()));
        assert_eq!(agentmux_common::desktop_upgrade::read(dir.path()), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_new_versions_number_is_read_from_the_folder_or_the_appimages_name() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(super::version_of(&portable_that(dir.path(), "0.60.103\n", "")).as_deref(), Some("0.60.103"));
        for name in ["AgentMux_0.60.103_amd64.AppImage", "AgentMux_0.60.103_amd64-2.AppImage"] {
            assert_eq!(super::version_of(&Path::new("/apps").join(name)).as_deref(), Some("0.60.103"));
        }
    }

    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_start_that_fails_at_once_is_seen_and_one_that_keeps_running_is_not() {
        let window = std::time::Duration::from_millis(1500);
        let mut failing = std::process::Command::new("sh").args(["-c", "exit 3"]).spawn().unwrap();
        let status = exited_early(&mut failing, window).expect("ended within the window");
        assert_eq!(status.code(), Some(3));
        let mut running = std::process::Command::new("sh").args(["-c", "sleep 5"]).spawn().unwrap();
        assert!(exited_early(&mut running, std::time::Duration::from_millis(200)).is_none());
        let _ = running.kill();
        let _ = running.wait();
    }

    #[test]
    fn a_process_in_a_user_service_is_found_and_an_app_scope_or_session_is_not() {
        let svc = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/agentmux.service\n";
        assert_eq!(user_service_of(svc).as_deref(), Some("agentmux.service"));
        let sub = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/agentmux.service/agents\n";
        assert_eq!(user_service_of(sub).as_deref(), Some("agentmux.service"), "a sub-group of the service");
        let app = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-agentmux-4242.scope\n";
        assert_eq!(user_service_of(app), None, "a desktop launcher's scope");
        let session = "0::/user.slice/user-1000.slice/session-3.scope\n";
        assert_eq!(user_service_of(session), None, "a login session");
        let system = "0::/system.slice/agentmux.service\n";
        assert_eq!(user_service_of(system), None, "a system service has no user manager to ask");
        let init = "0::/user.slice/user-1000.slice/user@1000.service/init.scope\n";
        assert_eq!(user_service_of(init), None);
        assert_eq!(user_service_of("12:cpu:/foo\n"), None, "cgroup v1 only");
        assert_eq!(user_service_of(""), None);
    }

    #[test]
    fn a_start_in_its_own_scope_keeps_the_program_arguments_environment_and_folder() {
        let mut cmd = std::process::Command::new("/opt/AgentMux/agentmux");
        cmd.arg("--flag").env("KEPT", "1").env_remove("DROPPED").current_dir("/opt/AgentMux");
        let run = in_own_scope(&cmd, "1797915653-77");
        assert_eq!(run.get_program(), "systemd-run");
        let args: Vec<_> = run.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["--user", "--scope", "--collect", "--quiet", "--unit=agentmux-start-1797915653-77", "--", "/opt/AgentMux/agentmux", "--flag"]);
        let envs: Vec<_> = run.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect();
        assert!(envs.contains(&("KEPT".to_string(), Some("1".to_string()))), "{envs:?}");
        assert!(envs.contains(&("DROPPED".to_string(), None)), "{envs:?}");
        assert_eq!(run.get_current_dir(), Some(Path::new("/opt/AgentMux")));
    }

    #[test]
    fn appimage_names_are_the_release_s_or_srv_s_copy() {
        assert!(is_appimage_name("AgentMux_0.59.30_amd64.AppImage", "0.59.30"));
        assert!(is_appimage_name("AgentMux_0.59.30_amd64-2.AppImage", "0.59.30"));
        assert!(!is_appimage_name("AgentMux_0.59.31_amd64.AppImage", "0.59.30"));
        assert!(!is_appimage_name("AgentMux_0.59.30_amd64-x.AppImage", "0.59.30"));
        assert!(!is_appimage_name("AgentMux_0.59.30_amd64.AppImage.part", "0.59.30"));
    }

    #[test]
    fn paths_show_as_they_are_in_zenity() {
        assert_eq!(pango_escape("/home/a&b/<x>"), "/home/a&amp;b/&lt;x&gt;");
    }

    fn portable(at: &Path, version: &str) -> PathBuf {
        std::fs::create_dir_all(at.join("usr/bin")).unwrap();
        std::fs::create_dir_all(at.join("usr/share/agentmux")).unwrap();
        std::fs::write(at.join("agentmux.sh"), b"").unwrap();
        std::fs::write(at.join("usr/share/agentmux/VERSION"), format!("{version}\n")).unwrap();
        std::fs::write(at.join("usr/bin").join(format!("agentmux-srv-{version}-linux.x64")), b"").unwrap();
        at.join("agentmux.sh")
    }

    #[test]
    fn only_that_versions_portable_beside_this_one_or_in_updates_starts() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let chan = root.path().join("channel");
        let own = root.path().join("AgentMux");
        portable(&own, "0.59.29");
        assert_eq!(portable_root(&own.join("usr/bin")).as_deref(), Some(own.as_path()));
        assert_eq!(portable_root(&own.join("usr/lib")), None);
        let new = portable(&root.path().join("AgentMux-0.59.30"), "0.59.30");
        assert!(check_target(&new, "0.59.30", Some(&own), None, &data, &chan).is_ok());
        let staged = portable(&data.join("updates/0.59.30/AgentMux-0.59.30"), "0.59.30");
        assert!(check_target(&staged, "0.59.30", Some(&own), None, &data, &chan).is_ok());
        // srv's fallback when the folder beside this one can't be written.
        let in_channel = portable(&chan.join("updates/0.59.30/AgentMux-0.59.30"), "0.59.30");
        assert!(check_target(&in_channel, "0.59.30", Some(&own), None, &data, &chan).is_ok());
        assert!(check_target(&in_channel, "0.59.30", Some(&own), None, &data, &root.path().join("other")).is_err());
        // Not that version, not this install's kind, the running one, or elsewhere.
        assert!(check_target(&new, "0.59.31", Some(&own), None, &data, &chan).is_err());
        assert!(check_target(&new, "0.59.30", None, Some(Path::new("/x.AppImage")), &data, &chan).is_err());
        assert!(check_target(&own.join("agentmux.sh"), "0.59.29", Some(&own), None, &data, &chan).is_err());
        let far = portable(&root.path().join("elsewhere/AgentMux-0.59.30"), "0.59.30");
        assert!(check_target(&far, "0.59.30", Some(&own), None, &data, &chan).is_err());
        assert!(check_target(Path::new("agentmux.sh"), "0.59.30", Some(&own), None, &data, &chan).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn only_that_versions_executable_appimage_beside_this_one_starts() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let chan = root.path().join("channel");
        let own = root.path().join("AgentMux_0.59.29_amd64.AppImage");
        std::fs::write(&own, b"").unwrap();
        let new = root.path().join("AgentMux_0.59.30_amd64.AppImage");
        std::fs::write(&new, b"").unwrap();
        assert!(check_target(&new, "0.59.30", None, Some(&own), &data, &chan).is_err(), "not executable yet");
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(check_target(&new, "0.59.30", None, Some(&own), &data, &chan).is_ok());
        // srv's fallback when the folder beside this one can't be written.
        std::fs::create_dir_all(chan.join("updates/0.59.30")).unwrap();
        let in_channel = chan.join("updates/0.59.30/AgentMux_0.59.30_amd64.AppImage");
        std::fs::copy(&new, &in_channel).unwrap();
        assert!(check_target(&in_channel, "0.59.30", None, Some(&own), &data, &chan).is_ok());
        assert!(check_target(&new, "0.59.30", Some(root.path()), None, &data, &chan).is_err(), "not an AppImage install");
        assert!(check_target(&new, "0.59.31", None, Some(&own), &data, &chan).is_err());
    }
}
