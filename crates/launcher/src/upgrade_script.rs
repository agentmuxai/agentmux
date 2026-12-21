// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The hand-off script of a `setup.exe` upgrade (`docs/specs/SPEC_UNATTENDED_UPGRADES_NEVER_WAIT_ON_A_PERSON_2026_12_20.md`):
//! the hidden PowerShell that waits for the launcher to leave, runs the installer, checks the result and starts AgentMux
//! again. It never waits on a person: it shows no window of its own and calls nothing that waits for a click or a key.

use std::path::Path;

use crate::upgrade_restart::{handoff_result_path, is_sha256_hex, ps_quote};

/// The hidden PowerShell that upgrades a `setup.exe` install: wait for this
/// launcher (its pid) to exit so its files can be replaced, run the installer
/// silently with `/LOG` under the updating folder, verify that the new
/// `runtime/<version>/agentmux-<version>.exe`, `runtime/<version>/frontend/index.html`
/// and the root launcher's version exist, write `result.txt`, then start AgentMux again.
///
/// The installer sits in the user's own data folder, which any process of
/// theirs can write, and on an all-users install Windows runs it elevated.
/// So the script opens it allowing others only to read, which blocks any
/// write, rename or delete; hashes it through that handle; and runs it only
/// if it is `sha256`, holding the handle until the installer exits. The file
/// that runs is the file that was checked.
///
/// `result.txt` always records version, parent/script PIDs, hash/start/exit
/// code, new-host/frontend/root-launcher checks, setup-log path and whether it
/// started `new`, `old` or `none`. On a failed check it also writes
/// `failed_marker` for the "Updating to <version>" window
/// ([`crate::updating_window`]), writes the durable record the next start reads
/// (`agentmux_common::desktop_upgrade`, in `record_dir`), and starts the old app
/// only if its own frontend (`runtime/<its version>/frontend/index.html`, or the
/// flat `runtime/frontend/index.html` of an install from before the per-version
/// layout) is still in place; it never starts a known-broken install.
/// It shows nothing of its own and never waits for a click: the last act of every
/// branch is to start the app (or, with nothing runnable left, to end).
pub(super) fn installer_script(
    installer: &Path,
    sha256: &str,
    own_dir: &Path,
    version: &str,
    handoff_dir: &Path,
    record_dir: &Path,
    launcher_pid: u32,
) -> String {
    debug_assert!(is_sha256_hex(sha256));
    debug_assert!(crate::updating_window::valid_version(version));
    let installer_arg = ps_quote(installer);
    let restart = ps_quote(&own_dir.join("agentmux.exe"));
    // A setup install keeps each version in `runtime/<version>/`.
    let version_dir = own_dir.join("runtime").join(version);
    let new_host = ps_quote(&version_dir.join(format!("agentmux-{version}.exe")));
    let frontend = ps_quote(&version_dir.join("frontend").join("index.html"));
    // The app that is running now keeps its own folder (the per-version layout) or the flat `runtime/frontend` (an install from
    // before it); either one being whole is what lets it start again after a failed install.
    let old_frontend = ps_quote(&own_dir.join("runtime").join(env!("CARGO_PKG_VERSION")).join("frontend").join("index.html"));
    let flat_frontend = ps_quote(&own_dir.join("runtime").join("frontend").join("index.html"));
    let handoff = ps_quote(handoff_dir);
    let marker = ps_quote(&crate::updating_window::failed_marker(handoff_dir));
    let result = ps_quote(&handoff_result_path(handoff_dir));
    let log_path = handoff_dir.join("setup.log");
    let log_quote = ps_quote(&log_path);
    let log_arg = ps_quote(Path::new(&format!("/LOG=\"{}\"", log_path.display())));
    let record = ps_quote(record_dir);
    [HEAD_SCRIPT, RECORD_SCRIPT, FINISH_SCRIPT]
        .concat()
        .replace("@PID@", &launcher_pid.to_string())
        .replace("@HANDOFF@", &handoff)
        .replace("@INSTALLER@", &installer_arg)
        .replace("@SHA@", sha256)
        .replace("@LOG_ARG@", &log_arg)
        .replace("@NEW_HOST@", &new_host)
        .replace("@FRONTEND@", &frontend)
        .replace("@OLD_FRONTEND@", &old_frontend)
        .replace("@FLAT_FRONTEND@", &flat_frontend)
        .replace("@MARKER@", &marker)
        .replace("@RESULT@", &result)
        .replace("@LOG_QUOTE@", &log_quote)
        .replace("@VERSION@", version)
        .replace("@RECORD@", &record)
        .replace("@FROM@", env!("CARGO_PKG_VERSION"))
        .replace("@RESTART@", &restart)
}

/// The script up to the installer's verdict: wait for the launcher, run the installer, check what it left, write `result.txt`.
const HEAD_SCRIPT: &str = r#"try { Wait-Process -Id @PID@ -Timeout 120 -ErrorAction SilentlyContinue } catch { }
try { New-Item -ItemType Directory -Force -Path @HANDOFF@ | Out-Null } catch { }
$ok = $false; $hashOk = $false; $started = $false; $exitCode = -1; $f = $null;
try {
  $f = [System.IO.File]::Open(@INSTALLER@, 'Open', 'Read', 'Read');
  $h = [System.BitConverter]::ToString([System.Security.Cryptography.SHA256]::Create().ComputeHash($f)).Replace('-', '');
  if ($h -eq '@SHA@') {
    $hashOk = $true;
    $p = Start-Process -FilePath @INSTALLER@ -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/SP-',@LOG_ARG@ -Wait -PassThru;
    $started = $true;
    $exitCode = $p.ExitCode;
  }
} catch { } finally { if ($f) { $f.Dispose() } }
$newHostOk = Test-Path -LiteralPath @NEW_HOST@;
$frontendOk = Test-Path -LiteralPath @FRONTEND@;
$oldFrontendOk = (Test-Path -LiteralPath @OLD_FRONTEND@) -or (Test-Path -LiteralPath @FLAT_FRONTEND@);
$rootVersion = '';
# The version resource of the root launcher, not its `--version` output: the release launcher is a GUI program (no console), and
# Windows PowerShell hands back nothing from such a program when its error stream is redirected (`2>$null`), so the check failed
# on a good install. Reading the file starts nothing.
try { $rootVersion = 'AgentMux ' + (Get-Item -LiteralPath @RESTART@).VersionInfo.FileVersion } catch { }
$rootOk = ($rootVersion -eq 'AgentMux @VERSION@') -or ($rootVersion -eq 'AgentMux @VERSION@.0') -or $rootVersion.StartsWith('AgentMux @VERSION@ ');
$ok = ($exitCode -eq 0 -and $newHostOk -and $frontendOk -and $rootOk);
$starting = 'none';
if ($ok) { $starting = 'new' } elseif ($oldFrontendOk) { $starting = 'old' }
$resultText = "version=@VERSION@`nparent_pid=@PID@`nscript_pid=$PID`nhash_ok=$hashOk`nstarted=$started`nexit_code=$exitCode`nnew_host=$newHostOk`nfrontend=$frontendOk`nroot_launcher=$rootOk`nroot_launcher_version=$rootVersion`nsetup_log=" + @LOG_QUOTE@ + "`nstarting=$starting";
$why = '';
try { $m = Select-String -LiteralPath @LOG_QUOTE@ -Pattern 'AGENTMUX_RUNNING: (.*)$' -ErrorAction SilentlyContinue | Select-Object -Last 1; if ($m) { $why = [string]$m.Matches[0].Groups[1].Value } } catch { }
if ($why) { $resultText = $resultText + "`nwhy=" + $why }
try { Set-Content -LiteralPath @RESULT@ -Value $resultText -Force } catch { }
"#;

/// What the next start reads when the upgrade did not finish (`agentmux_common::desktop_upgrade`), as a block the failed branch calls.
const RECORD_SCRIPT: &str = r#"# What the next start reads when this upgrade did not finish: one line of why, and the end of the installer's log. It outlives the
# temporary folder this script runs from. The record is a courtesy: when it cannot be written the app still starts.
$reason = '';
if ($why) { $reason = $why }
elseif (-not $hashOk) { $reason = 'the installer file was not the release that was downloaded' }
elseif ($exitCode -ne 0) { $reason = 'the installer ended with code ' + $exitCode }
elseif (-not $newHostOk) { $reason = 'the new version was not installed' }
elseif (-not $frontendOk) { $reason = 'the new version''s window files are missing' }
elseif (-not $rootOk) { $reason = 'the launcher was not replaced by the new version' }
$record = @RECORD@;
$writeRecord = {
  param($start)
  try {
    New-Item -ItemType Directory -Force -Path $record | Out-Null;
    try {
      $fs = [System.IO.File]::Open(@LOG_QUOTE@, 'Open', 'Read', 'ReadWrite');
      try {
        $n = [int][Math]::Min($fs.Length, 65536);
        $null = $fs.Seek(-$n, [System.IO.SeekOrigin]::End);
        $buf = New-Object byte[] $n;
        $got = $fs.Read($buf, 0, $n);
        $out = [System.IO.File]::Create((Join-Path $record 'setup.log'));
        try { $out.Write($buf, 0, $got) } finally { $out.Dispose() }
      } finally { $fs.Dispose() }
    } catch { }
    $line = ($reason -replace '[\r\n]+', ' ').Trim();
    if ($line.Length -gt 400) { $line = $line.Substring(0, 400) }
    $json = [ordered]@{ outcome = 'failed'; from = '@FROM@'; to = '@VERSION@'; finished_unix = [int64][DateTimeOffset]::UtcNow.ToUnixTimeSeconds(); reason = $line; starting = $start } | ConvertTo-Json -Compress;
    $tmp = Join-Path $record 'result.json.tmp';
    [System.IO.File]::WriteAllText($tmp, $json, (New-Object System.Text.UTF8Encoding($false)));
    Move-Item -LiteralPath $tmp -Destination (Join-Path $record 'result.json') -Force
  } catch { }
};
"#;

/// The two ends: failed (marker, record, the old app if it can run) and good (an old record goes, the new app starts).
const FINISH_SCRIPT: &str = r#"if (-not $ok) {
  try { Set-Content -LiteralPath @MARKER@ -Value $resultText -Force } catch { try { New-Item -ItemType File -Force -Path @MARKER@ | Out-Null } catch { } }
  & $writeRecord $starting;
  # Nobody is at the machine to answer anything: the app that can run starts now, and the script ends. What the person is
  # told is the next start's notice, from the record above.
  $oldStarted = $false;
  if ($oldFrontendOk) { try { Start-Process -FilePath @RESTART@ -ErrorAction Stop; $oldStarted = $true } catch { } }
  if ($oldFrontendOk -and -not $oldStarted) { & $writeRecord 'none' }
}
if ($ok) {
  # A failure an earlier upgrade left is over.
  try { Remove-Item -LiteralPath (Join-Path $record 'result.json'), (Join-Path $record 'setup.log') -Force -ErrorAction SilentlyContinue } catch { }
  Start-Process -FilePath @RESTART@
}
"#;

#[cfg(test)]
mod tests {
    #[cfg_attr(not(windows), allow(unused_imports))]
    use crate::upgrade_restart::{encoded_command, file_sha256, handoff_result_path, powershell_exe, ps_quote};
    use std::path::Path;

    use super::installer_script;

    const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    fn script_for_text() -> (String, &'static str, &'static Path, &'static Path) {
        let path = "C:/Users/A %TEMP% $x/AgentMux-0.59.27-x64-setup.exe";
        let handoff = Path::new("C:/Users/A %TEMP%/agentmux-updating-1");
        let record = Path::new("C:/Users/A/.agentmux/channels/stable/upgrade");
        let own = Path::new("C:/Apps/O'Neil");
        (installer_script(Path::new(path), EMPTY_SHA256, own, "0.59.27", handoff, record, 4242), path, handoff, record)
    }

    #[test]
    fn the_installer_script_waits_for_the_launcher_verifies_the_install_and_reports_failure() {
        let (script, path, handoff, _) = script_for_text();
        let own = Path::new("C:/Apps/O'Neil");
        let marker_quote = ps_quote(&crate::updating_window::failed_marker(handoff));
        let result_quote = ps_quote(&handoff_result_path(handoff));
        let log_quote = ps_quote(&handoff.join("setup.log"));
        let log_arg = ps_quote(Path::new(&format!("/LOG=\"{}\"", handoff.join("setup.log").display())));
        let new_host = ps_quote(&own.join("runtime").join("0.59.27").join("agentmux-0.59.27.exe"));
        let frontend = ps_quote(&own.join("runtime").join("0.59.27").join("frontend").join("index.html"));
        let restart = ps_quote(&own.join("agentmux.exe"));
        // Waits for the launcher PID, not a fixed sleep.
        assert!(script.starts_with("try { Wait-Process -Id 4242 -Timeout 120"), "{script}");
        assert!(!script.contains("Start-Sleep -Seconds 3"), "{script}");
        // Opened so nothing else can change it, hashed through that handle,
        // and run only on a match, with the setup log under the hand-off folder.
        let open = script.find(&format!("[System.IO.File]::Open('{path}', 'Open', 'Read', 'Read')")).expect(&script);
        let check = script.find(&format!("if ($h -eq '{EMPTY_SHA256}')")).expect(&script);
        let run = script
            .find(&format!("Start-Process -FilePath '{path}' -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/SP-',{log_arg} -Wait"))
            .expect(&script);
        let release = script.find("$f.Dispose()").expect(&script);
        assert!(open < check && check < run && run < release, "{script}");
        // After the installer returns, verify new host + frontend + root launcher version, always write the result file.
        let new_host_check = script.find(&format!("$newHostOk = Test-Path -LiteralPath {new_host}")).expect(&script);
        let frontend_check = script.find(&format!("$frontendOk = Test-Path -LiteralPath {frontend}")).expect(&script);
        let root_check = script
            .find(&format!("$rootVersion = 'AgentMux ' + (Get-Item -LiteralPath {restart}).VersionInfo.FileVersion"))
            .expect(&script);
        let root_ok = script
            .find("$rootOk = ($rootVersion -eq 'AgentMux 0.59.27') -or ($rootVersion -eq 'AgentMux 0.59.27.0') -or $rootVersion.StartsWith('AgentMux 0.59.27 ')")
            .expect(&script);
        let verify = script.find("$ok = ($exitCode -eq 0 -and $newHostOk -and $frontendOk -and $rootOk)").expect(&script);
        // The old app is restarted on its own frontend (its version folder, or the flat one), never on the new version's.
        let old_frontend_check = script.find("$oldFrontendOk = (Test-Path -LiteralPath").expect(&script);
        assert!(frontend_check < old_frontend_check && old_frontend_check < verify, "{script}");
        let result_write = script.find(&format!("Set-Content -LiteralPath {result_quote} -Value $resultText -Force")).expect(&script);
        assert!(release < new_host_check && new_host_check < frontend_check, "{script}");
        assert!(frontend_check < root_check && root_check < root_ok && root_ok < verify, "{script}");
        assert!(verify < result_write, "{script}");
        // The structured result records PIDs, checks, log path and start outcome.
        for key in [
            "version=0.59.27",
            "parent_pid=4242",
            "script_pid=$PID",
            "hash_ok=$hashOk",
            "started=$started",
            "exit_code=$exitCode",
            "new_host=$newHostOk",
            "frontend=$frontendOk",
            "root_launcher=$rootOk",
            "root_launcher_version=$rootVersion",
            "starting=$starting",
        ] {
            assert!(script.contains(key), "missing {key}: {script}");
        }
        assert!(script.contains(&format!("setup_log=\" + {log_quote}")), "{script}");
        assert!(script.contains(&format!("Set-Content -LiteralPath {marker_quote} -Value $resultText -Force")), "{script}");
        // Typographic quotes close a PowerShell string too: doubled as well.
        assert_eq!(ps_quote(Path::new("C:/Users/O\u{2019}Neil")), "'C:/Users/O\u{2019}\u{2019}Neil'");
        assert_eq!(ps_quote(Path::new("a\u{2018}b\u{201A}c\u{201B}")), "'a\u{2018}\u{2018}b\u{201A}\u{201A}c\u{201B}\u{201B}'");
        // The install keeps its own mode (UsePreviousPrivileges).
        assert!(!script.contains("ALLUSERS") && !script.contains("CURRENTUSER"));
    }

    // Spec section 6: the script never waits on a person, and in every branch the app starts after the result is written and the
    // durable record is attempted.
    #[test]
    fn the_script_never_waits_on_a_person_and_starts_the_app_after_the_record_in_every_branch() {
        let (script, _, handoff, record) = script_for_text();
        for banned in [
            "System.Windows.Forms",
            "MessageBox",
            "Read-Host",
            "ReadKey",
            "ReadLine",
            "ShowDialog",
            "Out-GridView",
            "PromptForChoice",
            "Get-Credential",
            "pause",
            "AGENTMUX_UPGRADE_NO_DIALOG",
        ] {
            assert!(!script.contains(banned), "the script must not contain {banned}: {script}");
        }
        // The one wait is the installer's own run, and the wait for the launcher to leave (bounded).
        assert_eq!(script.matches("-Wait").count(), 1, "{script}");
        assert!(script.contains("Wait-Process -Id 4242 -Timeout 120"), "{script}");

        let own = Path::new("C:/Apps/O'Neil");
        let restart = ps_quote(&own.join("agentmux.exe"));
        let result_quote = ps_quote(&handoff_result_path(handoff));
        let marker_quote = ps_quote(&crate::updating_window::failed_marker(handoff));
        let record_quote = ps_quote(record);
        let result_write = script.find(&format!("Set-Content -LiteralPath {result_quote} -Value $resultText -Force")).expect(&script);
        let record_var = script.find(&format!("$record = {record_quote};")).expect(&script);
        // The failed branch: marker, the record, then the old app, then (if it did not start) the record again.
        let failed = script.find("if (-not $ok) {").expect(&script);
        let marker = script[failed..].find(&format!("Set-Content -LiteralPath {marker_quote}")).expect(&script) + failed;
        let write_record = script[failed..].find("& $writeRecord $starting;").expect(&script) + failed;
        let old_start = script[failed..].find(&format!("Start-Process -FilePath {restart} -ErrorAction Stop; $oldStarted = $true")).expect(&script) + failed;
        let again = script[failed..].find("& $writeRecord 'none'").expect(&script) + failed;
        assert!(result_write < record_var && record_var < failed, "{script}");
        assert!(failed < marker && marker < write_record && write_record < old_start && old_start < again, "{script}");
        // The good branch: an old failure's record goes first, then the new version starts, and that is the last act.
        let good = script.rfind("if ($ok) {").expect(&script);
        let clear = script[good..].find("Remove-Item -LiteralPath (Join-Path $record 'result.json')").expect(&script) + good;
        let new_start = script[good..].find(&format!("Start-Process -FilePath {restart}\n")).expect(&script) + good;
        assert!(again < good && good < clear && clear < new_start, "{script}");
        assert!(script.trim_end().ends_with('}') && script[new_start..].matches("Start-Process").count() == 1, "{script}");
        // The record has the shape the server reads, written without a byte order mark.
        for key in ["outcome = 'failed'", "from = '", "to = '0.59.27'", "finished_unix = [int64]", "reason = $line", "starting = $start"] {
            assert!(script.contains(key), "missing {key}: {script}");
        }
        assert!(script.contains("New-Object System.Text.UTF8Encoding($false)"), "{script}");
        // The log kept is the last 64 KB.
        assert!(script.contains("[Math]::Min($fs.Length, 65536)"), "{script}");
    }

    #[cfg(windows)]
    mod run {
        use super::*;
        use std::time::{Duration, Instant};

        /// Runs `script` in a hidden PowerShell the way the launcher does, with no switch that hides a dialog: a script that waits on
        /// a person does not end, and this fails after `limit` instead of hanging.
        pub fn run_handoff_script_within(script: &str, limit: Duration) -> std::process::ExitStatus {
            use agentmux_common::win32::NoWindow;
            let mut cmd = std::process::Command::new(powershell_exe());
            cmd.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand"]).arg(encoded_command(script));
            cmd.no_window();
            let mut child = cmd.spawn().expect("powershell runs the hand-off");
            let deadline = Instant::now() + limit;
            loop {
                if let Some(status) = child.try_wait().expect("wait") {
                    return status;
                }
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("the hand-off script was still running after {limit:?}: it is waiting on something");
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }

        pub fn run_handoff_script(script: &str) -> std::process::ExitStatus {
            run_handoff_script_within(script, Duration::from_secs(120))
        }

        /// A stub root launcher shaped like the real one: a GUI program (no console) with a version resource, which leaves
        /// `started` beside itself when it is run. The real launcher's `--version` output cannot be captured by Windows PowerShell
        /// with `2>$null` (the failure of 0.60.88's upgrade), so the script reads the version resource.
        pub fn compile_stub_launcher(path: &Path, version: &str, started: &Path) {
            let compile = format!(
                "Add-Type -TypeDefinition '[assembly: System.Reflection.AssemblyFileVersion(\"{version}\")] public class Stub {{ public static int Main(string[] args) {{ System.IO.File.WriteAllText(@\"{}\", \"started\"); return 0; }} }}' -OutputAssembly {} -OutputType WindowsApplication",
                started.display(),
                ps_quote(path)
            );
            let compiled = run_handoff_script(&compile);
            assert!(compiled.success(), "stub root launcher compile failed: {compiled}");
        }

        /// Whether `file` appears within a few seconds (a started program is not waited for).
        pub fn appears(file: &Path) -> bool {
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline {
                if file.is_file() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            false
        }

        pub fn record_of(instance: &Path) -> Option<agentmux_common::desktop_upgrade::Record> {
            agentmux_common::desktop_upgrade::read(instance)
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_successful_install_handoff_verifies_the_root_launcher_starts_the_new_app_and_clears_an_old_record() {
        use agentmux_common::desktop_upgrade as record;
        let root = tempfile::tempdir().unwrap();
        let own = root.path().join("AgentMux");
        // The app that runs now has the flat layout; the new version's files land in its own folder.
        let old_frontend = own.join("runtime").join("frontend").join("index.html");
        std::fs::create_dir_all(old_frontend.parent().unwrap()).unwrap();
        std::fs::write(&old_frontend, "<html>old</html>").unwrap();
        let version_dir = own.join("runtime").join("0.60.85");
        let frontend = version_dir.join("frontend").join("index.html");
        std::fs::create_dir_all(frontend.parent().unwrap()).unwrap();
        let started = root.path().join("started-new.txt");
        run::compile_stub_launcher(&own.join("agentmux.exe"), "0.60.85", &started);
        let args_file = root.path().join("installer-args.txt");
        let installer = root.path().join("fake-ok-installer.cmd");
        let body = format!(
            "@echo off\r\necho %* > \"{}\"\r\necho new> \"{}\"\r\necho host> \"{}\"\r\nexit /b 0\r\n",
            args_file.display(),
            frontend.display(),
            version_dir.join("agentmux-0.60.85.exe").display()
        );
        std::fs::write(&installer, body).unwrap();
        let sha = file_sha256(&installer).unwrap();
        let handoff = root.path().join("agentmux-updating-ok");
        // A failure an earlier upgrade left: this success ends it.
        let instance = root.path().join("instance");
        std::fs::create_dir_all(record::record_dir(&instance)).unwrap();
        std::fs::write(
            record::record_dir(&instance).join("result.json"),
            serde_json::to_string(&record::Record {
                outcome: agentmux_common::headless_upgrade::Outcome::Failed,
                from: "0.60.80".into(),
                to: "0.60.81".into(),
                finished_unix: 1,
                reason: "old".into(),
                starting: record::Starting::Old,
            })
            .unwrap(),
        )
        .unwrap();
        let script = installer_script(&installer, &sha, &own, "0.60.85", &handoff, &record::record_dir(&instance), u32::MAX);
        let status = run::run_handoff_script(&script);
        assert!(status.success(), "hand-off exited {status}");
        let result = std::fs::read_to_string(handoff_result_path(&handoff)).expect("result written");
        assert!(result.contains("hash_ok=True"), "{result}");
        assert!(result.contains("started=True"), "{result}");
        assert!(result.contains("exit_code=0"), "{result}");
        assert!(result.contains("new_host=True"), "{result}");
        assert!(result.contains("frontend=True"), "{result}");
        assert!(result.contains("root_launcher=True"), "{result}");
        assert!(result.contains("root_launcher_version=AgentMux 0.60.85"), "{result}");
        assert!(result.contains("starting=new"), "{result}");
        assert!(!crate::updating_window::failed_marker(&handoff).exists(), "no marker on success");
        assert!(run::appears(&started), "the new app was started");
        assert_eq!(run::record_of(&instance), None, "a success leaves no record, and takes an old one away");
        let args = std::fs::read_to_string(&args_file).expect("fake installer ran");
        assert!(args.contains("/LOG="), "{args}");
    }

    // The failing-installer case of the spec (section 6): the script ends by itself with nothing on screen, the failure is in the
    // result, the marker and the durable record, the old app was started, and no switch hid a message box (a script that waited
    // would be killed by the time limit).
    #[cfg(windows)]
    #[test]
    fn a_failing_installer_ends_by_itself_records_the_failure_and_starts_the_old_app() {
        use agentmux_common::desktop_upgrade as record;
        let root = tempfile::tempdir().unwrap();
        let own = root.path().join("AgentMux");
        let frontend = own.join("runtime").join("frontend").join("index.html");
        std::fs::create_dir_all(frontend.parent().unwrap()).unwrap();
        std::fs::write(&frontend, "<html>old</html>").unwrap();
        let started = root.path().join("started-old.txt");
        run::compile_stub_launcher(&own.join("agentmux.exe"), env!("CARGO_PKG_VERSION"), &started);
        let handoff = root.path().join("agentmux-updating-fail");
        let instance = root.path().join("instance");
        let installer = root.path().join("fake-failing-installer.cmd");
        let body = format!("@echo off\r\necho the setup log line> \"{}\"\r\nexit /b 7\r\n", handoff.join("setup.log").display());
        std::fs::write(&installer, body).unwrap();
        let sha = file_sha256(&installer).unwrap();
        // The log must exist for the installer to write into: the script makes the folder before it runs it.
        let script = installer_script(&installer, &sha, &own, "0.60.85", &handoff, &record::record_dir(&instance), u32::MAX);
        let status = run::run_handoff_script_within(&script, std::time::Duration::from_secs(90));
        assert!(status.success(), "hand-off exited {status}");
        let result = std::fs::read_to_string(handoff_result_path(&handoff)).expect("result.txt written");
        assert!(result.contains("exit_code=7") && result.contains("starting=old"), "{result}");
        assert!(crate::updating_window::failed_marker(&handoff).is_file(), "the failed marker is left for the Updating window");
        assert!(run::appears(&started), "the version the person had was started");
        let got = run::record_of(&instance).expect("the durable record is written");
        assert_eq!(got.outcome, agentmux_common::headless_upgrade::Outcome::Failed);
        assert_eq!((got.from.as_str(), got.to.as_str()), (env!("CARGO_PKG_VERSION"), "0.60.85"));
        assert_eq!(got.starting, record::Starting::Old);
        assert!(got.reason.contains("code 7"), "{}", got.reason);
        assert!(got.finished_unix > 1_700_000_000, "{}", got.finished_unix);
        let log = std::fs::read_to_string(record::record_dir(&instance).join(record::SETUP_LOG)).expect("the end of the setup log is kept");
        assert!(log.contains("the setup log line"), "{log}");
        // The record outlives the hand-off folder.
        std::fs::remove_dir_all(&handoff).unwrap();
        assert!(run::record_of(&instance).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_install_with_the_old_files_gone_ends_starts_nothing_and_says_so() {
        use agentmux_common::desktop_upgrade as record;
        let root = tempfile::tempdir().unwrap();
        let own = root.path().join("AgentMux");
        let frontend = own.join("runtime").join("frontend").join("index.html");
        std::fs::create_dir_all(frontend.parent().unwrap()).unwrap();
        std::fs::write(&frontend, "<html>old</html>").unwrap();
        let started = root.path().join("started-old.txt");
        run::compile_stub_launcher(&own.join("agentmux.exe"), env!("CARGO_PKG_VERSION"), &started);
        let args_file = root.path().join("installer-args.txt");
        let installer = root.path().join("fake-installer.cmd");
        let body = format!("@echo off\r\necho %* > \"{}\"\r\ndel /q \"{}\"\r\nexit /b 7\r\n", args_file.display(), frontend.display());
        std::fs::write(&installer, body).unwrap();
        let sha = file_sha256(&installer).unwrap();
        let handoff = root.path().join("agentmux-updating-test");
        let instance = root.path().join("instance");
        // A PID that cannot exist: Wait-Process returns at once.
        let script = installer_script(&installer, &sha, &own, "0.60.85", &handoff, &record::record_dir(&instance), u32::MAX);
        let status = run::run_handoff_script_within(&script, std::time::Duration::from_secs(90));
        assert!(status.success(), "hand-off exited {status}");
        let result = std::fs::read_to_string(handoff_result_path(&handoff)).expect("result written");
        assert!(result.contains("hash_ok=True"), "{result}");
        assert!(result.contains("started=True"), "{result}");
        assert!(result.contains("exit_code=7"), "{result}");
        assert!(result.contains("new_host=False"), "{result}");
        assert!(result.contains("frontend=False"), "{result}");
        assert!(result.contains("root_launcher=False"), "{result}");
        assert!(result.contains("starting=none"), "{result}");
        assert!(result.contains("parent_pid=4294967295"), "{result}");
        assert!(result.contains("setup.log"), "{result}");
        let marker = std::fs::read_to_string(crate::updating_window::failed_marker(&handoff)).expect("failed marker written");
        assert!(marker.contains("exit_code=7"), "{marker}");
        assert!(marker.contains("setup.log"), "{marker}");
        assert!(!frontend.exists(), "the fake installer deleted the frontend");
        let args = std::fs::read_to_string(&args_file).expect("fake installer ran");
        assert!(args.contains("/LOG="), "{args}");
        assert!(args.contains("setup.log"), "{args}");
        std::thread::sleep(std::time::Duration::from_secs(2));
        assert!(!started.exists(), "nothing was started");
        let got = run::record_of(&instance).expect("the durable record is written");
        assert_eq!(got.starting, record::Starting::Nothing);
        assert!(got.reason.contains("code 7"), "{}", got.reason);
    }

    #[cfg(windows)]
    #[test]
    fn a_setup_that_stops_for_a_running_agentmux_hands_its_reason_to_the_result_and_the_record() {
        use agentmux_common::desktop_upgrade as record;
        let root = tempfile::tempdir().unwrap();
        // No frontend and no launcher file in the folder: the script has no old app to start again, so it ends without starting anything.
        let own = root.path().join("AgentMux");
        std::fs::create_dir_all(&own).unwrap();
        let handoff = root.path().join("agentmux-updating-running");
        let log = handoff.join("setup.log");
        let installer = root.path().join("fake-running-installer.cmd");
        // What setup's own check leaves in its log when another AgentMux still runs from the folder, then a non-zero exit.
        let body = format!(
            "@echo off\r\necho AGENTMUX_RUNNING: AgentMux is running from the folder: agentmux-0.60.85.exe (process 4242) > \"{}\"\r\nexit /b 5\r\n",
            log.display()
        );
        std::fs::write(&installer, body).unwrap();
        let sha = file_sha256(&installer).unwrap();
        let instance = root.path().join("instance");
        let script = installer_script(&installer, &sha, &own, "0.60.87", &handoff, &record::record_dir(&instance), u32::MAX);
        let status = run::run_handoff_script_within(&script, std::time::Duration::from_secs(90));
        assert!(status.success(), "hand-off exited {status}");
        let result = std::fs::read_to_string(handoff_result_path(&handoff)).expect("result written");
        assert!(result.contains("exit_code=5"), "{result}");
        assert!(result.contains("why=AgentMux is running from the folder: agentmux-0.60.85.exe (process 4242)"), "{result}");
        assert!(result.contains("starting=none"), "{result}");
        let marker = std::fs::read_to_string(crate::updating_window::failed_marker(&handoff)).expect("failed marker written");
        assert!(marker.contains("why=AgentMux is running from the folder"), "{marker}");
        // The reason that reaches the person names what to close.
        let got = run::record_of(&instance).expect("the durable record is written");
        assert_eq!(got.reason, "AgentMux is running from the folder: agentmux-0.60.85.exe (process 4242)");
        assert_eq!(got.starting, record::Starting::Nothing);
    }

    #[cfg(windows)]
    #[test]
    fn a_zero_exit_install_with_no_files_is_a_failed_handoff() {
        use agentmux_common::desktop_upgrade as record;
        let root = tempfile::tempdir().unwrap();
        let own = root.path().join("AgentMux");
        std::fs::create_dir_all(&own).unwrap();
        let args_file = root.path().join("installer-args.txt");
        let installer = root.path().join("fake-zero-installer.cmd");
        let body = format!("@echo off\r\necho %* > \"{}\"\r\nexit /b 0\r\n", args_file.display());
        std::fs::write(&installer, body).unwrap();
        let sha = file_sha256(&installer).unwrap();
        let handoff = root.path().join("agentmux-updating-zero");
        let instance = root.path().join("instance");
        let script = installer_script(&installer, &sha, &own, "0.60.85", &handoff, &record::record_dir(&instance), u32::MAX);
        let status = run::run_handoff_script_within(&script, std::time::Duration::from_secs(90));
        assert!(status.success(), "hand-off exited {status}");
        let result = std::fs::read_to_string(handoff_result_path(&handoff)).expect("result written");
        assert!(result.contains("hash_ok=True"), "{result}");
        assert!(result.contains("started=True"), "{result}");
        assert!(result.contains("exit_code=0"), "{result}");
        assert!(result.contains("new_host=False"), "{result}");
        assert!(result.contains("frontend=False"), "{result}");
        assert!(result.contains("root_launcher=False"), "{result}");
        assert!(result.contains("starting=none"), "{result}");
        assert!(crate::updating_window::failed_marker(&handoff).is_file(), "failure marker written");
        let args = std::fs::read_to_string(&args_file).expect("fake installer ran");
        assert!(args.contains("/LOG="), "{args}");
        let got = run::record_of(&instance).expect("the durable record is written");
        assert_eq!(got.reason, "the new version was not installed");
    }
}
