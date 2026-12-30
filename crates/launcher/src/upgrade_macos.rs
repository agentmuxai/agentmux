// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The macOS side of "Upgrade & restart"
//! (`docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md` §4.2, phase
//! 3c), for `upgrade_restart`: checking the `.dmg` srv downloaded and verified,
//! asking the user with a native dialog (`osascript`), and the script that
//! replaces `AgentMux.app` once this launcher has exited.
//!
//! The app can't replace itself while it runs (its own launcher is inside
//! it), so the swap is a small `/bin/sh` script started detached just before
//! the launcher exits ([`apply_command`]). It works on a private copy of the
//! `.dmg`, checks it again against the release's SHA-256, mounts it read-only,
//! checks the new app's code signature (and, when this app passes Gatekeeper,
//! that the new one does too, from the same team), copies it into a private
//! folder it creates beside the running one (a folder only this user, root or
//! `admin` can change, all the way up) and swaps the two, holding a
//! lock on the app so two launchers (two channels can run one `.app`) never
//! swap it at once. This version goes to the Trash, so it can still be put
//! back. Whatever fails, the script opens an AgentMux again: the
//! new one, or this one, still in place.
//!
//! The pure parts (paths, checks, the dialog's answer, the script's
//! arguments) build and are tested on every platform; only showing the
//! dialog is macOS-only.

use std::path::{Path, PathBuf};

/// The release file a macOS install upgrades with, as
/// `.github/workflows/build-macos.yml` names it (srv's `update::install`).
pub fn dmg_name(version: &str) -> String {
    format!("AgentMux_{version}_arm64.dmg")
}

/// The `.app` this launcher (in `AgentMux.app/Contents/MacOS/`) belongs to,
/// by the bundle layout (`runtime_mode::app_bundle_of`).
pub fn app_of(path: &Path) -> Option<PathBuf> {
    agentmux_common::runtime_mode::app_bundle_of(path)
}

/// Why `app` can't be replaced where it is, or `None` when it can: macOS runs
/// a quarantined app from a read-only copy (App Translocation), an app opened
/// straight from its mounted `.dmg` is on a read-only volume, the folder
/// that holds it must be one this user can write, and so must the app itself:
/// moving a folder to another parent (the Trash) takes write access to it.
pub fn not_replaceable(app: &Path) -> Option<String> {
    if app.to_string_lossy().contains("/AppTranslocation/") {
        return Some(format!(
            "macOS runs this AgentMux from a temporary read-only copy (App Translocation); move {} to Applications and open it from there",
            app.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        ));
    }
    let Some(parent) = app.parent() else {
        return Some(format!("{} has no folder", app.display()));
    };
    if let Some(who) = agentmux_common::runtime_mode::folder_others_can_change(parent) {
        return Some(format!("{who}, so AgentMux isn't replaced there; move it to Applications to upgrade it in place"));
    }
    if !can_write_in(parent) {
        return Some(format!(
            "{} can't be written (a mounted .dmg, or a folder this user can't change); move AgentMux to Applications to upgrade it in place",
            parent.display()
        ));
    }
    if app.is_dir() && !can_write_in(app) {
        return Some(format!(
            "{} was installed by another account, so this user can't move it; upgrade it from that account, or replace it in Applications with the new version's .dmg",
            app.display()
        ));
    }
    None
}

/// Whether this user can create and remove entries in `dir`, asked without
/// writing anything there (`access(2)`, which also says no on a read-only
/// volume): a probe file at a predictable name could follow a link someone
/// else planted.
#[cfg(unix)]
fn can_write_in(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(dir.as_os_str().as_bytes())
        // SAFETY: `c` is a NUL-terminated path; `access` only reads it.
        .is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) } == 0)
}

#[cfg(not(unix))]
fn can_write_in(_dir: &Path) -> bool {
    true
}

/// What a confirmed macOS upgrade needs: the verified `.dmg`, its digest, the
/// app it replaces, the data channel to keep, and where the script logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacUpgrade {
    pub dmg: PathBuf,
    pub sha256: String,
    pub version: String,
    pub app: PathBuf,
    pub channel: String,
    /// Where a failed swap leaves its record for the next start.
    pub record_dir: PathBuf,
}

impl MacUpgrade {
    /// `updates/<v>/apply.log` beside the `.dmg`: what the script did.
    pub fn log(&self) -> PathBuf {
        self.dmg.with_file_name("apply.log")
    }
}

/// Check what srv names for a macOS upgrade to `version`: that version's
/// `.dmg`, in this version's own `updates/<v>/`, whole by the release's
/// `sha256`, and an app here that can be replaced. `own_dir` is the
/// launcher's folder (`AgentMux.app/Contents/MacOS`), `channel_dir` this
/// channel's data folder, whose name is the channel the new version keeps.
pub fn check_dmg(
    dmg: &Path,
    sha256: &str,
    version: &str,
    own_dir: &Path,
    data_dir: &Path,
    channel_dir: &Path,
) -> Result<MacUpgrade, String> {
    let named_right = dmg.file_name().is_some_and(|n| n == dmg_name(version).as_str());
    let in_updates = dmg.parent() == Some(data_dir.join("updates").join(version).as_path());
    if !dmg.is_absolute() || !named_right || !in_updates || !dmg.is_file() {
        return Err(format!("{} isn't the AgentMux {version} disk image AgentMux downloaded", dmg.display()));
    }
    let app = app_of(own_dir).ok_or("this AgentMux isn't running from an .app")?;
    if let Some(why) = not_replaceable(&app) {
        return Err(why);
    }
    // Before asking: a file changed since srv checked it fails here. The
    // check that binds is the script's, on its own private copy.
    if !crate::upgrade_restart::is_sha256_hex(sha256) || crate::upgrade_restart::file_sha256(dmg).as_deref() != Some(sha256) {
        return Err(format!("{} isn't the AgentMux {version} release; download it again", dmg.display()));
    }
    let channel = channel_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let record_dir = agentmux_common::desktop_upgrade::record_dir(channel_dir);
    Ok(MacUpgrade { dmg: dmg.to_path_buf(), sha256: sha256.to_string(), version: version.to_string(), app, channel, record_dir })
}

/// The dialog's question.
pub fn question(up: &MacUpgrade, stopping_paragraph: &str) -> String {
    format!(
        "Restart AgentMux to upgrade to {v}?\n\n\
         Every window closes and every agent stops, then AgentMux {v} replaces\n{}\nand opens. \
         This version goes to the Trash.\n\n\
         Your tabs come back and agents resume their conversations. macOS may ask again for \
         permissions it gave this version.{stopping_paragraph}",
        up.app.display(),
        v = up.version
    )
}

/// The label of the dialog's Yes.
const YES: &str = "Upgrade & restart";

/// Whether `osascript`'s output for the dialog is an explicit Yes: the button,
/// and not given up (the dialog closes itself, as No, when its time is up).
pub fn said_yes(stdout: &str) -> bool {
    stdout.contains(&format!("button returned:{YES}")) && !stdout.contains("gave up:true")
}

/// The dialog's open `osascript`, 0 when none.
#[cfg(target_os = "macos")]
static DIALOG_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Ask with a native dialog, which no page or agent tool in AgentMux can
/// click. "Not now" is the default button. The text goes to `osascript` as
/// arguments, never into the script, so nothing in it is parsed. It closes
/// itself after `upgrade_restart::ANSWER_WITHIN`.
#[cfg(target_os = "macos")]
pub fn confirm(title: &str, body: &str) -> bool {
    use std::sync::atomic::Ordering;
    let within = crate::upgrade_restart::ANSWER_WITHIN.as_secs();
    let script = format!(
        "on run argv\n\
         display dialog (item 1 of argv) with title (item 2 of argv) buttons {{\"Not now\", \"{YES}\"}} \
         default button \"Not now\" cancel button \"Not now\" with icon note giving up after {within}\n\
         end run"
    );
    let child = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .arg(body)
        .arg(title)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    let child = match child {
        Ok(c) => c,
        Err(e) => {
            crate::log(&format!("upgrade: couldn't open osascript to ask: {e}"));
            return false;
        }
    };
    let pid = child.id();
    DIALOG_PID.store(pid, Ordering::SeqCst);
    let answer = child.wait_with_output();
    let _ = DIALOG_PID.compare_exchange(pid, 0, Ordering::SeqCst, Ordering::SeqCst);
    answer.is_ok_and(|out| out.status.success() && said_yes(&String::from_utf8_lossy(&out.stdout)))
}

/// Close the open dialog (as "Not now").
#[cfg(target_os = "macos")]
pub fn dismiss() {
    let pid = DIALOG_PID.swap(0, std::sync::atomic::Ordering::SeqCst);
    if pid != 0 {
        // SAFETY: signals the dialog this launcher started and still waits on.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    }
}

/// The swap, run by `/bin/sh` once this launcher (`$1`) has exited. Every
/// path is an argument, never part of the script, so nothing in one is
/// parsed. Arguments: launcher pid, `.dmg`, SHA-256, version, the app to
/// replace, the channel to record beside it (may be empty), the log, the file
/// to leave when the upgrade failed ([`crate::updating_window::failed_marker`]),
/// the folder of the record that says why to the next start
/// (`agentmux_common::desktop_upgrade`), and this version.
const APPLY_SCRIPT: &str = r#"
pid="$1"; dmg="$2"; sha="$3"; ver="$4"; app="$5"; channel="$6"; log="$7"; marker="$8"
failure_dir="$9"; from="${10}"
exec >>"$log" 2>&1
say() { echo "$(/bin/date -u +%Y-%m-%dT%H:%M:%SZ) $*"; }
work=""; mnt=""; staging=""
cleanup() {
  [ -n "$mnt" ] && { /usr/bin/hdiutil detach -quiet "$mnt" || /usr/bin/hdiutil detach -quiet -force "$mnt"; }
  [ -n "$staging" ] && /bin/rm -rf "$staging"
  [ -n "$work" ] && /bin/rm -rf "$work"
  [ -n "$locked" ] && /bin/rm -rf "$lock"
}
# The "Updating to <version>" window (updating_window) says the update failed when this file is there. The
# folder is the window's own: with no window it isn't there and touch fails quietly (an external command, so a
# failed redirect can't end this shell, as one on a special builtin would).
mark_failed() { [ -n "$marker" ] && /usr/bin/touch "$marker" 2>/dev/null; return 0; }
# Why, for the version panel of the AgentMux that opens again. Plain characters on one line, so that the JSON is whole.
record_failure() {
  why=$(printf '%s' "$*" | LC_ALL=C /usr/bin/tr -cd '\40-\176' | /usr/bin/cut -c1-400 | /usr/bin/sed 's/[\\"]/\\&/g')
  tmp="$failure_dir/result.tmp"
  /bin/mkdir -p "$failure_dir" && printf '{"outcome":"failed","from":"%s","to":"%s","finished_unix":%s,"reason":"%s","starting":"old"}\n' \
    "$from" "$ver" "$(/bin/date +%s)" "$why" 2>/dev/null > "$tmp" && /bin/mv "$tmp" "$failure_dir/result.json" || say "couldn't leave the reason for the next start"
}
# A process that runs from this app, by the path it was started with: the launcher, server and windows of an AgentMux on another
# channel. Not the programs agents run (tools, MCP server, shell wrapper): one left behind by a background command is no other
# AgentMux, and every AgentMux that runs has its launcher.
runs_from_app() { /bin/ps -axww -o pid= -o args= | APP="$app/" /usr/bin/awk '
  { pid = $1; sub(/^ *[0-9]+ +/, "") }
  index($0, ENVIRON["APP"]) == 1 {
    rest = substr($0, length(ENVIRON["APP"]) + 1)
    if (index(rest, "Contents/MacOS/tools/") == 1 || index(rest, "Contents/Helpers/AgentMux MCP.app/") == 1 || index(rest, "Contents/Helpers/AgentMux Shell Wrapper.app/") == 1) next
    print pid; exit
  }'; }
again=""
fail() { say "failed: $*; opening the AgentMux that is in place"; record_failure "$*"; mark_failed; cleanup; /usr/bin/open $again "$app"; exit 1; }
team_of() { /usr/bin/codesign -dv "$1" 2>&1 | /usr/bin/sed -n 's/^TeamIdentifier=//p'; }
parent=$(/usr/bin/dirname "$app"); base=$(/usr/bin/basename "$app")
lock="$parent/.$base.upgrade-lock"; locked=""
say "upgrade to $ver: waiting for the launcher ($pid) to exit"
i=0
while /bin/kill -0 "$pid" 2>/dev/null; do
  i=$((i+1)); [ "$i" -gt 600 ] && { say "the launcher is still running after 60 s; nothing changed"; record_failure "AgentMux did not quit in time"; mark_failed; /usr/bin/open "$app"; exit 1; }
  /bin/sleep 0.1
done
# One swap of this app at a time: two launchers on different channels can
# run the same .app. A lock left by a script that is gone is taken over.
if ! /bin/mkdir "$lock" 2>/dev/null; then
  other=$(/bin/cat "$lock/pid" 2>/dev/null)
  if [ -n "$other" ] && /bin/kill -0 "$other" 2>/dev/null; then
    # That swap opens the app when it is done.
    say "another upgrade of $app is running ($other); nothing changed"; exit 1
  fi
  /bin/rm -rf "$lock"; /bin/mkdir "$lock" 2>/dev/null || { say "couldn't take the upgrade lock; nothing changed"; record_failure "couldn't write beside the app"; mark_failed; /usr/bin/open "$app"; exit 1; }
fi
locked=1; echo "$$" > "$lock/pid"
work=$(/usr/bin/mktemp -d "${TMPDIR:-/tmp}/agentmux-upgrade.XXXXXX") || fail "no temporary folder"
/bin/cp "$dmg" "$work/u.dmg" || fail "couldn't copy the disk image"
got=$(/usr/bin/shasum -a 256 "$work/u.dmg" | /usr/bin/awk '{print $1}')
[ "$got" = "$sha" ] || fail "the disk image isn't the release (sha256 $got)"
mnt="$work/mnt"; /bin/mkdir "$mnt" || fail "no mount point"
/usr/bin/hdiutil attach -quiet -nobrowse -noautoopen -readonly -mountpoint "$mnt" "$work/u.dmg" || { mnt=""; fail "couldn't mount the disk image"; }
new="$mnt/AgentMux.app"
[ -d "$new" ] || new=$(/bin/ls -d "$mnt"/*.app 2>/dev/null | /usr/bin/head -n 1)
[ -n "$new" ] && [ -d "$new" ] || fail "no app in the disk image"
got_ver=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$new/Contents/Info.plist" 2>/dev/null)
[ "$got_ver" = "$ver" ] || fail "the disk image holds version '$got_ver', not $ver"
/usr/bin/codesign --verify --deep --strict "$new" || fail "the new app's code signature doesn't verify"
old_team=$(team_of "$app")
if [ -n "$old_team" ] && [ "$old_team" != "not set" ]; then
  [ "$(team_of "$new")" = "$old_team" ] || fail "the new app isn't signed by this app's team ($old_team)"
fi
if /usr/sbin/spctl -a -t exec "$app" 2>/dev/null; then
  /usr/sbin/spctl -a -t exec "$new" || fail "Gatekeeper doesn't accept the new app"
fi
# A folder of our own beside the app (created new, unpredictable name), so
# nothing another account placed there is followed or overwritten.
staging=$(/usr/bin/mktemp -d "$parent/.$base.upgrading.XXXXXX") || fail "couldn't make a folder beside the app"
/usr/bin/ditto "$new" "$staging/$base" || fail "couldn't copy the new app beside this one"
/usr/bin/codesign --verify --deep --strict "$staging/$base" || fail "the copied app's code signature doesn't verify"
/usr/bin/hdiutil detach -quiet "$mnt" || /usr/bin/hdiutil detach -quiet -force "$mnt"; mnt=""
# The other AgentMux would get this version's files under it. What this channel left may take a moment to end.
i=0
while other=$(runs_from_app) && [ -n "$other" ]; do
  i=$((i+1))
  # `open` alone would only bring the one that runs to the front.
  [ "$i" -gt 50 ] && { again="-n"; fail "another AgentMux still runs from this app (process $other). Quit it, then try again"; }
  /bin/sleep 0.1
done
old_ver=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$app/Contents/Info.plist" 2>/dev/null)
trash="$HOME/.Trash/${base%.app} $old_ver $(/bin/date +%Y%m%d-%H%M%S).app"
/bin/mv "$app" "$trash" || fail "couldn't move this version to the Trash"
if ! /bin/mv "$staging/$base" "$app"; then
  /bin/mv "$trash" "$app"
  fail "couldn't put the new app in place; this version is back"
fi
if [ -n "$channel" ]; then
  # Written to a new file of our own, then renamed over the record: a rename
  # replaces whatever is at that name and never follows it.
  record="$parent/.$base.agentmux-channel"
  tmp=$(/usr/bin/mktemp "$parent/.$base.agentmux-channel.XXXXXX") &&
    printf '%s\n' "$channel" > "$tmp" && /bin/mv "$tmp" "$record" || { [ -n "$tmp" ] && /bin/rm -f "$tmp"; say "couldn't record the channel beside the app"; }
fi
cleanup
say "replaced $app with $ver; this version is in the Trash as $trash"
/usr/bin/open "$app" || say "couldn't open the new app"
"#;

/// The detached `/bin/sh` that swaps the app once launcher `launcher_pid` is
/// gone. `upgrade_restart::relaunch` adds the environment and process group.
pub fn apply_command(up: &MacUpgrade, launcher_pid: u32) -> std::process::Command {
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(APPLY_SCRIPT)
        .arg("agentmux-upgrade")
        .arg(launcher_pid.to_string())
        .arg(&up.dmg)
        .arg(&up.sha256)
        .arg(&up.version)
        .arg(&up.app)
        .arg(&up.channel)
        .arg(up.log())
        .arg(crate::updating_window::failed_marker(&crate::updating_window::dir()))
        .arg(&up.record_dir)
        .arg(env!("CARGO_PKG_VERSION"));
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_the_launcher_is_in_is_the_one_replaced() {
        let srv = Path::new("/Applications/AgentMux.app/Contents/Helpers/AgentMux Server.app/Contents/MacOS/srv");
        assert_eq!(app_of(srv).as_deref(), Some(Path::new("/Applications/AgentMux.app")));
        let launcher = Path::new("/Users/u/Apps/AgentMux 2.app/Contents/MacOS");
        assert_eq!(app_of(launcher).as_deref(), Some(Path::new("/Users/u/Apps/AgentMux 2.app")));
        // Never a folder around the install that only ends in .app.
        let archived = Path::new("/Users/u/Old.app/AgentMux.app/Contents/MacOS");
        assert_eq!(app_of(archived).as_deref(), Some(Path::new("/Users/u/Old.app/AgentMux.app")));
        assert_eq!(app_of(Path::new("/opt/agentmux/bin")), None);
    }

    #[test]
    fn a_translocated_or_unwritable_app_is_not_replaced() {
        let translocated = Path::new("/private/var/folders/x/T/AppTranslocation/ABC/d/AgentMux.app");
        assert!(not_replaceable(translocated).unwrap().contains("App Translocation"));
        // The folder checks are Unix's (the module only runs on macOS).
        #[cfg(unix)]
        {
            let missing = not_replaceable(Path::new("/no/such/folder/AgentMux.app")).unwrap();
            assert!(missing.contains("can't be read") || missing.contains("can't be written"), "{missing}");
        }
        let dir = tempfile::tempdir().unwrap();
        only_ours_to_change(dir.path());
        assert_eq!(not_replaceable(&dir.path().join("AgentMux.app")), None);
    }

    #[cfg(unix)]
    #[test]
    fn an_app_in_a_folder_every_account_can_write_is_not_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o1777)).unwrap();
        assert!(not_replaceable(&dir.path().join("AgentMux.app")).unwrap().contains("every account"));
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(not_replaceable(&dir.path().join("AgentMux.app")), None);
    }

    /// Moving a folder to another parent (the old app to the Trash) takes write access to the folder itself, which an
    /// administrator who didn't install it lacks: said before anything is downloaded or stopped.
    #[cfg(unix)]
    #[test]
    fn an_app_this_user_cannot_move_is_not_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let app = dir.path().join("AgentMux.app");
        std::fs::create_dir(&app).unwrap();
        assert_eq!(not_replaceable(&app), None);
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o555)).unwrap();
        let why = not_replaceable(&app);
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: geteuid has no preconditions. Root may write whatever the mode says.
        if unsafe { libc::geteuid() } != 0 {
            assert!(why.as_deref().is_some_and(|w| w.contains("another account")), "{why:?}");
        }
    }

    /// A folder that only its owner can change, whatever umask the tests run with.
    fn only_ours_to_change(_dir: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn layout(root: &Path, version: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let own_dir = root.join("Apps/AgentMux.app/Contents/MacOS");
        std::fs::create_dir_all(&own_dir).unwrap();
        only_ours_to_change(root);
        only_ours_to_change(&root.join("Apps"));
        let channel_dir = root.join("channels/stable");
        let data_dir = channel_dir.join("versions/0.59.35");
        let updates = data_dir.join("updates").join(version);
        std::fs::create_dir_all(&updates).unwrap();
        let dmg = updates.join(dmg_name(version));
        std::fs::write(&dmg, b"dmg").unwrap();
        (own_dir, data_dir, channel_dir, dmg)
    }

    #[test]
    fn only_the_downloaded_release_dmg_is_accepted() {
        let root = tempfile::tempdir().unwrap();
        let (own_dir, data_dir, channel_dir, dmg) = layout(root.path(), "0.59.36");
        let sha = crate::upgrade_restart::file_sha256(&dmg).unwrap();
        let up = check_dmg(&dmg, &sha, "0.59.36", &own_dir, &data_dir, &channel_dir).unwrap();
        assert_eq!(up.app, root.path().join("Apps/AgentMux.app"));
        assert_eq!(up.channel, "stable");
        assert_eq!(up.log(), dmg.with_file_name("apply.log"));

        // Another version's name, a wrong digest, or a file outside updates/<v>/.
        assert!(check_dmg(&dmg, &sha, "0.59.37", &own_dir, &data_dir, &channel_dir).is_err());
        assert!(check_dmg(&dmg, &"0".repeat(64), "0.59.36", &own_dir, &data_dir, &channel_dir).is_err());
        let elsewhere = root.path().join(dmg_name("0.59.36"));
        std::fs::write(&elsewhere, b"dmg").unwrap();
        assert!(check_dmg(&elsewhere, &sha, "0.59.36", &own_dir, &data_dir, &channel_dir).is_err());
        // Not running from an .app.
        assert!(check_dmg(&dmg, &sha, "0.59.36", root.path(), &data_dir, &channel_dir).is_err());
    }

    #[test]
    fn only_an_explicit_yes_in_time_counts() {
        assert!(said_yes("button returned:Upgrade & restart, gave up:false\n"));
        assert!(!said_yes("button returned:, gave up:true\n"));
        assert!(!said_yes("button returned:Not now, gave up:false\n"));
        assert!(!said_yes(""));
    }

    #[test]
    fn the_script_gets_every_path_as_an_argument() {
        let up = MacUpgrade {
            dmg: PathBuf::from("/Users/u/.agentmux/channels/stable/versions/0.59.35/updates/0.59.36/AgentMux_0.59.36_arm64.dmg"),
            sha256: "a".repeat(64),
            version: "0.59.36".into(),
            app: PathBuf::from("/Users/u/My Apps/AgentMux.app"),
            channel: "stable".into(),
            record_dir: PathBuf::from("/Users/u/.agentmux/channels/stable/upgrade"),
        };
        let cmd = apply_command(&up, 4242);
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(cmd.get_program(), "/bin/sh");
        assert_eq!(args[0], "-c");
        assert!(!args[1].contains("My Apps"), "no path is inside the script");
        // The record the script writes is the one the next version reads.
        let record = agentmux_common::runtime_mode::mac_app_channel_file(&up.app);
        assert_eq!(record, Path::new("/Users/u/My Apps/.AgentMux.app.agentmux-channel"));
        assert!(args[1].contains(r#"record="$parent/.$base.agentmux-channel""#));
        assert!(args[1].contains("mkdir \"$lock\""), "the swap holds a lock on the app");
        // Every way the swap fails leaves the marker the "Updating" window reads, before the old app is opened.
        assert!(args[1].contains("mark_failed; cleanup; /usr/bin/open"), "fail() marks the failure");
        assert_eq!(args[1].matches("mark_failed;").count(), 3, "fail(), the launcher that never exited, the lock");
        assert_eq!(
            &args[2..],
            &[
                "agentmux-upgrade",
                "4242",
                &up.dmg.display().to_string(),
                &up.sha256,
                "0.59.36",
                "/Users/u/My Apps/AgentMux.app",
                "stable",
                &up.log().display().to_string(),
                &crate::updating_window::failed_marker(&crate::updating_window::dir()).display().to_string(),
                "/Users/u/.agentmux/channels/stable/upgrade",
                env!("CARGO_PKG_VERSION"),
            ]
        );
    }

    /// Run the real script against a disk image that isn't there: it fails at its first step, which must leave the
    /// marker the "Updating to <version>" window reads, and end with status 1 whether or not the window's folder
    /// exists (no window: the marker can't be written, which must not end the script early or differently).
    #[cfg(target_os = "macos")]
    #[test]
    fn a_failed_swap_leaves_the_marker_for_the_updating_window() {
        let root = tempfile::tempdir().unwrap();
        // A launcher pid that is already gone, so the script goes straight on.
        let mut gone = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = gone.id();
        gone.wait().unwrap();
        let apps = root.path().join("Apps");
        std::fs::create_dir(&apps).unwrap();
        let run = |marker: &Path| {
            let log = root.path().join("apply.log");
            let st = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(APPLY_SCRIPT)
                .arg("agentmux-upgrade")
                .arg(pid.to_string())
                .arg(root.path().join("missing.dmg"))
                .arg("0".repeat(64))
                .arg("0.60.36")
                // Not an app, so the script's `open` of it opens nothing.
                .arg(apps.join("NoSuchAgentMux.app"))
                .arg("stable")
                .arg(&log)
                .arg(marker)
                .env("TMPDIR", root.path())
                .status()
                .unwrap();
            (st.code(), std::fs::read_to_string(&log).unwrap_or_default())
        };
        let window_dir = root.path().join("agentmux-updating-1");
        std::fs::create_dir(&window_dir).unwrap();
        let marker = crate::updating_window::failed_marker(&window_dir);
        let (code, log) = run(&marker);
        assert_eq!(code, Some(1), "{log}");
        assert!(log.contains("failed: couldn't copy the disk image"), "{log}");
        assert!(marker.exists(), "the window is told the update failed");
        // No window folder: the failure is the same, nothing else breaks.
        let (code, log) = run(&root.path().join("no-such-folder/failed"));
        assert_eq!(code, Some(1), "{log}");
        assert!(log.contains("failed: couldn't copy the disk image"), "{log}");
    }

    #[cfg(unix)]
    #[test]
    fn the_script_parses() {
        let out = std::process::Command::new("/bin/sh").arg("-n").arg("-c").arg(APPLY_SCRIPT).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    /// The swap script with stand-ins for the programs only a Mac has, so that it runs wherever the tests do. An "app" here is
    /// a folder whose `Contents/version` says its version.
    #[cfg(unix)]
    struct Swap {
        root: tempfile::TempDir,
        script: String,
        app: PathBuf,
        log: PathBuf,
        channel_dir: PathBuf,
    }

    #[cfg(unix)]
    impl Swap {
        fn new() -> Swap {
            use std::os::unix::fs::PermissionsExt;
            let root = tempfile::tempdir().unwrap();
            let bin = root.path().join("bin");
            std::fs::create_dir_all(root.path().join("home/.Trash")).unwrap();
            std::fs::create_dir(&bin).unwrap();
            let stand_ins = [
                // Mounting puts the new app in the mount point (the argument after -mountpoint).
                ("hdiutil", "[ \"$1\" = attach ] || exit 0\nwhile [ \"$1\" != -mountpoint ]; do shift; done\nmkdir -p \"$2/AgentMux.app/Contents/MacOS\"\necho 0.60.103 > \"$2/AgentMux.app/Contents/version\"\n"),
                ("PlistBuddy", "for p; do :; done\ncat \"$(dirname \"$p\")/version\"\n"),
                ("codesign", "exit 0\n"),
                ("spctl", "exit 0\n"),
                ("ditto", "cp -R \"$1\" \"$2\"\n"),
                ("open", "exit 0\n"),
                ("shasum", "echo \"release  $3\"\n"),
            ];
            let mut script = APPLY_SCRIPT.to_string();
            for (name, body) in stand_ins {
                let path = bin.join(name);
                std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
                for real in ["/usr/bin/", "/usr/sbin/", "/usr/libexec/"] {
                    script = script.replace(&format!("{real}{name} "), &format!("{} ", path.display()));
                }
            }
            let app = root.path().join("Apps/AgentMux.app");
            std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
            std::fs::write(app.join("Contents/version"), "0.60.102\n").unwrap();
            let channel_dir = root.path().join("channels/stable");
            let updates = channel_dir.join("versions/0.60.102/data/updates/0.60.103");
            std::fs::create_dir_all(&updates).unwrap();
            std::fs::write(updates.join(dmg_name("0.60.103")), "dmg").unwrap();
            let log = updates.join("apply.log");
            Swap { root, script, app, log, channel_dir }
        }

        /// Runs the swap after a launcher that is gone, for a release with the digest `sha`.
        fn run(&self, sha: &str) -> String {
            let mut gone = std::process::Command::new("true").spawn().unwrap();
            let pid = gone.id();
            gone.wait().unwrap();
            let up = MacUpgrade {
                dmg: self.log.with_file_name(dmg_name("0.60.103")),
                sha256: sha.into(),
                version: "0.60.103".into(),
                app: self.app.clone(),
                channel: "stable".into(),
                record_dir: agentmux_common::desktop_upgrade::record_dir(&self.channel_dir),
            };
            let given = apply_command(&up, pid);
            let args: Vec<_> = given.get_args().map(|a| a.to_os_string()).collect();
            std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(&self.script)
                .args(&args[2..])
                .env("HOME", self.root.path().join("home"))
                .env("TMPDIR", self.root.path())
                .status()
                .unwrap();
            std::fs::read_to_string(&self.log).unwrap_or_default()
        }

        /// A program that keeps running, as the process list shows one of the app's at `path`. Not a copy of `sleep` put there:
        /// a Mac ends a copy of a system program.
        fn running_at(&self, path: &str) -> std::process::Child {
            use std::os::unix::process::CommandExt;
            std::process::Command::new("/bin/sleep").arg0(self.app.join(path)).arg("30").spawn().unwrap()
        }

        fn version_in_place(&self) -> String {
            std::fs::read_to_string(self.app.join("Contents/version")).unwrap_or_default().trim().to_string()
        }
    }

    /// After a failed `setup.exe` upgrade the next start says what went wrong (`agentmux_common::desktop_upgrade`), and a Linux
    /// package leaves its reason for the version panel. A failed swap has to leave the same.
    #[cfg(unix)]
    #[test]
    fn a_failed_swap_leaves_its_reason_for_the_next_start() {
        let swap = Swap::new();
        let log = swap.run("another digest");
        assert_eq!(swap.version_in_place(), "0.60.102");
        assert!(log.contains("the disk image isn't the release"), "{log}");
        let record = agentmux_common::desktop_upgrade::read(&swap.channel_dir);
        let record = record.expect("the old version opens again and nothing tells it why");
        assert_eq!((record.from.as_str(), record.to.as_str()), (env!("CARGO_PKG_VERSION"), "0.60.103"));
        assert_eq!(record.reason, "the disk image isn't the release (sha256 release)");
        assert_eq!(record.starting, agentmux_common::desktop_upgrade::Starting::Old);
    }

    /// What a program said goes into the record as it is, whatever is in it.
    #[cfg(unix)]
    #[test]
    fn a_reason_with_quotes_and_odd_characters_still_makes_a_whole_record() {
        let mut swap = Swap::new();
        let bad = r#"printf 'a "b" \\ c\nd \303\251'"#;
        std::fs::write(swap.root.path().join("bin/PlistBuddy"), format!("#!/bin/sh\n{bad}\n")).unwrap();
        swap.log = swap.log.with_file_name("odd.log");
        swap.run("release");
        let record = agentmux_common::desktop_upgrade::read(&swap.channel_dir).expect("a record that can be read");
        assert_eq!(record.reason, r#"the disk image holds version 'a "b" \ cd ', not 0.60.103"#);
    }

    /// Two channels can run one `.app`. The other channel's AgentMux goes on starting its window processes from the app's path,
    /// so a swap under it hands them another version's files. Windows keeps a folder per version, and the Linux package's helper
    /// refuses while anything runs from the install.
    #[cfg(unix)]
    #[test]
    fn the_app_is_not_swapped_while_another_channel_runs_from_it() {
        let swap = Swap::new();
        // The other channel's AgentMux: a program of the app that keeps running.
        let mut other = swap.running_at("Contents/MacOS/agentmux-launcher");

        let log = swap.run("release");
        let in_place = swap.version_in_place();
        other.kill().unwrap();
        other.wait().unwrap();

        assert_eq!(in_place, "0.60.102", "the app was replaced under a running AgentMux: {log}");
        let record = agentmux_common::desktop_upgrade::read(&swap.channel_dir).expect("the reason, for the next start");
        assert!(record.reason.starts_with(&format!("another AgentMux still runs from this app (process {})", other.id())), "{}", record.reason);
        let left: Vec<_> = std::fs::read_dir(swap.app.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["AgentMux.app"], "nothing else is left beside the app");
    }

    /// A shell wrapper can outlive the AgentMux that started it (a background command that left its session).
    #[cfg(unix)]
    #[test]
    fn a_helper_left_behind_does_not_keep_the_app_from_being_swapped() {
        let swap = Swap::new();
        let mut left: Vec<_> = [
            "Contents/MacOS/tools/bin/agentmux-bashwrap",
            "Contents/Helpers/AgentMux Shell Wrapper.app/Contents/MacOS/agentmux-bashwrap",
            "Contents/Helpers/AgentMux MCP.app/Contents/MacOS/agentmux-mcp",
        ]
        .map(|path| swap.running_at(path))
        .into();

        let log = swap.run("release");
        for helper in &mut left {
            helper.kill().unwrap();
            helper.wait().unwrap();
        }
        assert_eq!(swap.version_in_place(), "0.60.103", "{log}");
    }

    #[cfg(unix)]
    #[test]
    fn the_app_is_swapped_when_nothing_runs_from_it() {
        let swap = Swap::new();
        let log = swap.run("release");
        assert_eq!(swap.version_in_place(), "0.60.103", "{log}");
    }
}
