// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which volume of the Disk readout holds AgentMux's own data, its history among it.
//!
//! The sysinfo event lists every volume as `disk:vol:<mount>:*` keys and marks the one the readout watches. On Unix the watched
//! volume is the one backing the data folder; on Windows it is the page file's drive, which is not always that one. The `:data`
//! marker names the volume that does hold the data, so the status bar's low-disk notice says "agents' history is kept on this
//! volume" only of a volume that carries it.

use std::collections::HashMap;

/// Marks `mount` (as `disk:vol:<mount>:*` names it) as the volume that holds AgentMux's data.
pub(super) fn mark(values: &mut HashMap<String, f64>, mount: &str) {
    values.insert(format!("disk:vol:{mount}:data"), 1.0);
}

/// Marks the Windows drive AgentMux's data folder is on, when it is on one the readout can name.
#[cfg(target_os = "windows")]
pub(super) fn mark_windows(values: &mut HashMap<String, f64>) {
    if let Some(letter) = drive_letter_of(&crate::backend::base::get_mux_data_dir().to_string_lossy()) {
        mark(values, &format!("{letter}:\\"));
    }
}

/// The upper-case drive letter a Windows path starts with (`C:\Users\me`, `c:/x`, `\\?\D:\y`); `None` for a path with no drive (a
/// UNC share, a relative path), which names no volume the Disk readout lists.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn drive_letter_of(path: &str) -> Option<char> {
    let mut chars = path.trim_start_matches(r"\\?\").chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    (chars.next() == Some(':')).then(|| letter.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drive_of_a_windows_path_is_its_upper_case_letter() {
        assert_eq!(drive_letter_of(r"C:\Users\me\.agentmux"), Some('C'));
        assert_eq!(drive_letter_of("e:/data"), Some('E'));
        assert_eq!(drive_letter_of(r"\\?\D:\agentmux"), Some('D'), "the long-path prefix is looked through");
        assert_eq!(drive_letter_of(r"\\?\UNC\server\share"), None, "a verbatim share has no drive");
    }

    #[test]
    fn a_path_with_no_drive_names_no_volume() {
        assert_eq!(drive_letter_of(r"\\server\share\x"), None);
        assert_eq!(drive_letter_of(".agentmux"), None);
        assert_eq!(drive_letter_of("/home/me"), None);
        assert_eq!(drive_letter_of(""), None);
    }

    #[test]
    fn the_marker_is_written_under_the_volume_the_readout_names() {
        let mut values = HashMap::new();
        mark(&mut values, r"E:\");
        mark(&mut values, "/home");
        assert_eq!(values[r"disk:vol:E:\:data"], 1.0);
        assert_eq!(values["disk:vol:/home:data"], 1.0);
        assert_eq!(values.len(), 2);
    }
}
