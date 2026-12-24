// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Every place a Windows-reachable crate starts a child process, pinned, so that a new
//! spawn without a console-window decision fails here instead of flashing a console over
//! the splash on a user's desktop.
//!
//! # Why this exists
//!
//! `agentmux-srv` is a console-subsystem program, and the launcher and cef host are GUI
//! programs. A console-program child started from a console-less parent without
//! `CREATE_NO_WINDOW` makes Windows allocate a console window. Nothing checked that:
//! #2171, #2173 and #3788 (`schtasks /Query` at every startup) all shipped it and were found by
//! a person watching the splash. The `--crash-monitor` self-spawn had the same gap since #246.
//!
//! # Shape
//!
//! This is the same design as `spawn_site_coverage` in `crates/srv-core/src/backend/pane_env.rs`
//! (which pins the same surface for the *environment* sanitiser): an exact
//! `(file, program, count, classification)` table. A per-file check ("does this file call
//! `no_window()` somewhere?") is too weak, because a new unflagged spawn next to an old
//! flagged one passes it. An exact count changes when a spawn is added or removed, so someone
//! has to read the diff and classify it.
//!
//! Adding a spawn is a one-row diff: give it `.no_window()` (`agentmux_common::win32::NoWindow`)
//! or `creation_flags`, and say so here.
//!
//! # Classifications
//!
//! - `no-window:` the file calls `no_window()` or `creation_flags(`; checked against the file.
//! - `mixed:` as above, and the count also includes test fixtures in the same file. Not for `git`, `sh`
//!   or `bash`: a test that starts those opens a console on the machine it runs on too, so its helper
//!   hides it like any other spawn.
//! - `gui-program:` the child is a GUI-subsystem program, so no console can appear.
//! - `pty:` a `portable-pty` `CommandBuilder`, which runs on a ConPTY pseudoconsole.
//! - `not-windows:` the spawn is in a macOS/Linux/unix-only code path.
//! - `test:` test code only; not for `git`, `sh` or `bash` (see `mixed:`).
//!
//! What this does not prove: that the flag is on *that* spawn rather than a neighbour. It
//! proves a human classified every spawn, and that the file calls the helper at least once.

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Crates whose spawns this covers. `agentmux-srv`'s environment inventory is separate.
const CRATES: &[&str] = &["bashwrap", "cef", "common", "launcher", "srv", "srv-core", "tray"];

const SPAWN_MARKERS: &[&str] = &["CommandBuilder::new", "process::Command::new", "Command::new("];

const CLASSES: &[&str] = &["no-window:", "mixed:", "gui-program:", "pty:", "not-windows:", "test:"];

/// Defines the spawn markers as strings and does not itself spawn.
const SKIP_FILES: &[&str] = &["crates/srv-core/src/backend/pane_env.rs"];

/// `(file, program, count, classification)`. `program` is the literal text between `new(` and
/// the first `,` or `)`, which is stable across edits in a way line numbers are not.
const SPAWN_INVENTORY: &[(&str, &str, usize, &str)] = &[
    ("crates/bashwrap/src/bash_wrap.rs", "bash.as_os_str(", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/bashwrap/src/bash_wrap.rs", "bash", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/bashwrap/src/github.rs", "\"git\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/bashwrap/src/gh_shim.rs", "bash", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/bashwrap/src/gh_shim.rs", "real", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/bashwrap/src/publish_scan.rs", "\"git\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/http_client_tests.rs", "std::env::current_exe(", 2,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/common/src/local_http_proxy_tests.rs", "std::env::current_exe(", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/gpu/nvml.rs", "\"cc\"", 1,
     "test: Linux-only unit test compiles a fake NVIDIA library in a temp folder, never on a user machine"),
    ("crates/srv-core/src/identity/gh_agent_token.rs", "&exe", 3,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/identity/aws_broker/mint.rs", "&spec.program", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/disk_encryption.rs", "FDESETUP", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/app_version.rs", "\"/usr/bin/plutil\"", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/srv-core/src/backend/blockcontroller/subprocess/container_spawn.rs", "&argv[0]", 1,
     "not-windows: a unix-only test runs the container turn launcher's argv"),
    ("crates/srv-core/src/backend/lan/firewall_setup.rs", "helper", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/prepare_child.rs", "\"ping\"", 1,
     "test: the Windows stand-in for a preparation that runs for a long time"),
    ("crates/srv/src/agentmux_cli/prepare_child.rs", "\"sleep\"", 1,
     "test: the unix stand-in for a preparation that runs for a long time"),
    ("crates/srv/src/agentmux_cli/prepare_child.rs", "\"no such program\"", 1,
     "test: nothing may be started after a stop; this one never is"),
    ("crates/srv/src/drone/executor/blocks/run_host.rs", "&spec.command[0]", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/keyring_probe.rs", "srv", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/vault_key.rs", "&srv", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/channel.rs", "&srv", 1,
     "no-window: calls no_window() in this file; the import runs `srv channel-import` and its lines go back through the same console handles"),
    ("crates/srv/src/agentmux_cli/main.rs", "&srv", 2,
     "no-window: calls no_window() in this file; of these two, one is the Unix-only exec that becomes the server and the other is `update --offline` when no server runs, which keeps the person's console for its question"),
    ("crates/srv/src/agentmux_cli/client.rs", "&srv", 1,
     "no-window: calls no_window() in this file; the client calls whose output is taken back (`status` asking its sessions, `stop` asking the server to shut down) hide their console, while `open`, `logout` and `sessions` keep the person's console for the confirmation and the lines they print"),
    ("crates/srv/src/agentmux_cli/main.rs", "exe", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/main.rs", "srv", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmuxw.rs", "agentmux", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/process.rs", "\"ps\"", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/doctor.rs", "\"node\"", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/doctor.rs", "\"systemd-analyze\"", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv-core/src/identity/secret_sealing.rs", "program", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/first_run.rs", "program", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/service.rs", "program", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/upgrade_apply.rs", "\"cmd\"", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/upgrade_apply.rs", "\"taskkill\"", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/agentmux_cli/upgrade_apply.rs", "\"launchctl\"", 1,
     "not-windows: macOS only: removes the helper's own one-shot launchd job when it has finished"),
    ("crates/srv/src/agentmux_cli/launchd_app.rs", "\"launchctl\"", 1,
     "no-window: macOS only in use: drives the person's own launchd for the Headless service; the helper hides a console where there is one"),
    ("crates/srv/src/agentmux_cli/launchd_app.rs", "\"ditto\"", 1,
     "no-window: macOS only in use: copies the AgentMux Headless app into the install folder"),
    ("crates/srv/src/agentmux_cli/launchd_app.rs", "lsregister", 1,
     "no-window: macOS only in use: tells Launch Services the AgentMux Headless app is in the install folder"),
    ("crates/srv/src/agentmux_cli/upgrade_apply.rs", "program", 1,
     "no-window: calls no_window() in this file; starts the new version's `run`"),
    ("crates/srv-core/src/backend/update/handover.rs", "&args[0]", 1,
     "no-window: starts the helper detached with creation_flags( in this file (Windows: no console of its own)"),
    ("crates/srv-core/src/backend/update/handover.rs", "exe", 1,
     "no-window: starts `agentmux restart` detached with creation_flags( in this file (Windows: no console of its own)"),
    ("crates/srv-core/src/backend/update/handover.rs", "program", 1,
     "no-window: the helper's start through systemd-run or launchctl (not Windows: creation_flags( in this file is the Windows spawn's)"),
    ("crates/srv/src/agentmux_cli/uninstall.rs", "\"cmd.exe\"", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv/src/open_cli.rs", "\"open\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv/src/open_cli.rs", "\"rundll32\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv/src/tray_helper.rs", "&helper", 1,
     "no-window: starts agentmux-tray beside the server with no console window; calls no_window() in this file"),
    ("crates/tray/src/helper/desktop_wait.rs", "exe", 1,
     "not-windows: Linux only: the helper starts itself again with the desktop session's variables"),
    ("crates/tray/src/helper/desktop_wait.rs", "\"systemctl\"", 1,
     "not-windows: Linux only: asks the person's service manager for the desktop session's variables"),
    ("crates/tray/src/helper/browser.rs", "program", 1,
     "no-window: calls creation_flags( in this file (CREATE_NO_WINDOW) for the browser launcher"),
    ("crates/srv/src/server/streamed_browser/chromium.rs", "&binary", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/srv/src/server/streamed_browser/screen/session.rs", "program", 1,
     "not-windows: macOS/Linux/unix-only code path (the screen-mode Xvfb, window manager and Chrome)"),
    ("crates/srv/src/server/editor_handlers/save_whole.rs", "\"setfacl\"", 1,
     "not-windows: Linux-only test gives a scratch folder a default access list"),
    ("crates/srv/src/server/editor_handlers/save_whole.rs", "tool", 1,
     "not-windows: Linux and macOS test gives a scratch file an access list"),
    ("crates/srv/src/server/files_root.rs", "\"cmd\"", 1,
     "test: the Windows-only junction test makes a junction in a temp folder with mklink /J"),
    ("crates/srv/src/server/agent_folder_open.rs", "\"cmd\"", 1,
     "test: the Windows side of a test's link swap makes a junction in a temp folder with mklink /J"),
    ("crates/srv/src/server/agent_media_files.rs", "\"cmd\"", 1,
     "test: the Windows side of a test's link swap makes a junction in a temp folder with mklink /J"),
    ("crates/bashwrap/src/git_hooks.rs", "\"git\"", 4,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/bashwrap/src/git_hooks.rs", "\"sh\"", 2,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/bashwrap/src/git_hooks.rs", "path", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/bashwrap/src/git_hooks.rs", "&own", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/bashwrap/src/prefix.rs", "&bash", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/bashwrap/src/prefix.rs", "program", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/bashwrap/src/prefix.rs", "resolved", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/bashwrap/src/shim_functions.rs", "&bash", 4,
     "no-window: a test helper, hidden with no_window() like the production spawns; calls it in this file"),
    ("crates/bashwrap/src/shim_functions.rs", "bash", 1,
     "no-window: a test helper, hidden with no_window() like the production spawns; calls it in this file"),
    ("crates/cef/src/lib.rs", "&exe", 1,
     "not-windows: Linux-only (zenity/kdialog dialogs) or the unix exec() self-relaunch"),
    ("crates/cef/src/startup_error.rs", "\"zenity\"", 1,
     "not-windows: Linux-only startup failure notice, compiled only on Linux"),
    ("crates/cef/src/startup_error.rs", "\"kdialog\"", 1,
     "not-windows: Linux-only startup failure notice, compiled only on Linux"),
    ("crates/cef/src/startup_error.rs", "\"notify-send\"", 1,
     "not-windows: Linux-only startup failure notice, compiled only on Linux"),
    ("crates/cef/src/linux_sandbox.rs", "exe", 1,
     "not-windows: Linux sandbox probe, compiled only on Linux"),
    ("crates/cef/src/linux_sandbox.rs", "\"which\"", 1,
     "not-windows: Linux sandbox probe, compiled only on Linux"),
    ("crates/cef/src/linux_sandbox.rs", "\"zenity\"", 1,
     "not-windows: Linux sandbox probe, compiled only on Linux"),
    ("crates/cef/src/linux_sandbox.rs", "\"kdialog\"", 1,
     "not-windows: Linux sandbox probe, compiled only on Linux"),
    ("crates/cef/src/linux_sandbox.rs", "\"pkexec\"", 1,
     "not-windows: Linux sandbox probe, compiled only on Linux"),
    ("crates/cef/src/memory_heartbeat/ui_stall.rs", "\"/usr/bin/vm_stat\"", 1,
     "not-windows: macOS-only (free memory for the UI-stall line)"),
    ("crates/cef/src/sidecar.rs", "&backend_path", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/cef/src/app/gl_probe.rs", "exe", 1,
     "gui-program: re-runs agentmux-cef itself (GUI subsystem, no console) to probe GL"),
    ("crates/cef/src/commands/file_dialog_helper.rs", "exe", 1,
     "not-windows: Linux-only, re-runs agentmux-cef itself to show a file dialog the portal accepts"),
    ("crates/common/src/open_url.rs", "&launcher.program", 1,
     "not-windows: the Linux link opener (omarchy-launch-browser, xdg-open, gio); only Linux code paths call it"),
    ("crates/common/src/xauthority.rs", "\"systemctl\"", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/autostart.rs", "exe", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/cef/src/commands/cli_login.rs", "cli_path", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/cef/src/commands/cli_login.rs", "&spawn_program", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/cef/src/commands/store_reopen.rs", "exe", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/cef/src/commands/clipboard.rs", "\"wl-paste\"", 3,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/clipboard.rs", "\"xclip\"", 4,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/clipboard.rs", "\"xsel\"", 2,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/clipboard.rs", "\"wl-copy\"", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/clipboard.rs", "\"osascript\"", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/clipboard.rs", "program", 1,
     "not-windows: macOS only; pb_command builds pbcopy or pbpaste with a UTF-8 character set"),
    ("crates/cef/src/commands/clipboard_image.rs", "\"osascript\"", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/clipboard_image.rs", "\"wl-copy\"", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/clipboard_image.rs", "\"xclip\"", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/platform.rs", "\"explorer\"", 1,
     "gui-program: explorer/rundll32 are GUI-subsystem, on user action only"),
    ("crates/cef/src/commands/platform.rs", "editor", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/platform.rs", "\"open\"", 4,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/platform.rs", "\"xdg-open\"", 2,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/cef/src/commands/platform.rs", "program", 1,
     "gui-program: spawn_detached runs explorer.exe on Windows, GUI-subsystem, on user action only"),
    ("crates/cef/src/commands/platform.rs", "\"rundll32.exe\"", 1,
     "gui-program: explorer/rundll32 are GUI-subsystem, on user action only"),
    ("crates/cef/src/commands/platform.rs", "\"explorer.exe\"", 1,
     "gui-program: explorer/rundll32 are GUI-subsystem, on user action only"),
    ("crates/common/src/build_slot.rs", "&bash", 3,
     "no-window: test fixtures running the shim, the lock script and the lane stand-in under bash; calls no_window() in this file"),
    ("crates/common/src/build_slot.rs", "bash", 5,
     "no-window: test fixtures running the cargo shim and the wait under bash; calls no_window() in this file"),
    ("crates/common/src/cli.rs", "&program", 2,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/common/src/process.rs", "\"taskkill\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/common/src/process.rs", "\"sleep\"", 4,
     "test: the unix-only kill and start-time tests' children"),
    ("crates/common/src/process.rs", "\"sh\"", 7,
     "not-windows: the unix-only group-kill tests' agent stand-ins"),
    ("crates/common/src/process.rs", "\"powershell\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/common/src/secret_env.rs", "std::env::current_exe(", 1,
     "test: the unix-only test re-runs the test binary to read its real environment block"),
    ("crates/common/src/agent_roots.rs", "\"sleep\"", 1,
     "test: the unix-only orphan-cleanup test's stand-in CLIs"),
    ("crates/common/src/agent_roots.rs", "\"sh\"", 1,
     "not-windows: the unix-only leaderless-group cleanup test's stand-in CLI"),
    ("crates/srv-core/src/backend/file_icons/pool.rs", "exe", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/process_tracker/roots_file.rs", "\"sleep\"", 1,
     "test: the unix-only prune test's stand-in CLI"),
    ("crates/srv-core/src/backend/spawn_env/endpoint.rs", "\"claude\"", 1,
     "test: builds a command only to read the environment it would get; never spawned"),
    ("crates/srv-core/src/backend/blockcontroller/shell/spawn_command.rs", "\"agentmux-test-shell\"", 1,
     "test: builds a command only to read the credential-prompt environment applied to it; never spawned"),
    ("crates/srv-core/src/backend/blockcontroller/shell/spawn_command.rs", "\"agentmux-test-ssh\"", 1,
     "test: builds a command only to read the credential-prompt environment applied to it; never spawned"),
    ("crates/common/src/runtime_mode.rs", "\"git\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/common/src/toolchain_path.rs", "shell", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/common/src/win32.rs", "\"agentmux-no-such-program\"", 2,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/common/src/process_hardening.rs", "std::env::current_exe(", 2,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/common/src/process_restrictions.rs", "exe", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/launcher/src/host_hang_dump.rs", "std::env::current_exe(", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/launcher/src/old_versions.rs", "&running_copy", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/launcher/src/old_appimages/tests.rs", "&file", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/launcher/src/host_spawn.rs", "real_exe", 2,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/launcher/src/host_spawn.rs", "\"sleep\"", 3,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/launcher/src/host_spawn.rs", "\"true\"", 2,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/launcher/src/host_spawn.rs", "\"agentmux-host\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/common/src/quit_question.rs", "\"/usr/bin/osascript\"", 1,
     "not-windows: macOS-only (osascript quit dialog)"),
    ("crates/launcher/src/quit_ask.rs", "program", 1,
     "not-windows: Linux-only (zenity/kdialog quit dialog)"),
    ("crates/launcher/src/install_gate.rs", "\"/usr/bin/osascript\"", 1,
     "not-windows: macOS-only (osascript install-incomplete alert)"),
    ("crates/launcher/src/install_gate.rs", "program", 1,
     "not-windows: Linux-only (zenity/kdialog install-incomplete dialog)"),
    ("crates/launcher/src/install_gate.rs", "\"notify-send\"", 1,
     "not-windows: Linux-only (notification fallback for the install-incomplete notice)"),
    ("crates/launcher/src/splash_info.rs", "cmd", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/launcher/src/srv_spawner.rs", "&backend_path", 2,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/launcher/src/stale_srv.rs", "\"/bin/ps\"", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/launcher/src/stale_srv.rs", "\"/usr/sbin/lsof\"", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/launcher/src/install_gate.rs", "std::env::current_exe(", 2,
     "test: box_probe::shown_by and tests::notified_when_the_dialogs, both compiled on Linux only, run the test binary again with stand-in dialog programs"),
    ("crates/launcher/src/srv_spawner.rs", "std::env::current_exe(", 1,
     "test: migration_failed_tests::a_failed_start_is_shown_by_a_native_box, compiled on Linux only, runs the test binary again with a stand-in zenity"),
    ("crates/launcher/src/portable_command.rs", "\"bash\"", 1,
     "not-windows: follow_once_up, in a module compiled on unix only; its only caller is the unix supervisor, and it runs bash only when the Linux tarball's agentmux.sh started the launcher"),
    ("crates/srv/src/server/keychain_probe.rs", "\"/usr/bin/security\"", 1,
     "not-windows: macOS-only code path (the default-keychain probe)"),
    ("crates/srv-core/src/identity/secret_store.rs", "\"/usr/bin/security\"", 1,
     "test: adds a keychain entry that trusts no app, for the ignored macOS needs-consent test"),
    ("crates/srv-core/src/backend/container/keychain_credentials.rs", "\"/usr/bin/security\"", 1,
     "not-windows: macOS-only code path (the Keychain calls)"),
    ("crates/srv-core/src/backend/container/keychain_credentials/tests.rs", "\"/usr/bin/security\"", 5,
     "not-windows: macOS-only ignored live tests (throwaway entries)"),
    ("crates/srv-core/src/backend/container/cli_release_tests.rs", "\"sh\"", 3,
     "not-windows: macOS/Linux/unix-only code path (the shell tests are cfg(unix))"),
    ("crates/srv-core/src/backend/container/cli_release_tests.rs", "\"tar\"", 2,
     "not-windows: macOS/Linux/unix-only code path (the shell tests are cfg(unix))"),
    ("crates/srv-core/src/backend/container/acp_channel_tests.rs", "\"sh\"", 1,
     "not-windows: a Linux-only test runs the ACP stop script (cfg(target_os = \"linux\"))"),
    ("crates/srv-core/src/backend/container/acp_channel_tests.rs", "\"setsid\"", 1,
     "not-windows: a Linux-only test starts a session the way the channel does (cfg(target_os = \"linux\"))"),
    ("crates/srv-core/src/backend/container/shared_cli_tests.rs", "\"sh\"", 1,
     "not-windows: a Linux-only test runs the shared-CLI install script against a stand-in uv (cfg(target_os = \"linux\"))"),
    ("crates/srv/src/server/identity_auth_container_tests.rs", "\"sh\"", 2,
     "not-windows: unix-only tests run the container sign-in's input wrapper and the seed script against stand-ins (cfg(unix))"),
    ("crates/srv/src/server/tests/tmux_stand.rs", "\"tmux\"", 1,
     "not-windows: the Linux-only tmux tests run servers of their own (cfg(target_os = \"linux\"))"),
    ("crates/srv/src/server/tests/tmux_stand.rs", "\"script\"", 1,
     "not-windows: the Linux-only tmux tests attach to one on a terminal (cfg(target_os = \"linux\"))"),
    ("crates/srv/src/server/tests/confirm_peer_tests.rs", "\"sleep\"", 1,
     "not-windows: the unix-only peer tests' stand-in process (cfg(unix))"),
    ("crates/srv/src/server/tests/confirm_peer_tests.rs", "\"sh\"", 1,
     "not-windows: the unix-only peer tests' stand-in whose parent has exited (cfg(unix))"),
    ("crates/srv/src/server/tests/confirm_peer_tests.rs", "\"setsid\"", 1,
     "not-windows: a Linux-only test runs a command on a terminal in its own session (cfg(target_os = \"linux\"))"),
    ("crates/srv-core/src/backend/container_task_probe.rs", "\"sh\"", 1,
     "not-windows: the script test runs the probe's shell script on Linux only (cfg(target_os = \"linux\"))"),
    ("crates/srv-core/src/backend/process_tracker/cgroup_linux.rs", "\"sleep\"", 2,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv/src/bootstrap/watchers.rs", "\"sleep\"", 2,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/process_tracker/cgroup_linux.rs", "&argv[0]", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/process_tracker/scan.rs", "\"sh\"", 1,
     "not-windows: a unix-only test (cfg(unix), target_os, or a branch cfg!(windows) skips)"),
    ("crates/srv-core/src/backend/process_tracker/cgroup_linux.rs", "\"sh\"", 2,
     "not-windows: a unix-only test (cfg(unix), target_os, or a branch cfg!(windows) skips)"),
    ("crates/launcher/src/supervisor/unix.rs", "\"sleep\"", 3,
     "test: sleeps killed with SIGKILL, for how srv's exit by signal is logged and for ending the CLIs a reaped srv left"),
    ("crates/launcher/src/upgrade.rs", "\"sleep\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/launcher/src/upgrade.rs", "\"cmd\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/launcher/src/upgrade.rs", "\"sh\"", 3,
     "not-windows: a unix-only test (cfg(unix), target_os, or a branch cfg!(windows) skips)"),
    ("crates/launcher/src/upgrade.rs", "if cfg!(windows", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/launcher/src/upgrade_linux.rs", "program", 2,
     "not-windows: Linux-only (zenity/kdialog upgrade dialog)"),
    ("crates/launcher/src/upgrade_linux.rs", "\"systemd-run\"", 1,
     "not-windows: Linux-only (the next version starts in a scope of its own)"),
    ("crates/launcher/src/upgrade_linux.rs", "\"sh\"", 2,
     "not-windows: a unix-only test starts a short shell to see how it ended"),
    ("crates/launcher/src/upgrade_linux.rs", "\"/opt/AgentMux/agentmux\"", 1,
     "test: builds a command to look at its arguments, never runs it"),
    ("crates/launcher/src/upgrade_macos.rs", "\"/bin/sh\"", 3,
     "not-windows: macOS-only (the upgrade's app swap, its syntax test, and the test that runs it against a missing disk image)"),
    ("crates/launcher/src/upgrade_macos.rs", "\"/usr/bin/true\"", 1,
     "not-windows: a macOS-only test starts a process that has already ended"),
    ("crates/launcher/src/splash_mac/updating.rs", "\"/usr/bin/true\"", 1,
     "not-windows: a macOS-only test starts a process that has already ended"),
    ("crates/launcher/src/upgrade_macos.rs", "\"/usr/bin/osascript\"", 1,
     "not-windows: macOS-only (osascript upgrade dialog)"),
    ("crates/launcher/src/autostart/login_item.rs", "\"/usr/bin/open\"", 1,
     "not-windows: macOS-only (the login job opens the app through LaunchServices; on Windows the function returns before it)"),
    ("crates/launcher/src/upgrade_package.rs", "\"/bin/sh\"", 2,
     "not-windows: Linux-only (the .deb/.rpm install waiter, and its test)"),
    ("crates/launcher/src/upgrade_package.rs", "\"sleep\"", 2,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/launcher/src/upgrade_restart.rs", "launcher", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/launcher/src/upgrade_restart.rs", "powershell_exe(", 1,
     "no-window: the production hand-off spawns hidden via no_window()"),
    ("crates/launcher/src/upgrade_script.rs", "powershell_exe(", 1,
     "test: the Windows integration tests run the hand-off script hidden via no_window()"),
    ("crates/launcher/src/updating_window.rs", "&copy", 2,
     "mixed: the Windows copy calls no_window(); the other is the macOS clone's launcher (a unix-only code path, no console)"),
    ("crates/launcher/src/autostart/mod.rs", "\"schtasks\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv/src/crash_monitor.rs", "&exe", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv/src/crash_monitor.rs", "std::env::current_exe(", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/test_support.rs", "\"rustc\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/util.rs", "\"cmd\"", 3,
     "mixed: production spawn sets the flag; the rest are test fixtures in the same file"),
    ("crates/srv-core/src/util.rs", "\"open\"", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/srv-core/src/backend/remote/host.rs", "&self.ssh_path", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/remote/ssh.rs", "ssh", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/tmux/run.rs", "&launch.program", 1,
     "no-window: calls no_window() in execute on Windows"),
    ("crates/srv-core/src/backend/tmux/real_tests.rs", "\"sh\"", 1,
     "not-windows: a unix-only test (the tmux module is cfg(all(test, unix))) standing in for the remote shell"),
    ("crates/srv-core/src/backend/tmux/login_shell_tests.rs", "&launch.program", 1,
     "not-windows: a unix-only test (the tmux module is cfg(all(test, unix))) running the probe's search"),
    ("crates/srv-core/src/backend/tmux/login_shell_tests.rs", "\"bash\"", 1,
     "not-windows: a unix-only test (the tmux module is cfg(all(test, unix))) asking bash, with a tmux alias defined, to search PATH for the executable"),
    ("crates/srv-core/src/backend/git_program_settings.rs", "\"git\"", 2,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/git_program_settings.rs", "\"wsl.exe\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/git_program_settings_tests.rs", "tool", 1,
     "pty: portable-pty CommandBuilder, runs on a ConPTY pseudoconsole"),
    ("crates/srv-core/src/backend/git_program_settings_tests.rs", "program", 1,
     "no-window: a test helper, hidden with no_window() like the production spawns; calls it in this file"),
    ("crates/srv-core/src/backend/claude_layout.rs", "\"git\"", 1,
     "no-window: a test helper, hidden with no_window() like the production spawns; calls it in this file"),
    ("crates/srv-core/src/backend/gh_guard.rs", "\"git\"", 1,
     "no-window: a test helper, hidden with no_window() like the production spawns; runs `git credential fill` against a stub askpass in a temp folder; calls it in this file"),
    ("crates/srv-core/src/backend/container/mounts/credential_mode.rs", "\"sh\"", 1,
     "not-windows: a unix-only test (cfg(unix), target_os, or a branch cfg!(windows) skips)"),
    ("crates/srv-core/src/backend/container/cli.rs", "\"sh\"", 2,
     "not-windows: a unix-only test (cfg(unix), target_os, or a branch cfg!(windows) skips)"),
    ("crates/srv-core/src/backend/cli_prune.rs", "\"ps\"", 1,
     "not-windows: returns None on Windows before it spawns `ps`"),
    ("crates/srv-core/src/backend/cli_install.rs", "\"cmd\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/cli_install.rs", "\"npm\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/cli_uv.rs", "self.uv", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/memory/dream_model_tests.rs", "program", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/remote/helper_install.rs", "\"sh\"", 2,
     "not-windows: a unix-only test (cfg(unix), target_os, or a branch cfg!(windows) skips)"),
    ("crates/srv-core/src/backend/fs_ops/host_jobs/tests.rs", "\"mkfifo\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/tower/remote.rs", "\"wsl.exe\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/remote/wsl.rs", "\"wsl.exe\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/remote/address.rs", "\"wsl.exe\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/remote/address.rs", "binary", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/shell_node.rs", "\"cmd\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/shell_node.rs", "\"sh\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/shell_node.rs", "program", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/storage/muxbus.rs", "std::env::current_exe(", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/storage/filestore/tests_checkpoint.rs", "std::env::current_exe(", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/registry/shared_guard_follow.rs", "&target.srv", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/storage/private_meta_trial_tests.rs", "std::env::current_exe(", 1,
     "no-window: calls no_window() in this file (an ignored trial test)"),
    ("crates/srv-core/src/backend/storage/filestore/tests_tail_slack.rs", "std::env::current_exe(", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/transcript/framer_tests.rs", "&exe", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/transcript/framer_tests.rs", "\"ping\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/transcript/framer_tests.rs", "\"sleep\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/update/download.rs", "dir.join(\"bin\"", 1,
     "no-window: calls no_window() in this file"),
    ("crates/srv-core/src/backend/update/download.rs", "tar_exe(", 2,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/skill_import.rs", "\"git\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/attachments/extract.rs", "exe", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/attachments/extract.rs", "harness", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/blockcontroller/app_server.rs", "fake_server_binary(", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/blockcontroller/persistent/tests/eager_resume.rs", "\"taskkill\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/blockcontroller/persistent/tests/eager_resume.rs", "\"kill\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/blockcontroller/shell/spawn_command.rs", "&program", 1,
     "pty: portable-pty CommandBuilder, runs on a ConPTY pseudoconsole"),
    ("crates/srv-core/src/backend/blockcontroller/shell/spawn_command.rs", "\"cmd.exe\"", 1,
     "pty: portable-pty CommandBuilder, runs on a ConPTY pseudoconsole"),
    ("crates/srv-core/src/backend/blockcontroller/shell/spawn_command.rs", "\"/bin/sh\"", 1,
     "pty: portable-pty CommandBuilder, runs on a ConPTY pseudoconsole"),
    ("crates/srv-core/src/backend/blockcontroller/shell/spawn_command.rs", "&shell_path", 1,
     "pty: portable-pty CommandBuilder, runs on a ConPTY pseudoconsole"),
    ("crates/srv-core/src/backend/blockcontroller/shell/lifecycle.rs", "\"shell-under-test\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/blockcontroller/shell/spawn_command.rs", "\"wsl.exe\"", 1,
     "pty: portable-pty CommandBuilder, runs on a ConPTY pseudoconsole (a WSL pane)"),
    ("crates/srv-core/src/backend/shells.rs", "&c.path", 1,
     "no-window: asks each installed shell its version for Settings; calls no_window() in this file"),
    ("crates/srv-core/src/backend/blockcontroller/shell/ssh_pane.rs", "ssh_path", 1,
     "pty: portable-pty CommandBuilder, runs on a ConPTY pseudoconsole (an SSH pane)"),
    ("crates/srv-core/src/backend/blockcontroller/durable_tmux.rs", "ssh", 1,
     "pty: portable-pty CommandBuilder, runs on a ConPTY pseudoconsole (a tmux-backed SSH pane's client)"),
    ("crates/srv-core/src/backend/blockcontroller/durable_tmux_tests.rs", "\"sh\"", 1,
     "not-windows: a unix-only test (cfg(all(test, unix))) running a pty writer that fills the client's channel"),
    ("crates/srv-core/src/backend/blockcontroller/durable_tmux_tests.rs", "bin", 1,
     "not-windows: a unix-only test (cfg(all(test, unix))) asking the tmux server it started about its sessions"),
    ("crates/srv-core/src/backend/blockcontroller/durable_ssh_tests.rs", "&program", 1,
     "not-windows: a unix-only test (cfg(unix); it starts a tmux server on AgentMux's own socket)"),
    ("crates/srv-core/src/backend/tmux/real_tests.rs", "&client", 1,
     "test: Unix only; runs the tmux client on a pty against a real tmux (the tmux harness)"),
    ("crates/srv-core/src/backend/blockcontroller/shell/container_pane.rs", "\"docker\"", 1,
     "pty: portable-pty CommandBuilder, runs on a ConPTY pseudoconsole (a container agent's shell)"),
    ("crates/srv-core/src/backend/blockcontroller/shell/tests.rs", "\"sleep\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/blockcontroller/shell/tests.rs", "\"/bin/sh\"", 3,
     "not-windows: unix-only tests start a shell to prove how a pane stops its process group"),
    ("crates/srv-core/src/backend/shellintegration.rs", "\"zsh\"", 1,
     "not-windows: unix-only test runs the zsh integration script in a scratch home"),
    ("crates/srv-core/src/backend/shellintegration.rs", "zsh", 1,
     "not-windows: unix-only test starts zsh as a pane does, in a scratch home"),
    ("crates/srv-core/src/backend/fs_ops/git.rs", "\"git\"", 6,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/work_facts/git.rs", "\"git\"", 1,
     "no-window: a test helper, hidden with no_window() like the production spawns; calls it in this file"),
    ("crates/srv-core/src/backend/fs_ops/platform.rs", "\"explorer.exe\"", 2,
     "gui-program: explorer.exe is GUI-subsystem, on user action only (Files pane open/reveal)"),
    ("crates/srv-core/src/backend/fs_ops/platform.rs", "\"open\"", 2,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/srv-core/src/backend/fs_ops/platform.rs", "\"xdg-open\"", 3,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/srv-core/src/backend/fs_ops/platform.rs", "\"dbus-send\"", 1,
     "not-windows: the Linux file manager's D-Bus call"),
    ("crates/srv-core/src/backend/fs_ops/platform.rs", "\"agentmux-no-such-program-for-this-test\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/fs_ops/platform.rs", "\"false\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/fs_ops/platform.rs", "\"sleep\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/fs_ops/platform.rs", "\"true\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/fs_watch/pool.rs", "\"wsl.exe\"", 2,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/lsp/supervisor.rs", "&resolved", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv-core/src/backend/lsp/supervisor.rs", "\"ping\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/lsp/supervisor.rs", "\"sleep\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/process_tracker/registry.rs", "\"cmd\"", 5,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/process_tracker/registry.rs", "\"sh\"", 3,
     "not-windows: a unix-only test (cfg(unix), target_os, or a branch cfg!(windows) skips)"),
    ("crates/srv-core/src/backend/process_tracker/registry.rs", "&argv[0]", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/process_tracker/registry.rs", "\"ping\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv-core/src/backend/process_tracker/registry.rs", "\"sleep\"", 1,
     "not-windows: a unix-only test (cfg(unix), target_os, or a branch cfg!(windows) skips)"),
    ("crates/srv/src/server/peer_process.rs", "\"lsof\"", 1,
     "not-windows: macOS-only code path (the lookup of a loopback peer's process)"),
    ("crates/srv-core/src/backend/process_tracker/windows.rs", "\"cmd\"", 3,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv/src/server/app_api/blockstats.rs", "\"ping\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv/src/server/app_api/blockstats.rs", "\"sleep\"", 1,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv/src/sagas/close_pane.rs", "\"cmd\"", 2,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv/src/sagas/close_pane.rs", "\"sh\"", 2,
     "not-windows: a unix-only test (cfg(unix), target_os, or a branch cfg!(windows) skips)"),
    ("crates/srv/src/server/agent_resources.rs", "\"cmd\"", 2,
     "test: unit-test or fixture code, never on a user machine"),
    ("crates/srv/src/server/agent_resources.rs", "\"sh\"", 2,
     "not-windows: a unix-only test (cfg(unix), target_os, or a branch cfg!(windows) skips)"),
    ("crates/srv/src/server/editor_handlers/file_io.rs", "\"explorer.exe\"", 1,
     "gui-program: explorer.exe is GUI-subsystem, on user action only"),
    ("crates/srv/src/server/editor_handlers/file_io.rs", "\"open\"", 1,
     "not-windows: macOS/Linux/unix-only code path"),
    ("crates/srv/src/server/identity_auth_spawn_steps.rs", "&spawn_program", 1,
     "pty: portable-pty CommandBuilder, runs on a ConPTY pseudoconsole"),
    ("crates/srv/src/server/install_task.rs", "if cfg!(windows", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv/src/server/shell_handlers.rs", "&shell", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv/src/server/system_install_handlers.rs", "\"winget\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv/src/server/system_install_handlers.rs", "\"brew\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv/src/server/system_install_handlers.rs", "\"apt-cache\"", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv/src/server/system_install_handlers.rs", "&step.program", 1,
     "no-window: calls no_window()/creation_flags in this file"),
    ("crates/srv/src/server/voice.rs", "&cli", 1,
     "no-window: calls no_window()/creation_flags in this file"),
];

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rs_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// `Command::new(` must not match `AgentCommand::new(`: a hit preceded by an identifier character
/// is a different type. Comment lines are not spawns.
fn line_spawns(line: &str) -> bool {
    if line.trim_start().starts_with("//") {
        return false;
    }
    for marker in SPAWN_MARKERS {
        let mut from = 0;
        while let Some(idx) = line[from..].find(marker) {
            let at = from + idx;
            let prev_is_ident =
                at > 0 && line[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !prev_is_ident {
                return true;
            }
            from = at + marker.len();
        }
    }
    false
}

/// The text between `new(` and the first `,` or `)`.
fn program_of(line: &str) -> String {
    let Some(at) = line.find("new(") else { return "?".to_string() };
    let rest = &line[at + 4..];
    let end = rest.find([',', ')']).unwrap_or(rest.len());
    rest[..end].trim().to_string()
}

fn workspace_root() -> PathBuf {
    // CARGO_MANIFEST_DIR is <root>/crates/common.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn actual_inventory() -> BTreeMap<(String, String), usize> {
    let root = workspace_root();
    let mut map: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut walked = 0;
    for krate in CRATES {
        let mut files = Vec::new();
        rs_files(&root.join("crates").join(krate).join("src"), &mut files);
        walked += files.len();
        for file in files {
            let rel = file.strip_prefix(&root).unwrap_or(&file).to_string_lossy().replace('\\', "/");
            if SKIP_FILES.contains(&rel.as_str()) {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&file) else { continue };
            for line in src.lines() {
                if line_spawns(line) {
                    *map.entry((rel.clone(), program_of(line))).or_default() += 1;
                }
            }
        }
    }
    assert!(walked > 100, "source walk found only {walked} files; the walk is broken");
    map
}

#[test]
fn the_spawn_surface_matches_the_inventory_exactly() {
    let expected: BTreeMap<(String, String), usize> =
        SPAWN_INVENTORY.iter().map(|(f, p, c, _)| ((f.to_string(), p.to_string()), *c)).collect();
    assert_eq!(expected.len(), SPAWN_INVENTORY.len(), "duplicate (file, program) row in SPAWN_INVENTORY");
    let actual = actual_inventory();

    let mut problems = Vec::new();
    for (key, count) in &actual {
        match expected.get(key) {
            None => problems.push(format!("NEW spawn site: {} -> Command::new({}) x{count}", key.0, key.1)),
            Some(exp) if exp != count => problems.push(format!(
                "COUNT changed: {} -> Command::new({}): inventory says {exp}, source has {count}",
                key.0, key.1
            )),
            Some(_) => {}
        }
    }
    for key in expected.keys() {
        if !actual.contains_key(key) {
            problems.push(format!(
                "GONE: {} -> Command::new({}) is in the inventory but not in the source",
                key.0, key.1
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "The set of process spawns changed. For a new one, call `.no_window()` \
         (agentmux_common::win32::NoWindow) on it and add it to SPAWN_INVENTORY with a classification; \
         if you removed one, drop its row.\n{}",
        problems.join("\n")
    );
}

#[test]
fn every_row_is_classified_and_the_no_window_ones_hold_up() {
    let root = workspace_root();
    for (file, program, _, reason) in SPAWN_INVENTORY {
        assert!(
            CLASSES.iter().any(|c| reason.starts_with(c)),
            "{file} -> {program}: reason must start with one of {CLASSES:?}, got {reason:?}"
        );
        // A console program started by a test on a person's machine opens a window there too:
        // Windows Terminal is the default console, and one that exits with an error stays open.
        // So `git`, `sh` and `bash` get no `test:` or `mixed:` exemption; hide them or say they never run
        // on Windows.
        if matches!(program.trim_matches('"'), "git" | "sh" | "bash" | "&bash") {
            assert!(
                !reason.starts_with("test:") && !reason.starts_with("mixed:"),
                "{file} -> {program}: a git, sh or bash spawn is `no-window:` (a test helper hides it too) or                  `not-windows:`, never `test:` or `mixed:`; got {reason:?}"
            );
        }
        if reason.starts_with("no-window:") || reason.starts_with("mixed:") {
            let src = std::fs::read_to_string(root.join(file)).unwrap_or_default();
            assert!(
                src.contains(".no_window()") || src.contains("creation_flags("),
                "{file} -> {program} is classified `no-window:` but the file never calls `no_window()` or \
                 `creation_flags(`; a console window will flash on Windows"
            );
        }
    }
}
