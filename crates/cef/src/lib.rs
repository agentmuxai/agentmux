// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// AgentMux Host — Library entry point.
//
// This cdylib is the Windows DLL wrapper sandbox target (Phase 3, issue #1374).
// `bootstrap.exe` (renamed `agentmux-cef.exe`) loads this DLL and calls
// `RunWinMain` with a pre-initialized `cef_sandbox_info_t *` pointer, which we
// forward into `run()`.
//
// On non-Windows or sandbox-off builds, only the `[[bin]]` target is used;
// this file must still compile on those platforms.

mod app;
mod dev_home_check;
#[cfg(test)]
mod tls_test_init;
mod background_audit;
mod start_hidden;
mod browser_api;
mod browser_panes;
mod cdp_port;
mod client;
mod commands;
mod dev_authfile;
mod dev_mode;
mod ipc_forward;
mod drag_stash;
mod events;
mod health_signals;
mod ipc;
mod ipc_query;
mod launcher_event_bridge;
mod launcher_ipc;
// Not #[cfg]-gated at the mod-declaration level like macos_compat/macos_menu
// below — this module deliberately mixes OS-agnostic pure logic (unit tested on
// any host) with target_os = "linux"-gated OS interaction (gated within the file). See its own doc comment.
mod linux_sandbox;
mod logging;
mod parent_process;
mod srv_event_bridge;
mod srv_ipc;
mod memory_heartbeat;
mod memory_pressure;
mod browser_pane;
mod pane_backend;
mod credential_broker;
mod ssh_approval;
#[cfg(target_os = "windows")]
mod floating_pane;
mod input_owner;
mod reducer;
mod renderer_map;
mod saga_dispatch;
mod side_buttons;
mod sidecar;
mod state;
mod ui_tasks;
mod wrr;
#[cfg(target_os = "macos")]
mod macos_compat;
#[cfg(target_os = "macos")]
mod macos_menu;

use std::sync::Arc;

use cef::*;

/// Suppress the Windows "Application Error" / WER crash dialog so an unhandled
/// fault (a Chromium `LOG(FATAL)`, an `abort()`, a breakpoint) terminates the
/// process immediately instead of wedging it behind a modal the user must
/// dismiss. While that dialog is up the process is frozen and cannot be
/// auto-recovered. No-op off Windows. Spec:
/// docs/specs/SPEC_SERVICE_SUPERVISION_AND_RECOVERY_2026_05_20.md.
#[cfg(target_os = "windows")]
fn suppress_os_crash_dialogs() {
    use windows_sys::Win32::System::Diagnostics::Debug::{SetErrorMode, SEM_FAILCRITICALERRORS};
    use windows_sys::Win32::System::ErrorReporting::{WerSetFlags, WER_FAULT_REPORTING_NO_UI};
    // Process-wide; also covers the CEF subprocesses.
    unsafe {
        // Suppress the WER crash-dialog UI WITHOUT disabling WER itself —
        // SEM_NOGPFAULTERRORBOX would also kill WER/LocalDumps crash-dump
        // collection, the postmortem diagnostics this stability work needs.
        // WER_FAULT_REPORTING_NO_UI is the documented "no UI, keep
        // reports" path.
        let _ = WerSetFlags(WER_FAULT_REPORTING_NO_UI);
        // SEM_FAILCRITICALERRORS suppresses the critical-error handler
        // (e.g. "no disk in drive" popups) — unrelated to crash reporting.
        SetErrorMode(SEM_FAILCRITICALERRORS);
    }
}

#[cfg(not(target_os = "windows"))]
fn suppress_os_crash_dialogs() {}

/// Resolve CEF's `browser_subprocess_path` (the executable CEF spawns for
/// renderer / GPU / utility processes).
///
/// On a packaged macOS `.app`, return the dedicated `AgentMux Helper`
/// executable inside `Contents/Frameworks/AgentMux Helper.app` — re-execing
/// the main bundle binary for subprocesses is rejected by the macOS process
/// model (every child would inherit the main bundle's identity), which makes
/// the renderers crash-loop. When no Helper.app is present (dev: a bare binary
/// with no bundle) fall back to the current exe — self-reexec works there.
/// Windows/Linux always use the current exe (self-reexec is fine off-bundle).
#[cfg(target_os = "macos")]
fn resolve_browser_subprocess_path() -> String {
    let exe = std::env::current_exe().unwrap();
    // exe = AgentMux.app/Contents/MacOS/agentmux-cef
    // → AgentMux.app/Contents/Frameworks/AgentMux Helper.app/Contents/MacOS/AgentMux Helper
    if let Some(contents) = exe.parent().and_then(|macos| macos.parent()) {
        let helper = contents
            .join("Frameworks")
            .join("AgentMux Helper.app")
            .join("Contents")
            .join("MacOS")
            .join("AgentMux Helper");
        if helper.exists() {
            return helper.to_string_lossy().into_owned();
        }
    }
    exe.to_string_lossy().into_owned()
}

#[cfg(not(target_os = "macos"))]
fn resolve_browser_subprocess_path() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(|s| s.to_owned()))
        .unwrap_or_default()
}

/// True when a launcher is THIS host's actual parent process this run.
///
/// The launcher (which spawns the host directly) stamps
/// `AGENTMUX_LAUNCHER_PID` with its own pid; since we are its direct
/// child, that pid equals our `getppid()`. This distinguishes a fresh,
/// authoritative launcher hand-off from a STALE `AGENTMUX_BACKEND_WS`
/// inherited down the environment from a parent agentmux pane (whose
/// launcher pid will not match our real parent). Used only to relax the
/// dev-build "ignore the env hand-off" rule for launcher-driven `task dev`
/// (macOS/Linux Phase 1 launcher dev integration; Windows since #3868's
/// follow-up — before that a Windows dev host always spawned a SECOND srv
/// on the same data dir beside the launcher's).
#[cfg(unix)]
fn launcher_is_genuine_parent() -> bool {
    // SAFETY: getppid() takes no arguments, touches no memory, and is
    // documented as always succeeding.
    let ppid = unsafe { libc::getppid() };
    stamped_pid_is_parent(
        std::env::var("AGENTMUX_LAUNCHER_PID").ok().as_deref(),
        u32::try_from(ppid).ok(),
    )
}

#[cfg(windows)]
fn launcher_is_genuine_parent() -> bool {
    stamped_pid_is_parent(
        std::env::var("AGENTMUX_LAUNCHER_PID").ok().as_deref(),
        parent_process::parent_pid(),
    )
}

#[cfg(not(any(unix, windows)))]
fn launcher_is_genuine_parent() -> bool {
    false
}

/// `stamp` (the launcher's `AGENTMUX_LAUNCHER_PID`) names our actual
/// parent. No stamp, an unparsable one, or an unknown parent → false.
fn stamped_pid_is_parent(stamp: Option<&str>, parent_pid: Option<u32>) -> bool {
    match (stamp.and_then(|s| s.trim().parse::<u32>().ok()), parent_pid) {
        (Some(stamped), Some(parent)) => stamped == parent,
        _ => false,
    }
}

#[cfg(test)]
mod launcher_parent_tests {
    use super::stamped_pid_is_parent;

    #[test]
    fn matches_only_the_real_parent() {
        assert!(stamped_pid_is_parent(Some("4242"), Some(4242)));
        assert!(stamped_pid_is_parent(Some(" 4242\n"), Some(4242)));
        // A stamp inherited from a parent agentmux pane names some other process.
        assert!(!stamped_pid_is_parent(Some("4242"), Some(777)));
    }

    #[test]
    fn missing_or_bad_input_is_not_a_launcher_parent() {
        assert!(!stamped_pid_is_parent(None, Some(4242)));
        assert!(!stamped_pid_is_parent(Some(""), Some(4242)));
        assert!(!stamped_pid_is_parent(Some("-1"), Some(4242)));
        assert!(!stamped_pid_is_parent(Some("abc"), Some(4242)));
        assert!(!stamped_pid_is_parent(Some("4242"), None));
    }
}

/// Write this host's discovery file for test harnesses (see `dev_authfile`): the full `authkey.dev` for a dev build,
/// `instance.json` without a key or token for any other.
fn publish_discovery_file(app_state: &state::AppState, ipc_port: u16, is_dev: bool, debug_port: u16) {
    let endpoints = app_state.backend_endpoints.lock().clone();
    let auth_key = app_state.auth_key.lock().clone();
    let data_dir_path = std::path::PathBuf::from(app_state.version_data_dir.lock().clone().unwrap_or_default());
    let ipc_endpoint = format!("127.0.0.1:{}", ipc_port);
    let instance = format!("v{}", env!("CARGO_PKG_VERSION"));
    match dev_authfile::publish_discovery(
        is_dev,
        &data_dir_path,
        &auth_key,
        &endpoints.web_endpoint,
        &endpoints.ws_endpoint,
        &ipc_endpoint,
        &app_state.ipc_token,
        &instance,
        std::process::id(),
        debug_port,
    ) {
        Ok(p) => {
            if p.removed_leftover {
                tracing::info!("Removed a leftover authkey.dev from the data folder");
            }
            tracing::info!("Wrote discovery file: {}", p.path.display());
        }
        Err(e) => tracing::warn!("Failed to write discovery file: {}", e),
    }
}

/// Registers this host with srv (`host_ipc.Register`), then hands over the deep link the launcher started it with,
/// if any: srv checks a link's sender by the token just registered. Off the UI thread.
fn register_with_srv(app_state: &Arc<state::AppState>, runtime: &tokio::runtime::Runtime, ipc_port: u16) {
    let web_endpoint = app_state.backend_endpoints.lock().web_endpoint.clone();
    let auth_key = app_state.auth_key.lock().clone();
    let host_reg_secret = app_state.host_reg_secret.lock().clone();
    let state = app_state.clone();
    runtime.spawn_blocking(move || {
        client::register_ipc_with_backend(&web_endpoint, &auth_key, ipc_port, &state.ipc_token, &host_reg_secret);
        commands::deeplink_open::hand_over_launch_link(&state);
    });
}

/// Run the AgentMux host.
///
/// `windows_sandbox_info` is the `cef_sandbox_info_t *` created by
/// `bootstrap.exe` before loading this DLL (Windows + sandbox feature), or
/// `null_mut()` on all other platforms / sandbox-off builds.
pub fn run(windows_sandbox_info: *mut std::ffi::c_void) -> i32 {
    agentmux_common::secret_env::stash_startup_secrets(); // first: no child inherits them
    agentmux_common::tls_provider::install_ring_provider(); // reqwest 0.13 builds no client without it
    // Internal self-probe mode (Linux userns-sandbox detection) — must be
    // the very first check in this function, before anything else: a
    // probe-mode process does nothing but this one syscall and exits, so
    // none of the startup work below is relevant to it. See
    // linux_sandbox::run_internal_userns_probe_and_exit()'s doc comment.
    #[cfg(target_os = "linux")]
    if std::env::args().any(|a| a == linux_sandbox::INTERNAL_PROBE_USERNS_FLAG) {
        linux_sandbox::run_internal_userns_probe_and_exit();
    }
    // Same for the GL-renderer probe behind the hw-gl GPU tier: it only makes
    // a throwaway EGL context and exits (app::gl_probe).
    #[cfg(target_os = "linux")]
    if std::env::args().any(|a| a == app::gl_probe::INTERNAL_PROBE_GL_FLAG) {
        app::gl_probe::run_internal_gl_probe_and_exit();
    }
    commands::file_dialog_helper::run_and_exit_if_asked(); // the Linux file-dialog helper: shows one dialog, exits
    // Phase 0 (service supervision & recovery): suppress the Windows crash
    // modal so a fault terminates the process immediately instead of freezing
    // it behind an "Application Error" dialog. Must be the first statement —
    // set before anything can fault.
    suppress_os_crash_dialogs();
    dev_home_check::refuse_hand_started_dev_host(launcher_is_genuine_parent());

    // Set the DLL search path so CEF's runtime LoadLibrary calls (chrome_elf,
    // libEGL, libGLESv2, d3dcompiler_47, …) resolve against the directory that
    // actually holds libcef.dll. Two layouts exist:
    //
    //   Portable / installed: <root>/runtime/host.exe + libcef.dll alongside.
    //                         The launcher (agentmux-launcher) already sets
    //                         the path to <root>/runtime/ before spawning us;
    //                         this block is a no-op safety net for that mode.
    //
    //   Dev (`task dev`):     dist/cef-dev/agentmux-cef.exe + libcef.dll
    //                         alongside (flat layout). Taskfile launches the
    //                         host directly with no launcher, so nothing else
    //                         has set the DLL path. Without it, CEF's internal
    //                         LoadLibrary chain can fail and `cef::initialize`
    //                         returns 0 — the empty-chrome_debug.log mode.
    //
    // Fall back to the host's own directory whenever a runtime/ subdir isn't
    // present. Idempotent in portable mode (launcher set it first), correct
    // in dev mode.
    #[cfg(target_os = "windows")]
    {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let runtime_dir = dir.join("runtime");
                let dll_dir = if runtime_dir.exists() {
                    runtime_dir
                } else {
                    dir.to_path_buf()
                };
                unsafe {
                    use std::os::windows::ffi::OsStrExt;
                    let wide: Vec<u16> = dll_dir.as_os_str().encode_wide().chain(Some(0)).collect();
                    windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW(wide.as_ptr());
                }
            }
        }
    }

    // Tracing is initialized after the subprocess check below — browser process
    // gets dual file+stderr output; subprocesses exit before tracing is needed.

    // Escape hatch — read once here so both macOS subprocess sandbox init
    // (below) and the browser-process Settings construction share the same
    // value. Only mutated on the target_os = "linux" branch below.
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut force_no_sandbox = std::env::var("AGENTMUX_UNSAFE_NOSANDBOX")
        .map(|v| v.trim() == "1")
        .unwrap_or(false);

    // Linux-only, browser-process-only: proactively probe whether the
    // kernel-namespace sandbox will actually work BEFORE ever attempting
    // CefInitialize, and offer a one-time AppArmor fix (or an explicit,
    // visible downgrade) instead of letting a doomed init attempt trail
    // into the generic post-init-failure path further down (search this
    // file for "CEF initialization failed"). Must be skipped for
    // subprocess roles — CEF re-execs this same binary for every
    // renderer/GPU/utility process, and showing a dialog from one of
    // those would be wrong, and would multiply once per subprocess.
    // `--type=` is the same subprocess-detection pattern already used
    // twice further down in this function. No-op if the user already
    // opted out themselves (their explicit choice takes precedence, and
    // the probe would just be wasted work).
    // See docs/specs/SPEC_LINUX_SANDBOX_APPARMOR_USERNS_2026_08_23.md.
    #[cfg(all(target_os = "linux", feature = "sandbox"))]
    {
        let is_subprocess = std::env::args().any(|a| a.starts_with("--type="));
        if !is_subprocess && !force_no_sandbox {
            use linux_sandbox::SandboxDialogChoice;
            // Loop rather than a single check-then-act: re-probes at the
            // top of every iteration (so a successful relaunch — see
            // FixNow below — falls straight through without a dialog),
            // and a FAILED fix attempt loops back to re-show the dialog
            // instead of silently downgrading (reagent P1 on PR #2783 —
            // the user asked to FIX it, not to run without a sandbox;
            // never auto-disable on their behalf).
            while !linux_sandbox::probe_userns_available() {
                linux_sandbox::stop_if_nobody_can_answer();
                match linux_sandbox::show_userns_blocked_dialog() {
                    SandboxDialogChoice::FixNow => {
                        let helper = linux_sandbox::resolve_helper_script_path();
                        match linux_sandbox::run_pkexec_fix(&helper) {
                            Ok(()) => {
                                // AppArmor confinement attaches at exec()
                                // time only — this already-running process
                                // can never benefit from the
                                // newly-installed profile no matter what
                                // we do next (reagent P0 on PR #2783).
                                // Relaunch in place so the ENTIRE process
                                // tree (this process and every CEF
                                // subprocess it spawns) starts fresh under
                                // the new profile.
                                eprintln!(
                                    "AgentMux: sandbox fix installed — relaunching to apply it."
                                );
                                let exe = std::env::current_exe()
                                    .unwrap_or_else(|_| std::path::PathBuf::from("agentmux-cef"));
                                let args: Vec<String> = std::env::args().skip(1).collect();
                                use std::os::unix::process::CommandExt;
                                let err = std::process::Command::new(&exe).args(&args).envs(agentmux_common::secret_env::stashed()).exec();
                                // exec() replaces the process image and
                                // never returns on success — reaching here
                                // means it failed.
                                eprintln!(
                                    "AgentMux: relaunch failed after installing the fix ({err}) \
                                     — please start AgentMux again manually."
                                );
                                std::process::exit(1);
                            }
                            Err(e) => {
                                eprintln!("AgentMux: sandbox fix failed: {e}");
                                // Loop back to the dialog rather than
                                // falling through unsandboxed.
                            }
                        }
                    }
                    SandboxDialogChoice::ContinueWithoutSandbox => {
                        // SAFETY: single-threaded at this point in startup —
                        // before any additional threads (async runtime,
                        // CEF's own internal threads) have been spawned,
                        // and gated to the browser process only
                        // (subprocess roles never reach this branch) — no
                        // concurrent env reader exists yet for this
                        // mutation to race with.
                        unsafe {
                            std::env::set_var("AGENTMUX_UNSAFE_NOSANDBOX", "1");
                        }
                        force_no_sandbox = true;
                        // Keep the downgrade visible for the rest of the
                        // session (window title) — reagent/codex P2 on
                        // PR #2783.
                        linux_sandbox::RUNNING_UNSANDBOXED
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                        break;
                    }
                    SandboxDialogChoice::Cancel => {
                        std::process::exit(1);
                    }
                    SandboxDialogChoice::NoDialogToolAvailable => linux_sandbox::exit_no_dialog_tool(),
                }
            }
        }
    }

    // macOS sandbox availability: probe for libcef_sandbox.dylib to detect
    // whether we are running inside a packaged .app bundle. Two uses:
    //   1. Seatbelt init (subprocess only) — skip if dylib not reachable.
    //   2. no_sandbox flag to CefInitialize — must be 1 when not in bundle,
    //      otherwise CEF kills GPU/network/renderer with a sandbox error.
    //
    // The path is relative to current_exe().parent() and differs by role
    // because the Host and Helper processes live at different depths:
    //
    //   Host   — Contents/MacOS/AgentMux
    //            → ../Frameworks/Chromium Embedded Framework.framework/…
    //
    //   Helper — Contents/Frameworks/AgentMux Helper.app/Contents/MacOS/AgentMux Helper
    //            → ../../../Chromium Embedded Framework.framework/…
    //
    // In task dev neither path exists (flat dist/cef-dev/ tree), so the probe
    // returns false for both roles → sandbox skipped, no crash.
    #[cfg(all(target_os = "macos", feature = "sandbox"))]
    let macos_sandbox_available = {
        let is_subprocess = std::env::args().any(|a| a.starts_with("--type="));
        let rel: &str = if is_subprocess {
            "../../../Chromium Embedded Framework.framework/Libraries/libcef_sandbox.dylib"
        } else {
            "../Frameworks/Chromium Embedded Framework.framework/Libraries/libcef_sandbox.dylib"
        };
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(rel)))
            .map(|p| p.exists())
            .unwrap_or(false)
    };

    // Non-macOS / sandbox-off: define macos_sandbox_available as a no-op
    // placeholder so the no_sandbox computation below compiles on all targets.
    // On those targets cfg!(all(target_os="macos",feature="sandbox")) is false,
    // so the `&& !macos_sandbox_available` branch is never reached at runtime.
    #[cfg(not(all(target_os = "macos", feature = "sandbox")))]
    let macos_sandbox_available = true; // irrelevant — guarded by cfg!() in no_sandbox

    // macOS: initialize Seatbelt sandbox context BEFORE the CEF framework is
    // loaded. This is the order required by CEF (cefsimple/process_helper_mac.cc):
    //   1. cef_sandbox_initialize     ← here, before dlopen
    //   2. LoadInHelper / _library    ← CEF framework loaded within the sandbox
    //   3. CefExecuteProcess
    // Subprocess mode is detected from raw argv (--type=…) because cef::Args
    // cannot be parsed until after the framework is loaded. Browser process
    // skips this entirely — the host process is unsandboxed by design.
    #[cfg(all(target_os = "macos", feature = "sandbox"))]
    let _macos_sandbox = if std::env::args().any(|a| a.starts_with("--type="))
        && !force_no_sandbox
        && macos_sandbox_available
    {
        let raw = cef::args::Args::new();
        let mut s = cef::sandbox::Sandbox::new();
        s.initialize(raw.as_main_args());
        Some(s)
    } else {
        None
    };

    // macOS: load the CEF framework library explicitly.
    // For subprocesses this load happens within the Seatbelt policy established above.
    //
    // Timed locally (Instant, not IPC) because this happens before
    // connect_to_launcher runs — there's no live launcher connection yet
    // to report through. The duration is sent retroactively as soon as
    // the connection exists (see the report_startup_stage_* call right
    // after connect_to_launcher below). Reported for every process role
    // that reaches here (browser + subprocesses), but only the browser
    // process ever has a live COMMAND_TX to actually send through —
    // report_startup_stage_* silently no-ops otherwise, so no extra
    // role-gating is needed here.
    #[cfg(target_os = "macos")]
    let dlopen_started_at = std::time::Instant::now();
    #[cfg(target_os = "macos")]
    let _library = {
        let exe = std::env::current_exe().unwrap();
        // Inside a packaged .app, renderer/GPU/utility subprocesses run as the
        // bundled "AgentMux Helper" at
        // …/Contents/Frameworks/AgentMux Helper.app/Contents/MacOS/AgentMux Helper
        // — 4 levels below the framework — so it must resolve the framework via
        // the deeper `../../../../Frameworks/…` path (helper=true). The main
        // host (Contents/MacOS/) and the bare dev binary use `../Frameworks/…`
        // (helper=false). Detect the helper by its exe path; the main bundle
        // binary is never under Contents/Frameworks/. See
        // docs/specs/SPEC_MACOS_PACKAGING_2026_05_30.md.
        let is_helper = exe.to_string_lossy().contains(".app/Contents/Frameworks/");
        let loader = library_loader::LibraryLoader::new(&exe, is_helper);
        assert!(loader.load(), "Failed to load CEF framework");
        loader
    };
    #[cfg(target_os = "macos")]
    let dlopen_ms = dlopen_started_at.elapsed().as_millis() as u64;

    // Initialize the CEF API hash for version verification.
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);

    // Parse command-line arguments.
    let args = cef::args::Args::new();
    let Some(cmd_line) = args.as_cmd_line() else {
        eprintln!("agentmux-cef: Failed to parse command line arguments");
        std::process::exit(1);
    };

    // Detect subprocess mode: CEF injects --type=renderer|gpu-process|utility
    // for child processes. If --type is present, this is a subprocess.
    let type_switch = CefString::from("type");
    let is_browser_process = cmd_line.has_switch(Some(&type_switch)) != 1;

    // macOS 26 + dev build: ChromeWebAppShortcutCopierMain CHECK-aborts (SIGTRAP)
    // because the dev binary is not in a signed .app bundle.
    // --disable-features=MacAppCodeSignClone in on_before_command_line_processing
    // cannot prevent the spawn because the feature flag is checked before FeatureList
    // is initialized (same timing problem as MachPortRendezvous). Exit 0 immediately
    // for this subprocess type so the main process sees a "clean" failure and
    // continues without the code-sign clone (which is irrelevant for dev builds).
    // The main process logs "Failed to send Mojo invitation to web_app_shortcut_copier"
    // (harmless) and continues. This exit must happen BEFORE execute_process() which
    // calls ChromeWebAppShortcutCopierMain() and SIGTRAP-kills the subprocess.
    #[cfg(target_os = "macos")]
    if !is_browser_process {
        let pt = CefString::from(&cmd_line.switch_value(Some(&type_switch)));
        let pt_str = pt.to_string();
        if pt_str == "web-app-shortcut-copier" {
            eprintln!("agentmux-cef: intercepted web-app-shortcut-copier (dev build, not in .app bundle) — exiting 0");
            std::process::exit(0);
        }
    }

    let ret = execute_process( // runs a subprocess (exiting below); renderer_map.rs says why its app
        Some(args.as_main_args()),
        (!is_browser_process).then(renderer_map::SubprocessApp::new).as_mut(),
        windows_sandbox_info as *mut u8,
    );

    if is_browser_process {
        // Browser process: execute_process returns -1, we continue with initialization.
        assert_eq!(ret, -1, "execute_process should return -1 for browser process");
    } else {
        // Subprocess: execute_process returns the exit code.
        let process_type = CefString::from(&cmd_line.switch_value(Some(&type_switch)));
        eprintln!("agentmux-cef: subprocess exiting: type={}", process_type);
        assert!(ret >= 0, "execute_process failed for subprocess");
        std::process::exit(ret);
    }

    // -----------------------------------------------------------------------
    // Browser process initialization
    // -----------------------------------------------------------------------

    // Set the Application User Model ID before any UI is created. This lets
    // Windows group our windows under one pinned identity and is required for
    // the `DeleteTab` + per-HWND AppID treatment used by the full-instance /
    // sub-window model (see docs/specs/SPEC_MULTIWINDOW_TASKBAR_GROUPING.md).
    // Use a VERSION-STABLE ID — never embed the patch number or pinning forks.
    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
        let aumid: Vec<u16> = "AgentMuxCorp.AgentMux\0".encode_utf16().collect();
        let _ = SetCurrentProcessExplicitAppUserModelID(aumid.as_ptr());
    }

    let version = env!("CARGO_PKG_VERSION");

    // Read paths + mode from the launcher-injected env vars. Two
    // reachable configurations:
    //   a) Launcher-managed startup → env vars present, from_env()
    //      returns Some.
    //   b) Standalone `task dev` → env absent. We re-derive via
    //      `RuntimeMode::current` + `DataPaths::resolve` (symmetric
    //      with sidecar.rs::spawn_backend's fallback so they agree on
    //      the disk layout).
    let host_exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_default();
    // Dev builds NEVER inherit AGENTMUX_* env vars from a parent process.
    // `task dev` is routinely launched from inside an AgentMux terminal
    // pane, which means the child host inherits the parent instance's
    // AGENTMUX_DATA_DIR pointing at the parent's version-isolated dir.
    // Without this guard the dev build would resolve its data dir to the
    // running portable's path and trip CEF's process-singleton lock,
    // routing every "open" back to the existing window — the user would
    // never see the dev code run. Path-based detection is authoritative
    // for dev builds; for installed/portable we still honor the
    // launcher-provided env (it's the launcher's job to publish them).
    let common_paths = if agentmux_common::is_dev_build_exe(&host_exe_dir) {
        let mode = agentmux_common::RuntimeMode::current_path_only(&host_exe_dir);
        // resolve_path_only mirrors current_path_only's env-isolation:
        // ignore inherited AGENTMUX_CHANNEL so a dev host launched from
        // inside a parent agentmux instance doesn't redirect into the
        // parent's channel (would trip the channel single-instance lock).
        agentmux_common::DataPaths::resolve_path_only(version, &mode).ok()
    } else {
        agentmux_common::DataPaths::from_env().or_else(|| {
            let mode = agentmux_common::RuntimeMode::current(&host_exe_dir);
            agentmux_common::DataPaths::resolve(version, &mode).ok()
        })
    };
    let is_dev = match &common_paths {
        Some(p) => matches!(p.mode, agentmux_common::RuntimeMode::Dev { .. }),
        None => false,
    };

    let (data_dir, log_dir) = match &common_paths {
        Some(p) => (p.cef_cache_dir.clone(), p.logs_dir.clone()),
        None => {
            // Both env-read AND fallback resolution failed (no home
            // dir on disk, or platform unsupported). Use a degraded
            // path so log init at least works; the runtime-startup
            // check below will surface the underlying error.
            (
                std::path::PathBuf::from("."),
                dirs::home_dir()
                    .unwrap_or_default()
                    .join(".agentmux")
                    .join("logs"),
            )
        }
    };
    std::fs::create_dir_all(&data_dir).ok();

    // Initialize dual-output tracing: rolling log file + stderr.
    // The log file guard must live for the entire process to ensure flushing.
    let _log_guard = logging::init_logging(&log_dir);
    commands::store_restart::at_startup(common_paths.as_ref());

    tracing::info!(
        version,
        runtime_mode = ?common_paths.as_ref().map(|p| p.mode.to_env_string()),
        data_dir = %data_dir.display(),
        log_dir = %log_dir.display(),
        "Initializing CEF browser process"
    );

    // macOS 26 Tahoe compat: CEF 146 calls private NSApplication selectors
    // (e.g. `isHandlingSendEvent`, `isSendingEvent`) during NSDraggingSession
    // setup. Apple removed them in macOS 26, so the calls go through
    // `___forwarding___`, find nothing, and `objc_exception_throw` fires —
    // AppKit's default uncaught-exception handler then calls `_objc_terminate`
    // and the host dies (EXC_BREAKPOINT / SIGTRAP on CrBrowserMain). Inject
    // `+[NSApplication resolveInstanceMethod:]` to add typed stubs *before*
    // the forwarding machinery is entered. Must run before `cef::initialize`.
    // See docs/specs/SPEC_MACOS_TEAROFF_STABILITY_2026_05_29.md and PR #403.
    #[cfg(target_os = "macos")]
    unsafe { macos_compat::patch_nsapp_unrecognized_selector() };

    // macOS tear-off polish: suppress AppKit's native drag slide-back
    // ("poof" / fly-back-to-origin) animation. When a pane/tab is torn
    // off, the pointer is released OUTSIDE any DOM drop target (the new
    // floating window is created on mouseup), so blink hands AppKit
    // NSDragOperationNone and AppKit animates the drag image sliding
    // back into the source window — the very "rejection" animation the
    // tear-off is trying to avoid. `preventUnhandled` (PR #1186) only
    // covers in-document drops, not this out-of-window case. Disable the
    // session-level animation flag globally; we never want a
    // drop-rejected slide-back anywhere in the app.
    #[cfg(target_os = "macos")]
    unsafe { macos_compat::disable_macos_drag_slideback() };

    // Name the app early (sets CFBundleName on the main bundle, which AppKit
    // may read when it first builds a menu). Also re-run post-init below, since
    // Chromium can reset the process name during cef::initialize.
    // NOTE: CFBundleIdentifier is NOT set here (pre-init) — setting it before
    // cef::initialize triggers MacAppCodeSignClone which SIGTRAP-crashes dev builds.
    #[cfg(target_os = "macos")]
    unsafe { macos_compat::set_macos_app_display_name_pre_init() };

    // Phase B.6 (post-fix): the named-pipe bind in the launcher is
    // the AUTHORITATIVE single-instance lock — a second launcher
    // hits ERROR_ACCESS_DENIED and never reaches the host. We still
    // publish `<launcher-shared-data-dir>/ipc-port` (port:token) so
    // the second launcher can FORWARD an `open_new_window` request
    // to the existing instance over HTTP and exit silently — the
    // legacy forwarding UX users expect when double-clicking the
    // exe twice. The pipe-bind-first ordering closes the stale-state
    // defect (gap #8 in
    // docs/specs/ANALYSIS_WINDOW_PROCESS_STATE_INVENTORY_2026_04_27.md):
    // a stale ipc-port file from a hard crash is irrelevant on the
    // FIRST-instance path because pipe-bind succeeds and the file is
    // overwritten; on the SECOND-instance path the live first
    // instance wrote a fresh port:token, so forwarding lands.
    //
    // CRITICAL: write the port file at the LAUNCHER-shared data dir
    // (`AGENTMUX_DATA_DIR`, == `paths.data_dir` in the launcher), NOT
    // the host-local CEF cache dir (`<portable>/data/cef/`). The two
    // diverge in portable mode (cef cache is one level deeper) and
    // the launcher's `forward_open_new_window` reads the launcher-
    // shared path. Falls back to the cef cache dir only when the env
    // is unset (`task dev` mode without launcher), where forwarding
    // wouldn't be wired anyway.
    // Dev builds inherit AGENTMUX_DATA_DIR from the parent pane they were
    // launched from. Writing ipc-port there would overwrite the parent
    // instance's port:token and break its single-instance forwarding.
    // That hazard is real ONLY when no launcher spawned us; see
    // `port_file_dir` for why the launcher's presence is the deciding
    // factor rather than "is this a dev build".
    let port_file_dir = port_file_dir(
        std::env::var_os("AGENTMUX_IPC_HASH").is_some_and(|h| !h.is_empty()),
        std::env::var_os("AGENTMUX_DATA_DIR").map(std::path::PathBuf::from),
        agentmux_common::is_dev_build_exe(&host_exe_dir),
        &data_dir,
    );
    let _ = std::fs::create_dir_all(&port_file_dir);
    // Use a version-scoped filename so two concurrent release versions
    // don't overwrite each other's port file (codex P1 on #1227).
    // AGENTMUX_IPC_HASH is set by the launcher to hash(data_dir, version).
    let port_file_name = std::env::var("AGENTMUX_IPC_HASH")
        .ok()
        .filter(|h| !h.is_empty())
        .map(|h| format!("ipc-port-{}", h))
        .unwrap_or_else(|| "ipc-port".to_string());
    let port_file = port_file_dir.join(&port_file_name);

    // Create shared application state.
    let app_state = Arc::new(state::AppState::default());

    // Start tokio runtime for async operations (IPC server, sidecar management).
    let runtime = tokio::runtime::Runtime::new().expect("Failed to create tokio runtime");

    // Install the runtime Handle into browser_pane::auth so the
    // CEF `get_auth_credentials` callback (which runs on CEF's IO
    // thread) can spawn the parked-auth TTL timer. A bare
    // `tokio::spawn` there would panic with "there is no reactor
    // running" because that thread has no `Handle::current()`.
    browser_pane::auth::set_runtime_handle(runtime.handle().clone());

    // Same rationale, for the credential broker's async orchestration
    // (and the approval registry's TTL timer, which shares this handle) —
    // see `credential_broker::set_runtime_handle`'s doc comment.
    credential_broker::set_runtime_handle(runtime.handle().clone());

    // Lets the approval registry's TTL timer close an expired approval's
    // subwindow. It holds `window_id` strings and nothing else by design, and
    // its timer task has neither `AppState` nor a window handle — without
    // this, a timed-out approval left a dead, unresponsive window open until
    // the human closed it by hand (reagent P2 on PR #2824).
    {
        let closer_state = app_state.clone();
        credential_broker::set_window_closer(move |window_id: &str| {
            if let Err(e) = commands::window::close_window_by_label(
                &closer_state,
                &serde_json::json!({ "label": window_id }),
            ) {
                tracing::warn!("[credential-broker] failed to close approval window {window_id}: {e}");
            }
        });
    }

    // Start the IPC HTTP server and get the assigned port.
    let ipc_port = runtime.block_on(ipc::start_ipc_server(app_state.clone()));
    *app_state.ipc_port.lock() = ipc_port;

    tracing::info!("IPC server started on port {}", ipc_port);
    agentmux_common::test_offscreen::begin("host");

    // Phase B.2: connect to launcher's named-pipe IPC (if launcher
    // is in the loop) so the launcher can route Commands and Events
    // through us. The handle is held in main scope for the host's
    // lifetime — dropping it closes the pipe (logged by launcher).
    // Failure to connect is non-fatal in B.2 (host can still run);
    // B.5+ will tighten when the host depends on IPC for state.
    //
    // Env-isolation guard: a dev build inheriting
    // `AGENTMUX_LAUNCHER_PIPE` from a parent AgentMux pane (e.g. a
    // shell inside an active pane that re-invokes the host directly)
    // would otherwise connect to that parent's launcher pipe and
    // route its host events into the parent's launcher state.
    //
    // Discriminator: connect when our parent process IS the launcher
    // (production portable, installed build, OR post-#SPEC_LAUNCHER_DEV_INTEGRATION
    // `task dev` which spawns the host via the launcher). Skip when
    // it isn't.
    //
    // Older path-only guard (`is_dev_build_exe`) over-fired in dev
    // mode after launcher integration shipped — see
    // docs/specs/SPEC_DEV_MODE_LAUNCHER_IPC_2026_05_16.md.
    let parent_is_launcher = parent_process::parent_is_agentmux_launcher();
    let should_connect_launcher = match parent_is_launcher {
        Some(true) => true,
        Some(false) => false,
        // Parent detection failed — fall back to the path-based guard
        // so production builds still connect (they would otherwise
        // silently lose the launcher IPC) and dev builds still skip.
        None => !agentmux_common::is_dev_build_exe(&host_exe_dir),
    };
    let _launcher_ipc = if should_connect_launcher {
        runtime.block_on(launcher_ipc::connect_to_launcher(app_state.clone()))
    } else {
        None
    };

    // Report the CEF framework dlopen timing now that a launcher
    // connection exists (it didn't when dlopen actually happened, above).
    // Sent as a StageBegin+StageEnd pair with the already-elapsed
    // duration on the End message — the launcher's splash renders this
    // like any other completed stage. No-op if _launcher_ipc is None
    // (dev:standalone, or this is a subprocess role that never connects).
    #[cfg(target_os = "macos")]
    {
        launcher_ipc::report_startup_stage_begin("dlopen", "Load CEF library");
        launcher_ipc::report_startup_stage_end("dlopen", dlopen_ms, "ok", None);
    }

    // Phase E.2c.5a — connect to the srv reducer's pipe. Forwards
    // srv events (workspace / tab / block lifecycle) to every
    // top-level renderer via the JS bridge. Renderer-side handler
    // (`window.__agentmux_srv_event`) lands in E.2c.5b. Non-fatal
    // if absent: `AGENTMUX_SRV_PIPE_PATH` is only set on the srv
    // child by the launcher (`crates/launcher/src/srv_spawner.rs`),
    // not on the host spawn — so today the host never has the env
    // var and `connect_to_srv` (`srv_ipc.rs`) short-circuits to None at
    // its env-var check. Path-based dev guard is the right gate
    // for this branch; restoring full srv-IPC parity in dev needs
    // the launcher to propagate the env var to the host first.
    // See spec §11 of SPEC_DEV_MODE_LAUNCHER_IPC_2026_05_16.md.
    let _srv_ipc = if agentmux_common::is_dev_build_exe(&host_exe_dir) {
        None
    } else {
        runtime.block_on(srv_ipc::connect_to_srv(app_state.clone()))
    };

    // Phase B.1: if launcher already spawned srv (the normal portable
    // / installed path post-PR-#570 + B.1), populate state from the
    // env vars launcher set — no need to re-spawn srv. Falls back to
    // spawn_backend() ONLY when env vars are absent (`task dev` mode
    // where the host runs without the launcher).
    //
    // Spawn the backend sidecar SYNCHRONOUSLY — block until it
    // signals ready (AGENTMUXSRV-ESTART) before creating the browser
    // window. This eliminates the race condition where CEF loads the
    // frontend before the backend is available, which causes a "raw
    // browser" appearance on slow machines or first launch.
    let backend_ready = runtime.block_on(async {
        // Dev builds inherit AGENTMUX_BACKEND_WS from the parent pane.
        // Consuming it would connect to the parent's srv instead of
        // spawning our own, so the dev frontend runs against the wrong
        // (parent's) backend and no dev-version srv is ever started.
        //
        // EXCEPTION (launcher-driven `task dev` on every platform —
        // SPEC_LAUNCHER_MACOS_DEV_INTEGRATION_2026_05_30 for macOS/Linux,
        // Windows since #3868's follow-up): when a launcher
        // is our GENUINE parent this run (it stamped AGENTMUX_LAUNCHER_PID
        // with its pid == our getppid), the env it set is fresh + ours —
        // adopt its launcher-owned srv instead of double-spawning. The
        // getppid match can't be satisfied by a value merely inherited
        // down the env from a parent pane, so `task dev:standalone`
        // (direct host invoke) still spawns its own srv.
        let launcher_provided = if !sidecar::may_adopt_launcher_backend(&host_exe_dir) {
            None
        } else {
            sidecar::use_launcher_endpoints(&app_state)
        };
        // Captured before the match below consumes launcher_provided by value.
        // Phase 0f: distinguishes which path result.pending_migrations came
        // from, so we know when it's safe to trust a 0.
        let is_host_owned_spawn = launcher_provided.is_none();
        let result = match launcher_provided {
            Some(Ok(r)) => {
                tracing::info!(
                    "Using launcher-provided backend endpoints: ws={} web={} pid={}",
                    r.ws_endpoint,
                    r.web_endpoint,
                    r.instance_id
                );
                Ok(r)
            }
            Some(Err(e)) => {
                tracing::error!(
                    "Launcher set AGENTMUX_BACKEND_WS but env was malformed: {} — refusing to fall back to spawn_backend (would fight launcher's srv)",
                    e
                );
                Err(e)
            }
            None => {
                tracing::info!("No launcher-provided backend env (dev mode) — spawning srv ourselves");
                sidecar::spawn_backend(&app_state).await
            }
        };
        match result {
            Ok(result) => {
                {
                    let mut endpoints = app_state.backend_endpoints.lock();
                    endpoints.ws_endpoint = result.ws_endpoint.clone();
                    endpoints.web_endpoint = result.web_endpoint.clone();
                }
                // On the host-owned spawn_backend path, result.pending_migrations
                // is the authoritative signal for THIS spawn — always trust it,
                // including 0, so a stale nonzero count cached from an earlier
                // spawn in this process's lifetime (e.g. before a restart) gets
                // cleared on a clean re-spawn instead of sticking forever
                // (Phase 0f, docs/specs/SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03.md
                // §1.6/F8). On the launcher path use_launcher_endpoints always
                // returns 0 here (meaningless stub) and the real count was
                // already seeded into AppState from AGENTMUX_PENDING_MIGRATIONS
                // at construction time — only ever overwrite it with a
                // genuinely positive value, never clobber it with this stub 0.
                if is_host_owned_spawn || result.pending_migrations > 0 {
                    *app_state.pending_migrations.lock() = result.pending_migrations;
                }
                tracing::info!(
                    "Backend ready: ws={} web={}",
                    result.ws_endpoint,
                    result.web_endpoint
                );
                true
            }
            Err(e) => {
                tracing::error!("Failed to set up backend: {}", e);
                false
            }
        }
    });

    if !backend_ready {
        tracing::error!("Backend failed to start — exiting");
        std::process::exit(1);
    }

    // Dev-only: write authkey.dev so external test harnesses can call
    // the service API without polling logs or driving the UI. Gate is
    // Pick a FREE remote-debugging port instead of a fixed one: AgentMux runs
    // many instances in parallel (isolation I1–I6), so a hardcoded port collides
    // (WSAEADDRINUSE / 0x2740) and the 2nd+ instance gets no DevTools server →
    // the browser DOM API (`/agentmux/browser/*`) can't connect. Prefer the
    // conventional port (9223 dev / 9222 release) for muscle memory; fall back to
    // an OS-assigned free port. Store the ACTUAL port so `browser_api` targets
    // it. SPEC_CEF_LOG_ROBUSTNESS_2026_06_20.md §2.
    //
    // Off entirely in release builds unless AGENTMUX_CDP_PORT opts in
    // (#3681): the server is unauthenticated on a loopback every local user
    // shares, and nothing in the app needs it — the browser API is in-process
    // now. `debug_port == 0` means "no server"; CEF treats a 0
    // `remote_debugging_port` the same way. See `cdp_port`.
    let requested = cdp_port::requested_cdp_port(
        is_dev,
        std::env::var(cdp_port::CDP_PORT_ENV).ok().as_deref(),
    );
    let debug_port: u16 = match requested {
        None => 0,
        Some(preferred) => {
            use std::net::TcpListener;
            if TcpListener::bind(("127.0.0.1", preferred)).is_ok() {
                preferred
            } else {
                TcpListener::bind(("127.0.0.1", 0))
                    .and_then(|l| l.local_addr())
                    .map(|a| a.port())
                    .unwrap_or(preferred)
            }
        }
    };
    *app_state.debug_port.lock() = debug_port;
    match requested {
        Some(preferred) => tracing::info!("CEF remote-debugging port: {} (preferred {})", debug_port, preferred),
        None => tracing::info!(
            "CEF remote-debugging server off (set {}=<port> to enable it)",
            cdp_port::CDP_PORT_ENV
        ),
    }

    // Resolved BEFORE authkey.dev is written, so the file can publish it.
    // Tooling used to hardcode 9222/9223, which silently targets whichever
    // instance won the race rather than the one the caller meant — an agent
    // attached a debugger to a DIFFERENT running instance that way. A
    // well-known constant cannot identify an instance; the per-instance file
    // can. See docs/specs/SPEC_INSTANCE_DISCOVERY_FOR_TOOLING_2026_09_17.md.
    // A dev build writes authkey.dev (instance key and host token) for its test
    // harnesses; an installed or portable build writes instance.json (endpoints,
    // pid, version, debug port) and removes a leftover authkey.dev. See dev_authfile.
    publish_discovery_file(&app_state, ipc_port, is_dev, debug_port);

    // Push this host's ipc_port/ipc_token to srv (host_ipc.Register) so
    // srv can proxy /api/v1/ui/{screenshot,click,query} (agent-facing UI
    // automation) to this host's /agentmux/browser/* routes. Must run
    // after backend_endpoints.web_endpoint is known (just above) — see
    // SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18.md. Runs off
    // the UI thread via spawn_blocking (raw-TCP, synchronous, same as
    // every other client::helpers call) so a slow/unreachable srv can't
    // stall startup.
    register_with_srv(&app_state, &runtime, ipc_port);

    // Create the App handler with state.
    let mut cef_app = app::AgentMuxApp::new(app_state.clone(), ipc_port);

    // Resolve resource directories for portable layout. In portable
    // mode the CEF host is IN runtime/, so resources are flat
    // alongside it. In dev mode they are also flat in dist/cef-dev/.
    // Reuses `host_exe_dir` from the startup mode-detection block.
    //
    // macOS is the exception: Chromium ships icudtl.dat + the .pak
    // files + locales inside the framework bundle's `Resources/`
    // directory, not flat next to the binary. cef-rs's LibraryLoader
    // already finds the framework via `../Frameworks/...`; we point
    // CefSettings at the same place so Chromium's icu_util loader,
    // pack loader, and locale loader resolve correctly. See
    // docs/specs/SPEC_MACOS_CEF_FRAMEWORK_BUNDLING_2026_05_28.md.
    let runtime_dir = host_exe_dir.join("runtime");
    let base_dir = if runtime_dir.exists() {
        runtime_dir
    } else {
        host_exe_dir.clone()
    };
    #[cfg(not(target_os = "macos"))]
    let (resources_path, locales_path) = (base_dir.clone(), base_dir.join("locales"));
    #[cfg(target_os = "macos")]
    let (framework_path, resources_path, locales_path) = {
        let framework = base_dir
            .join("..")
            .join("Frameworks")
            .join("Chromium Embedded Framework.framework");
        let resources = framework.join("Resources");
        (framework, resources.clone(), resources)
    };
    let resources_dir = CefString::from(resources_path.to_str().unwrap_or(""));
    let locales_dir = CefString::from(locales_path.to_str().unwrap_or(""));
    #[cfg(target_os = "macos")]
    let framework_dir = CefString::from(framework_path.to_str().unwrap_or(""));

    // Reuse data_dir from single-instance check as CEF cache path.
    // Remove stale lockfile from a previous killed run.
    let lockfile = data_dir.join("lockfile");
    if lockfile.exists() {
        tracing::warn!("Removing stale CEF lockfile: {}", lockfile.display());
        let _ = std::fs::remove_file(&lockfile);
    }
    browser_pane::profile_carry::prepare(&data_dir); // logs it; carries the last version's profiles
    let cache_dir = CefString::from(browser_pane::identity::canonical_dir(&data_dir).to_str().unwrap_or("")); // CEF compares it as text with profile folders
    // Expose root_cache_path. Secondary windows share the default context
    // (`commands::secondary_window_request_context`) and create nothing under
    // it, but the legacy-litter sweep below and future consumers still need
    // the resolved path.
    *app_state.cef_cache_dir.lock() = Some(cache_dir.to_string());
    // Remove dirs left by the earlier isolated-context path schemes
    // (`browser-contexts/`, `ctx-*`) — labels are per-run UUIDs, so they can
    // never be referenced again. SPEC_CEF_LOG_ROBUSTNESS_2026_06_20.md §1.6.
    crate::commands::cleanup_legacy_context_dirs(&data_dir.to_string_lossy());

    // Configure CEF settings.

    // Route CEF's internal Chromium logging into our log dir alongside the
    // tracing-subscriber file. Without this, init failures leave an empty
    // chrome_debug.log in the cache dir and we have nothing to read. INFO is
    // verbose enough to expose load-library / resource problems but quiet
    // enough not to swamp the file in normal operation.
    let cef_log_path = log_dir.join("cef-debug.log");
    let cef_log_file = CefString::from(cef_log_path.to_str().unwrap_or(""));

    if force_no_sandbox {
        tracing::warn!(
            "AGENTMUX_UNSAFE_NOSANDBOX=1: renderer sandbox disabled. \
             Only use in environments where namespace/Seatbelt sandbox is known-incompatible."
        );
    }

    // Sandbox active on macOS (Seatbelt via libcef_sandbox.dylib), Linux
    // (kernel namespace isolation), and Windows (bootstrap.exe DLL wrapper,
    // Phase 3) when built with `--features sandbox` (the default).
    // Escape hatch: AGENTMUX_UNSAFE_NOSANDBOX=1 disables on all platforms.
    let no_sandbox: i32 = if cfg!(not(feature = "sandbox"))
        || force_no_sandbox
        || cfg!(all(target_os = "macos", feature = "sandbox")) && !macos_sandbox_available
    {
        1
    } else {
        0
    };

    let settings = Settings {
        no_sandbox,
        // ARGB: alpha=0 → SK_AlphaTRANSPARENT → triggers the transparency
        // cascade in the patched libcef.so (see cef commits b921ffe18 +
        // 68e0dc668). The CSS layer's rgba(_,_,_,<1) body bg then composites
        // with the desktop instead of being clamped to opaque white.
        // Pair: BrowserSettings.background_color must also be 0 (app/mod.rs
        // sets it so only for alpha-capable windows).
        // Pair: WindowDelegate must return is_frameless=true (already does
        // for the main window).
        // Spec: docs/research/cef-transparency-research-2026-05-10.md.
        background_color: 0x00000000,
        remote_debugging_port: debug_port as i32,
        root_cache_path: cache_dir,
        resources_dir_path: resources_dir,
        locales_dir_path: locales_dir,
        // macOS-only: tell CEF where the framework bundle lives so it can
        // resolve icudtl.dat, *.pak, and helper-process binaries through
        // NSBundle. Without this, Chromium's icu_util loader looks via
        // [NSBundle mainBundle] (the host exe's pseudo-bundle) which has
        // no Resources/ and fails with "icudtl.dat not found in bundle".
        #[cfg(target_os = "macos")]
        framework_dir_path: framework_dir,
        log_file: cef_log_file,
        log_severity: LogSeverity::INFO,
        // CEF subprocess (renderer, GPU, utility) executable. On a packaged
        // macOS .app this is the dedicated "AgentMux Helper" (distinct bundle
        // id, LSUIElement) — re-execing the main bundle binary is rejected by
        // the macOS process model and the renderers crash-loop. In dev (bare
        // binary, no Helper.app) and on Windows/Linux it's the current exe
        // (self-reexec, which works there). See
        // docs/specs/SPEC_MACOS_PACKAGING_2026_05_30.md.
        browser_subprocess_path: CefString::from(resolve_browser_subprocess_path().as_str()),
        ..Default::default()
    };

    // Initialize CEF.
    // CefInitialize returns 1 on success and 0 either on real init failure OR
    // on "normal early exit" (process singleton, command-line forward, etc).
    // We can only tell the two apart by calling cef_get_exit_code() and
    // matching against cef_resultcode_t. Treat NORMAL_EXIT* codes as a clean
    // exit; everything else is a real failure that we surface via panic.
    // Common early-exit codes (cef_resultcode_t):
    //   0  CEF_RESULT_CODE_NORMAL_EXIT
    //   24 CEF_RESULT_CODE_NORMAL_EXIT_PROCESS_NOTIFIED  ← singleton relaunch
    //   36 CEF_RESULT_CODE_NORMAL_EXIT_PACK_EXTENSION_SUCCESS
    //   38 CEF_RESULT_CODE_NORMAL_EXIT_AUTO_DE_ELEVATED
    // Live-reportable on every platform: connect_to_launcher (above)
    // always runs before cef::initialize, so a launcher connection
    // exists by this point wherever one exists at all. No-op if it
    // doesn't (dev:standalone, subprocess roles).
    let cef_init_started_at = std::time::Instant::now();
    launcher_ipc::report_startup_stage_begin("cef_init", "CEF initialize");
    #[cfg(target_os = "windows")]
    commands::drop_source_wrap::install();
    let init_result = initialize(
        Some(args.as_main_args()),
        Some(&settings),
        Some(&mut cef_app),
        windows_sandbox_info as *mut u8,
    );
    if init_result != 1 {
        let exit_code = get_exit_code();
        // Sidecar was spawned before cef_initialize(); std::process::exit()
        // bypasses the normal shutdown block, so kill it here first.
        {
            let mut sidecar = app_state.sidecar_child.lock();
            if let Some(ref mut child) = *sidecar {
                tracing::info!("CEF early exit: killing backend sidecar before exit");
                let _ = child.kill();
            }
        }
        match exit_code {
            0 | 24 | 36 | 38 => {
                // `data_dir` (logged once already, above, as "CEF cache
                // dir") is the CEF profile directory whose own
                // SingletonLock is the most common real cause of this path
                // (exit_code 24 specifically = NORMAL_EXIT_PROCESS_NOTIFIED,
                // i.e. singleton relaunch) — printing it here turns "why did
                // this silently exit" into something directly inspectable
                // (e.g. `fuser`/`lsof` on this path) instead of requiring a
                // source read to rediscover it. See
                // docs/specs/SPEC_DEV_INSTANCE_ISOLATION_DIAGNOSTICS_2026_09_19.md.
                tracing::info!(
                    exit_code,
                    data_dir = %data_dir.display(),
                    "CEF early exit (process singleton or similar) — exiting cleanly"
                );
                std::process::exit(0);
            }
            _ => {
                tracing::error!(
                    exit_code,
                    "CEF initialization failed; see ~/.agentmux/logs/cef-debug.log for details"
                );
                // Surface a user-facing error instead of a silent splash-then-exit.
                // The most common cause is a bundled CEF runtime whose version does
                // not match the linked `cef` crate (e.g. a stale libcef.dll) — that
                // path logs "Request for unsupported CEF API version NNNNN" to
                // cef-debug.log and would otherwise just vanish after the splash.
                // See docs/specs/SPEC_WINDOWS_CEF_BUNDLE_VERSION_INTEGRITY_2026_06_03.md.
                #[cfg(target_os = "windows")]
                {
                    use windows_sys::Win32::UI::WindowsAndMessaging::{
                        MessageBoxW, MB_ICONERROR, MB_OK,
                    };
                    let title: Vec<u16> =
                        "AgentMux — startup failed\0".encode_utf16().collect();
                    let body = format!(
                        "AgentMux couldn't start its browser engine (CEF init failed, code {}).\n\n\
                         This usually means the bundled browser runtime is incompatible with this \
                         build — for example a stale or mismatched libcef.dll from an incomplete build.\n\n\
                         Details were written to:\n    %USERPROFILE%\\.agentmux\\logs\\cef-debug.log\n\n\
                         If you built this locally, run:  task clean:cef && task build:host",
                        exit_code
                    );
                    let body_w: Vec<u16> =
                        body.encode_utf16().chain(std::iter::once(0)).collect();
                    // SAFETY: null parent HWND with valid NUL-terminated wide strings.
                    unsafe {
                        MessageBoxW(
                            std::ptr::null_mut(),
                            body_w.as_ptr(),
                            title.as_ptr(),
                            MB_OK | MB_ICONERROR,
                        );
                    }
                }
                // Linux sibling of the Windows MessageBoxW block above — same
                // reasoning: the web frontend can't render an error here since
                // the host itself failed to start. This is the safety net for
                // CEF init failures OTHER than the userns-sandbox-blocked case
                // (that one is caught proactively, before ever reaching this
                // init call — see the probe near the top of this function).
                // Uses zenity/kdialog like linux_sandbox's dialog, but this is
                // a plain info dialog (no privileged fix to offer here, unlike
                // the userns case — this covers genuinely unknown failures).
                #[cfg(target_os = "linux")]
                {
                    let body = format!(
                        "AgentMux couldn't start its browser engine (CEF init failed, code {exit_code}).\n\n\
                         Details were written to:\n    ~/.agentmux/logs/cef-debug.log\n\n\
                         If this mentions a sandbox/userns/AppArmor error, see docs/linux.md."
                    );
                    let title = "AgentMux — startup failed";
                    let shown = std::process::Command::new("zenity")
                        .args(["--error", "--title", title, "--text", &body])
                        .status()
                        .map(|s| s.success() || s.code() == Some(1)) // zenity --error exits 1 on plain dismiss
                        .unwrap_or(false)
                        || std::process::Command::new("kdialog")
                            .args(["--title", title, "--error", &body])
                            .status()
                            .map(|s| s.success())
                            .unwrap_or(false);
                    if !shown {
                        eprintln!("{title}\n\n{body}");
                    }
                }
                std::process::exit(exit_code);
            }
        }
    }

    launcher_ipc::report_startup_stage_end(
        "cef_init",
        cef_init_started_at.elapsed().as_millis() as u64,
        "ok",
        None,
    );
    let denied = agentmux_common::process_hardening::deny_memory_access(false);
    tracing::info!("CEF initialized, entering message loop; memory access denied to other processes: {denied}");
    // Claim a Dock tile, THEN paint the icon onto it. A bare Mach-O launched
    // outside an `.app` bundle (both `task dev` direct-invoke and the launcher
    // flat layout) defaults to a background/accessory activation policy — no
    // Dock tile, no menu bar — so the AgentMux instance never shows in the
    // taskbar and the icon set below has nothing to land on. Force
    // NSApplicationActivationPolicyRegular first so the instance is a normal,
    // Dock-visible app. macOS-only; no-op elsewhere. Order matters: policy
    // before icon.
    #[cfg(target_os = "macos")]
    unsafe {
        // Friendly Dock + app-menu name ("AgentMux DEV" in dev) instead of the
        // raw process name "agentmux-cef". Done POST-init: Chromium overwrites
        // the process name during cef::initialize, so a pre-init set didn't
        // stick — set it here, right before the activation policy + our menu
        // bar are established.
        macos_compat::set_macos_app_display_name();
        macos_compat::set_macos_activation_policy_regular();
        macos_compat::set_macos_dock_icon();
        // Layer 1 of SPEC_MACOS_ACCESSIBILITY_ROBUSTNESS_2026-06-03: govern
        // Chromium's macOS accessibility activation so a window manager / KVM
        // poking the AX tree (Magnet, Synergy, …) can't force the crash-prone
        // web-content AX mode (CEF #3512). Must run after cef::initialize so
        // the CEF NSApplication subclass (which owns the legacy AX setter)
        // exists.
        macos_compat::install_macos_accessibility_governor();
    }

    // Native macOS menu bar (File/Edit/View/Window/Help) — Phase 1 of
    // SPEC_MACOS_NATIVE_MENU_BAR_2026-06-03. After cef::initialize (NSApplication
    // exists) and after set_macos_app_display_name (the app-menu title follows
    // the process name). Standard Edit/Window items route to the focused web
    // view; custom items dispatch through the frontend command registry.
    #[cfg(target_os = "macos")]
    macos_menu::install_menu_bar(app_state.clone());

    // Reopen handler — a plain re-launch / Finder/Dock double-click of the
    // running app opens a new window (Windows-parity) instead of just focusing
    // it. Installs an NSApplication delegate (`applicationShouldHandleReopen:`);
    // a raw NSAppleEventManager handler was inert because CEF re-registers its
    // own. After menu install, NSApplication exists.
    // SPEC_MACOS_LAUNCH_COHERENCE_2026_06_18.md.
    #[cfg(target_os = "macos")]
    macos_menu::install_reopen_handler(app_state.clone());

    // Start memory heartbeat — logs system/process memory stats every 20s.
    // Provides forensic data if the process later crashes from OOM / VA
    // exhaustion, and drives the debounced mem_pressure level + low-memory
    // banner (SPEC_MEMORY_PRESSURE_SUPERVISION_2026_06_16 §5.A/§5.F).
    memory_heartbeat::start(app_state.clone());

    // Phase B.6 (post-fix): publish port:token AFTER CEF init so a
    // second launcher only forwards `open_new_window` when we're
    // actually ready to handle it. Single-instance enforcement is
    // the launcher's named-pipe bind — this file is purely a
    // forwarding hint.
    ipc_forward::publish_port_file(&port_file, ipc_port);

    // Phase B.9.1 (WRR) — install Win32 event hooks. Must come
    // AFTER `connect_to_launcher` so the report_hwnd_* sync APIs
    // have a live `COMMAND_TX` to push into; AFTER CEF init so
    // any HWNDs CEF creates during initialize() are missed
    // (acceptable — they predate the user's session and are
    // accounted for by main-window startup paths). Idempotent;
    // safe to call multiple times. State arg lets the callback
    // peek `pending_window_creations` for `label_hint`.
    wrr::install_hooks(app_state.clone());

    // Run the CEF message loop. This blocks until quit_message_loop() is called
    // (triggered when all browser windows are closed in client.rs).
    run_message_loop();

    tracing::info!("CEF message loop exited, shutting down");
    commands::vault::clear_clipboard_on_shutdown();

    // Kill the backend sidecar. (The launcher's Job Object also reaps it once
    // we exit; kill explicitly for promptness.)
    {
        let mut sidecar = app_state.sidecar_child.lock();
        if let Some(ref mut child) = *sidecar {
            tracing::info!("Killing backend sidecar");
            let _ = child.kill();
        }
    }

    // Phase B.6 (post-fix): clean up the forwarding hint so a stale file doesn't
    // survive a graceful exit. (Hard crashes leave it behind; harmless because
    // pipe-bind on next launch is authoritative.)
    let _ = std::fs::remove_file(&port_file);

    // Reaching here means run_message_loop() returned, which ONLY happens on the
    // intended LastWindowClosed quit — so a hard exit(0) is correct here, NOT a
    // crash. It is also NECESSARY. After a CEF Views last-window close the
    // browsers are HIDDEN/recycled (the close never fires on_before_close), so
    // they're still alive at shutdown; CEF's teardown then access-violates on
    // Windows (`cef::shutdown()` / `UnhookWinEvent`, exit 0xC0000005) and wedges
    // in the tokio runtime drop on macOS. Either way the launcher (which
    // classifies host exit) sees an ABNORMAL exit and RELAUNCHES the instance —
    // the "reopens on its own" symptom (Discussion #1680). exit(0) gives the
    // launcher a clean code-0 shutdown; it reaps the host's children via its Job
    // Object (KILL_ON_JOB_CLOSE).
    // Unhook the Win32 event hooks before exit (no-op off Windows; a cheap,
    // safe UnhookWinEvent — NOT a crash site).
    wrr::uninstall_hooks();
    #[cfg(target_os = "macos")]
    {
        // macOS keeps the prior sequence (works): cef::shutdown() then a
        // non-blocking runtime teardown (#1268).
        shutdown();
        runtime.shutdown_background();
    }
    #[cfg(not(target_os = "macos"))]
    {
        // Windows/Linux: SKIP cef::shutdown() — the Windows crash site on the
        // still-alive recycled browsers. Drop the tokio runtime (safe +
        // non-blocking here) before the hard exit.
        drop(runtime);
    }
    tracing::info!("AgentMux host shutdown complete (fast exit)");

    // On Windows, hard-terminate so the C-runtime / CEF-DLL static teardown
    // (atexit handlers + DLL_PROCESS_DETACH) does NOT run: with the recycled
    // browsers still alive, that teardown raises a fail-fast (exit 0xC0000602)
    // even though we reached this line, which the launcher classifies as an
    // ABNORMAL exit and RELAUNCHES ("reopens on its own"). `std::process::exit`
    // still runs that cleanup, so use `TerminateProcess(self, 0)` for an
    // immediate, clean code-0 termination; the launcher then shuts down and
    // reaps the host's children via its Job Object. See Discussion #1680.
    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}

/// Windows DLL wrapper sandbox entry point (Phase 3, issue #1374).
///
/// `bootstrap.exe` (renamed `agentmux-cef.exe`) calls this after:
///   1. `cef_sandbox_info_create()` → `sandbox_info`
///   2. `LoadLibraryW("agentmux-cef.dll")` → this DLL
///   3. `GetProcAddress(hDll, "RunWinMain")` → this function
///
/// We forward `sandbox_info` into `run()` so CEF's `CefExecuteProcess` and
/// `CefInitialize` receive the pre-initialized sandbox context.
#[cfg(all(target_os = "windows", feature = "sandbox"))]
#[no_mangle]
pub unsafe extern "system" fn RunWinMain(
    _h_instance:   windows_sys::Win32::Foundation::HINSTANCE,
    _lp_cmd_line:  *mut u16,
    _n_cmd_show:   i32,
    sandbox_info:  *mut std::ffi::c_void,
    _version_info: *mut std::ffi::c_void,
) -> i32 {
    run(sandbox_info)
}

/// Which directory the host publishes its `ipc-port-<hash>` file into.
///
/// This MUST agree with where the launcher reads it — `paths.data_dir`, used by
/// `second_instance::forward_host_cmd` (single-instance window forwarding) and
/// by `tray::windows::service_reachable` (the tray's running-indicator). When the
/// two diverge the failure is silent: forwarding reports a transient read error
/// and the tray icon simply claims the service is down forever.
///
/// The deciding factor is **whether a launcher spawned us**, not whether this
/// is a dev build. `AGENTMUX_IPC_HASH` is set by the launcher and by nothing
/// else (`supervisor/windows.rs`, `supervisor/unix.rs`), and whenever it is
/// set, `AGENTMUX_DATA_DIR` came from that same launcher via
/// `paths.common.to_env_vars()` — so it is that instance's own data dir, not
/// some other instance's.
///
/// Keying on `is_dev_build_exe` instead was wrong, on a premise stated in the
/// old comment: "in dev mode there is no launcher". `task dev` DOES run the
/// launcher — only `task dev:standalone` bypasses it. So a dev build under a
/// launcher wrote the port file to its host-local data dir while the launcher
/// looked in the instance data dir, and the tray indicator was stuck at "not
/// running" for the whole session. Verified live, not theorised: the file
/// landed in `<instance>/cef-cache/` while the tray probed `<instance>/data/`.
///
/// The parent-pane hazard the old branch guarded against is still guarded:
/// with no launcher there is no `AGENTMUX_IPC_HASH`, so a dev build falls
/// through to its own data dir and cannot clobber the port file of the parent
/// AgentMux instance whose env it inherited.
fn port_file_dir(
    launcher_managed: bool,
    env_data_dir: Option<std::path::PathBuf>,
    is_dev_build: bool,
    host_data_dir: &std::path::Path,
) -> std::path::PathBuf {
    match (launcher_managed, env_data_dir) {
        // A launcher spawned us: its data dir is authoritative, dev or not.
        (true, Some(dir)) => dir,
        // No launcher (or it told us nothing): a dev build must not touch the
        // inherited parent instance's port file.
        (_, inherited) => {
            if is_dev_build {
                host_data_dir.to_path_buf()
            } else {
                inherited.unwrap_or_else(|| host_data_dir.to_path_buf())
            }
        }
    }
}

#[cfg(test)]
mod port_file_dir_tests {
    use super::port_file_dir;
    use std::path::{Path, PathBuf};

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    /// The bug this function exists to fix. Under `task dev` a launcher IS
    /// present, so the port file must go where the launcher reads it —
    /// otherwise the tray's running-indicator is stuck false forever.
    #[test]
    fn a_dev_build_under_a_launcher_writes_where_the_launcher_reads() {
        assert_eq!(
            port_file_dir(
                true,
                Some(p("/instance/data")),
                true,
                Path::new("/instance/cef-cache")
            ),
            p("/instance/data")
        );
    }

    /// The hazard the old dev branch was protecting against, kept intact:
    /// `dev:standalone` inherits the PARENT instance's `AGENTMUX_DATA_DIR`, and
    /// writing there would break that parent's single-instance forwarding.
    #[test]
    fn a_standalone_dev_build_does_not_clobber_the_parent_instances_port_file() {
        assert_eq!(
            port_file_dir(false, Some(p("/parent/data")), true, Path::new("/dev/cef-cache")),
            p("/dev/cef-cache")
        );
    }

    #[test]
    fn a_release_build_uses_the_launcher_supplied_data_dir() {
        assert_eq!(
            port_file_dir(true, Some(p("/prod/data")), false, Path::new("/prod/cef-cache")),
            p("/prod/data")
        );
    }

    /// An absent/empty `AGENTMUX_IPC_HASH` means no launcher, so a release
    /// build still honours an inherited data dir rather than losing it.
    #[test]
    fn a_release_build_without_a_launcher_still_honours_the_env_data_dir() {
        assert_eq!(
            port_file_dir(false, Some(p("/prod/data")), false, Path::new("/prod/cef-cache")),
            p("/prod/data")
        );
    }

    #[test]
    fn nothing_configured_falls_back_to_the_host_data_dir() {
        assert_eq!(port_file_dir(true, None, false, Path::new("/fallback")), p("/fallback"));
        assert_eq!(port_file_dir(false, None, true, Path::new("/fallback")), p("/fallback"));
    }
}
