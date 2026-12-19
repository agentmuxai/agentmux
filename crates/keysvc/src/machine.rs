// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Windows parts: DPAPI under the account the service runs as, and where the service keeps its files.

use crate::wrap::Wrap;
use agentmux_common::keysvc::blob::Layers;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION};
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

/// DPAPI under the account this process runs as (the system account, when it is the service). The wrapped bytes open only
/// for that account on this computer, so an ordinary user holding a copy cannot open them. The user's SID is extra
/// entropy, so bytes wrapped for one account do not open for another.
pub struct ServiceDpapi;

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

impl Wrap for ServiceDpapi {
    fn layers(&self) -> Layers {
        Layers::SYSTEM_DPAPI
    }

    fn wrap(&self, user: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
        let entropy = entropy_of(user);
        let (input, extra) = (blob_of(plain), blob_of(&entropy));
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
                // SAFETY: both blobs point at live slices for the call; `out` is filled by DPAPI and taken by `take`.
        let ok = unsafe { CryptProtectData(&input, std::ptr::null(), &extra, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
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

/// The access list of `path` as SDDL text, or `None` when it cannot be read.
fn dacl_text(path: &Path) -> Option<String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: `wide` is a NUL-terminated name that outlives the call; only the descriptor is asked for, and it is freed below.
    let status = unsafe {
        GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 || descriptor.is_null() {
        return None;
    }
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: `descriptor` was just returned by Windows; `text` is filled with a NUL-terminated string that is read once and freed.
    unsafe {
        let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut text,
            std::ptr::null_mut(),
        );
        let out = (ok != 0 && !text.is_null()).then(|| {
            let len = (0..).take_while(|&i| *text.add(i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
        });
        if !text.is_null() {
            LocalFree(text as *mut core::ffi::c_void);
        }
        LocalFree(descriptor);
        out
    }
}

/// Whether `dir` can be trusted with key files: the system or the administrators own it and its access list is theirs alone.
pub fn folder_is_locked_down(dir: &Path) -> bool {
    dacl_text(dir).is_some_and(|sddl| crate::acl::is_locked_down(&sddl))
}

/// Whether an image is below a per-machine AgentMux install root whose ACL prevents standard-user writes.
pub fn image_is_in_machine_install(image: &str) -> bool {
    let folder = crate::paths::folder_of(image).map(Path::new);
    let Some(folder) = folder else { return false };
    let roots = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"];
    roots.iter().any(|name| {
        let Some(root) = std::env::var_os(name) else { return false };
        let install = PathBuf::from(root).join("AgentMux");
        let Some(install) = install.to_str() else { return false };
        crate::paths::is_under(image, install)
            && dacl_text(folder).is_some_and(|sddl| crate::acl::standard_users_cannot_write(&sddl))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_made_by_the_current_user_is_not_locked_down() {
        let dir = tempfile::tempdir().unwrap();
        assert!(dacl_text(dir.path()).is_some());
        assert!(!folder_is_locked_down(dir.path()));
        assert!(!folder_is_locked_down(&dir.path().join("missing")));
    }

    #[test]
    fn a_key_wrapped_for_one_account_opens_only_for_it() {
        let (a, b) = ("S-1-5-21-1-2-3-1001", "S-1-5-21-1-2-3-1002");
        let wrapped = ServiceDpapi.wrap(a, b"the key").unwrap();
        assert_ne!(wrapped, b"the key");
        assert_eq!(ServiceDpapi.unwrap(a, &wrapped).unwrap(), b"the key");
        assert!(ServiceDpapi.unwrap(b, &wrapped).is_err());
    }

    #[test]
    fn a_user_writable_folder_is_not_a_machine_install() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("AgentMux").join("agentmux.exe");
        assert!(!image_is_in_machine_install(image.to_str().unwrap()));
    }
}
