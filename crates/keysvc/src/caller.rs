// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What Windows says about the process on the other end of the pipe. Every fact starts at its refusing value and is
//! set only when Windows answers, so a call that fails leaves the caller refused by the rule it would have passed.
//! The facts that need more than the process itself (the signature, the product name and file version, the process
//! protections, whether the service started it) are not read yet: until they are, no caller passes.

use crate::handle::Owned;
use agentmux_common::keysvc::policy::{Caller, Protections};
use agentmux_common::keysvc::version::Version;
use windows_sys::Win32::Foundation::FALSE;
use windows_sys::Win32::System::Diagnostics::Debug::CheckRemoteDebuggerPresent;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// The facts about process `pid`, which asked on behalf of a user whose interactive session is `user_session`.
pub fn facts(pid: u32, user_session: u32) -> Caller {
    let mut caller = Caller {
        image_name: String::new(),
        signature_valid: false,
        signer: String::new(),
        product: String::new(),
        started_by_service: false,
        same_session: false,
        debugger_attached: true,
        protections: Protections { data_execution_prevention: false, address_randomization: false, no_dynamic_code: false, extension_points_off: false, safe_image_loading: false },
        version: Version([0, 0, 0, 0]),
    };
    // SAFETY: plain query access to a process by id; the handle is closed by `Owned`.
    let process = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid) };
    let Some(process) = Owned::valid(process) else { return caller };
    if let Some(name) = image_name(&process) {
        caller.image_name = name;
    }
    let mut session = 0u32;
    // SAFETY: `session` is a live u32 for the call.
    let known = unsafe { ProcessIdToSessionId(pid, &mut session) } != 0;
    caller.same_session = known && session != 0 && session == user_session;
    let mut debugged = 1;
    // SAFETY: `process` is open and `debugged` is a live BOOL for the call.
    if unsafe { CheckRemoteDebuggerPresent(process.0, &mut debugged) } != 0 {
        caller.debugger_attached = debugged != 0;
    }
    caller
}

/// The file name (no folder) of the process's image, from the kernel.
fn image_name(process: &Owned) -> Option<String> {
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` has `len` units; Windows writes at most that many and sets `len` to the count written.
    let ok = unsafe { QueryFullProcessImageNameW(process.0, 0, buf.as_mut_ptr(), &mut len) } != 0;
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    ok.then(|| path.rsplit(['\\', '/']).next().unwrap_or("").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::keysvc::policy::{decide, Rule, Rules, Verdict};

    #[test]
    fn this_process_is_read_and_still_refused() {
        let me = facts(std::process::id(), 0);
        assert!(me.image_name.to_ascii_lowercase().ends_with(".exe"), "{}", me.image_name);
        assert!(!me.same_session, "no session is the user's session 0");
        let rules = Rules { publisher: "AgentMux Corp".into(), product: "AgentMux".into(), floor: Version([0, 0, 0, 0]) };
        assert_eq!(decide(&rules, &me), Verdict::Refuse(Rule::Image));
    }

    #[test]
    fn a_process_that_cannot_be_opened_is_refused() {
        let nobody = facts(u32::MAX - 3, 1);
        assert!(nobody.image_name.is_empty() && nobody.debugger_attached && !nobody.signature_valid);
    }
}
