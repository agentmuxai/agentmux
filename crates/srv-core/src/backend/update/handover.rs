// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The server's half of "Headless upgrades itself" (`docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md` §6.2, build U2):
//! the plan, the helper that is started to carry it out, and what the server says about an upgrade that did not finish.
//!
//! Once a release is staged (`update::download`) and the agents are out of their turns (`update::restart`), the server writes
//! the plan, starts `agentmux upgrade-apply` so that it outlives the server's own stop (spec §6.2 step 10: each platform needs
//! its own way, proved on all three), and stops itself. The helper waits for it to leave, moves `current`, starts the install
//! again, watches the new version answer, and puts everything back when it does not. It writes `<base>/upgrade/result.json`;
//! the server that starts next reads it (`recover`) and says so when the upgrade did not finish.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use agentmux_common::headless_upgrade::{
    current_uid, helper_label, program_name, read_pending_plan, read_report, remove_plan, write_plan, write_report, Outcome, Plan, Report, Starter, HELPER_LOG, RESULT_FILE,
    UPGRADE_DIR,
};

use crate::backend::update::install::{HeadlessManager, InstallKind};

/// What the server knows of itself that the plan carries, set once by the program that serves.
struct Context {
    web_port: u16,
    /// Ends the server the way a SIGTERM does.
    stop: tokio_util::sync::CancellationToken,
}

static CONTEXT: Mutex<Option<Context>> = Mutex::new(None);

/// The server's own web port, and the token that ends it, once it serves. Without it a Headless upgrade can't hand over.
pub fn set_context(web_port: u16, stop: tokio_util::sync::CancellationToken) {
    *CONTEXT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Context { web_port, stop });
}

/// The data root this server was started with (`--home`), when it is not the default. The variable it came in is taken out of
/// the environment as the server starts, so it is kept here first.
static HOME: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Keep `home_override`, the value of `AGENTMUX_HOME_OVERRIDE`, for the plan. Called before the server removes the variable.
pub fn note_home(home_override: Option<&std::ffi::OsStr>) {
    *HOME.lock().unwrap_or_else(|e| e.into_inner()) = home_override.filter(|v| !v.is_empty()).map(PathBuf::from);
}

/// The `--public-origin` this server was started with, for the plan.
static PUBLIC_ORIGIN: Mutex<Option<String>> = Mutex::new(None);

/// Keep the public address the server serves under, so that an upgrade starts the new version with it.
pub fn note_public_origin(origin: Option<&str>) {
    *PUBLIC_ORIGIN.lock().unwrap_or_else(|e| e.into_inner()) = origin.map(str::to_string);
}

/// A helper that has not finished this long after its plan was written is taken to have died: its own waits add up to well
/// under this (spec §6.2: 120 s for the server to leave, 300 s for the new version, 120 s for the old one again).
const ABANDONED_AFTER_SECS: u64 = 20 * 60;

/// The plan for upgrading the install `kind` from `from` to `to`, or why this install can't be handed over. Nothing is
/// written or started.
pub(crate) fn plan_for(kind: &InstallKind, from: &str, to: &str, web_port: u16, channel: &str, home: Option<PathBuf>, pid: u32, now: u64) -> Result<Plan, String> {
    let (base, manager) = match kind {
        InstallKind::HeadlessUser { base, manager } => (base, *manager),
        InstallKind::HeadlessService { .. } => return Err("the Windows service is upgraded with `agentmux service update`, from an administrator's terminal".to_string()),
        _ => return Err("this isn't a Headless install that upgrades itself".to_string()),
    };
    if channel.is_empty() {
        return Err("this server's channel isn't known".to_string());
    }
    let starter = match manager {
        HeadlessManager::Systemd => Starter::Systemd,
        HeadlessManager::Launchd => Starter::Launchd,
        HeadlessManager::Task => Starter::Task,
        HeadlessManager::Direct => Starter::Direct,
    };
    if !crate::backend::update::download::is_staged_headless(&base.join(to), to) {
        return Err(format!("{} is gone; download the new version again", base.join(to).display()));
    }
    // The helper is the running version's own program: it must be where the install says it is.
    if !base.join(from).join("bin").join(program_name()).is_file() {
        return Err(format!("this version's program isn't in {}, so the upgrade can't be started from it", base.join(from).display()));
    }
    Ok(Plan {
        from: from.to_string(),
        to: to.to_string(),
        base: base.clone(),
        starter,
        channel: channel.to_string(),
        home,
        web_port,
        // Filled by `plan_here`: only the running server knows them.
        secret_store: None,
        public_origin: None,
        server_pid: pid,
        at_unix: now,
        rollback: false,
    })
}

/// The plan for this server, from what it is and where it runs.
pub(crate) fn plan_here(kind: &InstallKind, from: &str, to: &str) -> Result<Plan, String> {
    let web_port = CONTEXT.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|c| c.web_port).ok_or("this server isn't serving yet")?;
    let channel = std::env::var("AGENTMUX_CHANNEL").unwrap_or_default();
    let home = HOME.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut plan = plan_for(kind, from, to, web_port, &channel, home, std::process::id(), agentmux_common::time::now_secs_u64())?;
    plan.secret_store = Some(crate::identity::secret_store::backend_name().to_string());
    plan.public_origin = PUBLIC_ORIGIN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // Right before the stop: an AgentMux of another version may have started while the agents' turns were waited for.
    match crate::registry::shared_guard::beside_refusal(to) {
        Some(why) => Err(why),
        None => Ok(plan),
    }
}

/// Write the plan, start the helper, and end this server. Blocking, and only called once the restart is decided. After an
/// `Err` nothing has been stopped: the server goes on, and the plan is taken away again.
pub(crate) fn hand_over(plan: &Plan) -> Result<(), String> {
    let stop = CONTEXT.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|c| c.stop.clone()).ok_or("this server isn't serving yet")?;
    // An answer left by an earlier upgrade must not be taken for this one's.
    let _ = std::fs::remove_file(plan.base.join(UPGRADE_DIR).join(RESULT_FILE));
    let path = write_plan(plan).map_err(|e| format!("can't write the plan: {e}"))?;
    if let Err(e) = launch_helper(plan, &path) {
        remove_plan(&plan.base);
        return Err(e);
    }
    // The request first, the line after: the server's shutdown deadline starts at the cancel, and a log that blocks must not
    // be able to hold it back.
    stop.cancel();
    tracing::info!(from = %plan.from, to = %plan.to, "upgrade: the helper is running; stopping this server");
    Ok(())
}

/// What the helper has said about `plan`, once it has said it.
pub(crate) fn report_for(plan: &Plan) -> Option<Report> {
    read_report(&plan.base).filter(|r| r.to == plan.to && r.from == plan.from && r.finished_unix >= plan.at_unix)
}

// --- Starting the helper so that it outlives the server ----------------------------------------------------------

/// The command that runs the helper for `plan`, as a `systemd-run` argument list (under `systemd --user` the helper is its
/// own transient unit, because systemd stops every process of the server's unit when the server leaves).
pub(crate) fn systemd_run_args(plan: &Plan, exe: &Path, plan_path: &Path, log: &Path) -> Vec<String> {
    let mut args: Vec<String> = ["--user", "--collect", "--quiet"].iter().map(|s| s.to_string()).collect();
    args.push(format!("--unit=agentmux-upgrade-{}", plan.at_unix));
    args.push(format!("--property=StandardOutput=append:{}", log.display()));
    args.push(format!("--property=StandardError=append:{}", log.display()));
    args.push("--".to_string());
    args.extend(helper_args(plan, exe, plan_path));
    args
}

/// The program and its arguments: `agentmux --channel C [--home H] upgrade-apply <plan>`.
pub(crate) fn helper_args(plan: &Plan, exe: &Path, plan_path: &Path) -> Vec<String> {
    let mut args = vec![exe.to_string_lossy().into_owned(), "--channel".to_string(), plan.channel.clone()];
    if let Some(home) = &plan.home {
        args.push("--home".to_string());
        args.push(home.to_string_lossy().into_owned());
    }
    args.push("upgrade-apply".to_string());
    args.push(plan_path.to_string_lossy().into_owned());
    args
}

/// The launchd job that runs the helper once, away from the server's own job: a separate job survives the server's, and it
/// works for a plist written before this feature existed. Loaded with `launchctl bootstrap` from `<base>/upgrade/` (never
/// `~/Library/LaunchAgents`, so it is not started again at the next login) and removed by the helper when it ends.
pub(crate) fn render_helper_plist(plan: &Plan, exe: &Path, plan_path: &Path, log: &Path) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let args: String = helper_args(plan, exe, plan_path).iter().map(|a| format!("<string>{}</string>", esc(a))).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict>\
         <key>Label</key><string>{}</string>\
         <key>ProgramArguments</key><array>{args}</array>\
         <key>RunAtLoad</key><true/>\
         <key>StandardOutPath</key><string>{log}</string>\
         <key>StandardErrorPath</key><string>{log}</string>\
         </dict></plist>\n",
        esc(&helper_label(plan)),
        log = esc(&log.to_string_lossy()),
    )
}

/// Start the helper so that it keeps running after the server's stop, the way the platform needs (proved on each:
/// spec §6.2 step 10). The helper's own output goes to `<base>/upgrade/helper.log`. The server's own `AGENTMUX_*` variables
/// are not passed on: the helper learns the channel and the data root from its arguments.
pub(crate) fn launch_helper(plan: &Plan, plan_path: &Path) -> Result<(), String> {
    let exe = plan.base.join(&plan.from).join("bin").join(program_name());
    let log = plan.base.join(UPGRADE_DIR).join(HELPER_LOG);
    let run = |program: &str, args: &[String]| -> Result<(), String> {
        let mut cmd = std::process::Command::new(program);
        cmd.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        crate::backend::pane_env::sanitize_external_std_command(&mut cmd);
        let status = cmd.status().map_err(|e| format!("cannot run {program}: {e}"))?;
        if status.success() { Ok(()) } else { Err(format!("{program} ended with {status}")) }
    };
    match plan.starter {
        Starter::Systemd => run("systemd-run", &systemd_run_args(plan, &exe, plan_path, &log)),
        Starter::Launchd => {
            let plist = plan.base.join(UPGRADE_DIR).join(format!("{}.plist", helper_label(plan)));
            std::fs::write(&plist, render_helper_plist(plan, &exe, plan_path, &log)).map_err(|e| format!("cannot write {}: {e}", plist.display()))?;
            run("launchctl", &["bootstrap".to_string(), format!("gui/{}", current_uid()), plist.to_string_lossy().into_owned()])
        }
        Starter::Task | Starter::Direct => {
            let out = std::fs::OpenOptions::new().create(true).append(true).open(&log).map_err(|e| format!("cannot open {}: {e}", log.display()))?;
            let err = out.try_clone().map_err(|e| e.to_string())?;
            let args = helper_args(plan, &exe, plan_path);
            let mut cmd = std::process::Command::new(&args[0]);
            cmd.args(&args[1..]).stdin(std::process::Stdio::null()).stdout(out).stderr(err);
            crate::backend::pane_env::sanitize_external_std_command(&mut cmd);
            detach(&mut cmd);
            cmd.spawn().map(|_| ()).map_err(|e| format!("cannot start the helper: {e}"))
        }
    }
}

/// The helper leaves the server's session (unix) or becomes a process of its own with no console (Windows: detached, its own
/// process group, and no breakaway from the task's job, which the task refuses).
#[cfg(unix)]
fn detach(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: `setsid` is async-signal-safe and the closure touches nothing else.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

#[cfg(windows)]
fn detach(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(not(any(unix, windows)))]
fn detach(_cmd: &mut std::process::Command) {}

/// Start `agentmux restart` as a process of its own, outside every pane's: those end with this server, so a restart run
/// in one would stop it and never start it.
pub fn start_restart_outside() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find this program: {e}"))?.with_file_name(program_name());
    if !exe.is_file() {
        return Err(format!("{} is not there", exe.display()));
    }
    let channel = std::env::var("AGENTMUX_CHANNEL").ok().filter(|c| !c.is_empty()).ok_or("this server's channel isn't known")?;
    let home = HOME.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--channel").arg(channel);
    if let Some(home) = home {
        cmd.arg("--home").arg(home);
    }
    cmd.arg("restart").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    crate::backend::pane_env::sanitize_external_std_command(&mut cmd);
    detach(&mut cmd);
    cmd.spawn().map(|_| ()).map_err(|e| format!("cannot start the restart: {e}"))
}

// --- After an upgrade that did not finish ------------------------------------------------------------------------

/// What `recover` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Recovery {
    /// Nothing to say.
    Nothing,
    /// The upgrade to `to` did not finish: what the version panel says.
    Failed { to: String, line: String },
    /// The person went back from this version, and what runs is what they went back to.
    WentBack { from: String },
    /// A helper that may still be at work: look again in this many seconds.
    Later(u64),
}

/// What the server that has just started makes of the last upgrade: the helper's `result.json`, and a plan with no result.
/// An upgrade that did not finish (rolled back, or failed) is said once the version it was for is offered again. A plan
/// whose helper is long gone with no result is closed here: if this is the new version the upgrade worked and is recorded as
/// so; if this is the old one it did not, and says so. A recent plan is a helper at work (the old version is started again by
/// the helper itself), so it is looked at again later.
pub(crate) fn recover(base: &Path, running: &str, now: u64) -> Recovery {
    let said = |report: &Report| -> Recovery {
        match report.failure_line() {
            Some(line) if report.from == running => Recovery::Failed { to: report.to.clone(), line },
            // Only a rollback goes to an older version.
            None if report.to == running && crate::backend::update::check::is_newer(&report.from, running) => Recovery::WentBack { from: report.from.clone() },
            _ => Recovery::Nothing,
        }
    };
    let Some(plan) = read_pending_plan(base) else {
        return read_report(base).map_or(Recovery::Nothing, |r| said(&r));
    };
    if let Some(report) = report_for(&plan) {
        remove_plan(base);
        return said(&report);
    }
    let abandoned_at = plan.at_unix.saturating_add(ABANDONED_AFTER_SECS);
    if now < abandoned_at {
        return Recovery::Later(abandoned_at - now);
    }
    remove_plan(base);
    if running == plan.to {
        let report = Report { outcome: Outcome::Ok, from: plan.from, to: plan.to, reason: None, finished_unix: now };
        let _ = write_report(base, &report);
        said(&report)
    } else if running == plan.from {
        let report = Report {
            outcome: Outcome::Failed,
            from: plan.from,
            to: plan.to,
            reason: Some("the upgrade helper stopped before it finished".to_string()),
            finished_unix: now,
        };
        let _ = write_report(base, &report);
        said(&report)
    } else {
        Recovery::Nothing
    }
}

/// The last upgrade that did not finish, as `recover` found it: the version it was for and what to say.
static NOTE: Mutex<Option<(String, String)>> = Mutex::new(None);

/// What to say with a staged `version`: why an upgrade to it did not finish earlier, if one did not.
pub(crate) fn note_for(version: &str) -> Option<String> {
    NOTE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(to, _)| to == version).map(|(_, line)| line.clone())
}

/// What to say of the last upgrade or rollback that did not finish, whichever release it was for.
pub(crate) fn last_failure() -> Option<String> {
    NOTE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(_, line)| line.clone())
}

/// The version the person went back from, while what they went back to runs.
static LEFT: Mutex<Option<String>> = Mutex::new(None);

/// Whether the timer leaves `version` alone: an upgrade to it did not finish, or the person went back from it. A click still
/// installs it.
pub(crate) fn held_from_the_timer(version: &str) -> bool {
    note_for(version).is_some() || LEFT.lock().unwrap_or_else(|e| e.into_inner()).as_deref() == Some(version)
}

fn set_left(from: String) {
    tracing::info!(%from, "update: the person went back from this version; it is not installed again without a click");
    *LEFT.lock().unwrap_or_else(|e| e.into_inner()) = Some(from);
}

#[cfg(test)]
pub(crate) fn set_note_for_test(to: &str, line: &str) {
    set_note(to.to_string(), line.to_string());
}

#[cfg(test)]
pub(crate) fn clear_note_for_test() {
    *NOTE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn set_note(to: String, line: String) {
    tracing::warn!(%to, "{line}");
    *NOTE.lock().unwrap_or_else(|e| e.into_inner()) = Some((to, line));
}

/// How long until the server looks again at a helper still at work, `secs` short of being given up on: a few seconds,
/// since the helper writes its report as soon as the server it started again answers, and `agentmux update` waits for it.
fn wait_before_looking_again(secs: u64) -> std::time::Duration {
    std::time::Duration::from_secs(secs.min(4) + 1)
}

/// Look at the last upgrade when the server starts, and again while a helper is still at work.
pub fn recover_at_start() {
    let base = match crate::backend::update::check::install_kind() {
        InstallKind::HeadlessUser { base, .. } | InstallKind::HeadlessService { base } => base,
        _ => return,
    };
    let running = env!("CARGO_PKG_VERSION").to_string();
    tokio::spawn(async move {
        loop {
            let (b, r) = (base.clone(), running.clone());
            let found = tokio::task::spawn_blocking(move || recover(&b, &r, agentmux_common::time::now_secs_u64())).await.unwrap_or(Recovery::Nothing);
            match found {
                Recovery::Nothing => return,
                Recovery::Failed { to, line } => return set_note(to, line),
                Recovery::WentBack { from } => return set_left(from),
                Recovery::Later(secs) => tokio::time::sleep(wait_before_looking_again(secs)).await,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::headless_upgrade::PLAN_FILE;

    /// The helper writes its report only once the old version it started again answers, so that server looks for it often.
    #[test]
    fn a_helper_still_at_work_is_looked_at_again_within_seconds() {
        assert!(wait_before_looking_again(ABANDONED_AFTER_SECS) <= std::time::Duration::from_secs(10));
        assert!(wait_before_looking_again(0) >= std::time::Duration::from_secs(1));
    }

    fn user(base: &Path, manager: HeadlessManager) -> InstallKind {
        InstallKind::HeadlessUser { base: base.to_path_buf(), manager }
    }

    /// An install with both versions staged as the package lays them out.
    fn install(dir: &Path) -> PathBuf {
        let base = dir.join("headless");
        for (version, server) in [("0.60.54", true), ("0.60.55", true)] {
            let root = base.join(version);
            std::fs::create_dir_all(root.join("bin")).unwrap();
            std::fs::create_dir_all(root.join("web")).unwrap();
            let (cli, srv) = crate::backend::update::download::headless_programs();
            std::fs::write(root.join("bin").join(cli), b"").unwrap();
            if server {
                std::fs::write(root.join("bin").join(srv), b"").unwrap();
            }
            std::fs::write(root.join("web").join("index.html"), b"").unwrap();
            std::fs::write(root.join("VERSION"), format!("{version}\n")).unwrap();
        }
        base
    }

    fn plan_in(base: &Path, at: u64) -> Plan {
        plan_for(&user(base, HeadlessManager::Systemd), "0.60.54", "0.60.55", 7380, "headless", Some(PathBuf::from("/data/am")), 4242, at).unwrap()
    }

    #[test]
    fn the_plan_names_the_install_the_server_and_how_it_is_started() {
        let dir = tempfile::tempdir().unwrap();
        let base = install(dir.path());
        for (manager, starter) in [
            (HeadlessManager::Systemd, Starter::Systemd),
            (HeadlessManager::Launchd, Starter::Launchd),
            (HeadlessManager::Task, Starter::Task),
            (HeadlessManager::Direct, Starter::Direct),
        ] {
            let plan = plan_for(&user(&base, manager), "0.60.54", "0.60.55", 7380, "work", None, 77, 1_000).unwrap();
            assert_eq!((plan.starter, plan.channel.as_str(), plan.web_port, plan.server_pid, plan.at_unix, plan.rollback), (starter, "work", 7380, 77, 1_000, false));
            assert_eq!((plan.from.as_str(), plan.to.as_str(), plan.base.as_path(), plan.home), ("0.60.54", "0.60.55", base.as_path(), None));
        }
    }

    #[test]
    fn an_install_that_cannot_be_handed_over_says_why_before_anything_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let base = install(dir.path());
        let kind = user(&base, HeadlessManager::Direct);
        let go = |kind: &InstallKind, from: &str, to: &str, channel: &str| plan_for(kind, from, to, 7380, channel, None, 1, 1);
        // The service is the administrator's, a container or a package build has no layout to switch.
        assert!(go(&InstallKind::HeadlessService { base: base.clone() }, "0.60.54", "0.60.55", "headless").unwrap_err().contains("service update"));
        for other in [InstallKind::Container, InstallKind::HeadlessOther, InstallKind::Unknown] {
            assert!(go(&other, "0.60.54", "0.60.55", "headless").unwrap_err().contains("isn't a Headless install"));
        }
        assert!(go(&kind, "0.60.54", "0.60.55", "").unwrap_err().contains("channel"));
        // The new version's folder is gone or half there; this version's program is not where the install says.
        assert!(go(&kind, "0.60.54", "0.60.56", "headless").unwrap_err().contains("download the new version again"));
        std::fs::remove_file(base.join("0.60.55").join("VERSION")).unwrap();
        assert!(go(&kind, "0.60.54", "0.60.55", "headless").unwrap_err().contains("download the new version again"));
        assert!(go(&kind, "0.60.50", "0.60.54", "headless").unwrap_err().contains("program isn't in"));
    }

    #[test]
    fn the_helper_is_started_as_its_own_unit_job_or_detached_process() {
        let dir = tempfile::tempdir().unwrap();
        let base = install(dir.path());
        let p = plan_in(&base, 1_000);
        let exe = Path::new("/h/.agentmux/headless/0.60.54/bin/agentmux");
        let plan_path = Path::new("/h/.agentmux/headless/upgrade/plan.json");
        let log = Path::new("/h/.agentmux/headless/upgrade/helper.log");
        let args = systemd_run_args(&p, exe, plan_path, log);
        assert_eq!(&args[..3], ["--user", "--collect", "--quiet"]);
        assert!(args.contains(&"--unit=agentmux-upgrade-1000".to_string()));
        assert!(args.iter().any(|a| a == "--property=StandardError=append:/h/.agentmux/headless/upgrade/helper.log"));
        let after: Vec<&str> = args.iter().skip_while(|a| *a != "--").skip(1).map(String::as_str).collect();
        assert_eq!(
            after,
            ["/h/.agentmux/headless/0.60.54/bin/agentmux", "--channel", "headless", "--home", "/data/am", "upgrade-apply", "/h/.agentmux/headless/upgrade/plan.json"]
        );
        let plist = render_helper_plist(&p, exe, plan_path, log);
        for needed in ["<key>Label</key><string>ai.agentmux.upgrade.1000</string>", "<key>RunAtLoad</key><true/>", "<string>upgrade-apply</string>", "<key>StandardErrorPath</key>"] {
            assert!(plist.contains(needed), "{needed}\n{plist}");
        }
        assert!(!plist.contains("KeepAlive"), "a one-shot job is not restarted");
        // A name with markup in it cannot break the file.
        let tricky = render_helper_plist(&p, Path::new("/a&b/<x>/agentmux"), plan_path, log);
        assert!(tricky.contains("/a&amp;b/&lt;x&gt;/agentmux"));
    }

    #[test]
    fn a_handover_with_no_server_to_stop_starts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let base = install(dir.path());
        // No serving context in this test process, or a context that is not ours: the helper is never started, so the plan
        // is not left behind.
        let plan = plan_in(&base, 1_000);
        if CONTEXT.lock().unwrap().is_none() {
            assert!(hand_over(&plan).unwrap_err().contains("isn't serving"));
            assert!(!base.join(UPGRADE_DIR).join(PLAN_FILE).exists());
        }
    }

    fn report(outcome: Outcome, from: &str, to: &str, reason: Option<&str>, at: u64) -> Report {
        Report { outcome, from: from.into(), to: to.into(), reason: reason.map(String::from), finished_unix: at }
    }

    #[test]
    fn a_finished_upgrade_that_failed_is_said_by_the_version_it_went_back_to() {
        let dir = tempfile::tempdir().unwrap();
        let base = install(dir.path());
        assert_eq!(recover(&base, "0.60.54", 5_000), Recovery::Nothing, "nothing happened yet");
        let rolled = report(Outcome::RolledBack, "0.60.54", "0.60.55", Some("0.60.55 did not answer within 300 seconds"), 2_000);
        write_report(&base, &rolled).unwrap();
        let found = recover(&base, "0.60.54", 5_000);
        assert_eq!(
            found,
            Recovery::Failed {
                to: "0.60.55".into(),
                line: "The upgrade to 0.60.55 did not finish: 0.60.55 did not answer within 300 seconds. 0.60.54 is running again.".into()
            }
        );
        // Not by another version, and not for an upgrade that worked.
        assert_eq!(recover(&base, "0.60.55", 5_000), Recovery::Nothing);
        write_report(&base, &report(Outcome::Ok, "0.60.54", "0.60.55", None, 2_000)).unwrap();
        assert_eq!(recover(&base, "0.60.54", 5_000), Recovery::Nothing);
    }

    #[test]
    fn a_version_the_person_went_back_from_is_held_from_the_timer_and_a_newer_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let base = install(dir.path());
        let back = report(Outcome::Ok, "0.60.55", "0.60.54", None, 2_000);
        let went_back = Recovery::WentBack { from: "0.60.55".into() };
        write_report(&base, &back).unwrap();
        // At every start of the version they went back to, and only there.
        assert_eq!(recover(&base, "0.60.54", 5_000), went_back);
        assert_eq!(recover(&base, "0.60.54", 9_000_000), went_back);
        assert_eq!(recover(&base, "0.60.55", 5_000), Recovery::Nothing);
        // The same when the helper was gone before it could write its report.
        let mut plan = plan_in(&base, 1_000);
        (plan.from, plan.to, plan.rollback) = ("0.60.55".into(), "0.60.54".into(), true);
        std::fs::remove_file(base.join(UPGRADE_DIR).join(RESULT_FILE)).unwrap();
        write_plan(&plan).unwrap();
        assert_eq!(recover(&base, "0.60.54", 1_000 + ABANDONED_AFTER_SECS), went_back);

        set_left("9.8.1".into());
        assert!(held_from_the_timer("9.8.1"));
        assert!(!held_from_the_timer("9.8.2"), "a newer release is installed as usual");
        assert_eq!(note_for("9.8.1"), None, "nothing went wrong, so nothing is said to have");
    }

    #[test]
    fn a_plan_the_helper_answered_is_closed() {
        let dir = tempfile::tempdir().unwrap();
        let base = install(dir.path());
        let plan = plan_in(&base, 1_000);
        write_plan(&plan).unwrap();
        // An answer from before the plan is not this plan's.
        write_report(&base, &report(Outcome::Failed, "0.60.54", "0.60.55", Some("old"), 900)).unwrap();
        assert_eq!(recover(&base, "0.60.54", 1_100), Recovery::Later(ABANDONED_AFTER_SECS - 100));
        write_report(&base, &report(Outcome::Failed, "0.60.54", "0.60.55", Some("the server did not stop in time, so nothing was changed"), 1_050)).unwrap();
        assert!(matches!(recover(&base, "0.60.54", 1_100), Recovery::Failed { .. }));
        assert!(read_pending_plan(&base).is_none(), "the plan is closed");
    }

    #[test]
    fn a_helper_that_never_answered_is_waited_for_and_then_closed_by_what_is_running() {
        let dir = tempfile::tempdir().unwrap();
        let base = install(dir.path());
        let plan = plan_in(&base, 1_000);
        let late = 1_000 + ABANDONED_AFTER_SECS;
        // The new version came up and the helper died before it wrote: the upgrade worked.
        write_plan(&plan).unwrap();
        assert!(matches!(recover(&base, "0.60.55", 1_100), Recovery::Later(_)), "the helper may still be writing");
        assert_eq!(recover(&base, "0.60.55", late), Recovery::Nothing);
        assert!(read_pending_plan(&base).is_none());
        assert_eq!(read_report(&base).unwrap().outcome, Outcome::Ok);
        // The old version is running and no answer ever came: it did not finish.
        write_plan(&plan).unwrap();
        let _ = std::fs::remove_file(base.join(UPGRADE_DIR).join(RESULT_FILE));
        match recover(&base, "0.60.54", late) {
            Recovery::Failed { to, line } => assert!(to == "0.60.55" && line.contains("stopped before it finished"), "{line}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(read_report(&base).unwrap().outcome, Outcome::Failed);
        // Some other version running says nothing.
        write_plan(&plan).unwrap();
        assert_eq!(recover(&base, "0.60.50", late), Recovery::Nothing);
    }

    #[test]
    fn the_data_root_the_server_started_with_is_kept_for_the_plan() {
        note_home(Some(std::ffi::OsStr::new("/data/am")));
        assert_eq!(HOME.lock().unwrap().clone(), Some(PathBuf::from("/data/am")));
        note_home(Some(std::ffi::OsStr::new("")));
        assert_eq!(HOME.lock().unwrap().clone(), None, "an empty override is no override");
        note_home(None);
        assert_eq!(HOME.lock().unwrap().clone(), None);
    }

    #[test]
    fn a_failed_upgrade_is_said_only_with_the_version_it_was_for() {
        set_note("0.60.77".into(), "The upgrade to 0.60.77 did not finish: x".into());
        assert_eq!(note_for("0.60.77").as_deref(), Some("The upgrade to 0.60.77 did not finish: x"));
        assert_eq!(note_for("0.60.78"), None);
    }
}
