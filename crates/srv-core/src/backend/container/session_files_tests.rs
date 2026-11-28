// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const SID: &str = "11111111-aaaa-bbbb-cccc-222222222222";

fn file(b: &mut tar::Builder<Vec<u8>>, path: &str, body: &[u8]) {
    let mut h = tar::Header::new_gnu();
    h.set_size(body.len() as u64);
    h.set_mode(0o600);
    h.set_cksum();
    b.append_data(&mut h, path, body).unwrap();
}

fn dir(b: &mut tar::Builder<Vec<u8>>, path: &str) {
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(tar::EntryType::Directory);
    h.set_mode(0o700);
    h.set_size(0);
    h.set_cksum();
    b.append_data(&mut h, path, &[][..]).unwrap();
}

fn link(b: &mut tar::Builder<Vec<u8>>, path: &str, to: &str) {
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(tar::EntryType::Symlink);
    h.set_size(0);
    h.set_cksum();
    b.append_link(&mut h, path, to).unwrap();
}

fn unpack(build: impl FnOnce(&mut tar::Builder<Vec<u8>>), top: &str) -> (tempfile::TempDir, Result<u64, String>) {
    let mut b = tar::Builder::new(Vec::new());
    build(&mut b);
    let bytes = b.into_inner().unwrap();
    let out = tempfile::tempdir().unwrap();
    let r = extract(&bytes[..], top, out.path());
    (out, r)
}

#[test]
fn a_session_is_two_paths_named_from_the_project_and_the_id() {
    let p = session_paths("-workspace", SID).unwrap();
    assert_eq!(p.jsonl, format!("/home/agent/.claude/projects/-workspace/{SID}.jsonl"));
    assert_eq!(p.folder, format!("/home/agent/.claude/projects/-workspace/{SID}"));
}

#[test]
fn nothing_with_a_separator_or_a_dot_part_names_a_path() {
    for project in ["", ".", "..", "a/b", "a\\b", "a b", "../x", "x;rm"] {
        assert!(session_paths(project, SID).is_none(), "{project:?}");
    }
    for sid in ["", "short", "../../../etc/passwd/x", "a/b/c/d/e/f/g/h", "has space in it 12345", "semi;colon-12345678"] {
        assert!(session_paths("-workspace", sid).is_none(), "{sid:?}");
    }
    assert!(valid_project("-home-agent-repo.v2"));
}

#[test]
fn the_removal_is_one_argv_naming_exactly_the_two_paths() {
    let p = session_paths("-workspace", SID).unwrap();
    assert_eq!(remove_argv(&p), ["rm", "-rf", "--", p.jsonl.as_str(), p.folder.as_str()]);
}

#[test]
fn the_helper_container_can_touch_only_the_volume_and_nothing_else() {
    let p = session_paths("-workspace", SID).unwrap();
    let c = helper_config("img:1", Some("agent"), "agentmux-claude-agentmux-x", &p);
    let host = c.host_config.as_ref().unwrap();
    assert_eq!(c.entrypoint.as_deref(), Some(&["rm".to_string()][..]));
    assert_eq!(c.cmd.as_ref().unwrap()[..2], ["-rf", "--"]);
    assert_eq!(c.network_disabled, Some(true));
    assert_eq!(host.network_mode.as_deref(), Some("none"));
    assert_eq!(host.readonly_rootfs, Some(true));
    assert_eq!(host.cap_drop.as_deref(), Some(&["ALL".to_string()][..]));
    assert_eq!(host.cap_add.as_deref(), Some(&["DAC_OVERRIDE".to_string()][..]));
    let mounts = host.mounts.as_ref().unwrap();
    assert_eq!(mounts.len(), 1, "only the agent's volume");
    assert_eq!(mounts[0].source.as_deref(), Some("agentmux-claude-agentmux-x"));
    assert_eq!(mounts[0].target.as_deref(), Some("/home/agent/.claude"));
    assert_eq!(c.user.as_deref(), Some("agent"));
    assert_eq!(helper_config("img:1", Some(""), "v", &p).user, None);
}

#[test]
fn the_archive_of_a_file_and_of_a_folder_unpacks_under_its_own_name() {
    let (out, r) = unpack(|b| file(b, &format!("{SID}.jsonl"), b"line\n"), &format!("{SID}.jsonl"));
    assert_eq!(r, Ok(5));
    assert_eq!(std::fs::read(out.path().join(format!("{SID}.jsonl"))).unwrap(), b"line\n");
    let (out, r) = unpack(
        |b| {
            dir(b, &format!("{SID}/"));
            dir(b, &format!("{SID}/tool-results/"));
            file(b, &format!("{SID}/tool-results/a.txt"), b"spill");
        },
        SID,
    );
    assert_eq!(r, Ok(5));
    assert_eq!(std::fs::read(out.path().join(SID).join("tool-results/a.txt")).unwrap(), b"spill");
}

#[test]
fn a_link_in_the_archive_is_refused() {
    let (_, r) = unpack(|b| { dir(b, &format!("{SID}/")); link(b, &format!("{SID}/x"), "/etc/passwd") }, SID);
    assert!(r.unwrap_err().contains("link"), "a symlink is never unpacked");
}

#[test]
fn a_name_outside_the_session_is_refused() {
    for name in ["other/x", "../x", "/abs/x"] {
        let mut b = tar::Builder::new(Vec::new());
        // The builder refuses to write a name that climbs out, so the header is written by hand.
        let mut h = tar::Header::new_gnu();
        h.set_size(1);
        h.set_mode(0o600);
        let raw = h.as_old_mut();
        raw.name[..name.len()].copy_from_slice(name.as_bytes());
        h.set_cksum();
        b.append(&h, &b"x"[..]).unwrap();
        let bytes = b.into_inner().unwrap();
        let out = tempfile::tempdir().unwrap();
        assert!(extract(&bytes[..], SID, out.path()).is_err(), "{name}");
        assert!(std::fs::read_dir(out.path()).unwrap().next().is_none(), "{name}: nothing written");
    }
}

/// Docker-gated: a session's files come out of a running container and a stopped one, and go by session id through an
/// exec and through the helper container, while another session in the same volume stays. Needs a built base image
/// present locally. Run with:
///   AGENTMUX_ITEST_BASE_IMAGE=ghcr.io/agentmuxai/agent-base:<tag> cargo nextest run -p agentmux-srv-core --run-ignored only itest_session_files
#[tokio::test]
#[ignore]
async fn itest_session_files_come_out_and_go_by_id_running_and_stopped() {
    use crate::backend::container::ContainerMountSpec;
    const OTHER: &str = "33333333-dddd-eeee-ffff-444444444444";
    let image = std::env::var("AGENTMUX_ITEST_BASE_IMAGE").expect("set AGENTMUX_ITEST_BASE_IMAGE to a base image present locally");
    let cm = ContainerManager::connect().expect("connect to docker");
    cm.check_available().await.expect("docker daemon must be reachable");
    let name = "agentmux-itest-session-files";
    let volume = claude_volume_name(name);
    let _ = cm.remove(name, true).await;
    let _ = cm.inner.docker.remove_volume(&volume, None).await;
    cm.ensure_running_observed(name, &image, &[], &[], &ContainerMountSpec::default(), &|_| {}).await.expect("ensure_running");
    let limit = std::time::Duration::from_secs(30);
    let sh = |script: String| ["sh".to_string(), "-c".to_string(), script];
    let seed = |cm: &ContainerManager| {
        let script = format!(
            "d=/home/agent/.claude/projects/-workspace && mkdir -p $d/{SID}/tool-results $d/{OTHER} && printf 'one\\n' > $d/{SID}.jsonl && printf 'spill' > $d/{SID}/tool-results/a.txt && printf 'other\\n' > $d/{OTHER}.jsonl"
        );
        let cm = cm.clone();
        async move { cm.exec_collect(name, &sh(script), limit).await.expect("seed").exit }
    };
    let listing = |cm: &ContainerManager| {
        let cm = cm.clone();
        async move { cm.exec_collect(name, &sh("ls -A /home/agent/.claude/projects/-workspace | sort | tr '\\n' ' '".to_string()), limit).await.expect("ls").output }
    };

    // Running: copied out as it is, removed by id through an exec, the other session stays.
    assert_eq!(seed(&cm).await, Some(0));
    let staged = tempfile::tempdir().unwrap();
    cm.session_files_stage_out(name, "-workspace", SID, staged.path()).await.expect("stage out");
    assert_eq!(std::fs::read(staged.path().join(format!("{SID}.jsonl"))).unwrap(), b"one\n");
    assert_eq!(std::fs::read(staged.path().join(SID).join("tool-results/a.txt")).unwrap(), b"spill");
    assert!(!staged.path().join(OTHER).exists() && !staged.path().join(format!("{OTHER}.jsonl")).exists());
    cm.session_files_remove(name, "-workspace", SID).await.expect("remove while running");
    let left = listing(&cm).await;
    assert!(left.contains(OTHER) && !left.contains(SID), "{left}");

    // Stopped: copied out of the stopped container, removed through the helper container.
    assert_eq!(seed(&cm).await, Some(0));
    cm.stop(name, 2).await.expect("stop");
    let staged = tempfile::tempdir().unwrap();
    cm.session_files_stage_out(name, "-workspace", SID, staged.path()).await.expect("stage out of a stopped container");
    assert_eq!(std::fs::read(staged.path().join(format!("{SID}.jsonl"))).unwrap(), b"one\n");
    cm.session_files_remove(name, "-workspace", SID).await.expect("remove through the helper");
    cm.ensure_running_observed(name, &image, &[], &[], &ContainerMountSpec::default(), &|_| {}).await.expect("start again");
    let left = listing(&cm).await;
    assert!(left.contains(OTHER) && !left.contains(SID), "{left}");
    // A session that is not there is not an error to stage or to remove.
    let nothing = tempfile::tempdir().unwrap();
    cm.session_files_stage_out(name, "-workspace", SID, nothing.path()).await.expect("stage a missing session");
    assert!(std::fs::read_dir(nothing.path()).unwrap().next().is_none());
    cm.session_files_remove(name, "-workspace", SID).await.expect("remove a missing session");

    // A container that is gone is not "no such session": the volume may still hold the files, so it is an error.
    cm.remove(name, true).await.expect("remove the container");
    let gone = tempfile::tempdir().unwrap();
    let err = cm.session_files_stage_out(name, "-workspace", SID, gone.path()).await.unwrap_err();
    assert!(err.contains("inspect"), "{err}");

    for v in [volume, format!("agentmux-cli-{name}")] {
        let _ = cm.inner.docker.remove_volume(&v, None).await;
    }
}
