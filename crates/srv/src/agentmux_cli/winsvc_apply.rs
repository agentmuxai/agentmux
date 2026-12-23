// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The steps that run as an administrator, for `agentmux service install / uninstall / start / stop`
//! (docs/specs/SPEC_WINDOWS_HEADLESS_AS_A_SERVICE_2026_11_20.md, B.1, B.3, C and E). The person's own command reads and holds the
//! package, then runs this step elevated; this step reads the same package again and must find the digest it was given, makes the
//! service, claims the folders, copies and verifies the files, and starts it. Everything it says is also written to
//! `last-run.log` in the program folder (only administrators write there), which the person's command prints afterwards: the
//! elevated window closes when it ends.

use std::io::Write;
use std::path::{Path, PathBuf};

use agentmux_common::owner_only;
use windows_service::service::{Service, ServiceAccess};

use super::winevent;
use super::winsvc_cli::{Action, ApplyArgs};
use super::winsvc_files as files;
use super::winsvc_release as release;
use super::winsvc_plan::{self as plan, Layout, Reach};
use super::winsvc_win::{self as win, Known};
use super::winservice;

/// The seconds a start or a stop may take before it is called stuck.
const WAIT_SECS: u64 = 60;

/// How long an updated service may take to answer as the new version (its first start copies the previous version's data
/// forward), and how often it is looked at meanwhile.
const WATCH_SECS: u64 = 300;
/// The longest an update is watched, however long its data keeps moving.
const WATCH_MOST_SECS: u64 = 30 * 60;
const WATCH_POLL: std::time::Duration = std::time::Duration::from_secs(1);

/// What the step says, to its window and to the log file the person's command reads.
struct Report {
    file: Option<std::fs::File>,
}

impl Report {
    fn say(&mut self, line: &str) {
        println!("{line}");
        if let Some(file) = &mut self.file {
            let _ = writeln!(file, "{line}");
        }
    }

    /// Start the log, replacing the last run's.
    fn open(&mut self, log: &Path) {
        if self.file.is_none() {
            self.file = std::fs::File::create(log).ok();
        }
    }
}

/// The log the step writes for a channel (only administrators can write there; everyone can read it).
pub fn log_path_of(channel: &str) -> Result<PathBuf, String> {
    let layout = plan::layout(&win::known_folder(Known::ProgramFiles)?, &win::known_folder(Known::ProgramData)?, channel, "0");
    layout.program_root.parent().map(|p| p.join(plan::log_name(channel))).ok_or_else(|| "cannot tell where the log goes".to_string())
}

/// `agentmux service apply <action>`: the step that needs an administrator. Returns the exit code.
pub fn run(channel: &str, a: &ApplyArgs) -> i32 {
    let mut report = Report { file: None };
    let outcome = run_inner(channel, a, &mut report);
    let code = match &outcome {
        Ok(()) => 0,
        Err(e) => {
            report.say(&format!("agentmux: {e}"));
            3
        }
    };
    // A window nobody reads is closed at once; one whose words reached no log is held open, or they would be lost.
    if a.pause && code != 0 && report.file.is_none() {
        println!("Press Enter to close this window.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    code
}

fn run_inner(channel: &str, a: &ApplyArgs, report: &mut Report) -> Result<(), String> {
    if !owner_only::is_elevated() {
        return Err(plan::NEEDS_ADMINISTRATOR.to_string());
    }
    let (files_dir, data_dir) = (win::known_folder(Known::ProgramFiles)?, win::known_folder(Known::ProgramData)?);
    let layout = plan::layout(&files_dir, &data_dir, channel, crate::VERSION);
    // The folder above the program folder is made first and checked, and the log is opened in it only once it is fit: a folder a
    // person could write in is refused before anything of the administrators' is created or truncated there.
    if let (Some(parent), Ok(log)) = (layout.program_root.parent(), log_path_of(channel)) {
        if parent.is_dir() || a.action == Action::Install {
            claim(parent, &plan::parent_sddl(), &[], Reach::Above, false)?;
            report.open(&log);
        }
    }
    match a.action {
        Action::Install => install(channel, a, &layout, report),
        Action::Update => update(channel, a, report),
        other => {
            only_the_installed_copy(&layout)?;
            let name = winservice::service_name(channel);
            match win::open(&name, ServiceAccess::ALL_ACCESS) {
                Ok(service) => manage(channel, other, a, &service, &layout, report),
                // The service is gone and its data may not be: `uninstall --purge` still deletes it.
                Err(_) if other == Action::Uninstall && a.purge && win::is_absent(&name)? => {
                    check_above(&layout.data_root)?;
                    purge_data(&layout.data_root, report)
                }
                Err(_) => Err("the service is not installed".to_string()),
            }
        }
    }
}

/// Stop, start or remove a service that is there.
fn manage(channel: &str, action: Action, a: &ApplyArgs, service: &Service, layout: &Layout, report: &mut Report) -> Result<(), String> {
    match action {
        Action::Start => win::start(service, WAIT_SECS).map(|_| report.say("The service is running.")),
        Action::Stop => win::stop(service, WAIT_SECS).map(|_| report.say("The service is stopped.")),
        Action::Uninstall => {
            win::stop(service, WAIT_SECS)?;
            service.delete().map_err(|e| format!("cannot remove the service: {e}"))?;
            // The Event Log source is shared by every channel's service: it goes with the last one.
            if !win::other_services_of_ours(&winservice::service_name(channel)) {
                winevent::unregister_source();
            }
            if a.purge {
                report.say("The service is removed. Its program folder is kept.");
                return purge_data(&layout.data_root, report);
            }
            report.say("The service is removed. Its program folder and its data are kept.");
            Ok(())
        }
        Action::Install | Action::Update => unreachable!("handled by the caller"),
    }
}

/// Delete the service's data, or say what could not be deleted. Running it again deletes what is left.
fn purge_data(data_root: &Path, report: &mut Report) -> Result<(), String> {
    if std::fs::symlink_metadata(data_root).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        report.say(&format!("{} is already gone: nothing to delete.", data_root.display()));
        return Ok(());
    }
    purge(data_root).map_err(|left| plan::purge_left(data_root, &left))?;
    report.say(&format!("{} is deleted: the service's data, its keys and the access it gave your browsers are gone.", data_root.display()));
    Ok(())
}

/// Delete a folder and everything in it, including what the service made for its own account alone: each folder and file is first
/// taken over by the administrators (the step runs elevated), and a link is removed as a link, never followed. The take-over is
/// made through a handle on the entry itself, which says whether it is a link, so an entry the service's account swapped for a link
/// is never followed; once a folder is taken over that account cannot change it, so what is read from it next is what was taken.
/// An entry that cannot be deleted (a program holds it) does not stop the others; the error names each one.
fn purge(path: &Path) -> Result<(), Vec<String>> {
    let mut left = Vec::new();
    purge_entry(path, &mut left);
    if left.is_empty() {
        Ok(())
    } else {
        Err(left)
    }
}

fn purge_entry(path: &Path, left: &mut Vec<String>) {
    let failed = |e: String| format!("{}: {e}", path.display());
    // Nothing is looked into or removed without the take-over, which is also what says the entry is not a link.
    let taken = match owner_only::take_over(path) {
        Ok(taken) => taken,
        Err(e) => return left.push(failed(e)),
    };
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) => return left.push(failed(e.to_string())),
    };
    let is_link = !taken || meta.file_type().is_symlink() || std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0;
    if is_link {
        if let Err(e) = std::fs::remove_dir(path).or_else(|_| std::fs::remove_file(path)) {
            left.push(failed(e.to_string()));
        }
        return;
    }
    if meta.is_dir() {
        let before = left.len();
        match std::fs::read_dir(path) {
            Ok(items) => {
                for item in items {
                    match item {
                        Ok(item) => purge_entry(&item.path(), left),
                        Err(e) => left.push(failed(e.to_string())),
                    }
                }
            }
            Err(e) => return left.push(failed(e.to_string())),
        }
        if let Err(e) = std::fs::remove_dir(path) {
            // A folder that is not empty because of what is already named is not named again.
            if left.len() == before {
                left.push(failed(e.to_string()));
            }
        }
        return;
    }
    let mut readonly = meta.permissions();
    readonly.set_readonly(false);
    let _ = std::fs::set_permissions(path, readonly);
    if let Err(e) = std::fs::remove_file(path) {
        left.push(failed(e.to_string()));
    }
}

/// An administrator step other than the install runs only the copy in the program folder, which only administrators write:
/// never a program a person's account could have replaced.
fn only_the_installed_copy(layout: &Layout) -> Result<(), String> {
    let me = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| format!("cannot find this program: {e}"))?;
    let root = layout.program_root.canonicalize().map_err(|_| "the service is not installed".to_string())?;
    if me.starts_with(&root) {
        Ok(())
    } else {
        Err(format!("this step runs only the installed copy of AgentMux Headless (in {}), not {}", root.display(), me.display()))
    }
}

/// The folder the package this program is in starts at: its `bin`'s parent.
fn package_root() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| format!("cannot find this program: {e}"))?;
    exe.parent().and_then(Path::parent).map(Path::to_path_buf).ok_or_else(|| "cannot find the package this program is in".to_string())
}

/// The accounts that may read the key, as given: each must be a person's own account, as Windows says too, or the install is
/// refused.
fn readers_of(a: &ApplyArgs) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for sid in &a.reader {
        if let Some(problem) = plan::reader_problem(sid) {
            return Err(problem);
        }
        if !owner_only::sid_is_user(sid) {
            return Err(format!("{sid} is not a user account on this computer (Windows says it is a group or unknown). Pass the SID `whoami /user` gives for the account that signs in"));
        }
        out.push(sid.clone());
    }
    Ok(out)
}

/// `service install`, as an administrator. Everything that can refuse comes first and leaves a service that is installed as it
/// was: the arguments, the package and its digest, the folders and the staged copy, hashed at its destination. Only then is the
/// service touched.
fn install(channel: &str, a: &ApplyArgs, layout: &Layout, report: &mut Report) -> Result<(), String> {
    if !plan::version_is_valid(crate::VERSION) {
        return Err(format!("{:?} is not a version a folder can be named for", crate::VERSION));
    }
    if !a.allow_domain_joined && win::domain_joined() {
        return Err(plan::DOMAIN_JOINED.to_string());
    }
    let readers = readers_of(a)?;
    let package = files::read_package(&package_root()?, true)?;
    let digest = package.digest();
    if let Some(problem) = plan::digest_problem(a.digest.as_deref(), &digest) {
        return Err(problem);
    }
    check_folders(layout)?;
    report.say(&format!("Copying AgentMux Headless {} to a staging folder and checking it.", crate::VERSION));
    let stage = stage_copy(layout, &package, &digest)?;
    // The copy is what is checked: every program in it must be signed by AgentMux Corp before the service is touched.
    if let Err(why) = programs_are_ours(stage.as_deref().unwrap_or(&layout.version_dir)) {
        if let Some(stage) = &stage {
            let _ = std::fs::remove_dir_all(stage);
        }
        return Err(format!("{why}. The copy is deleted and nothing was changed."));
    }
    let done = commit(channel, a, layout, stage.as_deref(), &readers, report);
    if let Some(stage) = &stage {
        let _ = std::fs::remove_dir_all(stage);
    }
    done
}

/// Every program of `dir` is signed by AgentMux Corp (a test run of a debug build can skip this check, and only that).
fn programs_are_ours(dir: &Path) -> Result<(), String> {
    if signature_check_skipped() {
        return Ok(());
    }
    release::every_program_signed(dir, &super::winsvc_trust::signed_by_us)
}

/// `service update --from <staged folder>`, as an administrator, by the installed copy. The folder is the person's staged release, a
/// hint: its files are copied into a folder only administrators write, and the copy is what is checked (the release key's signature
/// of the manifest, the package's size and hash against it, each program's publisher) and unpacked. Anything wrong deletes the copy
/// and changes nothing. Then the service is stopped, given the new version, started, and watched until it answers (or put back).
fn update(channel: &str, a: &ApplyArgs, report: &mut Report) -> Result<(), String> {
    let from = a.from.as_deref().ok_or_else(|| "no staged release was given (`--from <folder>`)".to_string())?;
    let version = release::staged_folder(from)?;
    let (files_dir, data_dir) = (win::known_folder(Known::ProgramFiles)?, win::known_folder(Known::ProgramData)?);
    let layout = plan::layout(&files_dir, &data_dir, channel, &version);
    only_the_installed_copy(&layout)?;
    if !win::exists(&winservice::service_name(channel)) {
        return Err("the service is not installed".to_string());
    }
    if !a.allow_domain_joined && win::domain_joined() {
        return Err(plan::DOMAIN_JOINED.to_string());
    }
    let readers = readers_of(a)?;
    if let Some(said) = plan::update_verdict(super::winsvc_report::installed_version(channel).as_deref(), &version)? {
        report.say(&said);
        return Ok(());
    }
    check_folders(&layout)?;
    report.say(&format!("Copying AgentMux Headless {version} into the program folder and checking the copy."));
    let parent = layout.program_root.parent().ok_or_else(|| "cannot tell where the program folder is".to_string())?;
    let work = parent.join(format!(".stage-{}", uuid::Uuid::new_v4().simple()));
    let package = work.join("package");
    let prepared = release::copy_and_verify(from, &version, &work.join("release"), agentmux_common::update_manifest::UPDATE_KEYS)
        .and_then(|archive| release::unpack_and_check(&archive, &package, &version, &super::winsvc_trust::signed_by_us));
    if let Err(why) = prepared {
        let _ = std::fs::remove_dir_all(&work);
        return Err(format!("{why}. The copy is deleted and nothing was changed."));
    }
    report.say("The copy is the release that was signed, and its programs are signed by AgentMux Corp.");
    let done = commit(channel, a, &layout, Some(&package), &readers, report);
    let _ = std::fs::remove_dir_all(&work);
    done
}

/// The version a layout is for: its version folder's name.
fn version_of(layout: &Layout) -> String {
    layout.version_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Touch the service: stop the one that is there, make or change it, give it its folders and its version, and start it. If this
/// fails after the old service was stopped, it is started again (the service it was, or the one this made is removed).
fn commit(channel: &str, a: &ApplyArgs, layout: &Layout, stage: Option<&Path>, readers: &[String], report: &mut Report) -> Result<(), String> {
    let name = winservice::service_name(channel);
    let old = win::open(&name, ServiceAccess::ALL_ACCESS).ok();
    if let Some(old) = &old {
        report.say("Stopping the service that is installed.");
        win::stop(old, WAIT_SECS)?;
    }
    // The service first: its account's SID is what the folders' access lists name.
    let (service, made) = match win::create_or_update(channel, &layout.exe, &layout.data_root, a.port) {
        Ok(done) => done,
        Err(e) => {
            if let Some(old) = &old {
                let _ = win::start(old, WAIT_SECS);
            }
            return Err(e);
        }
    };
    let port = service_port(a.port, &layout.data_root, channel);
    let done = commit_into(channel, layout, stage, readers, port, &service, report);
    if done.is_err() {
        if made {
            let _ = service.delete();
        } else {
            let _ = win::start(&service, WAIT_SECS);
        }
    }
    done
}

/// The web port the service will serve on, resolved as `cmd_run` does: the one it is given, else the one its channel's
/// settings keep, else the default (settings that do not read stop the server, which says so).
fn service_port(asked: Option<u16>, data_root: &Path, channel: &str) -> u16 {
    asked.unwrap_or_else(|| super::settings::read(&data_root.join("channels").join(channel)).map_or(super::settings::DEFAULT_PORT, |s| s.port))
}

fn commit_into(channel: &str, layout: &Layout, stage: Option<&Path>, readers: &[String], port: u16, service: &Service, report: &mut Report) -> Result<(), String> {
    win::finish_definition(service)?;
    let sid = owner_only::account_sid(&winservice::virtual_account(channel))?;
    if !readers.is_empty() {
        win::set_service_environment(&winservice::service_name(channel), &[format!("{}={}", owner_only::KEY_READERS_ENV, readers.join(","))])?;
    }
    claim_folders(layout, &sid)?;
    let version = version_of(layout);
    let previous = previous_version(layout, &version);
    if let Some(stage) = stage {
        place_version(layout, stage)?;
    }
    agentmux_common::data_paths::ensure_history_link(&layout.current, &layout.version_dir).map_err(|e| format!("cannot point {} at the new version: {e}", layout.current.display()))?;
    // Not being able to register the Event Log source costs the entries their friendly text, never the service.
    if let Err(e) = winevent::register_source() {
        report.say(&format!("Note: {e}"));
    }
    open_lan_ports(port, report);
    report.say("Starting the service.");
    let started = win::start(service, WAIT_SECS).map_err(|e| format!("{e}. The service stays installed: `agentmux service status` says how it is, and its log is in {}", layout.data_root.display()));
    // An update is watched until the new version answers, and put back on the version it was on when it does not.
    let Some(previous) = previous else { return started.map(|()| after_install_lines(channel, layout, report)) };
    let held = started.and_then(|()| watch(service, channel, layout, &version, port, report));
    match held {
        Ok(()) => {
            report.say(&format!("The service answers as {version}; it was {previous}."));
            after_install_lines(channel, layout, report);
            Ok(())
        }
        Err(why) => roll_back(service, channel, layout, &previous, &why, port, report),
    }
}

/// The two Windows Firewall rules on AgentMux's ports, which let other computers on a private network reach the service. They name
/// ports and no program (the range, and the port the service serves on with the websocket port after it), so every later version, in its new folder, is let in by the same rules and Windows never asks again. This
/// step is an administrator's already, so it adds no prompt; the rules are made only when they are not there. A failure costs the
/// LAN side and never the service: it is said, with the command that tries again.
fn open_lan_ports(port: u16, report: &mut Report) {
    use agentmux_lan_firewall::{EXIT_OK, EXIT_UNVERIFIED};
    let ports = [port, port.saturating_add(1)];
    match agentmux_lan_firewall::configure_for(&ports) {
        EXIT_OK => report.say("Windows Firewall lets other computers on your private networks reach AgentMux (rules on its ports; a new version keeps them)."),
        EXIT_UNVERIFIED => report.say("Note: the Windows Firewall rules for other computers are made, but some of the firewall's other rules could not be read, so it cannot be said that none of them blocks AgentMux. `agentmux doctor` says more."),
        code => report.say(&format!("Note: the Windows Firewall rules for other computers were not made (code {code}), so the LAN side stays off. `agentmux --configure-lan-firewall --lan-tcp-ports {},{}` tries again.", ports[0], ports[1])),
    }
}

fn after_install_lines(channel: &str, layout: &Layout, report: &mut Report) {
    for line in plan::after_install(&winservice::service_name(channel), &layout.exe, &layout.data_root) {
        report.say(&line);
    }
}

/// The version the service runs now, when this install replaces another version of it: the folder `current` leads to, unless that is
/// the version being installed.
fn previous_version(layout: &Layout, this: &str) -> Option<String> {
    let target = std::fs::read_link(&layout.current).ok()?;
    let name = target.file_name()?.to_string_lossy().into_owned();
    (name != this && layout.program_root.join(&name).is_dir()).then_some(name)
}

/// Whether the service of `version` answers: its port file names a port that answers `/health`. The file is the version's own (the
/// key and the port are written under the version's name), so an old version's answer is never taken for the new one's. `port` is
/// the one the service was made with, asked when the file cannot be read.
fn answers(channel: &str, layout: &Layout, version: &str, port: u16) -> bool {
    let key = plan::key_file(&layout.data_root, channel, version);
    port_answers(std::fs::read_to_string(plan::port_file(&key)), version, port)
}

/// `own` is the version's port file as read. The server keeps it to the person who typed the command (`publish_port`), so an
/// approving administrator with another account cannot read it: then the service's port is asked, and the version it says is
/// compared.
fn port_answers(own: std::io::Result<String>, version: &str, port: u16) -> bool {
    match own {
        Ok(text) => text.trim().parse::<u16>().ok().is_some_and(super::process::health_ok),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => super::process::health_version(port).as_deref() == Some(version),
        Err(_) => false,
    }
}

/// One look at the service while it comes up.
enum Look {
    Answers,
    Stopped,
    /// Neither yet, with a mark of its data that changes while a first start copies it.
    Waiting(u64),
}

/// Look at the service until it answers as `version`: `Err` with the reason when it stops first, shows no progress for `quiet`,
/// or has not answered after `most`. A first start may copy the earlier version's data before it listens, so the quiet time
/// runs from the last change of the mark.
fn wait_for_answer(version: &str, quiet: std::time::Duration, most: std::time::Duration, poll: std::time::Duration, mut look: impl FnMut() -> Look, sleep: impl Fn(std::time::Duration)) -> Result<(), String> {
    let (mut waited, mut still, mut last) = (std::time::Duration::ZERO, std::time::Duration::ZERO, None);
    loop {
        match look() {
            Look::Answers => return Ok(()),
            Look::Stopped => return Err(format!("the service stopped before it answered as {version}")),
            Look::Waiting(mark) => {
                if last.replace(mark).is_some_and(|before| before != mark) {
                    still = std::time::Duration::ZERO;
                }
            }
        }
        if still >= quiet {
            return Err(format!("the service did not answer as {version} within {} seconds of its last progress", quiet.as_secs()));
        }
        if waited >= most {
            return Err(format!("the service did not answer as {version} within {} seconds", most.as_secs()));
        }
        sleep(poll);
        waited += poll;
        still += poll;
    }
}

/// A mark of a version's data that changes while it is copied: from the sizes and change times of its files. 0 when there is
/// nothing to see, which leaves the quiet time running.
fn data_mark(data: &Path) -> u64 {
    let mut mark = 0u64;
    let mut folders = vec![data.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            // Asked by path: on Windows the folder's own entry for a file being written lags behind it.
            let Ok(meta) = std::fs::symlink_metadata(entry.path()).or_else(|_| entry.metadata()) else { continue };
            if meta.is_dir() {
                folders.push(entry.path());
                continue;
            }
            let changed = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
            mark = mark.wrapping_add(meta.len()).wrapping_add(changed).wrapping_add(1);
        }
    }
    mark
}

fn watch(service: &Service, channel: &str, layout: &Layout, version: &str, port: u16, report: &mut Report) -> Result<(), String> {
    report.say(&format!("Waiting for the service to answer as {version} (up to {WATCH_SECS} seconds, longer while it is still copying its data)."));
    let key = plan::key_file(&layout.data_root, channel, version);
    let look = || {
        if answers(channel, layout, version, port) {
            Look::Answers
        } else if service.query_status().is_ok_and(|s| s.current_state == windows_service::service::ServiceState::Stopped) {
            Look::Stopped
        } else {
            Look::Waiting(key.parent().map_or(0, data_mark))
        }
    };
    wait_for_answer(version, std::time::Duration::from_secs(WATCH_SECS), std::time::Duration::from_secs(WATCH_MOST_SECS), WATCH_POLL, look, std::thread::sleep)
}

/// The new version did not come up: stop it, lead `current` back to the version it was, start that and see it answer. The error
/// says why the update did not finish, and that the service is back (or, when it is not, that it is not).
fn roll_back(service: &Service, channel: &str, layout: &Layout, previous: &str, why: &str, port: u16, report: &mut Report) -> Result<(), String> {
    report.say(&format!("{why}. Putting the service back on {previous}."));
    let version = version_of(layout);
    // A service that does not stop is still the new version: nothing is started or watched as the previous one until it has stopped.
    let back = win::stop(service, WAIT_SECS)
        .map_err(|e| format!("cannot stop the new version: {e}"))
        .and_then(|()| {
            agentmux_common::data_paths::ensure_history_link(&layout.current, &layout.program_root.join(previous)).map_err(|e| format!("cannot point {} back at {previous}: {e}", layout.current.display()))
        })
        .and_then(|()| win::start(service, WAIT_SECS))
        .and_then(|()| watch(service, channel, layout, previous, port, report));
    match back {
        Ok(()) => Err(format!("the update to {version} did not finish: {why}. The service is back on {previous}.")),
        Err(e) => Err(format!("the update to {version} did not finish: {why}, and the service could not be put back on {previous}: {e}. `agentmux service status` says how it is.")),
    }
}

/// Every check that needs no service: the folders above, and a program folder or data root that is already there (it must be
/// owned by an administrator and be one nobody else can change, whichever service's account it names).
fn check_folders(layout: &Layout) -> Result<(), String> {
    for root in [&layout.program_root, &layout.data_root] {
        if let Some(parent) = root.parent() {
            claim(parent, &plan::parent_sddl(), &[], Reach::Above, false)?;
            check_above(parent)?;
        }
        if root.exists() {
            if let Some(problem) = plan::folder_problem(root, &owner_only::owner_and_sddl_of(root)?, &["S-1-5-80-*"], Reach::TheFolder) {
                return Err(problem);
            }
        }
    }
    Ok(())
}

/// Copy the package into a staging folder beside the program folder (which only administrators can write) and hash it there: it
/// must give the package's digest. `None` when this program already runs from the version folder it would install.
fn stage_copy(layout: &Layout, package: &files::Package, digest: &str) -> Result<Option<PathBuf>, String> {
    if package.root.canonicalize().ok() == layout.version_dir.canonicalize().ok() {
        return Ok(None);
    }
    let parent = layout.program_root.parent().ok_or_else(|| "cannot tell where the program folder is".to_string())?;
    let stage = parent.join(format!(".stage-{}", uuid::Uuid::new_v4().simple()));
    let copied = files::copy_package(package, &stage).and_then(|_| files::verify_copy(&stage, digest));
    if let Err(e) = copied {
        let _ = std::fs::remove_dir_all(&stage);
        return Err(e);
    }
    Ok(Some(stage))
}

/// Make the folders the service uses, each with its own access list from the moment it exists, or take over one that is
/// there only when an administrator owns it and it is fit.
fn claim_folders(layout: &Layout, service_sid: &str) -> Result<(), String> {
    claim(&layout.program_root, &plan::program_sddl(service_sid), &[], Reach::TheFolder, true)?;
    claim(&layout.data_root, &plan::data_sddl(service_sid), &[service_sid], Reach::TheFolder, true)
}

/// `own` says the folder is this service's own: a folder that is there already is given the list too. One that is not (the
/// `AgentMux` folder above, which a desktop install may also use) is only checked.
fn claim(folder: &Path, sddl: &str, allowed: &[&str], reach: Reach, own: bool) -> Result<(), String> {
    match owner_only::create_dir_with_sddl(folder, sddl) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if let Some(problem) = plan::folder_problem(folder, &owner_only::owner_and_sddl_of(folder)?, allowed, reach) {
                return Err(problem);
            }
            if own {
                owner_only::apply_sddl(folder, sddl)?;
            }
        }
        Err(e) => return Err(format!("cannot make {}: {e}", folder.display())),
    }
    match plan::folder_problem(folder, &owner_only::owner_and_sddl_of(folder)?, allowed, reach) {
        Some(problem) => Err(problem),
        None => Ok(()),
    }
}

/// No folder above `folder`, up to the root of its drive, may be one that a person who is not an administrator can change
/// or replace what is below (creating an entry beside it is not that).
fn check_above(folder: &Path) -> Result<(), String> {
    if skip_requested() {
        return Ok(());
    }
    for above in folder.ancestors().skip(1) {
        let who = plan::who_can_change(&owner_only::owner_and_sddl_of(above)?, &[], Reach::Above);
        if !who.is_empty() {
            return Err(plan::above_problem(above, &who));
        }
    }
    Ok(())
}

/// A test run of a debug build can skip the check that the programs are signed by us (and only that one). The release build does not
/// contain the code, or the name of the variable.
#[cfg(debug_assertions)]
fn signature_check_skipped() -> bool {
    std::env::var_os("AGENTMUX_TEST_SKIP_SIGNATURE_CHECK").is_some()
}

#[cfg(not(debug_assertions))]
fn signature_check_skipped() -> bool {
    false
}

/// A test run of a debug build can skip the check of the folders above (and only that one). The release build does not contain
/// the code, or the name of the variable.
#[cfg(debug_assertions)]
fn skip_requested() -> bool {
    std::env::var_os("AGENTMUX_TEST_SKIP_ABOVE_CHECK").is_some()
}

#[cfg(not(debug_assertions))]
fn skip_requested() -> bool {
    false
}

/// Move the staged package into its version folder. A version that is already there is moved aside first and removed once the new
/// one is in.
fn place_version(layout: &Layout, stage: &Path) -> Result<(), String> {
    let aside = layout.program_root.join(format!(".old-{}", uuid::Uuid::new_v4().simple()));
    let moved_aside = layout.version_dir.exists();
    if moved_aside {
        std::fs::rename(&layout.version_dir, &aside).map_err(|e| format!("cannot replace {}: {e}", layout.version_dir.display()))?;
    }
    if let Err(e) = std::fs::rename(stage, &layout.version_dir) {
        if moved_aside {
            let _ = std::fs::rename(&aside, &layout.version_dir);
        }
        return Err(format!("cannot move the copy into {}: {e}", layout.version_dir.display()));
    }
    if moved_aside {
        let _ = std::fs::remove_dir_all(&aside);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::Duration;

    #[test]
    fn the_watch_ends_when_the_new_version_answers_or_the_service_stops_or_the_time_is_up() {
        let s = Duration::from_secs;
        let looks = Cell::new(0u32);
        let ok = wait_for_answer("0.60.57", s(10), s(60), s(1), || { looks.set(looks.get() + 1); if looks.get() == 3 { Look::Answers } else { Look::Waiting(0) } }, |_| {});
        assert!(ok.is_ok() && looks.get() == 3, "it looks again until the answer comes");
        let stopped = wait_for_answer("0.60.57", s(10), s(60), s(1), || Look::Stopped, |_| {});
        assert!(stopped.unwrap_err().contains("stopped before it answered as 0.60.57"));
        let slept = Cell::new(0u32);
        let late = wait_for_answer("0.60.57", s(5), s(60), s(1), || Look::Waiting(7), |_| slept.set(slept.get() + 1));
        assert!(late.unwrap_err().contains("did not answer as 0.60.57 within 5 seconds") && slept.get() == 5);
    }

    #[test]
    fn the_watch_keeps_waiting_while_the_data_is_still_being_copied_but_not_for_ever() {
        let s = Duration::from_secs;
        let looks = Cell::new(0u64);
        let next = || { looks.set(looks.get() + 1); looks.get() };
        // Twenty seconds of copying, five of quiet allowed: the answer is still seen.
        let ok = wait_for_answer("0.60.57", s(5), s(60), s(1), || { let n = next(); if n == 20 { Look::Answers } else { Look::Waiting(n) } }, |_| {});
        assert!(ok.is_ok(), "{ok:?}");
        looks.set(0);
        let endless = wait_for_answer("0.60.57", s(5), s(30), s(1), || Look::Waiting(next()), |_| {});
        assert!(endless.unwrap_err().contains("within 30 seconds") && looks.get() == 31);
    }

    #[test]
    fn a_growing_file_changes_the_data_mark() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(data_mark(&dir.path().join("missing")), 0);
        std::fs::create_dir_all(dir.path().join("db")).unwrap();
        std::fs::write(dir.path().join("db").join("objects.db"), b"one").unwrap();
        let first = data_mark(dir.path());
        std::fs::write(dir.path().join("db").join("objects.db"), b"one and more").unwrap();
        assert_ne!(data_mark(dir.path()), first);
    }

    #[test]
    fn the_previous_version_is_the_folder_current_leads_to_unless_it_is_this_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Headless");
        for v in ["0.60.56", "0.60.57"] {
            std::fs::create_dir_all(root.join(v).join("bin")).unwrap();
        }
        let layout = Layout { program_root: root.clone(), version_dir: root.join("0.60.57"), current: root.join("current"), exe: root.join("current").join("bin").join("agentmux.exe"), data_root: dir.path().join("data") };
        assert_eq!(previous_version(&layout, "0.60.57"), None, "no link yet: a first install");
        agentmux_common::data_paths::ensure_history_link(&layout.current, &root.join("0.60.56")).unwrap();
        assert_eq!(previous_version(&layout, "0.60.57").as_deref(), Some("0.60.56"));
        assert_eq!(previous_version(&layout, "0.60.56"), None, "the same version again is not an update");
    }

    #[test]
    fn a_version_answers_only_through_its_own_port_file() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let layout = Layout { program_root: dir.path().join("p"), version_dir: dir.path().join("p").join("1"), current: dir.path().join("p").join("current"), exe: dir.path().join("e"), data_root: dir.path().join("data") };
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 256];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            }
        });
        let key = plan::key_file(&layout.data_root, "stable", "0.60.57");
        std::fs::create_dir_all(key.parent().unwrap()).unwrap();
        std::fs::write(plan::port_file(&key), port.to_string()).unwrap();
        assert!(!answers("stable", &layout, "0.60.56", 1), "another version's files say nothing of this one");
        assert!(answers("stable", &layout, "0.60.57", 1), "the port file's port, not the one given");
    }

    #[test]
    fn an_administrator_who_cannot_read_the_port_file_asks_the_services_port_for_its_version() {
        use std::io::{Read, Write};
        let service = |version: &str| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let body = format!(r#"{{"status":"ok","version":"{version}"}}"#);
            std::thread::spawn(move || {
                if let Ok((mut s, _)) = listener.accept() {
                    let mut buf = [0u8; 512];
                    let _ = s.read(&mut buf);
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes());
                }
            });
            port
        };
        let denied = || Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert!(port_answers(denied(), "0.60.57", service("0.60.57")));
        assert!(!port_answers(denied(), "0.60.57", service("0.60.56")), "the old version's answer is not the new one's");
        assert!(!port_answers(Err(std::io::ErrorKind::NotFound.into()), "0.60.57", service("0.60.57")), "no port file yet: not up yet");
    }

    /// Needs an elevated token (the take-over uses the right to take ownership), so it does nothing in a terminal that is not.
    #[test]
    fn the_firewall_is_given_the_port_the_service_will_serve_on() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(service_port(None, root.path(), "headless"), 7380);
        let channel = root.path().join("channels").join("headless");
        std::fs::create_dir_all(&channel).unwrap();
        std::fs::write(super::super::settings::settings_path(&channel), r#"{ "port": 7500 }"#).unwrap();
        assert_eq!(service_port(None, root.path(), "headless"), 7500);
        assert_eq!(service_port(Some(7600), root.path(), "headless"), 7600, "a port that is given wins");
    }

    #[test]
    fn purge_deletes_a_tree_and_never_follows_a_link_out_of_it() {
        if !owner_only::is_elevated() {
            return;
        }
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("keep.txt"), "kept").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("data");
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/b/key"), "k").unwrap();
        std::fs::write(root.join("top.txt"), "t").unwrap();
        agentmux_common::data_paths::ensure_history_link(&root.join("a/out"), outside.path()).unwrap();
        purge(&root).unwrap();
        assert!(!root.exists(), "the data root is gone");
        assert_eq!(std::fs::read_to_string(outside.path().join("keep.txt")).unwrap(), "kept", "what the link pointed to is untouched");
        assert!(owner_only::take_over(&root).is_err(), "a missing entry is an error, not a success");
    }

    /// With no service: the data that is there goes, what a program holds is named, and a second run finishes the job. Needs an
    /// elevated token, as above.
    #[test]
    fn a_purge_names_what_is_held_and_finishes_when_run_again() {
        use std::os::windows::fs::OpenOptionsExt;
        if !owner_only::is_elevated() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("data");
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a/held"), "h").unwrap();
        std::fs::write(root.join("free"), "f").unwrap();
        // No sharing at all: nobody else can delete it while this is open.
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(root.join("a/held")).unwrap();
        let mut report = Report { file: None };
        let said = purge_data(&root, &mut report).unwrap_err();
        assert!(said.contains("held") && !said.contains("free"), "{said}");
        assert!(!root.join("free").exists(), "what is not held is deleted");
        drop(held);
        purge_data(&root, &mut report).unwrap();
        assert!(!root.exists());
        purge_data(&root, &mut report).unwrap();
    }
}
