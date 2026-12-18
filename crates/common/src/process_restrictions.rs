// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Limits a server puts on what its own process can load and run, on Windows: no executable memory made at run time, no
//! extension points (the hooks other programs register into every process), and no program files from a network share
//! or from a low-integrity folder. The Windows Vault key service reads these back from the process that asks for the
//! key (`keysvc::policy::Protections`), so a server that did not apply them is not given it.
//!
//! The limits are set for this process only: Windows does not pass a policy set this way to the programs the process
//! starts, so the agents and tools a server runs are unaffected.

/// The flag words of the three policies, as `SetProcessMitigationPolicy` takes them.
#[cfg_attr(not(windows), allow(dead_code))]
mod flags {
    /// Dynamic code: bit 0 prohibits it (the bits that let a thread opt out or another process relax it stay clear).
    pub const DYNAMIC_CODE: u32 = 0b001;
    /// Extension points: bit 0 turns them off.
    pub const EXTENSION_POINTS: u32 = 0b001;
    /// Image loading: no remote images, none from low-integrity locations, and the system folder first.
    pub const IMAGE_LOAD: u32 = 0b111;
}

/// Applies the limits to the calling process. Returns whether all three took; one that Windows refuses leaves the
/// process as it was for that policy, and the key service then does not give it the key.
#[cfg(windows)]
pub fn apply() -> bool {
    use windows_sys::Win32::System::Threading::SetProcessMitigationPolicy;
    const DYNAMIC_CODE_POLICY: i32 = 2;
    const EXTENSION_POINT_POLICY: i32 = 6;
    const IMAGE_LOAD_POLICY: i32 = 10;
    [(DYNAMIC_CODE_POLICY, flags::DYNAMIC_CODE), (EXTENSION_POINT_POLICY, flags::EXTENSION_POINTS), (IMAGE_LOAD_POLICY, flags::IMAGE_LOAD)]
        .into_iter()
        .fold(true, |all, (kind, word)| {
            // SAFETY: each of these policy records is one 32-bit word of flags; `word` is live for the call.
            let ok = unsafe { SetProcessMitigationPolicy(kind, std::ptr::from_ref(&word).cast(), 4) } != 0;
            ok && all
        })
}

#[cfg(not(windows))]
pub fn apply() -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::keysvc::policy::Protections;
    use std::process::Command;
    use windows_sys::Win32::System::Memory::{VirtualAlloc, MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE};
    use windows_sys::Win32::System::Threading::GetProcessMitigationPolicy;

    const CHILD: &str = "AGENTMUX_TEST_RESTRICTIONS_CHILD";

    fn flags_of(kind: i32) -> u32 {
        let mut record = [0u32; 2];
        // SAFETY: `record` is eight live bytes; the current process is pseudo handle -1.
        assert_ne!(unsafe { GetProcessMitigationPolicy(-1isize as _, kind, record.as_mut_ptr().cast(), 4) }, 0);
        record[0]
    }

    #[test]
    fn applied_in_a_process_the_limits_read_back_and_hold() {
        if std::env::var_os(CHILD).is_some() {
            assert!(apply());
            let read = Protections::from_policy_flags(true, 0, flags_of(1), flags_of(2), flags_of(6), flags_of(10));
            assert!(read.no_dynamic_code && read.extension_points_off && read.safe_image_loading && read.address_randomization, "{read:?}");
            // SAFETY: plain allocations; the results are only compared with null.
            let (data, code) = unsafe {
                (
                    VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE),
                    VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE),
                )
            };
            assert!(!data.is_null(), "ordinary memory is still available");
            assert!(code.is_null(), "executable memory is refused");
            return;
        }
        let exe = std::env::current_exe().unwrap();
        let status = Command::new(exe)
            .args(["process_restrictions::tests::applied_in_a_process_the_limits_read_back_and_hold", "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
    }
}
