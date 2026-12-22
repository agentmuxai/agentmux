// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Windows paths, compared as the file system does: slashes either way, letters of any case.

fn normal(path: &str) -> String {
    path.replace('/', "\\").to_ascii_lowercase()
}

/// The folder part of `path` (no trailing separator), or `None` when it has none.
pub fn folder_of(path: &str) -> Option<&str> {
    path.rsplit_once(['\\', '/'])
        .map(|(dir, _)| dir)
        .filter(|d| !d.is_empty())
}

/// Whether `path` is inside `dir`, at any depth, and not `dir` itself or a folder whose name only begins like it.
pub fn is_under(path: &str, dir: &str) -> bool {
    let (path, dir) = (normal(path), normal(dir));
    let dir = dir.trim_end_matches('\\');
    !dir.is_empty()
        && path.len() > dir.len() + 1
        && path.starts_with(dir)
        && path.as_bytes()[dir.len()] == b'\\'
        && !path.contains("\\..\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_under_its_folder_at_any_depth_whatever_the_case_and_slashes() {
        assert!(is_under(
            r"C:\Apps\AgentMux\runtime\agentmux-srv-1.exe",
            r"C:\Apps\AgentMux"
        ));
        assert!(is_under(
            "c:/apps/agentmux/runtime/x.exe",
            r"C:\Apps\AgentMux\"
        ));
        assert!(is_under(r"C:\Apps\AgentMux\x.exe", r"C:\Apps\AgentMux"));
    }

    #[test]
    fn a_neighbour_a_parent_the_folder_itself_and_a_dotdot_are_not_under() {
        assert!(!is_under(
            r"C:\Apps\AgentMuxEvil\x.exe",
            r"C:\Apps\AgentMux"
        ));
        assert!(!is_under(r"C:\Apps\x.exe", r"C:\Apps\AgentMux"));
        assert!(!is_under(r"C:\Apps\AgentMux", r"C:\Apps\AgentMux"));
        assert!(!is_under(
            r"C:\Apps\AgentMux\..\Evil\x.exe",
            r"C:\Apps\AgentMux"
        ));
        assert!(!is_under(r"C:\x.exe", ""));
    }

    #[test]
    fn the_folder_of_a_path_drops_the_file_name() {
        assert_eq!(
            folder_of(r"C:\Apps\AgentMux\agentmux.exe"),
            Some(r"C:\Apps\AgentMux")
        );
        assert_eq!(folder_of("agentmux.exe"), None);
    }
}
