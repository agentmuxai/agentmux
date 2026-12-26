// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The test packs in `crates/srv-core/testdata/pack`: `good`, a folder that passes, and `vectors.json`, one small
//! pack per refusal, by code. Another implementation of these rules is held to the same two.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::*;
use crate::backend::widget::signature::{fingerprint, test_keys, SignatureState};

const RUNNING: &str = "0.60.94";
/// The content hash of the good pack, as its signer (the widget SDK's code) computed it.
const GOOD_HASH: &str = "ea95fecfa253b00b9c782d61224947ed4e60894916e335037354f519268729fb";

fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/pack")
}

fn vectors() -> Vec<Value> {
    let text = std::fs::read_to_string(testdata().join("vectors.json")).unwrap();
    serde_json::from_str::<Value>(&text).unwrap()["vectors"].as_array().unwrap().clone()
}

/// A vector's files in memory: its own, those `fill` sizes and those `many` counts out.
fn files_of(vector: &Value) -> Files {
    let mut files: Files = vector["files"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str().unwrap().as_bytes().to_vec()))
        .collect();
    for (path, size) in vector["fill"].as_object().into_iter().flatten() {
        files.insert(path.clone(), vec![b'#'; size.as_u64().unwrap() as usize]);
    }
    if let Some(many) = vector["many"].as_object() {
        for i in 0..many["count"].as_u64().unwrap() {
            files.insert(format!("{}{i}", many["prefix"].as_str().unwrap()), Vec::new());
        }
    }
    files
}

fn write_folder(dir: &Path, files: &Files) {
    for (path, bytes) in files {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, bytes).unwrap();
    }
}

/// A link at `at` leading to `to`; false where this account may not make one (Windows without the right to).
fn link(to: &Path, at: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(to, at).is_ok();
    #[cfg(windows)]
    return std::os::windows::fs::symlink_dir(to, at).is_ok();
}

fn good_copy() -> (tempfile::TempDir, Files) {
    let (files, _) = read_folder(&testdata().join("good")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    write_folder(dir.path(), &files);
    (dir, files)
}

#[test]
fn every_vector_is_taken_or_refused_as_it_says() {
    let mut refused = BTreeSet::new();
    for vector in vectors() {
        let name = vector["name"].as_str().unwrap();
        let expected = vector["refusal"].as_str();
        let got = if let Some(at) = vector["link"].as_str() {
            let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            write_folder(dir.path(), &files_of(&vector));
            if !link(outside.path(), &dir.path().join(at)) {
                refused.insert("link".to_string());
                continue;
            }
            check_folder(dir.path(), &Pins::new(), RUNNING).map(|(report, _)| report)
        } else {
            check(&files_of(&vector), &Pins::new(), RUNNING)
        };
        match (got, expected) {
            (Ok(_), None) => {}
            (Err(refusal), Some(code)) => {
                assert_eq!(refusal.code, code, "{name}: {refusal}");
                refused.insert(code.to_string());
            }
            (got, expected) => panic!("{name}: expected {expected:?}, got {got:?}"),
        }
    }
    let every = [
        "no-manifest", "manifest-too-large", "yaml", "newer-format", "needs-newer-app", "unknown-field", "bad-field",
        "path-escapes", "missing", "unlisted", "empty-pack", "bad-name", "case-clash", "litter", "link", "too-large",
        "too-many-files", "bad-widget", "bad-skill", "bad-plan", "bad-signature",
    ];
    assert_eq!(refused, every.iter().map(|c| c.to_string()).collect::<BTreeSet<_>>(), "every refusal has a pack that meets it");
}

#[test]
fn the_good_pack_reports_what_it_holds_and_who_signed_it() {
    let (report, files) = check_folder(&testdata().join("good"), &Pins::new(), RUNNING).unwrap();
    assert_eq!((report.id.as_str(), report.version.as_str(), report.files), ("acme.desk", "1.1.0", files.len()));
    assert_eq!(report.hash, GOOD_HASH, "the signer and this reader hash the same bytes");
    assert_eq!(report.widgets.len(), 1);
    assert_eq!((report.widgets[0].id.as_str(), report.widgets[0].permissions.clone()), ("acme.desk", vec!["storage".to_string()]));
    assert_eq!(report.skills, [PackSkill { name: "triage".to_string(), description: "Sort what came in.".to_string() }]);
    assert_eq!(report.plan, Some(PackPlan { name: "Small desk".to_string(), seats: vec!["writer".to_string()] }));
    assert_eq!(report.other_files, ["skills/triage/count.sh"]);
    assert_eq!(report.signature.state, SignatureState::SignedNew);
    assert_eq!(report.signature.fingerprint.as_deref(), Some(fingerprint(&test_keys::public_key(7)).as_str()));
}

#[test]
fn a_publisher_pinned_to_another_key_is_said_to_have_changed() {
    let good = testdata().join("good");
    let state = |key: String| {
        let pins: Pins = [("acme".to_string(), key)].into();
        check_folder(&good, &pins, RUNNING).unwrap().0.signature.state
    };
    assert_eq!(state(test_keys::public_key(7)), SignatureState::Signed);
    assert_eq!(state(test_keys::public_key(8)), SignatureState::KeyChanged);
}

#[test]
fn signing_writes_the_signature_the_check_reads_and_only_for_a_pack_that_passes() {
    let (dir, _) = good_copy();
    std::fs::remove_file(dir.path().join("pack.sig")).unwrap();
    let unsigned = check_folder(dir.path(), &Pins::new(), RUNNING).unwrap().0;
    assert_eq!((unsigned.signature.state, unsigned.hash.as_str()), (SignatureState::Unsigned, GOOD_HASH));
    let signed = sign_folder(dir.path(), &[7; 32], RUNNING).unwrap();
    assert_eq!(signed.signature.state, SignatureState::SignedNew);
    assert_eq!(check_folder(dir.path(), &Pins::new(), RUNNING).unwrap().0.signature, signed.signature);

    // Edited since: refused, and signing again takes it.
    std::fs::write(dir.path().join("skills/triage/count.sh"), "#!/bin/sh\necho 2\n").unwrap();
    assert_eq!(check_folder(dir.path(), &Pins::new(), RUNNING).unwrap_err().code, "bad-signature");
    sign_folder(dir.path(), &[7; 32], RUNNING).unwrap();
    check_folder(dir.path(), &Pins::new(), RUNNING).unwrap();

    // A pack that does not pass is left as it was.
    std::fs::write(dir.path().join("notes.txt"), "not listed").unwrap();
    let before = std::fs::read(dir.path().join("pack.sig")).unwrap();
    assert_eq!(sign_folder(dir.path(), &[8; 32], RUNNING).unwrap_err().code, "unlisted");
    assert_eq!(std::fs::read(dir.path().join("pack.sig")).unwrap(), before);
}

#[test]
fn a_systems_own_files_are_left_out_and_said_to_be() {
    let (dir, files) = good_copy();
    std::fs::write(dir.path().join("skills/triage/.DS_Store"), "x").unwrap();
    std::fs::create_dir_all(dir.path().join("__MACOSX")).unwrap();
    std::fs::write(dir.path().join("__MACOSX/a"), "x").unwrap();
    let (report, checked) = check_folder(dir.path(), &Pins::new(), RUNNING).unwrap();
    assert_eq!(report.skipped, ["__MACOSX", "skills/triage/.DS_Store"]);
    assert_eq!(report.hash, GOOD_HASH);
    assert_eq!(checked, files, "what was checked holds none of them");
}

#[cfg(unix)]
#[test]
fn what_is_neither_a_file_nor_a_folder_is_not_read() {
    let (dir, _) = good_copy();
    let _socket = std::os::unix::net::UnixListener::bind(dir.path().join("s")).unwrap();
    assert_eq!(check_folder(dir.path(), &Pins::new(), RUNNING).unwrap_err().code, "not-a-file");
}

#[test]
fn a_refusal_says_what_to_change() {
    let message = |vector_name: &str| {
        let vector = vectors().into_iter().find(|v| v["name"] == vector_name).unwrap();
        check(&files_of(&vector), &Pins::new(), RUNNING).unwrap_err().message
    };
    assert_eq!(message("an unknown field"), "pack.yaml has a field this AgentMux doesn't know: \"routines\"");
    assert_eq!(message("needs a newer AgentMux"), "this pack needs AgentMux 999.0.0 or newer; this one is 0.60.94");
    assert_eq!(message("a file nothing lists"), "notes.txt is in the folder but pack.yaml doesn't list it");
    assert!(message("a key set twice").contains("sets \"name\" twice"));
    assert!(message("an anchor").contains("anchor"));
    assert!(message("two documents").contains("more than one document"));
}

#[test]
fn an_icon_is_a_name_and_never_a_file() {
    let (_tmp, mut files) = good_copy();
    let manifest = String::from_utf8(files.remove(MANIFEST_FILE).unwrap()).unwrap();
    files.remove(signature::PACK.sig_file);
    let with = |icon: &str| {
        let mut files = files.clone();
        files.insert(MANIFEST_FILE.to_string(), format!("{manifest}\nicon: {icon}\n").into_bytes());
        check(&files, &Pins::new(), "0.60.94")
    };
    assert_eq!(with("rocket").unwrap().icon.as_deref(), Some("rocket"));
    for file in ["icon.svg", "widgets/acme.desk/icon.png", "../x", "https://example.com/i.png"] {
        assert_eq!(with(&format!("\"{file}\"")).unwrap_err().code, "bad-field", "{file}");
    }
}

#[test]
fn a_name_with_anything_hidden_in_it_is_refused() {
    let (_tmp, mut files) = good_copy();
    let manifest = String::from_utf8(files.remove(MANIFEST_FILE).unwrap()).unwrap();
    files.remove(signature::PACK.sig_file);
    // Written as YAML escapes, so the parser is what puts the character there.
    for hidden in [r"\u2028", r"\u2029", r"\u061C", r"\u00AD", r"\u202E", r"\u200B", r"\U000E0041"] {
        let named = manifest.replacen("name: Acme Desk", &format!("name: \"Acme{hidden}Desk\""), 1);
        assert_ne!(named, manifest);
        let mut files = files.clone();
        files.insert(MANIFEST_FILE.to_string(), named.into_bytes());
        assert_eq!(check(&files, &Pins::new(), RUNNING).unwrap_err().code, "bad-field", "{hidden}");
    }
}
