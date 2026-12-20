// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Headless tray helper (`SPEC_HEADLESS_TRAY_2026_12_19.md` §4.2): a small process spawned by
//! Headless that owns the tray icon, its platform event loop and the short menu. It has no listening
//! socket and no way to be driven except its menu; it reads the server's key file only to prove the
//! signed local-proof channel.

pub mod args;
pub mod auth;
pub mod browser;
pub mod flow;
pub mod host;
pub mod menu;
pub mod state;

#[cfg(target_os = "windows")]
use std::path::Path;
#[cfg(target_os = "windows")]
use std::sync::Arc;

use self::args::HelperArgs;
#[cfg(target_os = "windows")]
use self::auth::Auth;

/// Run the helper. Exits 0 quietly when there is no desktop session, no container, etc.; any tray
/// failure is a log line, never a fatal error for the server.
pub fn run(args: HelperArgs) -> i32 {
    if !crate::session::should_show_tray(true, crate::session::in_container(), crate::session::desktop_session()) {
        return 0;
    }
    #[cfg(target_os = "windows")]
    {
        run_windows(args)
    }
    #[cfg(not(target_os = "windows"))]
    {
        // The macOS menu bar and Linux StatusNotifier wiring land in the next slice of the spec.
        let _ = args;
        0
    }
}

#[cfg(target_os = "windows")]
fn read_key_file(path: &Path) -> Result<String, String> {
    let key = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?.trim().to_string();
    if key.is_empty() {
        return Err(format!("{}: empty key file", path.display()));
    }
    Ok(key)
}

#[cfg(target_os = "windows")]
fn run_windows(args: HelperArgs) -> i32 {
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
