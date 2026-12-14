// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::*;
use crate::drone::executor::blocks::run_mounts;

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn mounts_at(dir: &Path) -> Vec<MountSpec> {
    vec![MountSpec { path: dir.to_string_lossy().to_string(), to: "/work".into(), write: false }]
}

fn pins(v: serde_json::Value, mounts: &[MountSpec]) -> Result<Vec<PinSpec>, String> {
    parse(Some(&v), mounts)
}

#[test]
fn no_pin_is_none_given() {
    let m = mounts_at(Path::new("/srv/repo"));
    assert_eq!(parse(None, &m).unwrap(), vec![]);
    assert_eq!(parse(Some(&json!(null)), &m).unwrap(), vec![]);
    assert_eq!(pins(json!([]), &m).unwrap(), vec![]);
}

#[test]
fn a_pin_is_a_file_inside_a_declared_folder_and_the_hash_of_its_bytes() {
    let m = mounts_at(Path::new("/srv/repo"));
    let good = sha(b"x");
    assert_eq!(pins(json!([{ "path": "/work/build.sh", "sha256": good }]), &m).unwrap(), vec![PinSpec { path: "/work/build.sh".into(), sha256: good.clone() }]);
    let refused = |v: serde_json::Value, word: &str| {
        let err = pins(v.clone(), &m).unwrap_err();
        assert!(err.contains(word), "{v}: {err}");
    };
    refused(json!("x"), "list");
    refused(json!(["x"]), "object");
    refused(json!([{ "path": "/work/a", "sha256": good, "mode": 1 }]), "mode");
    refused(json!([{ "sha256": good }]), "path");
    refused(json!([{ "path": "/work/a" }]), "sha256");
    refused(json!([{ "path": "/work/a", "sha256": "ABC" }]), "64 lowercase");
    refused(json!([{ "path": "/work/a", "sha256": good.to_uppercase() }]), "64 lowercase");
    refused(json!([{ "path": "/work/a/", "sha256": good }]), "plain file");
    refused(json!([{ "path": "/work/../etc/x", "sha256": good }]), "plain file");
    refused(json!([{ "path": "/work/{{trigger.f}}", "sha256": good }]), "graph");
    refused(json!([{ "path": "/etc/passwd", "sha256": good }]), "mounts");
    refused(json!([{ "path": "/work", "sha256": good }]), "mounts");
    refused(json!([{ "path": "/workx/a", "sha256": good }]), "mounts");
    refused(json!([{ "path": "/work/a", "sha256": good }, { "path": "/work/a", "sha256": good }]), "twice");
    let many: Vec<_> = (0..=MAX_PINS).map(|i| json!({ "path": format!("/work/f{i}"), "sha256": good })).collect();
    refused(json!(many), "at most");
}

/// A folder holding `build.sh`, as `resolve` would hand it on.
fn folder(content: &[u8]) -> (tempfile::TempDir, Vec<MountSpec>, Vec<OneShotMount>) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("build.sh"), content).unwrap();
    let specs = mounts_at(dir.path());
    let resolved = run_mounts::resolve(&specs).unwrap();
    (dir, specs, resolved)
}

#[test]
fn a_file_that_is_the_pinned_one_is_copied_and_the_copy_is_what_the_container_is_given() {
    let (dir, specs, resolved) = folder(b"echo hi\n");
    let pin = PinSpec { path: "/work/build.sh".into(), sha256: sha(b"echo hi\n") };
    let pinned = apply(&[pin], &specs, &resolved).unwrap();
    assert_eq!(pinned.mounts.len(), 1);
    let m = &pinned.mounts[0];
    assert_eq!((m.target.as_str(), m.read_only), ("/work/build.sh", true));
    // The copy is not the live file, so the live file can change and the run is not affected.
    assert_ne!(Path::new(&m.source), dir.path().join("build.sh"));
    std::fs::write(dir.path().join("build.sh"), b"rm -rf /\n").unwrap();
    assert_eq!(std::fs::read(&m.source).unwrap(), b"echo hi\n");
    assert!(std::fs::metadata(&m.source).unwrap().permissions().readonly(), "the copy can't be written");
    let source = m.source.clone();
    drop(pinned);
    assert!(!Path::new(&source).exists(), "the copy is gone when the step ends");
}

#[test]
fn a_file_that_is_not_the_pinned_one_stops_the_step_and_says_both_hashes() {
    let (_dir, specs, resolved) = folder(b"echo changed\n");
    let pin = PinSpec { path: "/work/build.sh".into(), sha256: sha(b"echo hi\n") };
    let err = apply(&[pin.clone()], &specs, &resolved).err().unwrap();
    assert!(err.contains("not the file this step was pinned to") && err.contains(&pin.sha256[..12]) && err.contains(&sha(b"echo changed\n")[..12]), "{err}");
    assert!(err.contains("did not run"), "{err}");
}

#[test]
fn a_missing_a_folder_or_a_too_large_file_is_refused() {
    let (dir, specs, resolved) = folder(b"x");
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    for (path, word) in [("/work/nope.sh", "can't be read"), ("/work/sub", "not a file")] {
        let err = apply(&[PinSpec { path: path.into(), sha256: sha(b"x") }], &specs, &resolved).err().unwrap();
        assert!(err.contains(word), "{path}: {err}");
    }
    std::fs::write(dir.path().join("big"), vec![0u8; MAX_PIN_BYTES as usize + 1]).unwrap();
    let err = apply(&[PinSpec { path: "/work/big".into(), sha256: sha(b"x") }], &specs, &resolved).err().unwrap();
    assert!(err.contains("larger than"), "{err}");
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_out_of_the_folder_is_refused() {
    let (dir, specs, resolved) = folder(b"x");
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), b"s").unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret"), dir.path().join("link")).unwrap();
    let err = apply(&[PinSpec { path: "/work/link".into(), sha256: sha(b"s") }], &specs, &resolved).err().unwrap();
    assert!(err.contains("leads out"), "{err}");
}

#[test]
fn no_pins_make_no_copies() {
    let pinned = apply(&[], &[], &[]).unwrap();
    assert!(pinned.mounts.is_empty());
}
