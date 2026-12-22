// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! macOS: the app that stands for AgentMux Headless in the system's privacy list, and the safe change of its launchd job.
//!
//! macOS asks the person once, per program, before a program may use the local network (Apple TN3179, "Understanding local
//! network privacy"). What it remembers is the program's code-signature identity and its main executable's UUID, so a launchd
//! agent that runs `agentmux-srv` from a new version folder after every upgrade is a new program each time, and every upgrade
//! would ask again, with nobody at the screen. The note says the answer is recorded for the *responsible code*, and that a
//! launchd agent that is not an app of its own names the app it belongs to in `AssociatedBundleIdentifiers`. This is that app:
//! "AgentMux Headless.app", shipped in the package, copied once to the install folder and never replaced by an ordinary
//! upgrade, named by the service's file.
//!
//! The same app gives the service its name. The system lists a background item under the name of the app its program lives in,
//! and under the program's own file name (`agentmux`) when the program is not in an app. So the service's file runs the app's
//! own executable, a launcher that starts `<install>/current/bin/agentmux` with the arguments it was given (the sign-macos job
//! of build-server-package.yml builds it), so an upgrade changes nothing in the service's file: the program is whichever
//! version `current` leads to.
//!
//! The launcher stays running as the program's parent, and that is what keeps the system's permission lists short. What a
//! program asks for (Screen Recording, Accessibility, the local network) is recorded for the app that is responsible for it, and
//! a process started by another is the responsibility of its parent. A launcher that replaced itself with the program would
//! leave the program on its own, recorded under its path, which is a version folder: a new entry in every list for each upgrade.
//!
//! The service's file is changed by [`swap_file`], which never leaves the service down: it waits for the job to be gone before
//! it loads the new file, loads it again when the manager is slow to take it, and when the new file will not load puts the one
//! it had back and loads that.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use agentmux_common::win32::NoWindow;

/// The stub's bundle identifier: what the service's file names and what the Local Network list shows the person as one entry.
pub const BUNDLE_ID: &str = "ai.agentmux.headless";
/// The stub's folder name, in the package (beside `bin`) and in the install folder (beside the version folders and `current`).
pub const APP_NAME: &str = "AgentMux Headless.app";
const KEY: &str = "AssociatedBundleIdentifiers";
/// The app's executable: the launcher the service runs.
pub const LAUNCHER: &str = "agentmux-headless";
/// The first `CFBundleVersion` whose executable is the launcher that stays as the program's parent. Before it the executable did
/// nothing and returned, so a service file that ran it would be a service that is down: no file is pointed at an older app.
pub const LAUNCHER_FROM: u32 = 4;

/// Where the install keeps the stub: in the install folder, beside the version folders, so an upgrade never replaces it.
pub fn installed_app(base: &Path) -> PathBuf {
    base.join(APP_NAME)
}

/// Where the package puts the stub, as the version `current` leads to has it.
pub fn shipped_app(base: &Path) -> PathBuf {
    base.join("current").join(APP_NAME)
}

/// Does this service file already name the stub as its responsible app?
pub fn names_app(plist: &str) -> bool {
    plist.contains(&format!("<key>{KEY}</key>")) && plist.contains(&format!("<string>{BUNDLE_ID}</string>"))
}

/// The app's executable, the program the service runs.
pub fn launcher_of(app: &Path) -> PathBuf {
    app.join("Contents").join("MacOS").join(LAUNCHER)
}

/// The launcher of an app that has one: a version from [`LAUNCHER_FROM`] on, with the executable there.
pub fn launcher_in(app: &Path) -> Option<PathBuf> {
    let version: u32 = app_version(app)?.parse().ok()?;
    let exe = launcher_of(app);
    (version >= LAUNCHER_FROM && exe.is_file()).then_some(exe)
}

/// Where in a service file the program is: the first string of `ProgramArguments`.
fn program_span(plist: &str) -> Option<std::ops::Range<usize>> {
    let key = plist.find("<key>ProgramArguments</key>")?;
    let array = key + plist[key..].find("<array>")?;
    let start = array + plist[array..].find("<string>")? + "<string>".len();
    let end = start + plist[start..].find("</string>")?;
    Some(start..end)
}

/// Does this service file run that program?
pub fn runs_program(plist: &str, program: &Path) -> bool {
    program_span(plist).is_some_and(|at| plist[at] == *crate::service::xml_escape(&program.to_string_lossy()))
}

/// The service file with the app named as its responsible app, and with the launcher as its program when there is one: the
/// text as it is when it is that already, else the key added to the top-level dictionary and the program put in its place.
pub fn with_app(plist: &str, launcher: Option<&Path>) -> String {
    let mut text = plist.to_string();
    if !names_app(&text) {
        let entry = format!("\t<key>{KEY}</key>\n\t<array><string>{BUNDLE_ID}</string></array>\n");
        if let Some(at) = text.rfind("</dict>") {
            text.insert_str(at, &entry);
        }
    }
    if let (Some(launcher), Some(at)) = (launcher, program_span(&text)) {
        if !runs_program(&text, launcher) {
            text.replace_range(at, &crate::service::xml_escape(&launcher.to_string_lossy()));
        }
    }
    text
}

/// `CFBundleVersion` of an app, read from its `Info.plist`.
fn app_version(app: &Path) -> Option<String> {
    let text = std::fs::read_to_string(app.join("Contents").join("Info.plist")).ok()?;
    let after = &text[text.find("<key>CFBundleVersion</key>")? + "<key>CFBundleVersion</key>".len()..];
    let start = after.find("<string>")? + "<string>".len();
    let end = after[start..].find("</string>")?;
    Some(after[start..start + end].trim().to_string())
}

/// Put the shipped stub in the install folder when there is none there or the shipped one is another version of it, leaving it
/// alone otherwise: a copy that is not touched keeps what the person answered. `Ok(true)` when the install folder has the stub.
pub fn keep_app(shipped: &Path, installed: &Path) -> Result<bool, String> {
    if !shipped.is_dir() {
        return Ok(installed.is_dir());
    }
    if installed.is_dir() && app_version(installed) == app_version(shipped) {
        return Ok(true);
    }
    let parent = installed.parent().ok_or_else(|| format!("{} has no folder", installed.display()))?;
    let staged = parent.join(".AgentMux Headless.app.new");
    let _ = std::fs::remove_dir_all(&staged);
    copy_app(shipped, &staged).map_err(|e| format!("cannot copy {}: {e}", shipped.display()))?;
    let _ = std::fs::remove_dir_all(installed);
    std::fs::rename(&staged, installed).map_err(|e| format!("cannot put {} in place: {e}", installed.display()))?;
    register_app(installed);
    Ok(true)
}

/// Copy an app folder whole. `ditto` keeps what a signed and notarized app carries (its signature, flags and attributes) and is
/// on every Mac; the plain copy is for the machines the tests run on.
fn copy_app(from: &Path, to: &Path) -> std::io::Result<()> {
    if cfg!(target_os = "macos") {
        let status = Command::new("ditto").arg(from).arg(to).stdin(Stdio::null()).no_window().status()?;
        return if status.success() { Ok(()) } else { Err(std::io::Error::other(format!("ditto ended with {status}"))) };
    }
    copy_tree(from, to)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Tell Launch Services the app is there, so the system finds it by its identifier. Best effort: it is a no-op elsewhere.
fn register_app(app: &Path) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
    let _ = Command::new(lsregister).arg("-f").arg(app).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).no_window().status();
}

// --- Changing the service's file without leaving the service down ----------------------------------------------------

/// What the change asks of `launchctl`, so the sequence can be run against a fake.
pub trait Launchctl {
    /// Is the job loaded (`launchctl print` finds it)?
    fn loaded(&self, target: &str) -> bool;
    /// Ask the job to leave. It leaves some time after this returns.
    fn bootout(&self, target: &str);
    fn bootstrap(&self, domain: &str, file: &Path) -> Result<(), String>;
    fn pause(&self, d: Duration);
}

/// How long each wait lasts.
#[derive(Debug, Clone, Copy)]
pub struct Waits {
    /// How many polls to wait for a job to be gone.
    pub gone_polls: u32,
    pub poll: Duration,
    /// How many times to try a load.
    pub tries: u32,
    pub between: Duration,
}

impl Waits {
    /// 30 s for the job to leave (it has 20 s of its own to end), three tries 5 s apart.
    pub const REAL: Waits = Waits { gone_polls: 30, poll: Duration::from_secs(1), tries: 3, between: Duration::from_secs(5) };
}

/// The real `launchctl`.
pub struct Real;

impl Real {
    /// `what` names the command in an error; the arguments are not repeated there (they carry the user's id, which a log has no use for).
    fn run(what: &str, args: &[&str]) -> Result<(), String> {
        let out = Command::new("launchctl").args(args).stdin(Stdio::null()).stdout(Stdio::null()).no_window().output().map_err(|e| format!("cannot run launchctl: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        Err(format!("`launchctl {what}` failed: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

impl Launchctl for Real {
    fn loaded(&self, target: &str) -> bool {
        Self::run("print", &["print", target]).is_ok()
    }
    fn bootout(&self, target: &str) {
        let _ = Self::run("bootout", &["bootout", target]);
    }
    fn bootstrap(&self, domain: &str, file: &Path) -> Result<(), String> {
        Self::run("bootstrap", &["bootstrap", domain, &file.to_string_lossy()])
    }
    fn pause(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// Wait for the job to be gone, asking it to leave first when it is loaded. A bootout answers before the job has left, and a
/// load while it is leaving fails: the load is never tried before this has returned.
pub fn unload(ctl: &dyn Launchctl, waits: &Waits, target: &str) -> Result<(), String> {
    if !ctl.loaded(target) {
        return Ok(());
    }
    ctl.bootout(target);
    for _ in 0..waits.gone_polls {
        if !ctl.loaded(target) {
            return Ok(());
        }
        ctl.pause(waits.poll);
    }
    Err(format!("the service did not leave in {} seconds", u64::from(waits.gone_polls) * waits.poll.as_secs().max(1)))
}

/// Load the file, trying again when the manager refuses it (it is often still busy with the job that was there). With
/// `loaded_is_enough` a job that is loaded counts as loaded, even after a refusal: the file the person had is not touched by it.
pub fn load(ctl: &dyn Launchctl, waits: &Waits, domain: &str, target: &str, file: &Path, loaded_is_enough: bool) -> Result<(), String> {
    let mut last = String::new();
    for attempt in 0..waits.tries.max(1) {
        match ctl.bootstrap(domain, file) {
            Ok(()) => return Ok(()),
            Err(e) => last = e,
        }
        if loaded_is_enough && ctl.loaded(target) {
            return Ok(());
        }
        if attempt + 1 < waits.tries {
            ctl.pause(waits.between);
        }
    }
    Err(last)
}

fn write_file(file: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = file.with_extension("plist.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, file).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot replace {}: {e}", file.display())
    })
}

/// Replace the service's file with `new_text` and load it. When that cannot be done, the file it had is put back and loaded,
/// so a failed change never leaves the service down; the error says what failed and what was put back. Not to be called from
/// inside the job it replaces: the job's end would end this.
pub fn swap_file(ctl: &dyn Launchctl, waits: &Waits, domain: &str, label: &str, file: &Path, new_text: &str) -> Result<(), String> {
    let target = format!("{domain}/{label}");
    let before = std::fs::read(file).ok();
    write_file(file, new_text.as_bytes())?;
    let failed = match unload(ctl, waits, &target).and_then(|()| load(ctl, waits, domain, &target, file, false)) {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    let Some(before) = before else {
        // There was no service before: nothing to put back but the absence.
        let _ = std::fs::remove_file(file);
        return Err(failed);
    };
    if let Err(e) = write_file(file, &before) {
        return Err(format!("{failed}; and the file it had could not be put back: {e}"));
    }
    // A job that will not leave is still the one the file describes; one that is gone is loaded again from the file it had.
    let _ = unload(ctl, waits, &target);
    match load(ctl, waits, domain, &target, file, true) {
        Ok(()) => Err(format!("{failed}; the service file as it was is back and loaded")),
        Err(e) => Err(format!("{failed}; and the file it had did not load either ({e}). Run: launchctl bootstrap \"gui/$(id -u)\" \"{}\"", file.display())),
    }
}

/// Name the stub in the service's file, putting the stub in the install folder first. What happens is in the returned words.
pub fn name_app_in_service(ctl: &dyn Launchctl, waits: &Waits, uid: u32, label: &str, file: &Path, shipped: &Path, installed: &Path) -> Result<&'static str, String> {
    if !keep_app(shipped, installed)? {
        return Ok("this package has no AgentMux Headless app: nothing to name");
    }
    let text = std::fs::read_to_string(file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let launcher = launcher_in(installed);
    let wanted = with_app(&text, launcher.as_deref());
    if wanted == text {
        return Ok("the service already names the app");
    }
    swap_file(ctl, waits, &format!("gui/{uid}"), label, file, &wanted)?;
    Ok(if launcher.is_some() { "the service now names the app and runs it" } else { "the service now names the app" })
}

// --- An install made before the app existed: the new version names it once -----------------------------------------

/// The one-shot job that does the change. It is a job of its own, not the server's: the change ends the server's job, and a
/// change made from inside it would end with it.
pub fn render_job_plist(label: &str, args: &[String], log: &Path) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let args: String = args.iter().map(|a| format!("<string>{}</string>", esc(a))).collect();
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
        esc(label),
        log = esc(&log.to_string_lossy()),
    )
}

/// The install folder a command belongs to: `<base>/current/bin/<program>`, or `<base>/<version>/bin/<program>` where it is
/// the folder `current` leads to. The service often runs a link to the program (a command on the PATH that leads into the
/// install), whose own parents are not the install, so the link is followed first; the path as it was given is the way when
/// it cannot be followed (a program that is not there yet).
pub fn base_of(exe: &Path) -> Option<PathBuf> {
    let followed = exe.canonicalize().ok();
    followed.iter().map(PathBuf::as_path).chain(std::iter::once(exe)).find_map(|path| {
        let base = path.parent()?.parent()?.parent()?;
        base.join("current").symlink_metadata().ok()?;
        Some(base.to_path_buf())
    })
}

/// Called when the server starts under the service: an install made before the app existed gets the app named, once for each
/// version of the program, by a job of its own (see [`render_job_plist`]). Nothing here fails the start.
pub fn schedule_if_needed(paths: &agentmux_common::DataPaths, exe: &Path, data_home: Option<&Path>) {
    if let Err(e) = schedule(paths, exe, data_home) {
        eprintln!("the AgentMux Headless app was not named in the service: {e}");
    }
}

fn schedule(paths: &agentmux_common::DataPaths, exe: &Path, data_home: Option<&Path>) -> Result<(), String> {
    if crate::service::manager() != Some(crate::service::Manager::Launchd) {
        return Ok(());
    }
    let label = crate::service::label(&paths.channel);
    // Only the server the service started: a server started by hand must not have the service started beside it.
    if std::env::var("XPC_SERVICE_NAME").ok().as_deref() != Some(label.as_str()) {
        return Ok(());
    }
    let Some(base) = base_of(exe) else { return Ok(()) };
    let home = crate::user_home()?;
    let file = crate::service::file_path(crate::service::Manager::Launchd, &home, &paths.channel);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let shipped = shipped_app(&base);
    // Done when the file names the app and, with a package whose app has the launcher, runs it.
    let done = names_app(&text) && (launcher_in(&shipped).is_none() || runs_program(&text, &launcher_of(&installed_app(&base))));
    if done || !crate::service::file_names_exe(&text, exe) || !shipped.is_dir() {
        return Ok(());
    }
    let dir = base.join(agentmux_common::headless_upgrade::UPGRADE_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    // Once for each version: a change that did not take is not tried again at every start of the same program.
    let marker = dir.join(format!("responsible-app-{}.tried", crate::VERSION));
    if marker.exists() {
        return Ok(());
    }
    std::fs::write(&marker, b"").map_err(|e| format!("cannot write {}: {e}", marker.display()))?;
    let job = format!("ai.agentmux.responsible.{}", agentmux_common::time::now_secs_u64());
    let mut args = vec![exe.to_string_lossy().into_owned(), "--channel".to_string(), paths.channel.clone()];
    if let Some(h) = data_home {
        args.extend(["--home".to_string(), h.to_string_lossy().into_owned()]);
    }
    args.extend(["responsible-app".to_string(), "--base".to_string(), base.to_string_lossy().into_owned(), "--job".to_string(), job.clone()]);
    let plist = dir.join(format!("{job}.plist"));
    std::fs::write(&plist, render_job_plist(&job, &args, &dir.join("responsible-app.log"))).map_err(|e| format!("cannot write {}: {e}", plist.display()))?;
    Real::run("bootstrap", &["bootstrap", &format!("gui/{}", crate::service::uid()), &plist.to_string_lossy()])
}

/// `agentmux responsible-app`: what the job does. It waits for the server to answer (a server still preparing its data is
/// not stopped), gives it a few seconds more, then names the app in the service's file and loads that. Whatever it does, it
/// takes its own job away at the end: its file first, then the job, which ends this process.
pub fn command(paths: &agentmux_common::DataPaths, base: &Path, job: &str) -> i32 {
    let say = |line: &str| eprintln!("{} responsible-app: {line}", agentmux_common::time::now_secs_u64());
    let code = match change(paths, base, &say) {
        Ok(words) => {
            say(words);
            0
        }
        Err(e) => {
            say(&format!("not done: {e}"));
            3
        }
    };
    let plist = base.join(agentmux_common::headless_upgrade::UPGRADE_DIR).join(format!("{job}.plist"));
    let _ = std::fs::remove_file(plist);
    let _ = Real::run("bootout", &["bootout", &format!("gui/{}/{job}", crate::service::uid())]);
    code
}

fn change(paths: &agentmux_common::DataPaths, base: &Path, say: &dyn Fn(&str)) -> Result<&'static str, String> {
    say("waiting for the server to answer");
    let answers = || crate::state::read(&paths.instance_dir).filter(|s| crate::process::is_server(s.pid)).is_some_and(|s| crate::process::health_ok(s.web_port));
    let mut waited = 0;
    while !answers() {
        if waited >= 600 {
            return Err("the server did not answer in ten minutes, so nothing was changed".to_string());
        }
        std::thread::sleep(Duration::from_secs(1));
        waited += 1;
    }
    std::thread::sleep(Duration::from_secs(10));
    let home = crate::user_home()?;
    let file = crate::service::file_path(crate::service::Manager::Launchd, &home, &paths.channel);
    say("naming the app in the service");
    name_app_in_service(&Real, &Waits::REAL, crate::service::uid(), &crate::service::label(&paths.channel), &file, &shipped_app(base), &installed_app(base))
}

#[cfg(test)]
mod tests;
