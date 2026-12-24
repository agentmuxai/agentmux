// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where agents' working folders are. A working folder holds the person's work, so it outlives the version that made
//! it: every agent's goes under `<AgentMux home>/agents`, outside any version's folder, and an old version whose folder
//! holds one is kept. Versions before 0.60.96 made the folders of agents Move in created under their own data
//! (`versions/<v>/data/agents/moved-in/`); those stay where they are.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::backend::base::expand_home_dir_safe;
use crate::backend::move_in::team::MOVED_IN;
use crate::backend::storage::store::Store;

/// The folder agents' folders go in, for a srv whose data is in `data_dir`. A data folder outside the AgentMux home
/// keeps them with its data, so an instance on a home of its own never reaches into another.
pub fn agents_root(data_dir: &Path) -> PathBuf {
    agents_root_under(&expand_home_dir_safe("~/.agentmux"), data_dir)
}

fn agents_root_under(home: &Path, data_dir: &Path) -> PathBuf {
    if data_dir.starts_with(home) {
        home.join("agents")
    } else {
        data_dir.join("agents")
    }
}

/// Where a new folder proposed as `folder` is made. A proposal from an earlier version names one under that version's
/// own data, which becomes the same name under `moved_in`. Any other path is as given.
pub fn current_place(folder: &Path, moved_in: &Path) -> PathBuf {
    if folder.starts_with(moved_in) {
        return folder.to_path_buf();
    }
    let parts: Vec<&OsStr> = folder.components().map(|c| c.as_os_str()).collect();
    let earlier = |w: &[&OsStr]| w[0] == "versions" && w[2] == "data" && w[3] == "agents" && w[4] == MOVED_IN;
    match parts.windows(5).position(earlier) {
        Some(at) if parts.len() > at + 5 => moved_in.join(parts[at + 5..].iter().collect::<PathBuf>()),
        _ => folder.to_path_buf(),
    }
}

/// The folders the agents work in, expanded as a launch would; `None` when they cannot all be read.
pub fn all(store: &Store) -> Option<Vec<PathBuf>> {
    match store.agent_working_folders() {
        Ok(folders) => Some(
            folders.iter().map(|f| f.trim()).filter(|f| !f.is_empty()).map(expand_home_dir_safe).collect(),
        ),
        Err(e) => {
            tracing::warn!(error = %e, "agent folders: the agents could not be listed");
            None
        }
    }
}

/// [`all`], for removing old versions: also `None` without the list shared by every channel and version.
pub fn all_for_removal(store: &Store) -> Option<Vec<PathBuf>> {
    store.shared_def_registry()?;
    all(store)
}

/// `wanted`, or the first of `wanted-2`, `wanted-3`, … that is not an agent's folder and holds none.
pub fn free_of_agents(wanted: PathBuf, agents: &[PathBuf]) -> Result<PathBuf, String> {
    let taken = |folder: &Path| agents.iter().any(|a| is_inside(a, folder));
    if !taken(&wanted) {
        return Ok(wanted);
    }
    let name = wanted.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    (2..100)
        .map(|n| wanted.with_file_name(format!("{name}-{n}")))
        .find(|folder| !taken(folder))
        .ok_or_else(|| format!("every folder named like {} is an agent's already", wanted.display()))
}

/// Whether removing the version folder `dir` could take an agent's folder with it: one of `agents` is inside it, or Move
/// in made folders in its data. Yes when either cannot be read.
pub fn holds_agent_folder(dir: &Path, agents: Option<&[PathBuf]>) -> bool {
    let Some(agents) = agents else { return true };
    // A removal that stopped half way left the folder under another name; the agents name it as it was.
    let was = dir
        .file_name()
        .and_then(OsStr::to_str)
        .and_then(|n| n.split_once(".removing-"))
        .map(|(stem, _)| dir.with_file_name(stem));
    if agents.iter().any(|a| is_inside(a, dir) || was.as_deref().is_some_and(|was| is_inside(a, was))) {
        return true;
    }
    match std::fs::read_dir(dir.join("data").join("agents").join(MOVED_IN)) {
        Ok(mut entries) => entries.next().is_some(),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Whether `folder` is `dir` or inside it, by name or by where the links lead.
fn is_inside(folder: &Path, dir: &Path) -> bool {
    let inside = |f: String, d: String| f == d || f.starts_with(&format!("{d}/"));
    let real = |p: &Path| comparable(&std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
    inside(comparable(folder), comparable(dir)) || inside(real(folder), real(dir))
}

fn comparable(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    // `canonicalize` on Windows gives a `\\?\C:\...` path.
    let text = text.strip_prefix("//?/").unwrap_or(&text).trim_end_matches('/');
    if cfg!(any(windows, target_os = "macos")) {
        text.to_lowercase()
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_go_under_the_home_and_stay_with_data_that_is_outside_it() {
        let home = Path::new("/h/.agentmux");
        let version_data = home.join("channels/stable/versions/0.60.96/data");
        assert_eq!(agents_root_under(home, &version_data), home.join("agents"));
        let elsewhere = Path::new("/tmp/own/data");
        assert_eq!(agents_root_under(home, elsewhere), elsewhere.join("agents"));
    }

    #[test]
    fn a_folder_proposed_under_an_earlier_version_moves_to_the_current_place() {
        let moved_in = Path::new("/h/.agentmux/agents/moved-in");
        let earlier = Path::new("/h/.agentmux/channels/stable/versions/0.60.95/data/agents/moved-in/site");
        assert_eq!(current_place(earlier, moved_in), moved_in.join("site"));
        assert_eq!(current_place(&moved_in.join("site"), moved_in), moved_in.join("site"));
        let own = Path::new("/h/projects/site");
        assert_eq!(current_place(own, moved_in), own);
    }

    #[test]
    fn a_name_that_is_an_agents_folder_is_passed_over() {
        let root = Path::new("/h/.agentmux/agents/moved-in");
        let agents = [root.join("site"), root.join("site-2/inner")];
        assert_eq!(free_of_agents(root.join("notes"), &agents).unwrap(), root.join("notes"));
        assert_eq!(free_of_agents(root.join("site"), &agents).unwrap(), root.join("site-3"));
    }

    #[test]
    fn a_version_folder_holds_an_agent_folder_that_is_named_or_was_moved_in_there() {
        let root = tempfile::tempdir().unwrap();
        let version = root.path().join("0.60.95");
        std::fs::create_dir_all(&version).unwrap();
        assert!(!holds_agent_folder(&version, Some(&[])));
        assert!(holds_agent_folder(&version, None), "an unreadable list keeps the folder");

        let inside = [version.join("data/work/site")];
        assert!(holds_agent_folder(&version, Some(&inside)));
        assert!(holds_agent_folder(&root.path().join("0.60.95.removing-7"), Some(&inside)));
        let beside = [root.path().join("0.60.951/data")];
        assert!(!holds_agent_folder(&version, Some(&beside)));

        std::fs::create_dir_all(version.join("data/agents/moved-in")).unwrap();
        assert!(!holds_agent_folder(&version, Some(&[])), "nothing was made in it");
        std::fs::create_dir_all(version.join("data/agents/moved-in/site")).unwrap();
        assert!(holds_agent_folder(&version, Some(&[])));
    }
}
