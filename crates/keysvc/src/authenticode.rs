// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a file carries a valid Authenticode signature, and whose. The file is checked through a handle that is
//! already open with writing denied, so what is verified is the file that stays as it is.

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{BOOL, HANDLE, HWND};
use windows_sys::Win32::Security::Cryptography::{
    CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE,
};
use windows_sys::Win32::Security::WinTrust::{
    WTHelperGetProvCertFromChain, WinVerifyTrust, CRYPT_PROVIDER_DATA, CRYPT_PROVIDER_SGNR,
    WINTRUST_DATA, WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE,
    WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};

// Two of the trust provider's helpers that windows-sys does not carry; wintrust.dll exports them.
#[link(name = "wintrust")]
extern "system" {
    fn WTHelperProvDataFromStateData(state: HANDLE) -> *mut CRYPT_PROVIDER_DATA;
    fn WTHelperGetProvSignerFromChain(
        provider: *mut CRYPT_PROVIDER_DATA,
        signer: u32,
        counter_signer: BOOL,
        counter_signer_index: u32,
    ) -> *mut CRYPT_PROVIDER_SGNR;
}

/// WINTRUST_ACTION_GENERIC_VERIFY_V2: the ordinary Authenticode check.
const GENERIC_VERIFY_V2: GUID = GUID {
    data1: 0x00aac56b,
    data2: 0xcd44,
    data3: 0x11d0,
    data4: [0x8c, 0xc2, 0x00, 0xc0, 0x4f, 0xc2, 0x95, 0xee],
};

/// The results that mean the signature is good but the revocation list was not at hand (no network, nothing cached).
const REVOCATION_UNKNOWN: [i32; 2] = [0x8009_2012_u32 as i32, 0x8009_2013_u32 as i32];

/// The signer's name when `file`, open at `path`, has a valid embedded signature; `None` otherwise. Revocation is
/// looked up in the cache only, so a missing network never stalls the check.
pub fn signer(path: &str, file: HANDLE) -> Option<String> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut info: WINTRUST_FILE_INFO = unsafe { std::mem::zeroed() };
    info.cbStruct = std::mem::size_of::<WINTRUST_FILE_INFO>() as u32;
    info.pcwszFilePath = wide.as_ptr();
    info.hFile = file;
    let mut data: WINTRUST_DATA = unsafe { std::mem::zeroed() };
    data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_WHOLECHAIN;
    data.dwUnionChoice = WTD_CHOICE_FILE;
    data.Anonymous.pFile = &mut info;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    data.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;
    let mut action = GENERIC_VERIFY_V2;
    let no_window = -1isize as HWND;
    // SAFETY: `data`, `info` and `wide` live through both calls; the second call releases what the first one holds.
    let verdict = unsafe {
        WinVerifyTrust(
            no_window,
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
    let name = if verdict == 0 || REVOCATION_UNKNOWN.contains(&verdict) {
        first_signer(&data)
    } else {
        None
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: as above; this closes the state the first call opened.
    unsafe {
        WinVerifyTrust(
            no_window,
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
    name
}

/// The simple display name (the common name) of the first signer's certificate in the verified state.
fn first_signer(data: &WINTRUST_DATA) -> Option<String> {
    // SAFETY: the state is open, so the provider data and the chain pointers inside it are valid until it is closed.
    unsafe {
        let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
        if signer.is_null() {
            return None;
        }
        let cert = WTHelperGetProvCertFromChain(signer, 0);
        if cert.is_null() || (*cert).pCert.is_null() {
            return None;
        }
        let mut name = [0u16; 256];
        let n = CertGetNameStringW(
            (*cert).pCert,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            std::ptr::null(),
            name.as_mut_ptr(),
            name.len() as u32,
        );
        (n > 1).then(|| String::from_utf16_lossy(&name[..n as usize - 1]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;

    #[test]
    fn a_file_without_a_signature_has_no_signer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain.exe");
        std::fs::write(&path, b"MZ not a program").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        assert_eq!(
            signer(path.to_str().unwrap(), file.as_raw_handle() as HANDLE),
            None
        );
    }

    #[test]
    fn this_test_program_is_not_signed_by_us() {
        let path = std::env::current_exe().unwrap();
        let file = std::fs::File::open(&path).unwrap();
        assert_ne!(
            signer(path.to_str().unwrap(), file.as_raw_handle() as HANDLE).as_deref(),
            Some("AgentMux Corp")
        );
    }
}
