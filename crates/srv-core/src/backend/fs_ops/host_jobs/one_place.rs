// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Two sides that are one place: one folder reached by two connection names
//! (`box` and `me@box`), or this computer reached over SSH. Names don't tell,
//! so a marker file written on one side is looked for from the other. A move
//! that missed it would put a file over itself and then remove it.

use std::collections::HashMap;

use super::{host_error, stat_now, End, Transfer};
use crate::backend::rpc_types::FsOpKind;

/// One source to transfer, as planned.
pub(super) struct Item {
    pub(super) src: String,
    /// Copied into the folder it is already in: kept as `name (n)`.
    pub(super) duplicate: bool,
}

/// What a marker in the destination folder showed the source's side.
#[derive(Default)]
pub(super) struct Seen {
    /// The source's side sees the destination folder at the same path.
    same_paths: bool,
    /// By source: it is already in the destination folder.
    in_dest: Vec<bool>,
}

/// Ask the source's side whether it can see the destination folder. Nothing to
/// ask when both sides are one connection: their paths already tell.
pub(super) async fn look(
    kind: FsOpKind,
    src: &End,
    sources: &[String],
    dest: &End,
    dest_dir: &str,
) -> Result<Seen, String> {
    if src.same_host(dest) {
        return Ok(Seen::default());
    }
    let name = format!(".agentmux-part-{}", uuid::Uuid::new_v4().simple());
    let marker = dest.join(dest_dir, &name);
    if let Err(e) = write_empty(dest, &marker).await {
        // A copy destroys nothing: it goes on, and fails where it can't write.
        return match kind {
            FsOpKind::Move => Err(cant_tell(&e)),
            _ => Ok(Seen::default()),
        };
    }
    let seen = find(src, sources, dest_dir, &name).await;
    remove(dest, &marker).await;
    seen
}

async fn find(src: &End, sources: &[String], dest_dir: &str, marker: &str) -> Result<Seen, String> {
    // Not being able to look there at all is not seeing it: the look beside
    // each source, which the source's side can always do, still follows.
    let same_paths = matches!(
        stat_now(src, &src.join(dest_dir, marker)).await,
        Ok(Some(()))
    );
    let mut parents: HashMap<String, bool> = HashMap::new();
    let mut in_dest = Vec::with_capacity(sources.len());
    for source in sources {
        let parent = src.parent(source);
        let there = match parents.get(&parent) {
            Some(there) => *there,
            None => {
                let beside = src.join(&parent, marker);
                let there = stat_now(src, &beside)
                    .await
                    .map_err(|e| cant_tell(&e))?
                    .is_some();
                parents.insert(parent, there);
                there
            }
        };
        in_dest.push(there);
    }
    Ok(Seen {
        same_paths,
        in_dest,
    })
}

fn cant_tell(why: &str) -> String {
    format!("Couldn't check that the two are different places, so nothing was moved: {why}")
}

async fn write_empty(end: &End, path: &str) -> Result<(), String> {
    match end {
        End::Local => std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map(|_| ())
            .map_err(|e| e.to_string()),
        End::Host { files, .. } => files.write(path, Vec::new()).await.map_err(host_error),
    }
}

async fn remove(end: &End, path: &str) {
    let removed = match end {
        End::Local => std::fs::remove_file(path).map_err(|e| e.to_string()),
        End::Host { files, .. } => files.delete(path, false).await.map_err(host_error),
    };
    if let Err(e) = removed {
        tracing::debug!(error = %e, "fs.op: a marker file wasn't removed");
    }
}

fn under(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir)
        .is_some_and(|rest| rest.starts_with('/'))
        || (dir == "/" && path.starts_with('/') && path != "/")
}

/// The local plan's rules (`jobs::plan`) where source and destination are one
/// tree (one connection, or two that see it at the same paths): a folder never
/// into itself or a folder of its own; a move into the folder it is in is
/// nothing to do, a copy there is a duplicate; and no destination lands on a
/// folder holding another source. Between two trees only a source the marker
/// found in the destination folder is treated so.
/// `sources` and `dest_dir` have their parents' links resolved (`Realpath`),
/// each source its own name kept, so a link to an ancestor isn't taken for
/// the ancestor.
pub(super) fn plan(
    kind: FsOpKind,
    src: &End,
    sources: &[String],
    dest: &End,
    dest_dir: &str,
    seen: &Seen,
) -> Result<Vec<Item>, String> {
    let one_tree = src.same_host(dest) || seen.same_paths;
    let verb = if kind == FsOpKind::Move {
        "move"
    } else {
        "copy"
    };
    let mut items = Vec::new();
    let mut keys = Vec::new();
    for (i, key) in sources.iter().enumerate() {
        if one_tree && (dest_dir == key || under(dest_dir, key)) {
            return Err(format!("Can't {verb} a folder into itself."));
        }
        let in_dest_already =
            seen.in_dest.get(i) == Some(&true) || (one_tree && src.parent(key) == dest_dir);
        if in_dest_already && kind == FsOpKind::Move {
            continue;
        }
        items.push(Item {
            src: key.clone(),
            duplicate: in_dest_already,
        });
        keys.push(key);
    }
    if !one_tree {
        return Ok(items);
    }
    // E.g. copying `/a/d/d` into `/a` would merge into `/a/d`, which holds
    // the source itself.
    let landing: std::collections::HashSet<String> = items
        .iter()
        .filter(|i| !i.duplicate)
        .map(|i| src.name(&i.src))
        .collect();
    for (item, key) in items.iter().zip(&keys) {
        let rest = if dest_dir == "/" {
            key.strip_prefix('/')
        } else {
            key.strip_prefix(&format!("{dest_dir}/"))
        };
        let Some(rest) = rest else { continue };
        let mut parts = rest.split('/').filter(|p| !p.is_empty());
        if let (Some(first), Some(_)) = (parts.next(), parts.next()) {
            if landing.contains(first) {
                return Err(format!(
                    "Can't {verb} there: “{first}” would land on the folder that holds “{}”.",
                    src.name(&item.src)
                ));
            }
        }
    }
    Ok(items)
}

impl Transfer<'_> {
    /// Why a move that replaces a file must not go on. Its temp file showing up
    /// beside the source means the source's folder is the destination folder:
    /// the file to be replaced is the source, and removing the source would
    /// remove the result.
    pub(super) fn onto_itself(&self, src: &str, temp: &str, replace: bool) -> Option<String> {
        if !replace || self.kind != FsOpKind::Move || self.src.same_host(&self.dest) {
            return None;
        }
        let beside = self.src.join(&self.src.parent(src), &self.dest.name(temp));
        match self.src.stat(self.rt, &beside) {
            Ok(None) => None,
            Ok(Some(_)) => Some(format!(
                "“{}” is already there: both sides are one folder. Nothing was changed.",
                self.src.name(src)
            )),
            Err(e) => Some(cant_tell(&e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_under_its_ancestors_only() {
        assert!(
            under("/a/b", "/a") && under("/a", "/") && !under("/ab", "/a") && !under("/a", "/a")
        );
    }

    // Linux: a host's paths are POSIX, so the test home's must be.
    #[cfg(target_os = "linux")]
    mod two_names {
        use std::path::Path;

        use tokio::runtime::Handle;

        use super::super::super::tests::{events, finished};
        use super::super::super::{start, End, Transfer};
        use crate::backend::fs_ops::jobs::JOBS;
        use crate::backend::fs_ops::platform::display_path;
        use crate::backend::remote::files::RemoteFiles;
        use crate::backend::rpc_types::{FsOpChoice, FsOpEvent, FsOpEventState, FsOpKind};

        /// A connection called `conn` to a host whose home is `home`.
        async fn named(conn: &str, home: &Path) -> End {
            let (r, w) = crate::backend::remote::files::testing::helper(home.to_path_buf());
            End::host(RemoteFiles::over(conn, r, w, Box::new(())).await.unwrap())
        }

        /// Move `source` into `dest_dir`, answering any question with Replace.
        async fn move_replacing(src: End, source: &Path, dest: End, dest_dir: &Path) -> FsOpEvent {
            let (emit, seen) = events();
            let op = start(
                FsOpKind::Move,
                src,
                vec![display_path(source)],
                dest,
                display_path(dest_dir),
                emit,
            )
            .await
            .unwrap();
            for _ in 0..500 {
                let state = |s: FsOpEventState| seen.lock().unwrap().iter().any(|e| e.state == s);
                if state(FsOpEventState::Conflict) {
                    JOBS.resolve(&op.op_id, None, FsOpChoice::Replace, true).unwrap();
                    break;
                }
                if state(FsOpEventState::Done) || state(FsOpEventState::Failed) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            finished(&seen).await
        }

        fn names_in(dir: &Path) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_file_moved_onto_itself_through_another_name_stays() {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path().join("d");
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("a.txt"), b"keep me").unwrap();
            let one = named("box", home.path()).await;
            let other = named("me@box", home.path()).await;

            let end = move_replacing(one, &dir.join("a.txt"), other, &dir).await;

            assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
            assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), b"keep me");
            assert_eq!(names_in(&dir), ["a.txt"], "no marker or temp file is left");
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_folder_moved_onto_itself_through_another_name_keeps_everything() {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path().join("d");
            std::fs::create_dir_all(dir.join("proj/empty")).unwrap();
            std::fs::write(dir.join("proj/a.txt"), b"keep me").unwrap();
            let one = named("box", home.path()).await;
            let other = named("me@box", home.path()).await;

            let end = move_replacing(one, &dir.join("proj"), other, &dir).await;

            assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
            assert_eq!(names_in(&dir.join("proj")), ["a.txt", "empty"]);
            assert_eq!(std::fs::read(dir.join("proj/a.txt")).unwrap(), b"keep me");
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_folder_is_not_moved_into_itself_through_another_name() {
            let home = tempfile::tempdir().unwrap();
            let proj = home.path().join("proj");
            std::fs::create_dir_all(proj.join("sub")).unwrap();
            let one = named("box", home.path()).await;
            let other = named("me@box", home.path()).await;
            let (emit, _seen) = events();

            let refused = start(
                FsOpKind::Move,
                one,
                vec![display_path(&proj)],
                other,
                display_path(&proj.join("sub")),
                emit,
            )
            .await
            .unwrap_err();

            assert!(refused.contains("into itself"), "{refused}");
            assert_eq!(names_in(&proj.join("sub")), Vec::<String>::new());
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn two_different_hosts_still_move_and_replace() {
            let here = tempfile::tempdir().unwrap();
            let there = tempfile::tempdir().unwrap();
            for (home, text) in [(&here, "new"), (&there, "old")] {
                std::fs::create_dir(home.path().join("d")).unwrap();
                std::fs::write(home.path().join("d/a.txt"), text).unwrap();
            }
            let one = named("box", here.path()).await;
            let other = named("other", there.path()).await;

            let source = here.path().join("d/a.txt");
            let end = move_replacing(one, &source, other, &there.path().join("d")).await;

            assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
            assert!(!source.exists());
            assert_eq!(std::fs::read(there.path().join("d/a.txt")).unwrap(), b"new");
            assert_eq!(names_in(&there.path().join("d")), ["a.txt"]);
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn the_check_before_a_replace_sees_one_folder() {
            let home = tempfile::tempdir().unwrap();
            let source = display_path(&home.path().join("a.txt"));
            let temp = display_path(&home.path().join(".agentmux-part-x"));
            std::fs::write(&source, b"x").unwrap();
            std::fs::write(&temp, b"").unwrap();
            let one = named("box", home.path()).await;
            let same = named("me@box", home.path()).await;
            let rt = Handle::current();

            tokio::task::spawn_blocking(move || {
                let t = Transfer {
                    rt: &rt,
                    kind: FsOpKind::Move,
                    src: one,
                    dest: same,
                    measured: Default::default(),
                };
                let why = t.onto_itself(&source, &temp, true).unwrap();
                assert!(why.contains("one folder"), "{why}");
                // Not a replace: nothing that is there goes away.
                assert_eq!(t.onto_itself(&source, &temp, false), None);
                // A temp file that isn't beside the source: another folder.
                let elsewhere = display_path(&home.path().join(".agentmux-part-y"));
                assert_eq!(t.onto_itself(&source, &elsewhere, true), None);
            })
            .await
            .unwrap();
        }
    }
}
