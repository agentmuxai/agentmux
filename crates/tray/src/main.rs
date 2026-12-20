// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Headless tray helper (`SPEC_HEADLESS_TRAY_2026_12_19.md` §4.2): a GUI-subsystem program on
// Windows, so it shows no console window; it owns the icon and its menu, nothing else.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::ffi::OsString;

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let args = match agentmux_tray::helper::args::HelperArgs::parse(&args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("agentmux-tray: {e}");
            std::process::exit(2);
        }
    };
    let code = agentmux_tray::helper::run(args);
    std::process::exit(code);
}
