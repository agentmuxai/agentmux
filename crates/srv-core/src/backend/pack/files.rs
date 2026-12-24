// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pack's files, held in memory: what is hashed, checked and installed are the same bytes, read once.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::Path;

use super::{refuse, Refusal};
use crate::backend::widget::packages::is_system_litter;

/// Path inside the pack (`/`-separated) → the file's bytes.
pub type Files = BTreeMap<String, Vec<u8>>;

pub const MAX_PACK_BYTES: u64 = 100 * 1024 * 1024;
pub const MAX_PACK_FILES: usize = 5000;
/// A path inside a pack, so that it still fits under an install folder on a computer with short paths.
const MAX_PATH: usize = 180;

/// Read a pack folder: its files, and what was left out as a system's own litter. Sizes and counts are what was
/// read, not what the folder says beforehand.
pub fn read_folder(dir: &Path) -> Result<(Files, Vec<String>), Refusal> {
    let unreadable = |what: &str, e: std::io::Error| refuse("unreadable", format!("can't read {what}: {e}"));
    if !std::fs::metadata(dir).map_err(|e| unreadable("the pack folder", e))?.is_dir() {
        return Err(refuse("unreadable", "a pack is a folder"));
    }
    let mut files = Files::new();
    let mut skipped = Vec::new();
    let mut total: u64 = 0;
    let mut folders: usize = 0;
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((path, inside)) = stack.pop() {
        let shown = if inside.is_empty() { "the pack folder" } else { inside.as_str() };
        for entry in std::fs::read_dir(&path).map_err(|e| unreadable(shown, e))? {
            let entry = entry.map_err(|e| unreadable(shown, e))?;
            let os_name = entry.file_name();
            let Some(name) = os_name.to_str() else {
                return Err(refuse("bad-name", format!("{shown} has a file whose name isn't text")));
            };
            let rel = if inside.is_empty() { name.to_string() } else { format!("{inside}/{name}") };
            if is_system_litter(name) {
                skipped.push(rel);
                continue;
            }
            let kind = entry.file_type().map_err(|e| unreadable(&rel, e))?;
            if kind.is_symlink() {
                return Err(refuse("link", format!("{rel} is a link; a pack can't contain links")));
            }
            check_path(&rel)?;
            if kind.is_dir() {
                folders += 1;
                if folders > MAX_PACK_FILES {
                    return Err(refuse("too-many-files", format!("the pack has over {MAX_PACK_FILES} folders")));
                }
                stack.push((entry.path(), rel));
                continue;
            }
            if !kind.is_file() {
                return Err(refuse("not-a-file", format!("{rel} isn't a file or a folder")));
            }
            if files.len() >= MAX_PACK_FILES {
                return Err(too_many());
            }
            let mut bytes = Vec::new();
            let left = MAX_PACK_BYTES - total;
            std::fs::File::open(entry.path())
                .and_then(|f| f.take(left + 1).read_to_end(&mut bytes))
                .map_err(|e| unreadable(&rel, e))?;
            if bytes.len() as u64 > left {
                return Err(too_large());
            }
            total += bytes.len() as u64;
            files.insert(rel, bytes);
        }
    }
    skipped.sort();
    Ok((files, skipped))
}

fn too_large() -> Refusal {
    refuse("too-large", format!("the pack is over {} MB", MAX_PACK_BYTES / (1024 * 1024)))
}

fn too_many() -> Refusal {
    refuse("too-many-files", format!("the pack has over {MAX_PACK_FILES} files"))
}

/// The rules every set of files meets, however it was read: names every computer can hold, no two that differ
/// only in case, and the pack's limits.
pub fn check_files(files: &Files) -> Result<(), Refusal> {
    if files.len() > MAX_PACK_FILES {
        return Err(too_many());
    }
    if files.values().map(|b| b.len() as u64).sum::<u64>() > MAX_PACK_BYTES {
        return Err(too_large());
    }
    // Every file and folder by its lower-case spelling.
    let mut spelled: HashMap<String, &str> = HashMap::new();
    for path in files.keys() {
        check_path(path)?;
        if path.split('/').any(is_system_litter) {
            return Err(refuse("litter", format!("{path} is a system's own file and is never part of a pack")));
        }
        let ends = path.match_indices('/').map(|(i, _)| i).chain([path.len()]);
        for end in ends {
            let part = &path[..end];
            if end < path.len() && files.contains_key(part) {
                return Err(refuse("bad-name", format!("{part} is both a file and a folder")));
            }
            if let Some(other) = spelled.insert(part.to_ascii_lowercase(), part) {
                if other != part {
                    return Err(refuse("case-clash", format!("{other} and {part} differ only in case; rename one")));
                }
            }
        }
    }
    Ok(())
}

fn check_path(path: &str) -> Result<(), Refusal> {
    let bad = |why: &str| Err(refuse("bad-name", format!("{path:?} {why}")));
    if path.len() > MAX_PATH {
        return bad("is too long a path for some computers");
    }
    for name in path.split('/') {
        if name.is_empty() || name == "." || name == ".." {
            return bad("isn't a path inside the pack");
        }
        if !name.bytes().all(|b| (b' '..=b'~').contains(&b) && !b"<>:\"\\|?*".contains(&b)) {
            return bad("has a character some computers can't hold in a name (use plain letters, digits, . _ -)");
        }
        if name.ends_with('.') || name.ends_with(' ') || name.starts_with(' ') {
            return bad("starts or ends a name with a space or a dot, which some computers drop");
        }
        if reserved(name) {
            return bad("uses a name Windows keeps for itself (such as CON or COM1)");
        }
    }
    Ok(())
}

fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit())
}
