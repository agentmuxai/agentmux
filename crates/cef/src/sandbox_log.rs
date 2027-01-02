// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One line at start saying what CEF is told about its sandbox.

/// `no_sandbox` and `windows_sandbox_info` are what CEF is given; `unsafe_env` is the `AGENTMUX_UNSAFE_NOSANDBOX` opt-out.
/// Says "asked for", not "on": CEF decides.
pub(crate) fn log(no_sandbox: i32, unsafe_env: bool, windows_sandbox_info: *mut std::ffi::c_void) {
    let windows = cfg!(target_os = "windows");
    let info = match (windows, windows_sandbox_info.is_null()) {
        (false, _) => "not used here",
        (true, true) => "null",
        (true, false) => "not null",
    };
    let why = if unsafe_env {
        "AGENTMUX_UNSAFE_NOSANDBOX=1"
    } else if no_sandbox != 0 {
        "this build or place runs without it"
    } else if windows && windows_sandbox_info.is_null() {
        "no sandbox information from the bootstrap launcher"
    } else {
        tracing::info!("sandbox: asked for (no_sandbox={no_sandbox}, sandbox information {info})");
        return;
    };
    tracing::warn!("sandbox: off, {why} (no_sandbox={no_sandbox}, sandbox information {info})");
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    /// Fails if a subprocess path is set again on Windows: CEF's sandbox there works only with none.
    #[test]
    fn windows_sets_no_subprocess_path() {
        assert!(crate::resolve_browser_subprocess_path().is_empty());
    }
}
