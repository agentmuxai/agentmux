// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What Windows says about the process on the other end of the pipe. Every fact starts at its refusing value and is
//! set only when Windows answers, so a call that fails leaves the caller refused by the rule it would have passed.
//! The image is opened with writing denied and the signature, product name and file version are read from that file,
//! so what is checked is the file that runs. Whether the service started the process is answered by the registry, not
//! here, and stays refused until the registry says so.

use crate::handle::Owned;
use crate::{authenticode, fileinfo, mitigations, process};
use agentmux_common::keysvc::policy::{Caller, Protections};
use agentmux_common::keysvc::registry::Identity;
use agentmux_common::keysvc::version::Version;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Foundation::FALSE;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetFinalPathNameByHandleW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, OPEN_EXISTING, VOLUME_NAME_DOS,
};
use windows_sys::Win32::System::Diagnostics::Debug::CheckRemoteDebuggerPresent;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// The right to wait for a process to exit.
const SYNCHRONIZE: u32 = 0x0010_0000;

/// What was learned about a process: the facts the rules judge, which process it is, where its image is, and the open
/// handle that keeps it that process (an id can be given to another process once the first has gone; a handle cannot).
pub struct Inspected {
    pub caller: Caller,
    pub identity: Option<Identity>,
    pub image_path: Option<String>,
    pub process: Option<Owned>,
}

/// The facts about process `pid`, which asked on behalf of a user whose interactive session is `user_session`.
pub fn facts(pid: u32, user_session: u32) -> Caller {
    inspect(pid, user_session).caller
}

pub fn inspect(pid: u32, user_session: u32) -> Inspected {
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
    // SAFETY: query and wait access to a process by id; the handle is closed by `Owned`.
    let process = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE, pid) };
    let Some(process) = Owned::valid(process) else { return Inspected { caller, identity: None, image_path: None, process: None } };
    let identity = process::identity(pid, &process);
    let path = image_path(&process);
    if let Some(path) = &path {
        caller.image_name = path.rsplit(['\\', '/']).next().unwrap_or("").to_string();
        read_image(&process, path, &mut caller);
    }
    caller.protections = mitigations::read(&process);
    let mut session = 0u32;
    // SAFETY: `session` is a live u32 for the call.
    let known = unsafe { ProcessIdToSessionId(pid, &mut session) } != 0;
    caller.same_session = known && session != 0 && session == user_session;
    let mut debugged = 1;
    // SAFETY: `process` is open and `debugged` is a live BOOL for the call.
    if unsafe { CheckRemoteDebuggerPresent(process.0, &mut debugged) } != 0 {
        caller.debugger_attached = debugged != 0;
    }
    Inspected { caller, identity, image_path: path, process: Some(process) }
}

/// The full path of the process's image, from the kernel.
fn image_path(process: &Owned) -> Option<String> {
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` has `len` units; Windows writes at most that many and sets `len` to the count written.
    let ok = unsafe { QueryFullProcessImageNameW(process.0, 0, buf.as_mut_ptr(), &mut len) } != 0;
    ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

/// Opens the image, then checks the opened file's final path against the process's image path before reading
/// metadata. The handle denies writes, renames and deletes while the path-based version lookups use it.
fn read_image(process: &Owned, path: &str, caller: &mut Caller) {
    let wide: Vec<u16> = std::ffi::OsStr::new(path).encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated and lives through the call; the handle is closed by `Owned`.
    let file = unsafe { CreateFileW(wide.as_ptr(), 0x8000_0000, FILE_SHARE_READ, std::ptr::null(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut()) };
    let Some(file) = Owned::valid(file) else { return };
    // Query the mapped path only after opening P. The handle excludes rename/delete sharing, so if its final path
    // still matches the process path, the file whose metadata is read is the file at the process's image path.
    let Some(mapped) = image_path(process) else { return };
    let Some(opened) = final_path(&file) else { return };
    if !same_image_path(&opened, &mapped) {
        return;
    }
    if let Some(signer) = authenticode::signer(path, file.0) {
        caller.signature_valid = true;
        caller.signer = signer;
    }
    if let Some(info) = fileinfo::read(path) {
        caller.product = info.product;
        caller.version = info.version;
    }
}

fn final_path(file: &Owned) -> Option<String> {
    let mut buf = vec![0u16; 32768];
    // SAFETY: `buf` is writable for its full length and the file handle is open.
    let len = unsafe { GetFinalPathNameByHandleW(file.0, buf.as_mut_ptr(), buf.len() as u32, VOLUME_NAME_DOS) };
    (len != 0 && (len as usize) < buf.len()).then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

fn same_image_path(opened: &str, mapped: &str) -> bool {
    let normalize = |path: &str| {
        path.strip_prefix(r"\\?\").unwrap_or(path).replace('/', "\\").to_ascii_lowercase()
    };
    normalize(opened) == normalize(mapped)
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

    #[test]
    fn an_opened_image_must_be_the_process_image() {
        assert!(same_image_path(r"\\?\C:\AgentMux\agentmux.exe", r"c:\agentmux\agentmux.exe"));
        assert!(!same_image_path(r"\\?\C:\AgentMux\agentmux.exe", r"C:\Other\agentmux.exe"));
    }
}