// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
#[cfg(target_os = "linux")]
use {crate::backend::rpc_types::{FsOpEvent, FsOpEventState}, std::sync::Mutex};

#[cfg(target_os = "linux")]
pub(super) fn events() -> (super::super::jobs::Emit, Arc<Mutex<Vec<FsOpEvent>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    (
        Arc::new(move |e: &FsOpEvent| s.lock().unwrap().push(e.clone())),
        seen,
    )
}

#[cfg(target_os = "linux")]
pub(super) async fn finished(seen: &Arc<Mutex<Vec<FsOpEvent>>>) -> FsOpEvent {
    for _ in 0..500 {
        if let Some(e) = seen
            .lock()
            .unwrap()
            .iter()
            .find(|e| {
                matches!(
                    e.state,
                    FsOpEventState::Done | FsOpEventState::Failed | FsOpEventState::Canceled
                )
            })
            .cloned()
        {
            return e;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the op never finished");
}

#[cfg(target_os = "linux")]
async fn host(home: &Path) -> End {
    let (r, w) = crate::backend::remote::files::testing::helper(home.to_path_buf());
    End::host(
        RemoteFiles::over("testhost", r, w, Box::new(()))
            .await
            .unwrap(),
    )
}

/// Up to a host and back down, folders and all, in pieces bigger than
/// one read; links stay behind with a reason.
// Linux: a host's paths are POSIX, so the test home's must be.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn files_and_folders_go_up_to_a_host_and_back_down() {
    let local = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    let big: Vec<u8> = (0..(5 << 20) + 17).map(|i| (i % 251) as u8).collect();
    std::fs::create_dir_all(local.path().join("proj/src")).unwrap();
    std::fs::write(local.path().join("proj/src/big.bin"), &big).unwrap();
    std::fs::write(local.path().join("proj/readme.md"), b"hi").unwrap();
    let h = host(remote.path()).await;

    let (emit, seen) = events();
    let src = display_path(&local.path().join("proj"));
    let dest_dir = display_path(remote.path());
    start(
        FsOpKind::Copy,
        End::Local,
        vec![src],
        h.clone(),
        dest_dir,
        emit,
    )
    .await
    .unwrap();
    let end = finished(&seen).await;
    assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
    assert_eq!(end.done_bytes, end.total_bytes);
    assert_eq!(end.wrote_anew, Some(true));
    assert_eq!(
        std::fs::read(remote.path().join("proj/src/big.bin")).unwrap(),
        big
    );
    assert_eq!(
        std::fs::read(remote.path().join("proj/readme.md")).unwrap(),
        b"hi"
    );
    // No temp file left on the host.
    assert!(std::fs::read_dir(remote.path().join("proj/src"))
        .unwrap()
        .all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".agentmux-part")));

    // Back down, as a move: the host's copy goes once it landed.
    let down = tempfile::tempdir().unwrap();
    let (emit, seen) = events();
    let src = display_path(&remote.path().join("proj"));
    start(
        FsOpKind::Move,
        h,
        vec![src],
        End::Local,
        display_path(down.path()),
        emit,
    )
    .await
    .unwrap();
    let end = finished(&seen).await;
    assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
    assert_eq!(
        std::fs::read(down.path().join("proj/src/big.bin")).unwrap(),
        big
    );
    assert!(!remote.path().join("proj").exists());
}

/// Something already at the destination is asked about; Skip leaves it,
/// and Keep both puts the copy beside it.
// Linux: a host's paths are POSIX, so the test home's must be.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_existing_file_is_asked_about_never_overwritten_silently() {
    let local = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    std::fs::write(local.path().join("a.txt"), b"new").unwrap();
    std::fs::write(remote.path().join("a.txt"), b"old").unwrap();
    let h = host(remote.path()).await;
    let (emit, seen) = events();
    let op = start(
        FsOpKind::Copy,
        End::Local,
        vec![display_path(&local.path().join("a.txt"))],
        h,
        display_path(remote.path()),
        emit,
    )
    .await
    .unwrap();
    // Wait for the question, then keep both.
    for _ in 0..500 {
        if seen
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.state == FsOpEventState::Conflict)
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let asked = seen
        .lock()
        .unwrap()
        .iter()
        .find(|e| e.state == FsOpEventState::Conflict)
        .cloned()
        .unwrap();
    let c = asked.conflict.unwrap();
    assert_eq!((c.source_size, c.dest_size), (Some(3), Some(3)));
    assert!(c.dest.starts_with("testhost:"), "{}", c.dest);
    JOBS.resolve(&op.op_id, None, FsOpChoice::KeepBoth, false)
        .unwrap();
    let end = finished(&seen).await;
    assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
    assert_eq!(std::fs::read(remote.path().join("a.txt")).unwrap(), b"old");
    assert_eq!(
        std::fs::read(remote.path().join("a (2).txt")).unwrap(),
        b"new"
    );
}

/// Within one host a move is a rename there; nothing comes through here.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_within_one_host_is_a_rename_there() {
    let remote = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(remote.path().join("a")).unwrap();
    std::fs::create_dir_all(remote.path().join("b")).unwrap();
    std::fs::write(remote.path().join("a/x.txt"), b"x").unwrap();
    let h = host(remote.path()).await;
    let (emit, seen) = events();
    start(
        FsOpKind::Move,
        h.clone(),
        vec![display_path(&remote.path().join("a/x.txt"))],
        h,
        display_path(&remote.path().join("b")),
        emit,
    )
    .await
    .unwrap();
    let end = finished(&seen).await;
    assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
    assert_eq!(std::fs::read(remote.path().join("b/x.txt")).unwrap(), b"x");
    assert!(!remote.path().join("a/x.txt").exists());
    assert_eq!(end.wrote_anew, None, "a rename keeps what the file had");
}

/// The pane tells the person about attributes by this: set for a Replace within one host, which copies, and
/// not for a conflict that was skipped.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_file_written_anew_is_reported_so() {
    let remote = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(remote.path().join("a")).unwrap();
    std::fs::create_dir_all(remote.path().join("b")).unwrap();
    std::fs::write(remote.path().join("a/x.txt"), b"new").unwrap();
    std::fs::write(remote.path().join("b/x.txt"), b"old").unwrap();
    let h = host(remote.path()).await;
    for (choice, wrote) in [
        (FsOpChoice::Skip, None),
        (FsOpChoice::Replace, Some(true)),
    ] {
        let (emit, seen) = events();
        let op = start(
            FsOpKind::Move,
            h.clone(),
            vec![display_path(&remote.path().join("a/x.txt"))],
            h.clone(),
            display_path(&remote.path().join("b")),
            emit,
        )
        .await
        .unwrap();
        for _ in 0..500 {
            if seen
                .lock()
                .unwrap()
                .iter()
                .any(|e| e.state == FsOpEventState::Conflict)
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        JOBS.resolve(&op.op_id, None, choice, false).unwrap();
        let end = finished(&seen).await;
        assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
        assert_eq!(end.wrote_anew, wrote, "{end:?}");
    }
    assert_eq!(std::fs::read(remote.path().join("b/x.txt")).unwrap(), b"new");
}

/// Canceled mid-file: nothing half-written is left on the host.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_canceled_upload_leaves_nothing_behind() {
    let local = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    std::fs::write(local.path().join("huge.bin"), vec![1u8; 16 << 20]).unwrap();
    // A slow link: each piece takes a while, so the cancel lands halfway.
    let (r, w) = crate::backend::remote::files::testing::slow_helper(
        remote.path().to_path_buf(),
        std::time::Duration::from_millis(20),
    );
    let h = End::host(
        RemoteFiles::over("testhost", r, w, Box::new(()))
            .await
            .unwrap(),
    );
    let (emit, seen) = events();
    let op = start(
        FsOpKind::Copy,
        End::Local,
        vec![display_path(&local.path().join("huge.bin"))],
        h,
        display_path(remote.path()),
        emit,
    )
    .await
    .unwrap();
    for _ in 0..500 {
        if seen.lock().unwrap().iter().any(|e| e.done_bytes > 0) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    JOBS.cancel(&op.op_id);
    let end = finished(&seen).await;
    assert_eq!(end.state, FsOpEventState::Canceled, "{end:?}");
    let left: Vec<String> = std::fs::read_dir(remote.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// A host's system folders are never written, whatever is asked.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_protected_folder_on_the_host_is_refused() {
    let local = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    std::fs::write(local.path().join("a.txt"), b"a").unwrap();
    let h = host(remote.path()).await;
    // Refused before an op exists.
    let err = start(
        FsOpKind::Copy,
        End::Local,
        vec![display_path(&local.path().join("a.txt"))],
        h,
        "/etc".into(),
        events().0,
    )
    .await
    .unwrap_err();
    assert!(err.contains("doesn't change"), "{err}");
    assert!(!std::path::Path::new("/etc/a.txt").exists());
}

/// Within one host: never a folder into itself, a copy into its own
/// folder is a duplicate, and nothing lands on a folder holding a source.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn within_one_host_the_local_plans_rules_hold() {
    let remote = tempfile::tempdir().unwrap();
    let r = display_path(remote.path());
    std::fs::create_dir_all(remote.path().join("d/d/inner")).unwrap();
    std::fs::write(remote.path().join("d/a.txt"), b"a").unwrap();
    let h = host(remote.path()).await;
    let into_itself = start(
        FsOpKind::Copy,
        h.clone(),
        vec![format!("{r}/d")],
        h.clone(),
        format!("{r}/d/d"),
        events().0,
    )
    .await;
    assert!(into_itself.unwrap_err().contains("into itself"));
    let landing = start(
        FsOpKind::Copy,
        h.clone(),
        vec![format!("{r}/d/d")],
        h.clone(),
        r.clone(),
        events().0,
    )
    .await;
    assert!(landing.unwrap_err().contains("would land on the folder"));

    // A copy beside itself: `a (2).txt`, nothing asked.
    let (emit, seen) = events();
    start(
        FsOpKind::Copy,
        h.clone(),
        vec![format!("{r}/d/a.txt")],
        h,
        format!("{r}/d"),
        emit,
    )
    .await
    .unwrap();
    let end = finished(&seen).await;
    assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
    assert!(!seen
        .lock()
        .unwrap()
        .iter()
        .any(|e| e.state == FsOpEventState::Conflict));
    assert_eq!(
        std::fs::read(remote.path().join("d/a (2).txt")).unwrap(),
        b"a"
    );
    assert_eq!(std::fs::read(remote.path().join("d/a.txt")).unwrap(), b"a");
}

/// Within one host a link moves as itself; copied, it is reported.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_moves_within_one_host_and_is_not_copied() {
    let remote = tempfile::tempdir().unwrap();
    let r = display_path(remote.path());
    std::fs::create_dir_all(remote.path().join("to")).unwrap();
    std::fs::write(remote.path().join("target.txt"), b"t").unwrap();
    std::os::unix::fs::symlink("target.txt", remote.path().join("l1")).unwrap();
    std::os::unix::fs::symlink("target.txt", remote.path().join("l2")).unwrap();
    let h = host(remote.path()).await;
    let (emit, seen) = events();
    start(
        FsOpKind::Move,
        h.clone(),
        vec![format!("{r}/l1")],
        h.clone(),
        format!("{r}/to"),
        emit,
    )
    .await
    .unwrap();
    let end = finished(&seen).await;
    assert!(end.failures.is_none(), "{end:?}");
    let moved = remote.path().join("to/l1");
    assert!(std::fs::symlink_metadata(&moved)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        std::fs::read_link(&moved).unwrap(),
        std::path::Path::new("target.txt")
    );

    let (emit, seen) = events();
    start(
        FsOpKind::Copy,
        h.clone(),
        vec![format!("{r}/l2")],
        h,
        format!("{r}/to"),
        emit,
    )
    .await
    .unwrap();
    let end = finished(&seen).await;
    let failures = end.failures.unwrap_or_default();
    assert!(
        failures[0]
            .error
            .as_deref()
            .unwrap_or("")
            .contains("copying links on a host"),
        "{failures:?}"
    );
    assert!(!remote.path().join("to/l2").exists());
}

/// A link that is the folder itself is caught (#4296); a FIFO is
/// refused; the source's mode and time are kept.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn aliases_specials_and_metadata() {
    let local = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    let r = display_path(remote.path());
    std::fs::create_dir_all(remote.path().join("a")).unwrap();
    std::os::unix::fs::symlink(remote.path().join("a"), remote.path().join("link")).unwrap();
    let h = host(remote.path()).await;
    // `link` is `a`: copying `a` into it is into itself.
    let err = start(
        FsOpKind::Copy,
        h.clone(),
        vec![format!("{r}/a")],
        h.clone(),
        format!("{r}/link"),
        events().0,
    )
    .await
    .unwrap_err();
    assert!(err.contains("into itself"), "{err}");

    // A FIFO isn't streamed (it would block): refused with why.
    let fifo = remote.path().join("pipe");
    assert!(std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let (emit, seen) = events();
    start(
        FsOpKind::Copy,
        h.clone(),
        vec![format!("{r}/pipe")],
        End::Local,
        display_path(local.path()),
        emit,
    )
    .await
    .unwrap();
    let end = finished(&seen).await;
    let failures = end.failures.unwrap_or_default();
    assert!(
        failures[0]
            .error
            .as_deref()
            .unwrap_or("")
            .contains("isn't a regular file"),
        "{failures:?}"
    );

    // Mode and time come along.
    use std::os::unix::fs::PermissionsExt;
    let tool = local.path().join("tool.sh");
    std::fs::write(&tool, b"#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o750)).unwrap();
    let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    std::fs::File::options()
        .write(true)
        .open(&tool)
        .unwrap()
        .set_modified(when)
        .unwrap();
    let (emit, seen) = events();
    start(
        FsOpKind::Move,
        End::Local,
        vec![display_path(&tool)],
        h,
        r.clone(),
        emit,
    )
    .await
    .unwrap();
    let end = finished(&seen).await;
    assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
    let landed = std::fs::metadata(remote.path().join("tool.sh")).unwrap();
    assert_eq!(landed.permissions().mode() & 0o7777, 0o750);
    assert_eq!(landed.modified().unwrap(), when);
    assert!(!tool.exists());
}

/// A protected folder named through a link in its parent is still that
/// folder: refused (#4296).
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_linked_parent_does_not_spell_past_protection() {
    let remote = tempfile::tempdir().unwrap();
    let r = display_path(remote.path());
    // `etc-parent` is `/`: `etc-parent/etc` is `/etc`.
    std::os::unix::fs::symlink("/", remote.path().join("etc-parent")).unwrap();
    let h = host(remote.path()).await;
    let local = tempfile::tempdir().unwrap();
    std::fs::write(local.path().join("a.txt"), b"a").unwrap();
    let err = start(
        FsOpKind::Copy,
        End::Local,
        vec![display_path(&local.path().join("a.txt"))],
        h.clone(),
        format!("{r}/etc-parent/etc"),
        events().0,
    )
    .await
    .unwrap_err();
    assert!(err.contains("doesn't change"), "{err}");
    let moved = start(
        FsOpKind::Move,
        h,
        vec![format!("{r}/etc-parent/etc")],
        End::Local,
        display_path(local.path()),
        events().0,
    )
    .await
    .unwrap_err();
    assert!(moved.contains("doesn't change"), "{moved}");
}

/// A missing source or a protected place is refused before the op starts.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bad_sources_are_refused_before_an_op_exists() {
    let remote = tempfile::tempdir().unwrap();
    let r = display_path(remote.path());
    let h = host(remote.path()).await;
    let missing = start(
        FsOpKind::Move,
        h.clone(),
        vec![format!("{r}/nope")],
        End::Local,
        "/tmp".into(),
        events().0,
    )
    .await;
    assert!(missing.unwrap_err().contains("isn't there anymore"));
    std::fs::write(remote.path().join("f"), b"f").unwrap();
    let protected = start(
        FsOpKind::Copy,
        h,
        vec![format!("{r}/f")],
        End::Local,
        "/etc".into(),
        events().0,
    )
    .await;
    assert!(protected.is_err());
}

/// A read-only file moves between machines and lands read-only (synced
/// before its mode is set, so the sync can open it).
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_only_file_moves_and_stays_read_only() {
    use std::os::unix::fs::PermissionsExt;
    let local = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    let f = local.path().join("ro.txt");
    std::fs::write(&f, b"ro").unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o444)).unwrap();
    let h = host(remote.path()).await;
    let (emit, seen) = events();
    start(
        FsOpKind::Move,
        End::Local,
        vec![display_path(&f)],
        h,
        display_path(remote.path()),
        emit,
    )
    .await
    .unwrap();
    let end = finished(&seen).await;
    assert!(end.failures.is_none(), "{end:?}");
    let landed = remote.path().join("ro.txt");
    assert_eq!(std::fs::read(&landed).unwrap(), b"ro");
    assert_eq!(
        std::fs::metadata(&landed).unwrap().permissions().mode() & 0o777,
        0o444
    );
    assert!(!f.exists());
}

/// A local name with a backslash (Linux, macOS) goes up as itself.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_local_backslash_name_goes_up_as_itself() {
    let local = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    let name = format!("a{}b.txt", '\u{5c}');
    std::fs::write(local.path().join(&name), b"x").unwrap();
    let h = host(remote.path()).await;
    let (emit, seen) = events();
    start(
        FsOpKind::Copy,
        End::Local,
        vec![display_path(&local.path().join(&name))],
        h,
        display_path(remote.path()),
        emit,
    )
    .await
    .unwrap();
    let end = finished(&seen).await;
    assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
    assert_eq!(std::fs::read(remote.path().join(&name)).unwrap(), b"x");
    assert!(!remote.path().join("b.txt").exists());
}

/// A host's name never becomes more than one name here (#4296).
#[test]
fn only_a_plain_name_crosses_to_this_computer() {
    for bad in ["", ".", "..", "a/b", "nul\0x"] {
        assert!(!name_ok(bad, false) && !name_ok(bad, true), "{bad:?}");
    }
    for bad in [
        "..\\..\\x",
        "a\\b.txt",
        "c:x",
        "a:b",
        "x?",
        "trail.",
        "trail ",
    ] {
        assert!(!name_ok(bad, true), "{bad:?} on Windows");
    }
    // Fine on a Unix machine: a backslash or colon is just a character.
    assert!(name_ok("a\\b.txt", false) && name_ok("a:b", false));
    assert!(name_ok("notes.md", true) && name_ok(".bashrc", true));
}

/// On a host a backslash is part of a name: `a\b.txt` stays itself.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_backslash_is_part_of_a_hosts_file_name() {
    let local = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    std::fs::write(remote.path().join("a\\b.txt"), b"x").unwrap();
    let h = host(remote.path()).await;
    let (emit, seen) = events();
    let src = format!("{}/a\\b.txt", display_path(remote.path()));
    start(
        FsOpKind::Copy,
        h,
        vec![src],
        End::Local,
        display_path(local.path()),
        emit,
    )
    .await
    .unwrap();
    let end = finished(&seen).await;
    assert_eq!(end.state, FsOpEventState::Done, "{end:?}");
    assert_eq!(std::fs::read(local.path().join("a\\b.txt")).unwrap(), b"x");
    assert!(!local.path().join("b.txt").exists());
}

#[test]
fn host_paths_join_and_split_as_posix() {
    assert_eq!(posix_join("/home/u", "a.txt"), "/home/u/a.txt");
    assert_eq!(posix_join("/", "a"), "/a");
    assert_eq!(posix_parent("/home/u/a.txt"), "/home/u");
    assert_eq!(posix_parent("/a"), "/");
    assert_eq!(posix_parent("/"), "/");
    // Names from either side: a host's path, or this computer's.
    assert_eq!(file_name("/a/b/c.txt"), "c.txt");
    assert_eq!(file_name("C:\\x\\y.md"), "y.md");
    assert_eq!(file_name("/a/b/"), "b");
}

/// A move drops a source folder only once it is empty: what appeared in it meanwhile was never copied.
#[tokio::test]
async fn a_local_folder_that_still_holds_something_is_not_removed() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("proj");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("late.txt"), b"new").unwrap();
    let rt = Handle::current();
    assert!(End::Local.remove(&rt, &display_path(&folder)).is_err());
    assert_eq!(std::fs::read(folder.join("late.txt")).unwrap(), b"new");
    std::fs::remove_file(folder.join("late.txt")).unwrap();
    End::Local.remove(&rt, &display_path(&folder)).unwrap();
    assert!(!folder.exists());
}

/// A move removes a source file only while it is still what was copied.
#[tokio::test]
async fn a_source_that_changed_during_the_copy_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    std::fs::write(&path, b"one\n").unwrap();
    let rt = Handle::current();
    let shown = display_path(&path);
    let before = End::Local.stamp(&rt, &shown).ok();
    let mut log = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    log.write_all(b"two\n").unwrap();
    drop(log);
    assert!(End::Local.remove_copied(&rt, &shown, before, 4).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"one\ntwo\n");
    // Unchanged since it was read, it goes.
    let before = End::Local.stamp(&rt, &shown).ok();
    End::Local.remove_copied(&rt, &shown, before, 8).unwrap();
    assert!(!path.exists());
}
