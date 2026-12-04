// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The helper that switches an AgentMux Headless install to another version and watches it come up
//! (`docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md` §6.2, build U2).
//!
//! `agentmux upgrade-apply <plan.json>` is run by the old version's own program, detached so that it outlives the server
//! that started it. It waits for that server to leave, moves `current` to the new version's folder, starts the server the
//! way this install is started, and waits for the new version to answer. If it does not, the helper puts `current` back and
//! starts the old version again. It writes what happened to `result.json`.
//!
//! It takes no network input and no argument but the path to its plan. What it checks before it moves anything are
//! mistakes (a stale plan, a wrong folder), not attacks: a process that can write the install folder as this user could
//! change the program itself. The boundaries are the signed-manifest check when the release is staged and who may start an
//! upgrade (spec §7.1, §7.2, §7.4, §7.5).

// The handover that starts the helper (`launch_helper`, `write_plan`) is the next build step (spec §10, U2); until then only
// the command and the tests use these.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use agentmux_common::update_manifest::version_core;
use agentmux_common::win32::NoWindow;
use serde::{Deserialize, Serialize};

/// The folder in `<base>` that holds a plan, its result and the helper's log.
pub const UPGRADE_DIR: &str = "upgrade";
pub const PLAN_FILE: &str = "plan.json";
pub const RESULT_FILE: &str = "result.json";
/// The name of the version folder that was current before the last switch: what `--rollback` goes back to.
pub const PREVIOUS_FILE: &str = "previous";
pub const HELPER_LOG: &str = "helper.log";

/// How the install starts its server, which is how the helper starts the new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Starter {
    Systemd,
    Launchd,
    /// The Windows logon task.
    Task,
    /// Started by hand: the helper runs the new program's `start`.
    Direct,
}

/// What srv writes before it hands over, and the only input of the helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// The version running now: the folder name under `base`.
    pub from: String,
    /// The version to switch to: the folder name under `base`, already staged.
    pub to: String,
    /// The install's folder: `<base>/<version>/bin/agentmux` with a `current` link in it.
    pub base: PathBuf,
    pub starter: Starter,
    pub channel: String,
    /// The data root of the instance (`--home`), when it is not the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<PathBuf>,
    pub web_port: u16,
    /// The server that is about to stop.
    pub server_pid: u32,
    pub at_unix: u64,
    /// `to` is the recorded previous version (a rollback), so it may be older than `from`.
    #[serde(default)]
    pub rollback: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The new version answered.
    Ok,
    /// It did not, and the old version runs again.
    RolledBack,
    /// Nothing was switched (a refused plan, a server that did not stop), or the old version could not be started again.
    Failed,
}

/// What `result.json` says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub outcome: Outcome,
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub finished_unix: u64,
}

/// How long each wait lasts. The new version's start includes preparing its data, as the desktop's does.
#[derive(Debug, Clone, Copy)]
pub struct Waits {
    pub server_exit: Duration,
    pub new_start: Duration,
    pub old_start: Duration,
    pub poll: Duration,
}

impl Waits {
    pub const REAL: Waits = Waits {
        server_exit: Duration::from_secs(120),
        new_start: Duration::from_secs(300),
        old_start: Duration::from_secs(120),
        poll: Duration::from_millis(500),
    };
}

/// What the helper does to the machine, so the sequence can be run against a fake.
pub trait Host {
    /// Is the server of `plan` still running?
    fn server_running(&self, plan: &Plan) -> bool;
    /// Start the server the way the install is started, from whatever `current` leads to now.
    fn restart(&self, plan: &Plan) -> Result<(), String>;
    /// End the server that is running (the new one, when it did not come up), at once if it will not leave.
    fn stop_server(&self, plan: &Plan) -> Result<(), String>;
    /// The version of the server that answers `/health` on the plan's port, when one does.
    fn serving(&self, plan: &Plan) -> Option<String>;
    fn sleep(&self, d: Duration);
    fn now_unix(&self) -> u64;
}

/// A version folder's name: one plain path part.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':', '\0']) && !name.starts_with('.')
}

/// Is `to` a newer version than `from`? Only the numbers are compared, as everywhere else the updater decides this.
pub fn is_newer(to: &str, from: &str) -> bool {
    match (version_core(to), version_core(from)) {
        (Some(t), Some(f)) => t > f,
        _ => false,
    }
}

/// The program's file name inside a version's `bin` folder.
pub fn program_name() -> &'static str {
    if cfg!(windows) {
        "agentmux.exe"
    } else {
        "agentmux"
    }
}

/// `<base>/<name>` when it is a real folder (not a link) with the program in it.
fn version_dir(base: &Path, name: &str) -> Result<PathBuf, String> {
    let dir = base.join(name);
    let meta = std::fs::symlink_metadata(&dir).map_err(|_| format!("{} is not there", dir.display()))?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(format!("{} is not a plain folder", dir.display()));
    }
    if !dir.join("bin").join(program_name()).is_file() {
        return Err(format!("{} holds no program", dir.display()));
    }
    Ok(dir)
}

/// Before anything moves: the plan is for this program and these folders. `running` is this program's version, `program`
/// its path, and `plan_path` where the plan was read from.
pub fn check_plan(plan: &Plan, running: &str, program: &Path, plan_path: &Path) -> Result<(), String> {
    if plan.from != running {
        return Err(format!("the plan is for version {} and this program is {running}", plan.from));
    }
    if !plain_name(&plan.from) || !plain_name(&plan.to) {
        return Err("the plan names a folder that is not a plain version name".to_string());
    }
    if plan.from == plan.to {
        return Err("the plan switches to the version that is running".to_string());
    }
    let same = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    // This program is `<base>/<from>/bin/<program>`: the base is the one this program lives in.
    let own = program.parent().and_then(Path::parent);
    if !own.is_some_and(|dir| same(dir, &plan.base.join(&plan.from))) {
        return Err(format!("this program is not in {}", plan.base.join(&plan.from).display()));
    }
    if !plan_path.parent().is_some_and(|dir| same(dir, &plan.base.join(UPGRADE_DIR))) {
        return Err(format!("the plan is not in {}", plan.base.join(UPGRADE_DIR).display()));
    }
    if plan.rollback {
        let previous = std::fs::read_to_string(plan.base.join(UPGRADE_DIR).join(PREVIOUS_FILE)).unwrap_or_default();
        if previous.trim() != plan.to {
            return Err(format!("{} is not the recorded previous version", plan.to));
        }
    } else if !is_newer(&plan.to, &plan.from) {
        return Err(format!("{} is not newer than {}", plan.to, plan.from));
    }
    version_dir(&plan.base, &plan.to).map(|_| ())
}

/// The name of the folder `current` leads to.
pub fn current_target(base: &Path) -> Option<String> {
    let link = base.join("current");
    let target = std::fs::read_link(&link).ok()?;
    target.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// Move `<base>/current` to `<base>/<name>`. On macOS and Linux a new link is made beside it and renamed over it, so
/// `current` always leads somewhere; on Windows the junction is removed and made again, which is safe while nothing runs
/// from `current`.
pub fn switch_current(base: &Path, name: &str) -> std::io::Result<()> {
    let target = base.join(name);
    let current = base.join("current");
    #[cfg(unix)]
    {
        let fresh = base.join("current.new");
        let _ = std::fs::remove_file(&fresh);
        std::os::unix::fs::symlink(&target, &fresh)?;
        std::fs::rename(&fresh, &current)
    }
    #[cfg(windows)]
    {
        use agentmux_common::win32::NoWindow;
        if current.symlink_metadata().is_ok() {
            // A junction is removed as itself, never what it leads to.
            std::fs::remove_dir(&current)?;
        }
        let made = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(&current)
            .arg(&target)
            .no_window()
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        if !made.success() {
            return Err(std::io::Error::other(format!("could not link {} to {}", current.display(), target.display())));
        }
        Ok(())
    }
}

fn write_text(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

pub fn write_plan(plan: &Plan) -> std::io::Result<PathBuf> {
    let dir = plan.base.join(UPGRADE_DIR);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(PLAN_FILE);
    write_text(&path, &serde_json::to_string_pretty(plan).map_err(std::io::Error::other)?)?;
    Ok(path)
}

pub fn read_plan(path: &Path) -> Result<Plan, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{} is not a plan: {e}", path.display()))
}

pub fn write_report(base: &Path, report: &Report) -> std::io::Result<()> {
    let dir = base.join(UPGRADE_DIR);
    std::fs::create_dir_all(&dir)?;
    write_text(&dir.join(RESULT_FILE), &serde_json::to_string_pretty(report).map_err(std::io::Error::other)?)
}

pub fn read_report(base: &Path) -> Option<Report> {
    serde_json::from_str(&std::fs::read_to_string(base.join(UPGRADE_DIR).join(RESULT_FILE)).ok()?).ok()
}

/// Wait until `ready` holds, polling, for at most `limit`.
fn wait_until(host: &dyn Host, limit: Duration, poll: Duration, mut ready: impl FnMut() -> bool) -> bool {
    let mut waited = Duration::ZERO;
    loop {
        if ready() {
            return true;
        }
        if waited >= limit {
            return false;
        }
        host.sleep(poll);
        waited += poll;
    }
}

/// The sequence: wait for the server to leave, switch, restart, watch, and roll back when the new version does not
/// answer. Nothing here is skipped when a step fails: a server that was stopped is always started again.
pub fn apply(plan: &Plan, host: &dyn Host, waits: &Waits, log: &mut dyn FnMut(&str)) -> Report {
    let report = |outcome: Outcome, reason: Option<String>, host: &dyn Host| Report {
        outcome,
        from: plan.from.clone(),
        to: plan.to.clone(),
        reason,
        finished_unix: host.now_unix(),
    };
    log(&format!("waiting for the server (pid {}) of {} to leave", plan.server_pid, plan.from));
    if !wait_until(host, waits.server_exit, waits.poll, || !host.server_running(plan)) {
        log("the server did not leave; nothing was changed");
        return report(Outcome::Failed, Some("the server did not stop in time, so nothing was changed".to_string()), host);
    }
    let previous_path = plan.base.join(UPGRADE_DIR).join(PREVIOUS_FILE);
    let before = std::fs::read_to_string(&previous_path).ok();
    if let Err(e) = write_text(&previous_path, &plan.from) {
        log(&format!("could not record the previous version: {e}"));
    }
    // An upgrade that is undone leaves the record as it was, so an explicit rollback can still go back past it.
    let restore_previous = || {
        let _ = match &before {
            Some(text) => write_text(&previous_path, text),
            None => std::fs::remove_file(&previous_path),
        };
    };
    log(&format!("switching current to {}", plan.to));
    if let Err(e) = switch_current(&plan.base, &plan.to) {
        // The server is stopped and `current` was not moved (or not whole): start what is there again.
        log(&format!("could not switch: {e}"));
        let _ = switch_current(&plan.base, &plan.from);
        restore_previous();
        let _ = host.restart(plan);
        return report(Outcome::Failed, Some(format!("could not switch to {}: {e}; {} was started again", plan.to, plan.from)), host);
    }
    let failure = match host.restart(plan) {
        Err(e) => Some(format!("{} could not be started: {e}", plan.to)),
        Ok(()) => {
            log("waiting for the new version to answer");
            let up = wait_until(host, waits.new_start, waits.poll, || host.serving(plan).as_deref() == Some(plan.to.as_str()));
            (!up).then(|| format!("{} did not answer within {} seconds", plan.to, waits.new_start.as_secs()))
        }
    };
    let Some(why) = failure else {
        log(&format!("{} is running", plan.to));
        return report(Outcome::Ok, None, host);
    };
    log(&format!("{why}; going back to {}", plan.from));
    if let Err(e) = host.stop_server(plan) {
        log(&format!("could not stop the new server: {e}"));
    }
    if let Err(e) = switch_current(&plan.base, &plan.from) {
        log(&format!("could not switch back: {e}"));
        return report(Outcome::Failed, Some(format!("{why}; and {} could not be put back: {e}", plan.from)), host);
    }
    restore_previous();
    let back = host.restart(plan).is_ok()
        && wait_until(host, waits.old_start, waits.poll, || host.serving(plan).as_deref() == Some(plan.from.as_str()));
    if back {
        report(Outcome::RolledBack, Some(why), host)
    } else {
        report(Outcome::Failed, Some(format!("{why}; and {} did not answer when it was started again: run `agentmux start`", plan.from)), host)
    }
}

// --- The real machine ---------------------------------------------------------------------------------------------

/// The real [`Host`]: the process table, the service manager and the server's own `/health`.
pub struct RealHost<'a> {
    pub paths: &'a agentmux_common::DataPaths,
    /// The `run` this helper started itself (a server started by hand), which is still preparing its data before it has
    /// a record to be found by.
    pub launched: std::sync::Mutex<Option<std::process::Child>>,
}

impl<'a> RealHost<'a> {
    pub fn new(paths: &'a agentmux_common::DataPaths) -> Self {
        RealHost { paths, launched: std::sync::Mutex::new(None) }
    }
}

impl Host for RealHost<'_> {
    fn server_running(&self, plan: &Plan) -> bool {
        super::process::is_server(plan.server_pid) || super::running(self.paths).is_some()
    }

    fn restart(&self, plan: &Plan) -> Result<(), String> {
        match plan.starter {
            Starter::Systemd | Starter::Launchd | Starter::Task => {
                let home = super::user_home()?;
                super::service::control(&home, &plan.channel, "start")
            }
            Starter::Direct => {
                // The program that `current` leads to now, not this one: this helper is the old version.
                let program = plan.base.join("current").join("bin").join(program_name());
                // Started as `start` starts it (`run`, detached, its output in the server's log), and not through `start`,
                // which gives up after two minutes while a new version is still preparing its data: how long to wait is
                // `apply`'s to say.
                let out = super::state::open_log(&self.paths.instance_dir).map_err(|e| format!("cannot open the log: {e}"))?;
                let err = out.try_clone().map_err(|e| e.to_string())?;
                let mut cmd = std::process::Command::new(program);
                cmd.args(["--channel", &plan.channel]);
                if let Some(home) = &plan.home {
                    cmd.arg("--home").arg(home);
                }
                cmd.args(["run", "--port", &plan.web_port.to_string()]).no_window();
                cmd.stdin(std::process::Stdio::null()).stdout(out).stderr(err);
                super::process::detach(&mut cmd);
                super::process::keep_std_handles_private();
                let child = cmd.spawn().map_err(|e| format!("cannot run it: {e}"))?;
                *self.launched.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
                Ok(())
            }
        }
    }

    fn stop_server(&self, plan: &Plan) -> Result<(), String> {
        // What was started and may still be preparing its data has no record to be found by, so it is ended where it was
        // started and whole: the service manager's job (its unit, its launchd job, its task) with everything in it, and the
        // `run` this helper started with the migration it started in turn. Only then is a server with a record looked at.
        match plan.starter {
            Starter::Systemd | Starter::Launchd => {
                if let Ok(home) = super::user_home() {
                    let _ = super::service::control(&home, &plan.channel, "stop");
                }
            }
            Starter::Task => {
                let _ = super::service::end_task(&plan.channel);
            }
            Starter::Direct => {}
        }
        if let Some(mut child) = self.launched.lock().unwrap_or_else(|e| e.into_inner()).take() {
            if child.try_wait().ok().flatten().is_none() {
                kill_tree(child.id());
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        let Some(record) = super::state::read(&self.paths.instance_dir).filter(|s| super::process::is_server(s.pid)) else {
            return Ok(());
        };
        if !matches!(plan.starter, Starter::Systemd | Starter::Launchd) {
            super::process::terminate(record.pid);
        }
        if super::wait_gone(record.pid, Duration::from_secs(30)) {
            return Ok(());
        }
        super::process::kill(record.pid);
        if super::wait_gone(record.pid, Duration::from_secs(5)) { Ok(()) } else { Err(format!("pid {} did not end", record.pid)) }
    }

    fn serving(&self, _plan: &Plan) -> Option<String> {
        let record = super::state::read(&self.paths.instance_dir).filter(|s| super::process::is_server(s.pid))?;
        super::process::health_ok(record.web_port).then_some(record.version)
    }

    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }

    fn now_unix(&self) -> u64 {
        agentmux_common::time::now_secs_u64()
    }
}

/// End a process this helper started and everything it started. It was made a session leader (`process::detach`), so on
/// macOS and Linux its process group is its own and goes as one; on Windows `taskkill /T` walks the tree.
#[cfg(unix)]
fn kill_tree(pid: u32) {
    let Ok(pid) = libc::pid_t::try_from(pid) else { return };
    // Never a group of 0 or 1: that would be every process of this one's group, or all of them.
    if pid > 1 {
        // SAFETY: a negative id signals the process group of that leader; nothing else is touched.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
}

#[cfg(windows)]
fn kill_tree(pid: u32) {
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .no_window()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(not(any(unix, windows)))]
fn kill_tree(_pid: u32) {}

/// `agentmux upgrade-apply <plan>`: read, check and carry out the plan, and write its result. Exit 0 only when the new
/// version answered.
pub fn command(paths: &agentmux_common::DataPaths, plan_path: &Path) -> i32 {
    let plan = match read_plan(plan_path) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("upgrade-apply: {e}");
            return 2;
        }
    };
    let code = run_plan(paths, &plan, plan_path);
    // Whatever the plan did, a launchd job that was made for it goes away: after a refused plan as well.
    remove_launchd_job(&plan);
    code
}

fn run_plan(paths: &agentmux_common::DataPaths, plan: &Plan, plan_path: &Path) -> i32 {
    let program = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("upgrade-apply: cannot find this program: {e}");
            return 2;
        }
    };
    let finish = |report: Report| {
        if let Err(e) = write_report(&plan.base, &report) {
            eprintln!("upgrade-apply: cannot write the result: {e}");
        }
        eprintln!("upgrade-apply: {:?}{}", report.outcome, report.reason.as_deref().map(|r| format!(": {r}")).unwrap_or_default());
        if report.outcome == Outcome::Ok { 0 } else { 3 }
    };
    if let Err(why) = check_plan(&plan, super::VERSION, &program, plan_path) {
        return finish(Report { outcome: Outcome::Failed, from: plan.from.clone(), to: plan.to.clone(), reason: Some(format!("the plan was refused: {why}")), finished_unix: agentmux_common::time::now_secs_u64() });
    }
    let host = RealHost::new(paths);
    let mut log = |line: &str| eprintln!("{} upgrade-apply: {line}", agentmux_common::time::now_secs_u64());
    finish(apply(plan, &host, &Waits::REAL, &mut log))
}

/// The one-shot launchd job of [`launch_helper`] is taken away when its work is done: its file first (so nothing loads it
/// again), then the job itself, which ends this process, so this is the last thing the helper does.
fn remove_launchd_job(plan: &Plan) {
    if plan.starter != Starter::Launchd {
        return;
    }
    let _ = std::fs::remove_file(plan.base.join(UPGRADE_DIR).join(format!("{}.plist", helper_label(plan))));
    let _ = std::process::Command::new("launchctl").args(["bootout", &format!("gui/{}/{}", current_uid(), helper_label(plan))]).status();
}

// --- Starting the helper so that it outlives the server ----------------------------------------------------------

/// The command that runs the helper for `plan`, as `systemd-run` argument list (under `systemd --user` the helper is its
/// own transient unit, because systemd stops every process of the server's unit when the server leaves).
pub fn systemd_run_args(plan: &Plan, exe: &Path, plan_path: &Path, log: &Path) -> Vec<String> {
    let mut args: Vec<String> = ["--user", "--collect", "--quiet"].iter().map(|s| s.to_string()).collect();
    args.push(format!("--unit=agentmux-upgrade-{}", plan.at_unix));
    args.push(format!("--property=StandardOutput=append:{}", log.display()));
    args.push(format!("--property=StandardError=append:{}", log.display()));
    args.push("--".to_string());
    args.extend(helper_args(plan, exe, plan_path));
    args
}

/// The program and its arguments: `agentmux --channel C [--home H] upgrade-apply <plan>`.
pub fn helper_args(plan: &Plan, exe: &Path, plan_path: &Path) -> Vec<String> {
    let mut args = vec![exe.to_string_lossy().into_owned(), "--channel".to_string(), plan.channel.clone()];
    if let Some(home) = &plan.home {
        args.push("--home".to_string());
        args.push(home.to_string_lossy().into_owned());
    }
    args.push("upgrade-apply".to_string());
    args.push(plan_path.to_string_lossy().into_owned());
    args
}

/// The launchd job that runs the helper once, away from the server's own job: a separate job survives the server's, and
/// it works for a plist written before this feature existed. Loaded with `launchctl bootstrap` from `<base>/upgrade/`
/// (never `~/Library/LaunchAgents`, so it is not started again at the next login) and removed by the helper when it ends.
pub fn helper_label(plan: &Plan) -> String {
    format!("ai.agentmux.upgrade.{}", plan.at_unix)
}

pub fn render_helper_plist(plan: &Plan, exe: &Path, plan_path: &Path, log: &Path) -> String {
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
/// spec §6.2 step 10). The helper's own output goes to `<base>/upgrade/helper.log`.
pub fn launch_helper(plan: &Plan, plan_path: &Path) -> Result<(), String> {
    let exe = plan.base.join(&plan.from).join("bin").join(program_name());
    let log = plan.base.join(UPGRADE_DIR).join(HELPER_LOG);
    let run = |program: &str, args: &[String]| -> Result<(), String> {
        let status = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|e| format!("cannot run {program}: {e}"))?;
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
            detach_for_upgrade(&mut cmd);
            cmd.spawn().map(|_| ()).map_err(|e| format!("cannot start the helper: {e}"))
        }
    }
}

#[cfg(unix)]
fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions.
    unsafe { libc::getuid() }
}

#[cfg(not(unix))]
fn current_uid() -> u32 {
    0
}

/// The helper leaves the server's session (unix) or becomes a process of its own with no console (Windows: detached, its
/// own process group, and no breakaway from the task's job, which the task refuses).
#[cfg(unix)]
fn detach_for_upgrade(cmd: &mut std::process::Command) {
    super::process::detach(cmd);
}

#[cfg(windows)]
fn detach_for_upgrade(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(not(any(unix, windows)))]
fn detach_for_upgrade(_cmd: &mut std::process::Command) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// A fake machine: the server of each version answers when `serving` says so.
    struct Fake {
        /// Versions that start and answer, by the folder `current` leads to when `restart` runs.
        answers: Vec<&'static str>,
        base: PathBuf,
        running_polls: Cell<u32>,
        /// How many polls the old server takes to leave (`u32::MAX`: never).
        leaves_after: u32,
        up: RefCell<Option<String>>,
        restarts: RefCell<Vec<String>>,
        stopped: Cell<u32>,
        restart_fails: bool,
    }

    impl Fake {
        fn new(base: &Path, answers: &[&'static str]) -> Self {
            Fake {
                answers: answers.to_vec(),
                base: base.to_path_buf(),
                running_polls: Cell::new(0),
                leaves_after: 2,
                up: RefCell::new(None),
                restarts: RefCell::new(Vec::new()),
                stopped: Cell::new(0),
                restart_fails: false,
            }
        }
    }

    impl Host for Fake {
        fn server_running(&self, _: &Plan) -> bool {
            let n = self.running_polls.get() + 1;
            self.running_polls.set(n);
            n <= self.leaves_after
        }
        fn restart(&self, _: &Plan) -> Result<(), String> {
            let now = current_target(&self.base).unwrap_or_default();
            self.restarts.borrow_mut().push(now.clone());
            if self.restart_fails && now == "0.60.55" {
                return Err("no unit".to_string());
            }
            *self.up.borrow_mut() = self.answers.contains(&now.as_str()).then_some(now);
            Ok(())
        }
        fn stop_server(&self, _: &Plan) -> Result<(), String> {
            self.stopped.set(self.stopped.get() + 1);
            *self.up.borrow_mut() = None;
            Ok(())
        }
        fn serving(&self, _: &Plan) -> Option<String> {
            self.up.borrow().clone()
        }
        fn sleep(&self, _: Duration) {}
        fn now_unix(&self) -> u64 {
            1_000
        }
    }

    const WAITS: Waits = Waits {
        server_exit: Duration::from_secs(10),
        new_start: Duration::from_secs(10),
        old_start: Duration::from_secs(10),
        poll: Duration::from_secs(1),
    };

    /// An install: `<base>/<version>/bin/agentmux` for each version, and `current` leading to `from`.
    fn install(versions: &[&str], from: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join(".agentmux").join("headless");
        for v in versions {
            std::fs::create_dir_all(base.join(v).join("bin")).unwrap();
            std::fs::write(base.join(v).join("bin").join(program_name()), b"").unwrap();
        }
        std::fs::create_dir_all(base.join(UPGRADE_DIR)).unwrap();
        // The link `current` is a symlink on unix; on Windows `switch_current` makes the junction.
        switch_current(&base, from).unwrap();
        (dir, base)
    }

    fn plan(base: &Path, from: &str, to: &str) -> Plan {
        Plan {
            from: from.into(),
            to: to.into(),
            base: base.to_path_buf(),
            starter: Starter::Direct,
            channel: "headless".into(),
            home: None,
            web_port: 7380,
            server_pid: 4242,
            at_unix: 1_000,
            rollback: false,
        }
    }

    fn quiet() -> impl FnMut(&str) {
        |_: &str| {}
    }

    #[test]
    fn a_new_version_that_answers_is_the_result() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let host = Fake::new(&base, &["0.60.55"]);
        let report = apply(&plan(&base, "0.60.54", "0.60.55"), &host, &WAITS, &mut quiet());
        assert_eq!((report.outcome, report.reason), (Outcome::Ok, None));
        assert_eq!(current_target(&base).as_deref(), Some("0.60.55"));
        assert_eq!(std::fs::read_to_string(base.join(UPGRADE_DIR).join(PREVIOUS_FILE)).unwrap(), "0.60.54");
        assert_eq!(host.restarts.borrow().as_slice(), ["0.60.55"], "started once, from the new folder");
        assert_eq!(host.stopped.get(), 0);
    }

    #[test]
    fn a_new_version_that_never_answers_is_rolled_back_and_the_old_one_started_again() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let host = Fake::new(&base, &["0.60.54"]);
        let report = apply(&plan(&base, "0.60.54", "0.60.55"), &host, &WAITS, &mut quiet());
        assert_eq!(report.outcome, Outcome::RolledBack);
        assert!(report.reason.unwrap().contains("did not answer"));
        assert_eq!(current_target(&base).as_deref(), Some("0.60.54"));
        assert_eq!(host.restarts.borrow().as_slice(), ["0.60.55", "0.60.54"]);
        assert_eq!(host.stopped.get(), 1, "the new server was ended first");
        assert_eq!(host.serving(&plan(&base, "0.60.54", "0.60.55")).as_deref(), Some("0.60.54"));
    }

    #[test]
    fn a_new_version_that_cannot_be_started_is_rolled_back_at_once() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let mut host = Fake::new(&base, &["0.60.54"]);
        host.restart_fails = true;
        let report = apply(&plan(&base, "0.60.54", "0.60.55"), &host, &WAITS, &mut quiet());
        assert_eq!(report.outcome, Outcome::RolledBack);
        assert!(report.reason.unwrap().contains("could not be started"));
        assert_eq!(current_target(&base).as_deref(), Some("0.60.54"));
    }

    #[test]
    fn when_the_old_version_does_not_answer_either_it_says_so_and_what_to_run() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let host = Fake::new(&base, &[]);
        let report = apply(&plan(&base, "0.60.54", "0.60.55"), &host, &WAITS, &mut quiet());
        assert_eq!(report.outcome, Outcome::Failed);
        assert!(report.reason.unwrap().contains("agentmux start"));
        assert_eq!(current_target(&base).as_deref(), Some("0.60.54"), "current is back where it was");
    }

    #[test]
    fn a_server_that_does_not_leave_changes_nothing() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let mut host = Fake::new(&base, &["0.60.55"]);
        host.leaves_after = u32::MAX;
        let report = apply(&plan(&base, "0.60.54", "0.60.55"), &host, &WAITS, &mut quiet());
        assert_eq!(report.outcome, Outcome::Failed);
        assert_eq!(current_target(&base).as_deref(), Some("0.60.54"));
        assert!(host.restarts.borrow().is_empty());
        assert!(!base.join(UPGRADE_DIR).join(PREVIOUS_FILE).exists());
    }

    #[test]
    fn the_plan_is_checked_against_this_program_and_these_folders() {
        let (_dir, base) = install(&["0.60.54", "0.60.55", "0.60.50"], "0.60.54");
        let program = base.join("0.60.54").join("bin").join(program_name());
        let plan_path = base.join(UPGRADE_DIR).join(PLAN_FILE);
        let good = plan(&base, "0.60.54", "0.60.55");
        assert_eq!(check_plan(&good, "0.60.54", &program, &plan_path), Ok(()));
        // Not this program's version, not newer, the same, an odd name, a folder that is not there.
        assert!(check_plan(&good, "0.60.53", &program, &plan_path).unwrap_err().contains("this program is"));
        assert!(check_plan(&plan(&base, "0.60.54", "0.60.50"), "0.60.54", &program, &plan_path).unwrap_err().contains("not newer"));
        assert!(check_plan(&plan(&base, "0.60.54", "0.60.54"), "0.60.54", &program, &plan_path).unwrap_err().contains("running"));
        for odd in ["../0.60.55", "0.60.55/../x", "", "..", ".hidden", "C:x"] {
            assert!(check_plan(&plan(&base, "0.60.54", odd), "0.60.54", &program, &plan_path).unwrap_err().contains("plain version name"), "{odd}");
        }
        assert!(check_plan(&plan(&base, "0.60.54", "0.60.56"), "0.60.54", &program, &plan_path).unwrap_err().contains("not there"));
        // A plan for a program that is not in this base, or that was not read from `<base>/upgrade`.
        let other = tempfile::tempdir().unwrap();
        let mut foreign = good.clone();
        foreign.base = other.path().to_path_buf();
        assert!(check_plan(&foreign, "0.60.54", &program, &plan_path).is_err());
        let stray = other.path().join(PLAN_FILE);
        assert!(check_plan(&good, "0.60.54", &program, &stray).unwrap_err().contains("is not in"));
    }

    #[test]
    fn a_folder_that_is_a_link_or_has_no_program_is_not_a_version() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let program = base.join("0.60.54").join("bin").join(program_name());
        let plan_path = base.join(UPGRADE_DIR).join(PLAN_FILE);
        std::fs::create_dir_all(base.join("0.60.56")).unwrap();
        assert!(check_plan(&plan(&base, "0.60.54", "0.60.56"), "0.60.54", &program, &plan_path).unwrap_err().contains("no program"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("0.60.55"), base.join("0.60.57")).unwrap();
            assert!(check_plan(&plan(&base, "0.60.54", "0.60.57"), "0.60.54", &program, &plan_path).unwrap_err().contains("not a plain folder"));
        }
    }

    #[test]
    fn an_upgrade_that_is_undone_keeps_the_record_of_the_version_before_it() {
        // A to B worked, then B to C did not answer: the record still says A, so an explicit rollback can go back past B.
        let (_dir, base) = install(&["0.60.53", "0.60.54", "0.60.55"], "0.60.54");
        std::fs::write(base.join(UPGRADE_DIR).join(PREVIOUS_FILE), "0.60.53").unwrap();
        let host = Fake::new(&base, &["0.60.54"]);
        let report = apply(&plan(&base, "0.60.54", "0.60.55"), &host, &WAITS, &mut quiet());
        assert_eq!(report.outcome, Outcome::RolledBack);
        assert_eq!(std::fs::read_to_string(base.join(UPGRADE_DIR).join(PREVIOUS_FILE)).unwrap(), "0.60.53");
        let program = base.join("0.60.54").join("bin").join(program_name());
        let mut back = plan(&base, "0.60.54", "0.60.53");
        back.rollback = true;
        assert_eq!(check_plan(&back, "0.60.54", &program, &base.join(UPGRADE_DIR).join(PLAN_FILE)), Ok(()));
        // With no record before, an undone upgrade leaves none.
        let (_dir2, base2) = install(&["0.60.54", "0.60.55"], "0.60.54");
        apply(&plan(&base2, "0.60.54", "0.60.55"), &Fake::new(&base2, &["0.60.54"]), &WAITS, &mut quiet());
        assert!(!base2.join(UPGRADE_DIR).join(PREVIOUS_FILE).exists());
        // A good one records the version it left.
        let (_dir3, base3) = install(&["0.60.54", "0.60.55"], "0.60.54");
        apply(&plan(&base3, "0.60.54", "0.60.55"), &Fake::new(&base3, &["0.60.55"]), &WAITS, &mut quiet());
        assert_eq!(std::fs::read_to_string(base3.join(UPGRADE_DIR).join(PREVIOUS_FILE)).unwrap(), "0.60.54");
    }

    #[test]
    fn a_rollback_goes_only_to_the_recorded_previous_version() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.55");
        let program = base.join("0.60.55").join("bin").join(program_name());
        let plan_path = base.join(UPGRADE_DIR).join(PLAN_FILE);
        let mut back = plan(&base, "0.60.55", "0.60.54");
        back.rollback = true;
        // Nothing recorded, then another version recorded: refused. The recorded one: allowed, though older.
        assert!(check_plan(&back, "0.60.55", &program, &plan_path).unwrap_err().contains("recorded previous"));
        std::fs::write(base.join(UPGRADE_DIR).join(PREVIOUS_FILE), "0.60.50").unwrap();
        assert!(check_plan(&back, "0.60.55", &program, &plan_path).is_err());
        std::fs::write(base.join(UPGRADE_DIR).join(PREVIOUS_FILE), "0.60.54\n").unwrap();
        assert_eq!(check_plan(&back, "0.60.55", &program, &plan_path), Ok(()));
        // The same plan without the rollback mark is a downgrade and is refused.
        back.rollback = false;
        assert!(check_plan(&back, "0.60.55", &program, &plan_path).unwrap_err().contains("not newer"));
    }

    #[test]
    fn the_plan_and_the_result_round_trip_and_unknown_fields_do_not_break_an_older_helper() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let p = plan(&base, "0.60.54", "0.60.55");
        let path = write_plan(&p).unwrap();
        assert_eq!(path, base.join(UPGRADE_DIR).join(PLAN_FILE));
        assert_eq!(read_plan(&path).unwrap(), p);
        let report = Report { outcome: Outcome::RolledBack, from: "0.60.54".into(), to: "0.60.55".into(), reason: Some("x".into()), finished_unix: 5 };
        write_report(&base, &report).unwrap();
        assert_eq!(read_report(&base), Some(report));
        assert!(std::fs::read_to_string(base.join(UPGRADE_DIR).join(RESULT_FILE)).unwrap().contains("\"rolled_back\""));
        assert!(read_plan(&base.join("nothing.json")).is_err());
    }

    #[test]
    fn newer_means_a_greater_number_and_nothing_else() {
        assert!(is_newer("0.60.55", "0.60.54") && is_newer("0.61.0", "0.60.99") && is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.60.54", "0.60.54") && !is_newer("0.60.53", "0.60.54") && !is_newer("weird", "0.60.54"));
    }

    #[test]
    fn the_helper_is_started_as_its_own_unit_job_or_detached_process() {
        let (_dir, base) = install(&["0.60.54"], "0.60.54");
        let mut p = plan(&base, "0.60.54", "0.60.55");
        p.home = Some(PathBuf::from("/data/am"));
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
}
