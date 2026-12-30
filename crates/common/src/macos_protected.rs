// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which folders macOS protects with a privacy prompt (TCC).
//!
//! On macOS the first time an app reads, lists or watches inside one of these
//! folders, the system asks the person ("AgentMux would like to access files
//! in your Documents folder"). That is right when the person just asked for
//! that folder, and wrong when AgentMux did it by itself at launch or while
//! idle. Background work calls [`protected_place`] and leaves such a folder
//! alone until something the person did needs it.
//!
//! The lookup is by path text only: it never touches the disk, so asking
//! never raises a prompt. It compares ignoring case (APFS does by default).
//! Off macOS [`protected_place`] always answers `None`; [`protected_place_in`]
//! applies the macOS rules on any OS, for tests.

use std::path::{Component, Path};

/// A folder macOS guards with a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectedPlace {
    Desktop,
    Documents,
    Downloads,
    /// iCloud Drive (`~/Library/Mobile Documents`).
    ICloudDrive,
    /// A disk under `/Volumes` (external, network or a disk image).
    Volumes,
    /// Another app's data: Mail, Messages, Safari, Calendars, Contacts,
    /// Reminders, Photos, or another app's Containers.
    AppData,
}

impl ProtectedPlace {
    /// The name to show the person ("Documents").
    pub fn label(self) -> &'static str {
        match self {
            ProtectedPlace::Desktop => "Desktop",
            ProtectedPlace::Documents => "Documents",
            ProtectedPlace::Downloads => "Downloads",
            ProtectedPlace::ICloudDrive => "iCloud Drive",
            ProtectedPlace::Volumes => "an external or network volume",
            ProtectedPlace::AppData => "another app's data",
        }
    }
}

/// Folders under `~/Library` that hold other apps' data behind a prompt.
const LIBRARY_APP_DATA: &[&str] = &[
    "mail",
    "messages",
    "safari",
    "calendars",
    "reminders",
    "containers",
    "group containers",
    "suggestions",
    "homekit",
    "metadata",
    "ichat",
    "cookies",
    "mobile documents",
];

fn lower(c: Component<'_>) -> Option<String> {
    match c {
        Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
        _ => None,
    }
}

/// The protected place `path` is in or is, judged as macOS would, whatever
/// this OS is. `home` is the person's home folder. A relative path, or a path
/// holding `..`, is never judged ("absolute" meaning it starts at the root, which `/Users/me` does on
/// every OS, so the macOS rules can be tested anywhere) protected: callers pass a resolved path, and
/// a guess about an unresolved one could be wrong either way.
pub fn protected_place_in(path: &Path, home: &Path) -> Option<ProtectedPlace> {
    if !path.has_root() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let path_parts: Vec<String> = path.components().filter_map(lower).collect();
    if path_parts.first().map(String::as_str) == Some("volumes") && path_parts.len() >= 2 {
        // `/Volumes/<disk>`: the boot disk's own link (`Macintosh HD`) points back at `/`, but the
        // path text cannot tell, so every entry counts.
        return Some(ProtectedPlace::Volumes);
    }
    let home_parts: Vec<String> = home.components().filter_map(lower).collect();
    if home_parts.is_empty() || path_parts.len() <= home_parts.len() || !path_parts.starts_with(&home_parts) {
        return None;
    }
    let rest = &path_parts[home_parts.len()..];
    match rest[0].as_str() {
        "desktop" => Some(ProtectedPlace::Desktop),
        "documents" => Some(ProtectedPlace::Documents),
        "downloads" => Some(ProtectedPlace::Downloads),
        "library" => match rest.get(1).map(String::as_str) {
            Some("mobile documents") => Some(ProtectedPlace::ICloudDrive),
            Some(name) if LIBRARY_APP_DATA.contains(&name) => Some(ProtectedPlace::AppData),
            _ => None,
        },
        _ => None,
    }
}

/// [`protected_place_in`] for this machine: macOS rules on macOS, `None`
/// everywhere else (Windows and Linux have no such prompt for these folders).
pub fn protected_place(path: &Path) -> Option<ProtectedPlace> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let home = crate::home::dir()?;
    protected_place_in(path, &home)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(p: &str) -> Option<ProtectedPlace> {
        protected_place_in(Path::new(p), Path::new("/Users/me"))
    }

    #[test]
    fn the_three_user_folders_and_everything_inside_them() {
        assert_eq!(at("/Users/me/Documents"), Some(ProtectedPlace::Documents));
        assert_eq!(at("/Users/me/Documents/repo/src"), Some(ProtectedPlace::Documents));
        assert_eq!(at("/Users/me/Desktop/x"), Some(ProtectedPlace::Desktop));
        assert_eq!(at("/Users/me/Downloads"), Some(ProtectedPlace::Downloads));
    }

    #[test]
    fn the_names_are_compared_ignoring_case() {
        assert_eq!(at("/Users/me/documents/a"), Some(ProtectedPlace::Documents));
        assert_eq!(at("/users/ME/DESKTOP"), Some(ProtectedPlace::Desktop));
    }

    #[test]
    fn icloud_drive_and_other_apps_data() {
        assert_eq!(at("/Users/me/Library/Mobile Documents/com~apple~CloudDocs/x"), Some(ProtectedPlace::ICloudDrive));
        assert_eq!(at("/Users/me/Library/Mail/V10"), Some(ProtectedPlace::AppData));
        assert_eq!(at("/Users/me/Library/Messages"), Some(ProtectedPlace::AppData));
        assert_eq!(at("/Users/me/Library/Safari/History.db"), Some(ProtectedPlace::AppData));
        assert_eq!(at("/Users/me/Library/Containers/com.other.app/Data"), Some(ProtectedPlace::AppData));
        assert_eq!(at("/Users/me/Library/Group Containers/group.x"), Some(ProtectedPlace::AppData));
    }

    #[test]
    fn volumes_count_but_the_volumes_folder_itself_does_not() {
        assert_eq!(at("/Volumes/Backup/repo"), Some(ProtectedPlace::Volumes));
        assert_eq!(at("/Volumes/Backup"), Some(ProtectedPlace::Volumes));
        assert_eq!(at("/Volumes"), None);
    }

    #[test]
    fn our_own_folders_and_the_rest_of_home_are_not_protected() {
        assert_eq!(at("/Users/me"), None);
        assert_eq!(at("/Users/me/.agentmux/agents/x"), None);
        assert_eq!(at("/Users/me/.config/claude-a"), None);
        assert_eq!(at("/Users/me/code/repo"), None);
        assert_eq!(at("/Users/me/Library/Application Support/Cursor"), None);
        assert_eq!(at("/Users/me/Library/Caches"), None);
        assert_eq!(at("/Users/me/DocumentsOld"), None);
        assert_eq!(at("/tmp/Documents"), None);
        assert_eq!(at("/Users/other/Documents"), None);
    }

    #[test]
    fn an_unresolved_path_is_never_judged() {
        assert_eq!(at("Documents/x"), None);
        assert_eq!(at("/Users/me/code/../Documents"), None);
    }

    #[test]
    fn off_macos_nothing_is_protected() {
        if !cfg!(target_os = "macos") {
            assert_eq!(protected_place(Path::new("/Users/me/Documents")), None);
        }
    }

    #[test]
    fn labels_read_as_a_sentence_fragment() {
        assert_eq!(ProtectedPlace::Documents.label(), "Documents");
        assert_eq!(ProtectedPlace::ICloudDrive.label(), "iCloud Drive");
    }
}
