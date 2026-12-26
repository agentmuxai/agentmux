// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The one line about a server on Linux that a logout stops, or whose agents have no memory limit: a start and an update say
//! it, and `status` says it of a server that stops.

use agentmux_common::DataPaths;

/// Say it of the server `pid`, when there is something to say.
pub fn say(paths: &DataPaths, pid: u32) {
    if let Some(line) = notice(paths, pid, false) {
        tell!("{line}");
    }
}

/// The line when the server `pid` stops at the logout.
pub fn if_it_stops(paths: &DataPaths, pid: u32) -> Option<&'static str> {
    notice(paths, pid, true)
}

#[cfg(target_os = "linux")]
fn notice(paths: &DataPaths, pid: u32, only_if_it_stops: bool) -> Option<&'static str> {
    use agentmux_srv_core::backend::process_tracker::logout_linux;
    let service = crate::service_here(paths).is_some();
    if only_if_it_stops { logout_linux::stop_notice(pid, service) } else { logout_linux::notice(pid, service) }
}

#[cfg(not(target_os = "linux"))]
fn notice(_paths: &DataPaths, _pid: u32, _only_if_it_stops: bool) -> Option<&'static str> {
    None
}
