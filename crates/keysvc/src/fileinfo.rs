// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The product name and the file version in a program's version resource.

use agentmux_common::keysvc::version::Version;
use std::ffi::c_void;
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO};

pub struct Info {
    pub product: String,
    pub version: Version,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The version resource of the file at `path`, or `None` when it has none or it cannot be read.
pub fn read(path: &str) -> Option<Info> {
    let name = wide(path);
    let mut ignored = 0u32;
    // SAFETY: `name` is NUL-terminated and lives through the calls.
    let size = unsafe { GetFileVersionInfoSizeW(name.as_ptr(), &mut ignored) };
    if size == 0 || size > 1 << 20 {
        return None;
    }
    let mut block = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: `block` holds at least `size` bytes, as the call is told.
    if unsafe { GetFileVersionInfoW(name.as_ptr(), 0, size, block.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let version = fixed_version(block.as_ptr().cast())?;
    let product = product_name(block.as_ptr().cast()).unwrap_or_default();
    Some(Info { product, version })
}

/// A value of the version block: the pointer and its length in units, valid while the block lives.
fn query(block: *const c_void, sub_block: &str) -> Option<(*const c_void, u32)> {
    let sub = wide(sub_block);
    let mut at: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `block` is a version block from the caller; `sub` is NUL-terminated.
    let ok = unsafe { VerQueryValueW(block, sub.as_ptr(), &mut at, &mut len) } != 0;
    (ok && !at.is_null() && len > 0).then_some((at as *const c_void, len))
}

fn fixed_version(block: *const c_void) -> Option<Version> {
    let (at, len) = query(block, "\\")?;
    if (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>() {
        return None;
    }
    // SAFETY: Windows says `len` bytes of a fixed-info record start at `at`.
    let info = unsafe { std::ptr::read_unaligned(at.cast::<VS_FIXEDFILEINFO>()) };
    Some(Version([info.dwFileVersionMS >> 16, info.dwFileVersionMS & 0xffff, info.dwFileVersionLS >> 16, info.dwFileVersionLS & 0xffff]))
}

fn product_name(block: *const c_void) -> Option<String> {
    let (table, len) = query(block, "\\VarFileInfo\\Translation")?;
    if len < 4 {
        return None;
    }
    // SAFETY: the translation table is at least one (language, code page) pair of two u16s.
    let (language, code_page) = unsafe { (std::ptr::read_unaligned(table.cast::<u16>()), std::ptr::read_unaligned(table.cast::<u16>().add(1))) };
    let (value, units) = query(block, &format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\ProductName"))?;
    // SAFETY: the value is `units` UTF-16 units, the last of them the NUL.
    let text = unsafe { std::slice::from_raw_parts(value.cast::<u16>(), units as usize) };
    Some(String::from_utf16_lossy(text).trim_end_matches('\0').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_library_has_a_version_and_a_product_name() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let info = read(&format!("{root}\\System32\\kernel32.dll")).expect("kernel32 has a version resource");
        assert!(info.version.0[0] >= 6, "{:?}", info.version);
        assert!(!info.product.is_empty());
    }

    #[test]
    fn a_file_with_no_version_resource_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain.exe");
        std::fs::write(&path, b"MZ not a program").unwrap();
        assert!(read(path.to_str().unwrap()).is_none());
    }
}
