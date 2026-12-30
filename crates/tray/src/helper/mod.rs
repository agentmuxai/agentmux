// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Headless tray helper (`SPEC_HEADLESS_TRAY_2026_12_19.md` §4.2): a small process spawned by
//! Headless that owns the tray icon, its platform event loop and the short menu. It has no listening
//! socket and no way to be driven except its menu; it reads the server's key file only to prove the
//! signed local-proof channel.

pub mod args;
pub mod auth;
pub mod browser;
#[cfg(target_os = "linux")]
mod desktop_wait;
pub mod flow;
pub mod host;
pub mod menu;
pub mod state;

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
use std::path::Path;
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
use std::sync::Arc;

use self::args::HelperArgs;
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
use self::auth::Auth;

/// Run the helper. Exits 0 quietly when there is no desktop session, no container, etc.; any tray
/// failure is a log line, never a fatal error for the server.
pub fn run(args: HelperArgs) -> i32 {
    use crate::session::{desktop_session, in_container, on_start, OnStart};
    match on_start(in_container(), desktop_session(), args.login_start, cfg!(target_os = "linux")) {
        OnStart::Show => {}
        #[cfg(target_os = "linux")]
        OnStart::WaitForDesktop => return desktop_wait::wait(),
        _ => return 0,
    }
    #[cfg(target_os = "windows")]
    {
        run_platform(args)
    }
    #[cfg(target_os = "macos")]
    {
        run_macos(args)
    }
    #[cfg(target_os = "linux")]
    {
        run_platform(args)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = args;
        0
    }
}

/// The macOS menu bar lives on the AppKit main thread: prepare the accessory app there, pump it for
/// the process lifetime, and run the connecting/tray/action work on a worker that exits the process
/// when the tray ends (`SPEC_HEADLESS_TRAY_2026_12_19.md` §4.1, §4.2).
#[cfg(target_os = "macos")]
fn run_macos(args: HelperArgs) -> i32 {
    crate::macos::prepare_accessory_app(|| {});
    let spawned = std::thread::Builder::new()
        .name("agentmux-tray-main".into())
        .spawn(move || {
            let code = run_platform(args);
            std::process::exit(code);
        });
    if let Err(e) = spawned {
        eprintln!("agentmux-tray: could not start the helper worker: {e}");
        return 0;
    }
    crate::macos::pump_forever();
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
fn read_key_file(path: &Path) -> Result<String, String> {
    let key = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?.trim().to_string();
    if key.is_empty() {
        return Err(format!("{}: empty key file", path.display()));
    }
    Ok(key)
}

/// Connect to the server, start the platform tray, run its threads, and wait for exit.
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
fn run_platform(args: HelperArgs) -> i32 {
    let key = match read_key_file(&args.key_file) {
        Ok(key) => key,
        Err(e) => {
            eprintln!("agentmux-tray: {e}");
            return 0;
        }
    };
    let auth: Arc<dyn Auth> = match auth::LoopbackAuth::connect(args.port, &key) {
        Ok(a) => Arc::new(a),
        Err(e) => {
            eprintln!("agentmux-tray: {e}");
            return 0;
        }
    };
    let shared = Arc::new(state::Shared::new(args));
    let host = Arc::new(host::HeadlessHost { shared: shared.clone() });
    let (handle, rx) = match crate::start(host) {
        Ok(started) => started,
        Err(e) => {
            eprintln!("agentmux-tray: {e}");
            return 0;
        }
    };
    shared.attach_handle(handle);
    let s = shared.clone();
    let _ = std::thread::Builder::new().name("agentmux-tray-stdin".into()).spawn(move || flow::watch_stdin(s));
    let s = shared.clone();
    let a = auth.clone();
    let _ = std::thread::Builder::new()
        .name("agentmux-tray-status".into())
        .spawn(move || flow::poll_loop(s, a, crate::STATUS_POLL));
    let s = shared.clone();
    let a = auth.clone();
    let _ = std::thread::Builder::new()
        .name("agentmux-tray-actions".into())
        .spawn(move || flow::action_loop(rx, s, a, flow::SignInTimings::default()));
    shared.wait_for_exit();
    shared.shutdown_tray();
    0
}
