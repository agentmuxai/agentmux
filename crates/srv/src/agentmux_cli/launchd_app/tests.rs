use super::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;

const OLD: &str = "<plist><dict><key>Label</key><string>ai.agentmux.server</string>OLD</dict></plist>\n";
const NEW: &str = "<plist><dict><key>Label</key><string>ai.agentmux.server</string>NEW</dict></plist>\n";

/// A launchd that is slow to let a job go and refuses a load while the job is still there or when the file is the new one.
struct Fake {
    loaded: Cell<bool>,
    /// The pause count at which a job asked to leave is gone.
    gone_at: Cell<Option<u32>>,
    leave_after: u32,
    pauses: Cell<u32>,
    /// Loads of a file with `NEW` in it that are refused before one is taken (`u32::MAX`: never).
    new_refused: Cell<u32>,
    /// Loads of the file with `OLD` in it that are refused.
    old_refused: bool,
    /// What each load was given: the file's text, and whether a job was still loaded.
    loads: RefCell<Vec<(String, bool)>>,
    running_with: RefCell<Option<String>>,
}

impl Fake {
    fn new() -> Self {
        Fake {
            loaded: Cell::new(true),
            gone_at: Cell::new(None),
            leave_after: 3,
            pauses: Cell::new(0),
            new_refused: Cell::new(0),
            old_refused: false,
            loads: RefCell::new(Vec::new()),
            running_with: RefCell::new(Some("OLD".to_string())),
        }
    }
}

impl Launchctl for Fake {
    fn loaded(&self, _target: &str) -> bool {
        if self.gone_at.get().is_some_and(|t| self.pauses.get() >= t) {
            self.loaded.set(false);
            self.gone_at.set(None);
            *self.running_with.borrow_mut() = None;
        }
        self.loaded.get()
    }
    fn bootout(&self, _target: &str) {
        self.gone_at.set(Some(self.pauses.get().saturating_add(self.leave_after)));
    }
    fn bootstrap(&self, _domain: &str, file: &Path) -> Result<(), String> {
        let text = std::fs::read_to_string(file).unwrap();
        let still_there = self.loaded(&String::new());
        self.loads.borrow_mut().push((text.clone(), still_there));
        if still_there {
            return Err("Bootstrap failed: 5: Input/output error".to_string());
        }
        if text.contains("NEW") && self.new_refused.get() > 0 {
            self.new_refused.set(self.new_refused.get() - 1);
            return Err("Bootstrap failed: 5: Input/output error".to_string());
        }
        if text.contains("OLD") && self.old_refused {
            return Err("Bootstrap failed: 5: Input/output error".to_string());
        }
        self.loaded.set(true);
        *self.running_with.borrow_mut() = Some(if text.contains("NEW") { "NEW" } else { "OLD" }.to_string());
        Ok(())
    }
    fn pause(&self, _d: Duration) {
        self.pauses.set(self.pauses.get() + 1);
    }
}

const WAITS: Waits = Waits { gone_polls: 10, poll: Duration::from_secs(1), tries: 3, between: Duration::from_secs(5) };

fn service_file(text: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ai.agentmux.server.plist");
    std::fs::write(&file, text).unwrap();
    (dir, file)
}

fn swap(fake: &Fake, file: &Path) -> Result<(), String> {
    swap_file(fake, &WAITS, "gui/501", "ai.agentmux.server", file, NEW)
}

#[test]
fn the_new_file_is_loaded_only_after_the_old_job_has_left() {
    let (_dir, file) = service_file(OLD);
    let fake = Fake::new();
    swap(&fake, &file).unwrap();
    let loads = fake.loads.borrow();
    assert_eq!(loads.len(), 1, "one load, once the job was gone: {loads:?}");
    assert!(!loads[0].1, "the job had left when the load was asked for");
    assert!(fake.pauses.get() >= 3, "it waited for the job: {} pauses", fake.pauses.get());
    assert_eq!(fake.running_with.borrow().as_deref(), Some("NEW"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), NEW);
}

#[test]
fn a_load_the_manager_refuses_is_tried_again_and_then_takes() {
    let (_dir, file) = service_file(OLD);
    let fake = Fake::new();
    fake.new_refused.set(2);
    swap(&fake, &file).unwrap();
    assert_eq!(fake.loads.borrow().len(), 3);
    assert_eq!(fake.running_with.borrow().as_deref(), Some("NEW"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), NEW);
}

#[test]
fn a_new_file_that_will_not_load_leaves_the_old_one_back_and_running() {
    let (_dir, file) = service_file(OLD);
    let fake = Fake::new();
    fake.new_refused.set(u32::MAX);
    let err = swap(&fake, &file).unwrap_err();
    assert!(err.contains("back and loaded"), "{err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), OLD, "the file it had is back");
    assert_eq!(fake.running_with.borrow().as_deref(), Some("OLD"), "and the service runs from it");
    assert!(fake.loaded.get());
}

#[test]
fn when_neither_file_will_load_the_error_says_what_to_run_and_the_old_file_is_the_one_left() {
    let (_dir, file) = service_file(OLD);
    let mut fake = Fake::new();
    fake.new_refused.set(u32::MAX);
    fake.old_refused = true;
    let err = swap(&fake, &file).unwrap_err();
    assert!(err.contains("launchctl bootstrap \"gui/$(id -u)\""), "{err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), OLD);
}

#[test]
fn a_job_that_will_not_leave_is_left_as_it_was_and_the_file_it_had_comes_back() {
    let (_dir, file) = service_file(OLD);
    let mut fake = Fake::new();
    fake.leave_after = u32::MAX;
    let err = swap(&fake, &file).unwrap_err();
    assert!(err.contains("did not leave"), "{err}");
    assert!(fake.loads.borrow().iter().all(|(text, _)| !text.contains("NEW")), "the new file was never loaded over a job that was still there");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), OLD);
    assert!(fake.loaded.get(), "the job that was running still is");
}

#[test]
fn a_service_that_was_not_there_is_not_left_behind_by_a_change_that_failed() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ai.agentmux.server.plist");
    let fake = Fake::new();
    fake.loaded.set(false);
    fake.new_refused.set(u32::MAX);
    assert!(swap(&fake, &file).is_err());
    assert!(!file.exists());
}

#[test]
fn the_service_file_a_person_has_gets_the_app_named_once_and_still_reads_as_a_plist() {
    let plist = crate::service::render_plist(Path::new("/h/.agentmux/headless/current/bin/agentmux"), "headless", Path::new("/h/log"), "/usr/bin", Path::new("/h"), None);
    assert!(!names_app(&plist));
    let named = with_app(&plist, None);
    assert!(names_app(&named));
    assert_eq!(with_app(&named, None), named, "naming it again changes nothing");
    assert!(runs_program(&named, Path::new("/h/.agentmux/headless/current/bin/agentmux")), "without a launcher the program stays");
    assert!(named.trim_end().ends_with("</dict>\n</plist>"), "the key is inside the top dictionary: {named}");
    assert_eq!(named.matches("<key>AssociatedBundleIdentifiers</key>").count(), 1);
    assert!(named.contains("<key>ProgramArguments</key>") && named.contains("<key>KeepAlive</key>"), "what was there stays");
}

fn shipped_app_with(dir: &Path, version: &str, marker: &str) -> PathBuf {
    let app = dir.join("pkg").join(APP_NAME);
    std::fs::create_dir_all(app.join("Contents").join("MacOS")).unwrap();
    std::fs::write(app.join("Contents").join("Info.plist"), format!("<plist><dict><key>CFBundleVersion</key><string>{version}</string></dict></plist>")).unwrap();
    std::fs::write(app.join("Contents").join("MacOS").join("agentmux-headless"), marker).unwrap();
    app
}

#[test]
fn the_app_is_copied_once_and_an_upgrade_of_the_package_does_not_replace_it() {
    let dir = tempfile::tempdir().unwrap();
    let installed = dir.path().join(APP_NAME);
    let shipped = shipped_app_with(dir.path(), "1", "first");
    assert!(keep_app(&shipped, &installed).unwrap());
    let exe = installed.join("Contents").join("MacOS").join("agentmux-headless");
    assert_eq!(std::fs::read_to_string(&exe).unwrap(), "first");
    // The same version in a later package: what is installed is not touched.
    std::fs::write(&exe, "touched").unwrap();
    std::fs::write(shipped.join("Contents").join("MacOS").join("agentmux-headless"), "second build of the same version").unwrap();
    assert!(keep_app(&shipped, &installed).unwrap());
    assert_eq!(std::fs::read_to_string(&exe).unwrap(), "touched");
    // Another version of the app is put in its place.
    shipped_app_with(dir.path(), "2", "third");
    assert!(keep_app(&shipped, &installed).unwrap());
    assert_eq!(std::fs::read_to_string(&exe).unwrap(), "third");
}

#[test]
fn a_package_without_the_app_changes_nothing_and_says_whether_one_is_installed() {
    let dir = tempfile::tempdir().unwrap();
    let installed = dir.path().join(APP_NAME);
    assert!(!keep_app(&dir.path().join("pkg").join(APP_NAME), &installed).unwrap());
    std::fs::create_dir_all(&installed).unwrap();
    assert!(keep_app(&dir.path().join("pkg").join(APP_NAME), &installed).unwrap());
}

#[test]
fn naming_the_app_in_an_existing_service_installs_it_swaps_the_file_and_is_done_after_that() {
    let dir = tempfile::tempdir().unwrap();
    let plist = crate::service::render_plist(Path::new("/h/.agentmux/headless/current/bin/agentmux"), "headless", Path::new("/h/log"), "/usr/bin", Path::new("/h"), None);
    let file = dir.path().join("ai.agentmux.server.plist");
    std::fs::write(&file, &plist).unwrap();
    let shipped = shipped_app_with(dir.path(), "1", "stub");
    let installed = dir.path().join(APP_NAME);
    let fake = Fake::new();
    let said = name_app_in_service(&fake, &WAITS, 501, "ai.agentmux.server", &file, &shipped, &installed).unwrap();
    assert!(said.contains("now names"), "{said}");
    assert!(installed.is_dir());
    assert!(names_app(&std::fs::read_to_string(&file).unwrap()));
    let loads = fake.loads.borrow().len();
    let again = name_app_in_service(&fake, &WAITS, 501, "ai.agentmux.server", &file, &shipped, &installed).unwrap();
    assert!(again.contains("already"), "{again}");
    assert_eq!(fake.loads.borrow().len(), loads, "a service that names it is not touched");
}

#[test]
fn a_failed_naming_leaves_the_service_as_it_was_and_running() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ai.agentmux.server.plist");
    std::fs::write(&file, OLD).unwrap();
    let shipped = shipped_app_with(dir.path(), "1", "stub");
    let fake = Fake::new();
    fake.new_refused.set(u32::MAX);
    // `with_app` adds the key to OLD, and the fake refuses a file with `NEW` in it: make the text it is given carry it.
    std::fs::write(&file, OLD.replace("OLD", "OLD NEW")).unwrap();
    let before = std::fs::read_to_string(&file).unwrap();
    assert!(name_app_in_service(&fake, &WAITS, 501, "ai.agentmux.server", &file, &shipped, &dir.path().join(APP_NAME)).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
}

#[test]
fn the_one_shot_job_runs_what_it_is_given_once_and_escapes_it() {
    let text = render_job_plist("ai.agentmux.responsible.1", &["/a b/agentmux".to_string(), "--base".to_string(), "/x&y".to_string()], Path::new("/l/log"));
    assert!(text.contains("<string>/a b/agentmux</string><string>--base</string><string>/x&amp;y</string>"), "{text}");
    assert!(text.contains("<key>RunAtLoad</key><true/>") && !text.contains("KeepAlive"), "it runs once and is not kept alive: {text}");
}

#[test]
fn the_install_of_a_program_run_through_current_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(base.join("current").join("bin")).unwrap();
    let exe = base.join("current").join("bin").join("agentmux");
    std::fs::write(&exe, "x").unwrap();
    assert_eq!(base_of(&exe), Some(base));
}

#[test]
fn a_program_that_is_in_no_install_has_no_base() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().canonicalize().unwrap().join(".local").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("agentmux"), "x").unwrap();
    assert_eq!(base_of(&bin.join("agentmux")), None);
    // Not there at all, and not through `current`.
    assert_eq!(base_of(&dir.path().join("nowhere").join("bin").join("agentmux")), None);
}

/// The installer puts a link to the program on the PATH and the service runs that link: the link's own parents are not the
/// install, so the install is where the link leads. (On the machine this was found on, the stub app was never named in the
/// service, because the install was looked for beside the link.)
#[cfg(unix)]
#[test]
fn a_link_to_the_program_leads_to_its_install() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let base = home.join(".agentmux").join("headless");
    let bin = base.join("0.60.75").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("agentmux"), "x").unwrap();
    std::os::unix::fs::symlink(base.join("0.60.75"), base.join("current")).unwrap();
    let local = home.join(".local").join("bin");
    std::fs::create_dir_all(&local).unwrap();
    std::os::unix::fs::symlink(base.join("current").join("bin").join("agentmux"), local.join("agentmux")).unwrap();
    // A folder called `current` in the home folder is not the install the link leads into.
    std::fs::create_dir_all(home.join("current")).unwrap();
    assert_eq!(base_of(&local.join("agentmux")), Some(base.clone()));
    // Run through `current`, or from the version's own folder: the same install.
    assert_eq!(base_of(&base.join("current").join("bin").join("agentmux")), Some(base.clone()));
    assert_eq!(base_of(&bin.join("agentmux")), Some(base));
}

const LAUNCHER_PATH: &str = "/h/.agentmux/headless/AgentMux Headless.app/Contents/MacOS/agentmux-headless";

fn plist_of(program: &str) -> String {
    crate::service::render_plist(Path::new(program), "headless", Path::new("/h/log"), "/usr/bin", Path::new("/h"), None)
}

#[test]
fn the_service_runs_the_launcher_of_the_app_and_keeps_every_other_argument() {
    let plist = plist_of("/h/.local/bin/agentmux");
    let launcher = Path::new(LAUNCHER_PATH);
    assert!(!runs_program(&plist, launcher));
    let named = with_app(&plist, Some(launcher));
    assert!(runs_program(&named, launcher) && names_app(&named));
    assert!(!named.contains("/h/.local/bin/agentmux"), "the old program is gone: {named}");
    // What the program is given is what it was given.
    assert!(named.contains("<string>--channel</string>\n\t\t<string>headless</string>\n\t\t<string>run</string>"), "{named}");
    assert_eq!(with_app(&named, Some(launcher)), named, "again changes nothing");
    assert_eq!(named.matches("<key>AssociatedBundleIdentifiers</key>").count(), 1);
    // A file that already names the app but runs the bare program (an install of the version before) gets only the program.
    let only_named = with_app(&plist, None);
    let moved = with_app(&only_named, Some(launcher));
    assert_eq!(moved, named);
    assert_eq!(moved.matches("<key>AssociatedBundleIdentifiers</key>").count(), 1);
}

#[test]
fn the_launcher_path_is_written_the_way_a_plist_spells_it() {
    let launcher = Path::new("/Users/a&b/.agentmux/headless/AgentMux Headless.app/Contents/MacOS/agentmux-headless");
    let named = with_app(&plist_of("/x/agentmux"), Some(launcher));
    assert!(named.contains("<string>/Users/a&amp;b/.agentmux/headless/AgentMux Headless.app/Contents/MacOS/agentmux-headless</string>"), "{named}");
    assert!(runs_program(&named, launcher));
}

#[test]
fn a_file_without_a_program_is_not_given_one() {
    assert_eq!(with_app(OLD, Some(Path::new(LAUNCHER_PATH))), with_app(OLD, None));
}

fn app_of_version(dir: &Path, version: &str, with_exe: bool) -> PathBuf {
    let app = dir.join(APP_NAME);
    std::fs::create_dir_all(app.join("Contents").join("MacOS")).unwrap();
    std::fs::write(app.join("Contents").join("Info.plist"), format!("<plist><dict><key>CFBundleVersion</key><string>{version}</string></dict></plist>")).unwrap();
    if with_exe {
        std::fs::write(launcher_of(&app), "x").unwrap();
    }
    app
}

/// An app of the versions before the launcher has an executable that returns at once: a service file that ran it would be a
/// service that is down.
#[test]
fn only_an_app_with_the_launcher_is_one_the_service_runs() {
    let dir = tempfile::tempdir().unwrap();
    let old = tempfile::tempdir().unwrap();
    let bare = tempfile::tempdir().unwrap();
    assert_eq!(launcher_in(&app_of_version(dir.path(), &LAUNCHER_FROM.to_string(), true)), Some(launcher_of(&dir.path().join(APP_NAME))));
    assert_eq!(launcher_in(&app_of_version(dir.path(), &(LAUNCHER_FROM + 1).to_string(), true)), Some(launcher_of(&dir.path().join(APP_NAME))));
    assert_eq!(launcher_in(&app_of_version(old.path(), &(LAUNCHER_FROM - 1).to_string(), true)), None, "an older app");
    assert_eq!(launcher_in(&app_of_version(bare.path(), &LAUNCHER_FROM.to_string(), false)), None, "no executable");
    assert_eq!(launcher_in(&bare.path().join("nowhere")), None);
}

#[test]
fn an_app_that_has_the_launcher_is_what_the_service_is_changed_to_run_and_that_is_done_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ai.agentmux.server.plist");
    let before = plist_of("/h/.local/bin/agentmux");
    std::fs::write(&file, &before).unwrap();
    let shipped = shipped_app_with(dir.path(), &LAUNCHER_FROM.to_string(), "launcher");
    let installed = dir.path().join(APP_NAME);
    let fake = Fake::new();
    let said = name_app_in_service(&fake, &WAITS, 501, "ai.agentmux.server", &file, &shipped, &installed).unwrap();
    assert!(said.contains("runs it"), "{said}");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(runs_program(&text, &launcher_of(&installed)) && names_app(&text));
    let loads = fake.loads.borrow().len();
    assert!(name_app_in_service(&fake, &WAITS, 501, "ai.agentmux.server", &file, &shipped, &installed).unwrap().contains("already"));
    assert_eq!(fake.loads.borrow().len(), loads, "a service that runs it is not touched");
    // An app that only names itself leaves the program as it was.
    let other = dir.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let file = other.join("ai.agentmux.server.plist");
    std::fs::write(&file, &before).unwrap();
    let shipped = shipped_app_with(&other, &(LAUNCHER_FROM - 1).to_string(), "stub");
    name_app_in_service(&Fake::new(), &WAITS, 501, "ai.agentmux.server", &file, &shipped, &other.join(APP_NAME)).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(names_app(&text) && runs_program(&text, Path::new("/h/.local/bin/agentmux")));
}

/// The doctor asks whether the service's file names this command's own program: it does when the file runs the launcher of
/// the install this command is in.
#[cfg(unix)]
#[test]
fn a_service_that_runs_the_launcher_names_the_program_of_its_install() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let base = home.join(".agentmux").join("headless");
    let bin = base.join("0.60.77").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("agentmux"), "x").unwrap();
    std::os::unix::fs::symlink(base.join("0.60.77"), base.join("current")).unwrap();
    let exe = base.join("current").join("bin").join("agentmux");
    let launcher = launcher_of(&installed_app(&base));
    let text = with_app(&plist_of("/elsewhere/agentmux"), Some(&launcher));
    assert!(crate::service::file_names_exe(&text, &exe));
    assert!(!crate::service::file_names_exe(&plist_of("/elsewhere/agentmux"), &exe));
}
