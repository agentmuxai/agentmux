// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::cell::RefCell;

use zeroize::Zeroizing;

use super::*;
use crate::backend::storage::seal_discard::tests::sealed_home;

#[test]
fn only_a_key_that_cannot_be_had_is_reset() {
    let key: Key = Zeroizing::new([1u8; 32]);
    assert!(refusal(true, None).is_some(), "this process still holds it");
    assert!(refusal(false, Some(&key)).is_some(), "the secret store still has it");
    assert!(refusal(false, None).is_none());
}

#[test]
fn a_reset_is_refused_while_another_agentmux_runs_on_the_same_data() {
    assert!(beside_refusal(&[]).is_none());
    let refused = beside_refusal(&["AgentMux 0.60.1 (stable)".to_string()]).unwrap();
    assert!(refused.contains("AgentMux 0.60.1 (stable)") && refused.contains("back the key up"), "{refused}");
}

#[test]
fn a_reset_without_the_persons_yes_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let identity = Store::open(&dir.path().join("identity-store.db")).unwrap();
    let mstore = Store::open(&dir.path().join("objects.db")).unwrap();
    let refused = reset(&identity, &mstore, false).unwrap_err();
    assert!(refused.contains("yes"), "{refused}");
}

#[test]
fn the_sealed_text_is_kept_before_it_is_removed_and_then_the_new_key_is_made() {
    let (dir, paths) = sealed_home();
    let keep_dir = dir.path().join("shared");
    let installed: RefCell<Option<Key>> = RefCell::new(None);
    let done = reset_in(&paths, None, &keep_dir, 1, &|key| {
        *installed.borrow_mut() = Some(key.clone());
        Ok(())
    })
    .unwrap();
    assert!(installed.borrow().is_some());
    assert_eq!(done.vault_entries, 1);
    assert_eq!(done.discarded.get(&What::AgentToken), Some(&1));
    let kept = std::fs::read_to_string(keep_dir.join(done.kept_file.unwrap())).unwrap();
    let kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
    let items = kept["items"].as_array().unwrap();
    assert!(items.iter().any(|i| i["table"] == "db_agent_tokens" && i["sealed"] == "BgE="));
}

#[test]
fn nothing_is_removed_when_the_discarded_text_cannot_be_kept() {
    let (dir, paths) = sealed_home();
    let before = seal_discard::find(&paths, None).unwrap().len();
    let missing = dir.path().join("no-such-folder");
    let result = reset_in(&paths, None, &missing, 1, &|_| panic!("no key is made"));
    assert!(result.is_err());
    assert_eq!(seal_discard::find(&paths, None).unwrap().len(), before);
}
