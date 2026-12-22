// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The clean-up of sent files over a real state: what a conversation, an archived one and a database row name stays, and
//! what nothing names goes.

use super::*;
use crate::backend::storage::filestore::{FileMeta, FileOpts};
use crate::server::tests::test_state;

/// A file sent three weeks ago under `dir`, and its id.
fn sent(dir: &std::path::Path, svc: &Service, name: &str) -> String {
    let src = dir.join(name);
    std::fs::write(&src, name).unwrap();
    let store = svc.store();
    let (tmp, id, _) = store.copy_in(&src, |_| true).unwrap();
    store.place_undecoded(&tmp, &id, name).unwrap();
    store.mark_sent(&id);
    let then = SystemTime::now() - std::time::Duration::from_secs(21 * 24 * 60 * 60);
    let mark = store.root().join("derived").join(&id[..2]).join(format!("{id}.sent"));
    for path in [store.find_blob(&id).unwrap().0, store.root().join("unread").join(&id), mark] {
        std::fs::File::options().write(true).open(path).unwrap().set_modified(then).unwrap();
    }
    id
}

fn conversation(state: &AppState, zone: &str, id: &str) {
    state.filestore.make_file(zone, "output", FileMeta::default(), FileOpts::default()).unwrap();
    state.filestore.append_data(zone, "output", format!("1. a — /data/attachments/named/{id}/a\n").as_bytes()).unwrap();
}

#[tokio::test]
async fn files_of_a_deleted_conversation_are_counted_and_the_clean_up_removes_them() {
    let (state, dir) = (test_state(), tempfile::tempdir().unwrap());
    let svc = Service::new(attachments::Store::new(dir.path().join("attachments")), state.broker.clone(), state.config_watcher.clone());
    let [current, archived, posted, deleted] = ["current", "archived", "posted", "deleted"].map(|name| sent(dir.path(), &svc, name));
    conversation(&state, "agent:one:current", &current);
    conversation(&state, "agent:retired:archive:1700000000000", &archived);
    conversation(&state, "agent:two:current", &deleted);
    let row = format!("CREATE TABLE posted (hash TEXT); INSERT INTO posted VALUES ('{posted}');");
    state.mstore.conn().lock().unwrap().execute_batch(&row).unwrap();
    let measured = || measure_with(&svc, &named_now(&state, &svc, Vec::new()));
    assert_eq!(measured().usage.gone.files, 0, "every one of them is named");

    state.filestore.delete_zone("agent:two:current").unwrap();
    let shown = measured();
    assert_eq!((shown.usage.kept.files, shown.usage.gone.files, shown.usage.problem.as_deref()), (3, 1, None));
    let (result, _) = clean_up(&state, &svc, &shown, Vec::new());
    assert_eq!((result.removed.files, result.left, result.usage.gone.files, result.usage.kept.files), (1, 0, 0, 3));
    assert!(!svc.store().has_blob(&deleted));
    assert!([current, archived, posted].iter().all(|id| svc.store().has_blob(id)));
}
