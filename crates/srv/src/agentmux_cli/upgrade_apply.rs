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

use std::path::{Path, PathBuf};
use std::time::Duration;

use agentmux_common::headless_upgrade::{current_uid, helper_label, program_name, read_plan, write_previous, write_report};
pub use agentmux_common::headless_upgrade::{Outcome, Plan, Report, Starter, PLAN_FILE, PREVIOUS_FILE, UPGRADE_DIR};
use agentmux_common::update_manifest::version_core;
use agentmux_common::win32::NoWindow;

/// How long each wait lasts. The new version's start includes preparing its data, as the desktop's does.
#[derive(Debug, Clone, Copy)]
pub struct Waits {
    pub server_exit: Duration,
    pub new_start: Duration,
    pub old_start: Duration,
    pub poll: Duration,
    /// How often a start that has not been answered is asked for again ([`Host::start_again`]).
    pub retry: Duration,
}

impl Waits {
    pub const REAL: Waits = Waits {
        server_exit: Duration::from_secs(120),
        new_start: Duration::from_secs(300),
        old_start: Duration::from_secs(120),
        poll: Duration::from_millis(500),
        retry: Duration::from_secs(5),
    };
}

/// What the helper does to the machine, so the sequence can be run against a fake.
pub trait Host {
    /// Is the server of `plan` still running?
    fn server_running(&self, plan: &Plan) -> bool;
    /// Start the server the way the install is started, from whatever `current` leads to now.
    fn restart(&self, plan: &Plan) -> Result<(), String>;
    /// Ask again for the start `restart` asked for, while nothing has answered. A logon task that is still ending when it is
    /// asked to run drops the request (its policy runs one instance at a time), so the one request is not enough. Asking when
    /// the server is already starting changes nothing. Only the task needs it: the other starters keep their request.
    fn start_again(&self, _plan: &Plan) {}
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

/// Are `a` and `b` the same folder? The same text, or the same place once links and `..` are resolved.
fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Before anything moves: this run is for the instance the plan is for. The helper stops and starts the plan's service and
/// reads the server record of the channel and folder it was given, so one started without `--channel` and `--home` (or with
/// others) would act on another instance's service and record. It changes nothing and says how to start it.
pub fn check_instance(plan: &Plan, channel: &str, home: Option<&Path>) -> Result<(), String> {
    let same_home = match (plan.home.as_deref(), home) {
        (None, None) => true,
        (Some(a), Some(b)) => same_folder(a, b),
        _ => false,
    };
    if plan.channel == channel && same_home {
        return Ok(());
    }
    let show = |home: Option<&Path>| home.map_or("the default folder".to_string(), |h| h.display().to_string());
    let flags = match &plan.home {
        Some(h) => format!("--channel {} --home {}", plan.channel, h.display()),
        None => format!("--channel {}", plan.channel),
    };
    Err(format!(
        "the plan is for channel {} on {}, and this run is channel {channel} on {}; run it with {flags}",
        plan.channel,
        show(plan.home.as_deref()),
        show(home)
    ))
}

/// [`check_instance`] for the channel and folder this program was started with.
fn check_own_instance(plan: &Plan, paths: &agentmux_common::DataPaths) -> Result<(), String> {
    check_instance(plan, &paths.channel, super::data_home_override().as_deref())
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

/// Wait for `version` to answer, for at most `limit`, asking for the start again every `waits.retry` until it does.
fn wait_for_version(host: &dyn Host, plan: &Plan, waits: &Waits, limit: Duration, version: &str) -> bool {
    let mut since_asked = Duration::ZERO;
    wait_until(host, limit, waits.poll, || {
        if host.serving(plan).as_deref() == Some(version) {
            return true;
        }
        since_asked += waits.poll;
        if since_asked >= waits.retry {
            since_asked = Duration::ZERO;
            host.start_again(plan);
        }
        false
    })
}

/// `path` as a command the person can type: quoted, so a space in it doesn't split it. On Windows it is written for
/// PowerShell, which runs a quoted path with `&` and reads each of its single quotes (the typographic ones too) as two.
fn as_typed(path: &str, windows: bool) -> String {
    if !windows {
        return format!("'{}'", path.replace('\'', r"'\''"));
    }
    let mut quoted = String::new();
    for c in path.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    format!("& '{quoted}'")
}

/// Start the version that ran before again and wait for it to answer. `Err` says how to start it, once it has not.
fn start_old_again(plan: &Plan, host: &dyn Host, waits: &Waits) -> Result<(), String> {
    if host.restart(plan).is_ok() && wait_for_version(host, plan, waits, waits.old_start, &plan.from) {
        return Ok(());
    }
    // The command is found through `current`, which may be gone when it could not be made again (Windows).
    let how = if current_target(&plan.base).as_deref() == Some(plan.from.as_str()) {
        "`agentmux start`".to_string()
    } else {
        let program = plan.base.join(&plan.from).join("bin").join(program_name());
        let shell = if cfg!(windows) { " in PowerShell" } else { "" };
        format!("`{} start`{shell}", as_typed(&program.display().to_string(), cfg!(windows)))
    };
    Err(format!("{} did not answer when it was started again: run {how}", plan.from))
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
        // A server that was told to stop and hangs in its shutdown holds the install and its shared stores for as long as it is
        // left: end it (the stop that ends a new version that did not come up: asked first, then at once) and go on.
        log("the server did not leave in time; ending it");
        let ended = host.stop_server(plan);
        if ended.is_err() || host.server_running(plan) {
            let why = ended.err().map(|e| format!(" ({e})")).unwrap_or_default();
            log(&format!("the server could not be ended{why}; nothing was changed"));
            return report(Outcome::Failed, Some("the server did not stop and could not be ended, so nothing was changed".to_string()), host);
        }
        log("the server is gone; going on");
    }
    let previous_path = plan.base.join(UPGRADE_DIR).join(PREVIOUS_FILE);
    let before = std::fs::read_to_string(&previous_path).ok();
    if let Err(e) = write_previous(&plan.base, &plan.from) {
        log(&format!("could not record the previous version: {e}"));
    }
    // An upgrade that is undone leaves the record as it was, so an explicit rollback can still go back past it.
    let restore_previous = || {
        let _ = match &before {
            Some(text) => write_previous(&plan.base, text),
            None => std::fs::remove_file(&previous_path),
        };
    };
    log(&format!("switching current to {}", plan.to));
    if let Err(e) = switch_current(&plan.base, &plan.to) {
        // The server is stopped and `current` was not moved (or not whole): start what is there again.
        log(&format!("could not switch: {e}"));
        let _ = switch_current(&plan.base, &plan.from);
        restore_previous();
        let old = start_old_again(plan, host, waits).map_or_else(|how| how, |()| format!("{} was started again", plan.from));
        return report(Outcome::Failed, Some(format!("could not switch to {}: {e}; {old}", plan.to)), host);
    }
    let failure = match host.restart(plan) {
        Err(e) => Some(format!("{} could not be started: {e}", plan.to)),
        Ok(()) => {
            log("waiting for the new version to answer");
            let up = wait_for_version(host, plan, waits, waits.new_start, &plan.to);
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
    match start_old_again(plan, host, waits) {
        Ok(()) => report(Outcome::RolledBack, Some(why), host),
        Err(how) => report(Outcome::Failed, Some(format!("{why}; and {how}")), host),
    }
}

// --- The real machine ---------------------------------------------------------------------------------------------

/// How a server that was started by hand is started again: its port, and what it ran with that `run` would otherwise take
/// from the saved settings or their defaults. Without its secret store it can't open the keys it sealed.
fn run_args(plan: &Plan) -> Vec<String> {
    let mut args = vec!["run".to_string(), "--port".to_string(), plan.web_port.to_string()];
    if let Some(store) = &plan.secret_store {
        args.extend(["--secret-store".to_string(), store.clone()]);
    }
    if let Some(origin) = &plan.public_origin {
        args.extend(["--public-origin".to_string(), origin.clone()]);
    }
    args
}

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
                cmd.args(run_args(plan)).no_window();
                cmd.stdin(std::process::Stdio::null()).stdout(out).stderr(err);
                super::process::detach(&mut cmd);
                super::process::keep_std_handles_private();
                let child = cmd.spawn().map_err(|e| format!("cannot run it: {e}"))?;
                *self.launched.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
                Ok(())
            }
        }
    }

    fn start_again(&self, plan: &Plan) {
        if plan.starter == Starter::Task {
            if let Ok(home) = super::user_home() {
                let _ = super::service::control(&home, &plan.channel, "start");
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
    if let Err(why) = check_own_instance(plan, paths).and_then(|()| check_plan(plan, super::VERSION, &program, plan_path)) {
        return finish(Report { outcome: Outcome::Failed, from: plan.from.clone(), to: plan.to.clone(), reason: Some(format!("the plan was refused: {why}")), finished_unix: agentmux_common::time::now_secs_u64() });
    }
    let host = RealHost::new(paths);
    let mut log = |line: &str| eprintln!("{} upgrade-apply: {line}", agentmux_common::time::now_secs_u64());
    finish(apply(plan, &host, &Waits::REAL, &mut log))
}

/// `agentmux update` with no server: carry out the plan the command left, here, in the person's terminal, and say how it ended.
/// Exit 0 only when the new version answered.
pub fn run_here(paths: &agentmux_common::DataPaths, plan_path: &Path) -> i32 {
    let plan = match read_plan(plan_path) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("agentmux update: {e}");
            return 3;
        }
    };
    let checked = check_own_instance(&plan, paths)
        .and_then(|()| std::env::current_exe().map_err(|e| format!("cannot find this program: {e}")))
        .and_then(|program| check_plan(&plan, super::VERSION, &program, plan_path));
    let report = match checked {
        Err(why) => Report { outcome: Outcome::Failed, from: plan.from.clone(), to: plan.to.clone(), reason: Some(format!("the plan was refused: {why}")), finished_unix: agentmux_common::time::now_secs_u64() },
        Ok(()) => {
            let host = RealHost::new(paths);
            apply(&plan, &host, &Waits::REAL, &mut |line| {
                if let Some(said) = friendly(line) {
                    println!("{said}");
                }
            })
        }
    };
    if let Err(e) = write_report(&plan.base, &report) {
        eprintln!("agentmux update: cannot write the result: {e}");
    }
    let (code, lines) = ending(&plan, &report);
    for line in lines {
        println!("{line}");
    }
    code
}

/// What the person is told of a step of [`apply`], when it is worth telling.
fn friendly(line: &str) -> Option<String> {
    if let Some(to) = line.strip_prefix("switching current to ") {
        return Some(format!("Switching to {to}."));
    }
    (line == "waiting for the new version to answer").then(|| "Starting it. This can take a few minutes while it prepares its data.".to_string())
}

/// How the run ended: the exit code and what is said.
fn ending(plan: &Plan, report: &Report) -> (i32, Vec<String>) {
    let (from, to) = (&plan.from, &plan.to);
    let why = report.reason.clone().unwrap_or_default();
    match report.outcome {
        Outcome::Ok if plan.rollback => (0, vec![format!("Rolled back to {to}.")]),
        Outcome::Ok => (0, vec![format!("Upgraded to {to}. AgentMux Headless is running.")]),
        Outcome::RolledBack => (1, vec![format!("The upgrade to {to} did not finish: {why}"), format!("AgentMux Headless {from} is running again.")]),
        Outcome::Failed => (1, vec![format!("The {} to {to} did not finish: {why}", if plan.rollback { "rollback" } else { "upgrade" })]),
    }
}

/// The one-shot launchd job of [`launch_helper`] is taken away when its work is done: its file first (so nothing loads it
/// again), then the job itself, which ends this process, so this is the last thing the helper does.
fn remove_launchd_job(plan: &Plan) {
    if plan.starter != Starter::Launchd {
        return;
    }
    let _ = std::fs::remove_file(plan.base.join(UPGRADE_DIR).join(format!("{}.plist", helper_label(plan))));
    let _ = super::manager_program::run("launchctl", &["bootout", &format!("gui/{}/{}", current_uid(), helper_label(plan))]);
}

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
        /// `stop_server` ends the old server (what it does for a real one) unless this is set.
        cannot_be_ended: bool,
        ended: Cell<bool>,
        /// The first start is dropped, as a task that is still ending drops it: the version answers only after `start_again`.
        first_start_dropped: bool,
        asked_again: Cell<u32>,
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
                cannot_be_ended: false,
                ended: Cell::new(false),
                first_start_dropped: false,
                asked_again: Cell::new(0),
            }
        }
    }

    impl Host for Fake {
        fn server_running(&self, _: &Plan) -> bool {
            let n = self.running_polls.get() + 1;
            self.running_polls.set(n);
            n <= self.leaves_after && !self.ended.get()
        }
        fn restart(&self, _: &Plan) -> Result<(), String> {
            let now = current_target(&self.base).unwrap_or_default();
            self.restarts.borrow_mut().push(now.clone());
            if self.restart_fails && now == "0.60.55" {
                return Err("no unit".to_string());
            }
            *self.up.borrow_mut() = (!self.first_start_dropped && self.answers.contains(&now.as_str())).then_some(now);
            Ok(())
        }
        fn start_again(&self, _: &Plan) {
            self.asked_again.set(self.asked_again.get() + 1);
            let now = current_target(&self.base).unwrap_or_default();
            *self.up.borrow_mut() = self.answers.contains(&now.as_str()).then_some(now);
        }
        fn stop_server(&self, _: &Plan) -> Result<(), String> {
            self.stopped.set(self.stopped.get() + 1);
            *self.up.borrow_mut() = None;
            if self.cannot_be_ended {
                return Err("pid 1 did not end".to_string());
            }
            self.ended.set(true);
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
        retry: Duration::from_secs(3),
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
            secret_store: None,
            public_origin: None,
            server_pid: 4242,
            at_unix: 1_000,
            rollback: false,
        }
    }

    fn quiet() -> impl FnMut(&str) {
        |_: &str| {}
    }

    #[test]
    fn a_run_for_the_plans_channel_and_folder_is_accepted() {
        let (dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let mut p = plan(&base, "0.60.54", "0.60.55");
        assert_eq!(check_instance(&p, "headless", None), Ok(()), "the default folder, as planned");
        let home = dir.path().join("am");
        std::fs::create_dir_all(&home).unwrap();
        p.home = Some(home.clone());
        assert_eq!(check_instance(&p, "headless", Some(&home)), Ok(()));
        // The same folder by another way of writing it.
        let roundabout = home.join("..").join("am");
        assert_eq!(check_instance(&p, "headless", Some(&roundabout)), Ok(()));
    }

    #[test]
    fn a_run_without_the_plans_channel_or_folder_is_refused_and_says_how_to_start_it() {
        let (dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let mut p = plan(&base, "0.60.54", "0.60.55");
        // The default channel, as a bare `upgrade-apply <plan>` runs.
        let why = check_instance(&p, "stable", None).unwrap_err();
        assert!(why.contains("channel headless") && why.contains("channel stable") && why.contains("--channel headless"), "{why}");
        let home = dir.path().join("am");
        std::fs::create_dir_all(&home).unwrap();
        p.home = Some(home.clone());
        // The channel is right and the folder is missing, or another one.
        let why = check_instance(&p, "headless", None).unwrap_err();
        assert!(why.contains("the default folder") && why.contains(&format!("--home {}", home.display())), "{why}");
        let other = dir.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        assert!(check_instance(&p, "headless", Some(&other)).is_err());
        // A folder given where the plan has none.
        p.home = None;
        assert!(check_instance(&p, "headless", Some(&other)).is_err());
    }

    #[test]
    fn a_server_started_by_hand_comes_back_with_its_secret_store_and_public_address() {
        let mut started = plan(Path::new("/x"), "0.60.54", "0.60.55");
        started.secret_store = Some("keychain".to_string());
        started.public_origin = Some("http://127.0.0.1:8080".to_string());
        assert_eq!(run_args(&started), ["run", "--port", "7380", "--secret-store", "keychain", "--public-origin", "http://127.0.0.1:8080"]);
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
    fn a_start_that_was_dropped_is_asked_for_again_until_the_new_version_answers() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let mut host = Fake::new(&base, &["0.60.55"]);
        host.first_start_dropped = true;
        let report = apply(&plan(&base, "0.60.54", "0.60.55"), &host, &WAITS, &mut quiet());
        assert_eq!((report.outcome, report.reason), (Outcome::Ok, None));
        assert_eq!(current_target(&base).as_deref(), Some("0.60.55"));
        assert_eq!(host.restarts.borrow().as_slice(), ["0.60.55"]);
        assert_eq!(host.asked_again.get(), 1, "asked once more, at the first retry");
        assert_eq!(host.stopped.get(), 0);
    }

    #[test]
    fn a_new_version_that_answers_at_once_is_not_asked_for_again() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let host = Fake::new(&base, &["0.60.55"]);
        apply(&plan(&base, "0.60.54", "0.60.55"), &host, &WAITS, &mut quiet());
        assert_eq!(host.asked_again.get(), 0);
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
    fn a_server_that_cannot_be_ended_changes_nothing() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let mut host = Fake::new(&base, &["0.60.55"]);
        host.leaves_after = u32::MAX;
        host.cannot_be_ended = true;
        let report = apply(&plan(&base, "0.60.54", "0.60.55"), &host, &WAITS, &mut quiet());
        assert_eq!(report.outcome, Outcome::Failed);
        assert_eq!(host.stopped.get(), 1, "it was tried once");
        assert_eq!(current_target(&base).as_deref(), Some("0.60.54"));
        assert!(host.restarts.borrow().is_empty());
        assert!(!base.join(UPGRADE_DIR).join(PREVIOUS_FILE).exists());
    }

    #[test]
    fn a_server_that_hangs_in_its_shutdown_is_ended_and_the_upgrade_goes_on() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        let mut host = Fake::new(&base, &["0.60.55"]);
        host.leaves_after = u32::MAX;
        let mut said = Vec::new();
        let report = apply(&plan(&base, "0.60.54", "0.60.55"), &host, &WAITS, &mut |l: &str| said.push(l.to_string()));
        assert_eq!(report.outcome, Outcome::Ok, "{said:?}");
        assert_eq!(host.stopped.get(), 1);
        assert_eq!(current_target(&base).as_deref(), Some("0.60.55"));
        assert!(said.iter().any(|l| l.contains("did not leave in time; ending it")), "{said:?}");
        assert_eq!(std::fs::read_to_string(base.join(UPGRADE_DIR).join(PREVIOUS_FILE)).unwrap().trim(), "0.60.54");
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

    /// An install path can hold a space (a Windows user name often does), and a command printed bare splits there.
    #[test]
    fn a_path_typed_as_a_command_is_quoted_for_the_shell_it_goes_into() {
        assert_eq!(as_typed(r"C:\Users\Jane Doe\agentmux.exe", true), r"& 'C:\Users\Jane Doe\agentmux.exe'");
        assert_eq!(as_typed("C:\\O'Neil\u{2019}s\\agentmux.exe", true), "& 'C:\\O''Neil\u{2019}\u{2019}s\\agentmux.exe'");
        assert_eq!(as_typed("/home/jane doe/agentmux", false), "'/home/jane doe/agentmux'");
        assert_eq!(as_typed("/home/o'neil/agentmux", false), r"'/home/o'\''neil/agentmux'");
    }

    #[test]
    fn newer_means_a_greater_number_and_nothing_else() {
        assert!(is_newer("0.60.55", "0.60.54") && is_newer("0.61.0", "0.60.99") && is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.60.54", "0.60.54") && !is_newer("0.60.53", "0.60.54") && !is_newer("weird", "0.60.54"));
    }

    #[test]
    fn the_person_is_told_how_a_run_without_a_server_ended() {
        let report = |outcome, reason: Option<&str>| Report { outcome, from: "0.60.55".into(), to: "0.60.56".into(), reason: reason.map(str::to_string), finished_unix: 2_000 };
        let up = plan(Path::new("/b"), "0.60.55", "0.60.56");
        assert_eq!(ending(&up, &report(Outcome::Ok, None)), (0, vec!["Upgraded to 0.60.56. AgentMux Headless is running.".to_string()]));
        let (code, lines) = ending(&up, &report(Outcome::RolledBack, Some("0.60.56 did not answer within 300 seconds")));
        assert_eq!(code, 1);
        assert_eq!(lines, ["The upgrade to 0.60.56 did not finish: 0.60.56 did not answer within 300 seconds", "AgentMux Headless 0.60.55 is running again."]);
        let (code, lines) = ending(&up, &report(Outcome::Failed, Some("could not switch")));
        assert_eq!((code, lines.len()), (1, 1));
        let back = Plan { rollback: true, ..plan(Path::new("/b"), "0.60.56", "0.60.55") };
        assert_eq!(ending(&back, &report(Outcome::Ok, None)).1, ["Rolled back to 0.60.55."]);
        assert_eq!(friendly("switching current to 0.60.56").as_deref(), Some("Switching to 0.60.56."));
        assert!(friendly("waiting for the new version to answer").is_some());
        assert_eq!(friendly("waiting for the server (pid 0) of 0.60.55 to leave"), None, "nothing is waited for without a server, and the person is not told of it");
    }

    #[cfg(unix)]
    #[test]
    fn a_switch_that_fails_says_the_old_version_runs_only_when_it_does() {
        let run = |starts: &[&'static str]| {
            let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
            // The link can't be made: something stands where it is prepared (on Windows, `mklink` fails).
            std::fs::create_dir_all(base.join("current.new").join("in-the-way")).unwrap();
            let host = Fake::new(&base, starts);
            let report = apply(&plan(&base, "0.60.54", "0.60.55"), &host, &WAITS, &mut quiet());
            assert_eq!(report.outcome, Outcome::Failed);
            assert_eq!(host.serving(&plan(&base, "0.60.54", "0.60.55")).is_some(), !starts.is_empty());
            report.reason.unwrap()
        };
        let reason = run(&["0.60.54"]);
        assert!(reason.ends_with("0.60.54 was started again"), "{reason}");
        // It does not come up: that is said, with what to do, as after a failed way back.
        let reason = run(&[]);
        assert!(!reason.contains("0.60.54 was started again") && reason.ends_with("run `agentmux start`"), "{reason}");
    }

    #[cfg(unix)]
    #[test]
    fn with_no_current_the_old_version_is_started_by_its_own_path() {
        let (_dir, base) = install(&["0.60.54", "0.60.55"], "0.60.54");
        std::fs::create_dir_all(base.join("current.new").join("in-the-way")).unwrap();
        // What a failing `mklink` leaves on Windows: the old link was removed first.
        std::fs::remove_file(base.join("current")).unwrap();
        let reason = apply(&plan(&base, "0.60.54", "0.60.55"), &Fake::new(&base, &[]), &WAITS, &mut quiet()).reason.unwrap();
        let command = base.join("0.60.54").join("bin").join(program_name());
        assert!(reason.ends_with(&format!("run `'{}' start`", command.display())), "{reason}");
    }
}
