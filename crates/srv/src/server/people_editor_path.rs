// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The one way a path that names a shared file or folder becomes the text a grant is compared to
//! (docs/specs/SPEC_PEOPLE_2026_12_07.md §3.2, §4.1: "a canonical path; a folder ends in `/`").
//!
//! Two steps, both fail-closed (any doubt is a refusal, and a refusal says nothing about why):
//!
//! 1. **A text check that touches no disk**, so a hostile name never reaches the file system: absolute, no `.` or
//!    `..` segment, no NUL or control character, not over-long; on Windows also a drive-letter path only (no UNC,
//!    `\\?\` or `\\.\` prefix, no drive-relative `C:name`, no `:` after the drive so no alternate data stream), and no
//!    segment that ends in a dot or a space, holds a character Windows reads specially, or is a device name
//!    (`CON`, `NUL`, `COM1`, `lpt2.txt` ...). A network path is refused because resolving it would make this computer
//!    connect to a machine the requester named.
//! 2. **`canonicalize`**, which resolves every link (symlink, junction), `..`, case and 8.3 short name to the real
//!    path. The result is written with `/`, with an upper-case drive letter and without the `\\?\` prefix, so that
//!    the stored grant and every request meet in one spelling.

use std::path::{Path, PathBuf};

/// Longest path accepted, in bytes (the same bound the grant table keeps).
pub(crate) const MAX_PATH_LEN: usize = 4096;

/// A requested path, resolved: where it really is, and the two spellings a grant may hold for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Canonical {
    /// The real path, for the file system.
    pub(crate) os: PathBuf,
    /// The path as a grant to a **file** spells it (`C:/work/notes.md`).
    pub(crate) file_ref: String,
    /// The path as a grant to a **folder** spells it (`C:/work/docs/`).
    pub(crate) dir_ref: String,
}

/// Whether `path` is worth resolving at all, judged by its text alone.
pub(crate) fn lexical_ok(path: &str) -> bool {
    if path.is_empty() || path.len() > MAX_PATH_LEN || path.chars().any(|c| c.is_control()) {
        return false;
    }
    if cfg!(windows) {
        windows_text_ok(path)
    } else {
        unix_text_ok(path)
    }
}

fn unix_text_ok(path: &str) -> bool {
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    let rest = rest.trim_end_matches('/');
    rest.is_empty()
        || rest
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// `X:\` or `X:/` and then segments; nothing else is a path this computer will resolve for another person.
fn windows_text_ok(path: &str) -> bool {
    let b = path.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || (b[2] != b'\\' && b[2] != b'/')
    {
        return false;
    }
    let rest = path[3..].trim_end_matches(['\\', '/']);
    rest.is_empty() || rest.split(['\\', '/']).all(windows_segment_ok)
}

fn windows_segment_ok(seg: &str) -> bool {
    if seg.is_empty() || seg == "." || seg == ".." || seg.ends_with('.') || seg.ends_with(' ') {
        return false;
    }
    if seg
        .chars()
        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return false;
    }
    !is_device_name(seg)
}

/// `CON`, `nul.txt`, `COM1`, `LPT3 .log`: Windows opens the device, not a file, whatever the folder.
fn is_device_name(seg: &str) -> bool {
    let stem = seg
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let mut chars = stem.chars();
    let head: String = chars.by_ref().take(3).collect();
    matches!(head.as_str(), "COM" | "LPT")
        && matches!(
            (chars.next(), chars.next()),
            (Some('0'..='9' | '¹' | '²' | '³'), None)
        )
}

/// Resolve `path` to the real path, or `None` for anything that is not a plain file or folder this computer
/// should name to another person: bad text, a path that does not exist, a name that is not UTF-8.
pub(crate) fn canonical(path: &str) -> Option<Canonical> {
    if !lexical_ok(path) {
        return None;
    }
    let os = std::fs::canonicalize(path).ok()?;
    let file_ref = spelled(&os)?;
    let dir_ref = if file_ref.ends_with('/') {
        file_ref.clone()
    } else {
        format!("{file_ref}/")
    };
    Some(Canonical {
        os,
        file_ref,
        dir_ref,
    })
}

/// A resolved path in the one spelling grants use.
pub(crate) fn spelled(real: &Path) -> Option<String> {
    let s = real.to_str()?;
    if cfg!(windows) {
        // `canonicalize` answers `\\?\C:\x`; a share (`\\?\UNC\...`) or a volume without a letter is not shareable.
        let s = s.strip_prefix(r"\\?\").unwrap_or(s);
        let b = s.as_bytes();
        if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
            return None;
        }
        let mut out = s.replace('\\', "/");
        out[..1].make_ascii_uppercase();
        Some(trim_trailing_slash(out, 3))
    } else {
        Some(trim_trailing_slash(s.to_string(), 1))
    }
}

/// Drop a trailing `/` unless the path is only its root (`/` or `C:/`, `root_len` long).
fn trim_trailing_slash(mut s: String, root_len: usize) -> String {
    while s.len() > root_len && s.ends_with('/') {
        s.pop();
    }
    s
}

/// The ref a grant to `path` stores: the canonical path, a folder with its trailing `/`. `Err` says what to tell the
/// person making the grant (it is their own computer: the reason may name the problem).
pub(crate) fn grant_ref(path: &str) -> Result<String, String> {
    if !lexical_ok(path) {
        return Err("INVALID_ARG: share an absolute path on this computer (no `..`, no network or device path)".into());
    }
    let c =
        canonical(path).ok_or_else(|| "INVALID_ARG: that path does not exist here".to_string())?;
    let meta = std::fs::metadata(&c.os)
        .map_err(|_| "INVALID_ARG: that path cannot be read".to_string())?;
    if meta.is_dir() {
        Ok(c.dir_ref)
    } else if meta.is_file() {
        Ok(c.file_ref)
    } else {
        Err("INVALID_ARG: only a file or a folder can be shared".into())
    }
}
