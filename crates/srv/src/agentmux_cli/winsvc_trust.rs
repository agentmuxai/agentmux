// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a program is signed by AgentMux Corp (Authenticode), for the step that installs a release in the service's program
//! folder (`winsvc_release`): Windows judges the signature of the file (`WinVerifyTrust`, no window, no network), and the name of
//! the certificate that signed it must be ours.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows_sys::Win32::Security::WinTrust::{
    WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO,
    WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_REVOCATION_CHECK_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};

/// Who signs our programs: the subject of the release's signing certificate (scripts/windows-signing.ps1). A test-only build
/// (the `test-release-source` feature, which release builds refuse) expects its test publisher instead; the check is the same.
#[cfg(not(feature = "test-release-source"))]
pub const PUBLISHER: &str = "AgentMux Corp";
#[cfg(feature = "test-release-source")]
pub const PUBLISHER: &str = agentmux_common::test_release_source::PUBLISHER;

/// `Ok` when `path` carries a signature that Windows trusts and that is ours; otherwise why not, in words.
pub fn signed_by_us(path: &Path) -> Result<(), String> {
    let who = signer_of(path)?;
    if who == PUBLISHER {
        Ok(())
    } else {
        Err(format!("it is signed by {who:?}, not by {PUBLISHER:?}"))
    }
}

/// The name of the certificate that signed `path`, when its signature is valid.
fn signer_of(path: &Path) -> Result<String, String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: the structures are plain data that `WinVerifyTrust` reads and fills; `wide` and `file` outlive both calls, and the
    // state it opens is closed before this returns. Every pointer it hands back is checked for null before it is read, and is read
    // only before the state is closed.
    unsafe {
        let mut file: WINTRUST_FILE_INFO = std::mem::zeroed();
        file.cbStruct = std::mem::size_of::<WINTRUST_FILE_INFO>() as u32;
        file.pcwszFilePath = wide.as_ptr();
        let mut data: WINTRUST_DATA = std::mem::zeroed();
        data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
        data.dwUIChoice = WTD_UI_NONE;
        data.fdwRevocationChecks = WTD_REVOKE_NONE;
        data.dwUnionChoice = WTD_CHOICE_FILE;
        data.Anonymous.pFile = &mut file;
        data.dwStateAction = WTD_STATEACTION_VERIFY;
        data.dwProvFlags = WTD_REVOCATION_CHECK_NONE;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let no_window = -1isize as windows_sys::Win32::Foundation::HWND;
        let status = WinVerifyTrust(no_window, &mut action, &mut data as *mut WINTRUST_DATA as *mut core::ffi::c_void);
        let named = if status == 0 { name_of_signer(data.hWVTStateData) } else { Err(untrusted(status)) };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(no_window, &mut action, &mut data as *mut WINTRUST_DATA as *mut core::ffi::c_void);
        named
    }
}

fn untrusted(status: i32) -> String {
    match status as u32 {
        0x800B_0100 => "it carries no signature".to_string(),
        0x800B_0109 => "its signature is from an authority Windows does not trust".to_string(),
        0x8009_6010 => "its signature does not match its contents (it was changed after it was signed)".to_string(),
        code => format!("Windows does not trust its signature (code {code:#010x})"),
    }
}

/// The signer's certificate name, from the state `WinVerifyTrust` left open.
///
/// # Safety
/// `state` is the `hWVTStateData` of a `WinVerifyTrust` call that verified and has not been closed yet.
unsafe fn name_of_signer(state: windows_sys::Win32::Foundation::HANDLE) -> Result<String, String> {
    let provider = WTHelperProvDataFromStateData(state);
    if provider.is_null() {
        return Err("Windows did not say who signed it".to_string());
    }
    let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
    if signer.is_null() {
        return Err("Windows did not say who signed it".to_string());
    }
    let cert = WTHelperGetProvCertFromChain(signer, 0);
    if cert.is_null() || (*cert).pCert.is_null() {
        return Err("Windows did not say who signed it".to_string());
    }
    let context = (*cert).pCert;
    let len = CertGetNameStringW(context, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, std::ptr::null(), std::ptr::null_mut(), 0);
    if len <= 1 {
        return Err("its signer has no name".to_string());
    }
    let mut name = vec![0u16; len as usize];
    CertGetNameStringW(context, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, std::ptr::null(), name.as_mut_ptr(), len);
    name.truncate(len as usize - 1);
    Ok(String::from_utf16_lossy(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_with_no_signature_is_refused_in_words() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("agentmux.exe");
        std::fs::write(&program, b"MZ not a signed program").unwrap();
        let said = signed_by_us(&program).unwrap_err();
        assert!(said.contains("no signature") || said.contains("does not trust"), "{said}");
        assert!(signed_by_us(&dir.path().join("missing.exe")).is_err());
    }

    #[test]
    fn a_program_signed_by_another_publisher_is_refused() {
        // Any program Windows ships with its own signature inside it (not in a catalog) is a program signed by someone else.
        let Some(system) = std::env::var_os("SystemRoot") else { return };
        let found = ["System32\\OneDriveSetup.exe", "SysWOW64\\OneDriveSetup.exe", "System32\\DriverStore\\FileRepository\\..\\..\\mstsc.exe"].iter().map(|p| Path::new(&system).join(p)).find(|p| p.is_file() && signer_of(p).is_ok());
        let Some(program) = found else { return };
        let said = signed_by_us(&program).unwrap_err();
        assert!(said.contains("not by \"AgentMux Corp\""), "{said}");
    }
}
