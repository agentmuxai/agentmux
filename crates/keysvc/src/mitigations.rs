// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The process mitigation policies a process runs with, as Windows reports them for that process.

use crate::handle::Owned;
use agentmux_common::keysvc::policy::Protections;
use windows_sys::Win32::System::Threading::{GetProcessMitigationPolicy, IsWow64Process};

// The policy kinds (PROCESS_MITIGATION_POLICY) and the size in bytes of each one's record.
const DEP: i32 = 0;
const ASLR: i32 = 1;
const DYNAMIC_CODE: i32 = 2;
const EXTENSION_POINTS: i32 = 6;
const IMAGE_LOAD: i32 = 10;

/// The first word of one policy's record (its flags), or 0 when Windows will not say. The buffer is two words so the
/// largest record, the DEP one, fits.
fn flags(process: &Owned, kind: i32) -> u32 {
    let mut record = [0u32; 2];
    // SAFETY: `record` is eight live bytes and the length given is the record's own; Windows writes at most that.
    let ok = unsafe {
        GetProcessMitigationPolicy(
            process.0,
            kind,
            record.as_mut_ptr().cast(),
            if kind == DEP { 8 } else { 4 },
        )
    } != 0;
    if ok {
        record[0]
    } else {
        0
    }
}

/// What `process` runs with. A policy that cannot be read counts as absent.
pub fn read(process: &Owned) -> Protections {
    let mut wow = 1;
    // SAFETY: `wow` is a live BOOL for the call.
    let native_64 = unsafe { IsWow64Process(process.0, &mut wow) } != 0
        && wow == 0
        && cfg!(target_pointer_width = "64");
    Protections::from_policy_flags(
        native_64,
        flags(process, DEP),
        flags(process, ASLR),
        flags(process, DYNAMIC_CODE),
        flags(process, EXTENSION_POINTS),
        flags(process, IMAGE_LOAD),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    #[test]
    fn this_process_is_read_as_protected_against_execution_of_data() {
        // SAFETY: the pseudo handle of this process needs no closing, so it is kept from being closed.
        let me = std::mem::ManuallyDrop::new(Owned(unsafe { GetCurrentProcess() }));
        assert!(read(&me).data_execution_prevention);
    }
}
