// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::*;

fn spec(v: serde_json::Value) -> Result<Vec<MountSpec>, String> {
    parse(Some(&v))
}

#[test]
fn no_mounts_is_none_given() {
    assert_eq!(parse(None).unwrap(), vec![]);
    assert_eq!(parse(Some(&json!(null))).unwrap(), vec![]);
    assert_eq!(spec(json!([])).unwrap(), vec![]);
}

#[test]
fn a_folder_is_read_only_unless_it_says_write() {
    let got = spec(json!([{ "path": "/srv/repo", "to": "/work" }, { "path": "/srv/out", "to": "/out", "write": true }])).unwrap();
    assert_eq!(
        got,
        vec![
            MountSpec { path: "/srv/repo".into(), to: "/work".into(), write: false },
            MountSpec { path: "/srv/out".into(), to: "/out".into(), write: true },
        ]
    );
    assert!(spec(json!([{ "path": "C:\\work\\repo", "to": "/work" }])).is_ok(), "a Windows folder");
    assert!(spec(json!([{ "path": "C:/work/repo", "to": "/work" }])).is_ok());
}

#[test]
fn what_can_never_be_right_is_refused_where_it_is_written() {
    let refused = |v: serde_json::Value, word: &str| {
        let err = spec(v.clone()).unwrap_err();
        assert!(err.contains(word), "{v}: {err}");
    };
    refused(json!("/srv"), "list");
    refused(json!(["/srv"]), "object");
    refused(json!([{ "path": "/srv", "to": "/w", "mode": "rw" }]), "mode");
    refused(json!([{ "to": "/w" }]), "path");
    refused(json!([{ "path": "/srv" }]), "to");
    refused(json!([{ "path": "/srv", "to": "/w", "write": "yes" }]), "write");
    refused(json!([{ "path": "repo", "to": "/w" }]), "absolute");
    refused(json!([{ "path": "/srv/../etc", "to": "/w" }]), "..");
    refused(json!([{ "path": "/srv/{{trigger.dir}}", "to": "/w" }]), "graph");
    refused(json!([{ "path": "/srv/a\nb", "to": "/w" }]), "control");
}

#[test]
fn the_place_in_the_container_is_a_plain_folder_that_is_not_the_containers_own() {
    for to in ["/", "work", "/work/", "/a//b", "/a/../b", "/a/./b", "/a:b", "/a,b", "/tmp", "/tmp/x", "/proc", "/sys/fs", "/dev"] {
        assert!(spec(json!([{ "path": "/srv", "to": to }])).is_err(), "{to}");
    }
    // A name that only starts like a reserved folder is fine.
    assert!(spec(json!([{ "path": "/srv", "to": "/tmpfiles" }])).is_ok());
}

#[test]
fn two_folders_do_not_share_or_hide_a_place() {
    assert!(spec(json!([{ "path": "/a", "to": "/w" }, { "path": "/b", "to": "/w" }])).is_err(), "the same place");
    assert!(spec(json!([{ "path": "/a", "to": "/w" }, { "path": "/b", "to": "/w/x" }])).is_err(), "one inside the other");
    assert!(spec(json!([{ "path": "/a", "to": "/w/x" }, { "path": "/b", "to": "/w" }])).is_err(), "the other way round");
    assert!(spec(json!([{ "path": "/a", "to": "/w" }, { "path": "/b", "to": "/wx" }])).is_ok());
}

#[test]
fn a_step_is_given_at_most_so_many_folders() {
    let many: Vec<_> = (0..=MAX_MOUNTS).map(|i| json!({ "path": format!("/srv/{i}"), "to": format!("/m{i}") })).collect();
    assert!(spec(json!(many)).unwrap_err().contains("at most"));
    assert!(spec(json!(many[..MAX_MOUNTS])).is_ok());
}

#[test]
fn a_credential_folder_is_never_given_and_nor_is_what_holds_one() {
    let home = "C:/Users/me";
    for (source, folder) in [
        ("C:/Users/me/.ssh", ".ssh"),
        ("C:/Users/me/.ssh/keys", ".ssh"),
        ("C:/Users/ME/.AWS", ".aws"),
        ("C:/Users/me/.config", ".config/gcloud"),
        ("C:/Users/me/AppData/Roaming/Code", "appdata/roaming"),
        ("C:/Users/me/AppData", "appdata/roaming"),
    ] {
        assert_eq!(credential_folder(source, home), Some(folder), "{source}");
    }
    for source in ["C:/Users/me/work/repo", "C:/Users/me/.sshfs/x", "C:/Users/me/AppData/Local/Temp/t1", "D:/data", "C:/Users/mex/.ssh"] {
        assert_eq!(credential_folder(source, home), None, "{source}");
    }
}

#[test]
fn a_path_is_written_for_the_runtime_with_forward_slashes() {
    assert_eq!(docker_path(Path::new(r"\\?\C:\Users\me\repo")), "C:/Users/me/repo");
    assert_eq!(docker_path(Path::new("/srv/repo")), "/srv/repo");
}

#[test]
fn a_folder_on_the_disk_is_given_and_one_that_is_not_there_or_not_a_folder_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f.txt");
    std::fs::write(&file, "x").unwrap();
    let path = dir.path().to_string_lossy().to_string();
    let given = resolve(&[MountSpec { path: path.clone(), to: "/work".into(), write: false }]).unwrap();
    assert_eq!(given.len(), 1);
    assert_eq!((given[0].target.as_str(), given[0].read_only), ("/work", true));
    let writable = resolve(&[MountSpec { path, to: "/out".into(), write: true }]).unwrap();
    assert!(!writable[0].read_only);
    let missing = resolve(&[MountSpec { path: dir.path().join("nope").to_string_lossy().to_string(), to: "/w".into(), write: false }]).unwrap_err();
    assert!(missing.contains("can't be given to a command"), "{missing}");
    let not_a_folder = resolve(&[MountSpec { path: file.to_string_lossy().to_string(), to: "/w".into(), write: false }]).unwrap_err();
    assert!(not_a_folder.contains("not a folder"), "{not_a_folder}");
}

#[test]
fn the_home_folder_and_a_drives_root_are_never_given() {
    let root = if cfg!(windows) { "C:/" } else { "/" };
    assert!(resolve(&[MountSpec { path: root.into(), to: "/w".into(), write: false }]).is_err());
    if let Some(home) = agentmux_common::home::dir() {
        let err = resolve(&[MountSpec { path: home.to_string_lossy().to_string(), to: "/w".into(), write: false }]).unwrap_err();
        assert!(err.contains("can't be given to a command"), "{err}");
    }
}

fn folder(host: &std::path::Path, writable: bool) -> AgentFolder {
    AgentFolder { host: host.to_path_buf(), writable }
}

fn want(path: &std::path::Path, write: bool) -> Vec<MountSpec> {
    vec![MountSpec { path: path.to_string_lossy().to_string(), to: "/work".into(), write }]
}

#[test]
fn a_container_agents_step_may_be_given_only_folders_inside_its_own_mounts() {
    let dir = tempfile::tempdir().unwrap();
    let (own, other) = (dir.path().join("own"), dir.path().join("other"));
    for d in [&own, &other, &own.join("repo")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let mine = [folder(&own, true)];
    assert!(inside_folders(&want(&own, true), &mine).is_ok(), "its own folder, to write");
    assert!(inside_folders(&want(&own.join("repo"), false), &mine).is_ok(), "inside it");
    let outside = inside_folders(&want(&other, false), &mine).unwrap_err();
    assert!(outside.contains("no mount for") && outside.contains("ask a native agent or the person"), "{outside}");
    // A name that only starts like its folder is another folder.
    std::fs::create_dir_all(dir.path().join("own2")).unwrap();
    assert!(inside_folders(&want(&dir.path().join("own2"), false), &mine).is_err());
    // A way up out of its folder is the folder it leads to.
    assert!(inside_folders(&want(&dir.path().join("own/../other"), false), &mine).is_err());
}

#[test]
fn a_read_only_folder_of_the_agent_stays_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let (docs, work) = (dir.path().join("docs"), dir.path().join("work"));
    for d in [&docs, &work] {
        std::fs::create_dir_all(d).unwrap();
    }
    let mine = [folder(&docs, false), folder(&work, true)];
    assert!(inside_folders(&want(&docs, false), &mine).is_ok());
    let err = inside_folders(&want(&docs, true), &mine).unwrap_err();
    assert!(err.contains("read-only"), "{err}");
    assert!(inside_folders(&want(&work, true), &mine).is_ok());
}
