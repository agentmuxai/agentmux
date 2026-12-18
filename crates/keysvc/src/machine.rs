// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Windows parts: DPAPI at machine scope, and where the service keeps its files.

use crate::wrap::Wrap;
use agentmux_common::keysvc::blob::Layers;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_LOCAL_MACHINE, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

/// DPAPI with the machine's key, so the wrapped bytes open only on this computer. The user's SID is the extra entropy,
/// so bytes wrapped for one account do not open for another.
pub struct MachineDpapi;

fn blob_of(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 }
}

fn entropy_of(user: &str) -> Vec<u8> {
    let mut e = b"agentmux-keysvc:".to_vec();
    e.extend_from_slice(user.as_bytes());
    e
}

/// Takes the bytes DPAPI allocated into a vector and frees them.
fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if out.pbData.is_null() {
        return Vec::new();
    }
    // SAFETY: DPAPI filled `pbData` with `cbData` bytes it allocated; they are copied once and freed once.
    unsafe {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as *mut core::ffi::c_void);
        bytes
    }
}

impl Wrap for MachineDpapi {
    fn layers(&self) -> Layers {
        Layers::SYSTEM_DPAPI
    }

    fn wrap(&self, user: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
        let entropy = entropy_of(user);
        let (input, extra) = (blob_of(plain), blob_of(&entropy));
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let flags = CRYPTPROTECT_LOCAL_MACHINE | CRYPTPROTECT_UI_FORBIDDEN;
        // SAFETY: both blobs point at live slices for the call; `out` is filled by DPAPI and taken by `take`.
        let ok = unsafe { CryptProtectData(&input, std::ptr::null(), &extra, std::ptr::null(), std::ptr::null(), flags, &mut out) };
        if ok == 0 {
            return Err("Windows could not wrap the key".into());
        }
        Ok(take(out))
    }

    fn unwrap(&self, user: &str, wrapped: &[u8]) -> Result<Vec<u8>, String> {
        let entropy = entropy_of(user);
        let (input, extra) = (blob_of(wrapped), blob_of(&entropy));
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        // SAFETY: as in `wrap`.
        let ok = unsafe {
            CryptUnprotectData(&input, std::ptr::null_mut(), &extra, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 {
            return Err("Windows could not open the wrapped key".into());
        }
        Ok(take(out))
    }
}

/// The folder the service keeps its files in: `%ProgramData%\AgentMux\KeyService`.
pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("AgentMux").join("KeyService"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_wrapped_for_one_account_opens_only_for_it() {
        let (a, b) = ("S-1-5-21-1-2-3-1001", "S-1-5-21-1-2-3-1002");
        let wrapped = MachineDpapi.wrap(a, b"the key").unwrap();
        assert_ne!(wrapped, b"the key");
        assert_eq!(MachineDpapi.unwrap(a, &wrapped).unwrap(), b"the key");
        assert!(MachineDpapi.unwrap(b, &wrapped).is_err());
    }
}
