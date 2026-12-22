// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The product name and the file version in a program's version resource.

use agentmux_common::keysvc::version::Version;
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};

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
    let mut block = vec![0u8; size as usize];
    // SAFETY: `block` holds `size` bytes, as the call is told.
    if unsafe { GetFileVersionInfoW(name.as_ptr(), 0, size, block.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let version = fixed_version(&block)?;
    let product = product_name(&block).unwrap_or_default();
    Some(Info { product, version })
}

/// The bytes of the value `sub_block` names, taken from inside `block`: Windows answers with a pointer and a length, and
/// the answer is used only if it lies wholly within the block. `unit` is the size of one unit of the length.
fn query<'a>(block: &'a [u8], sub_block: &str, unit: usize) -> Option<&'a [u8]> {
    let sub = wide(sub_block);
    let mut at: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `block` is a version block Windows filled; `sub` is NUL-terminated; the pointer is only compared below.
    let ok = unsafe { VerQueryValueW(block.as_ptr().cast(), sub.as_ptr(), &mut at, &mut len) } != 0;
    if !ok || at.is_null() {
        return None;
    }
    let start = (at as usize).checked_sub(block.as_ptr() as usize)?;
    block.get(start..start.checked_add((len as usize).checked_mul(unit)?)?)
}

fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn fixed_version(block: &[u8]) -> Option<Version> {
    let info = query(block, "\\", 1)?;
    let (ms, ls) = (le_u32(info, 8)?, le_u32(info, 12)?);
    Some(Version([ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff]))
}

fn product_name(block: &[u8]) -> Option<String> {
    let table = query(block, "\\VarFileInfo\\Translation", 1)?;
    let (language, code_page) = (
        u16::from_le_bytes(table.get(0..2)?.try_into().ok()?),
        u16::from_le_bytes(table.get(2..4)?.try_into().ok()?),
    );
    let value = query(
        block,
        &format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\ProductName"),
        2,
    )?;
    let units: Vec<u16> = value
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(
        String::from_utf16_lossy(&units)
            .trim_end_matches('\0')
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_library_has_a_version_and_a_product_name() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let info = read(&format!("{root}\\System32\\kernel32.dll"))
            .expect("kernel32 has a version resource");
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
