// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The remote session of a durable SSH pane that is deleted while nothing runs in it. A window that closes and is kept
//! leaves its panes' sessions running on their hosts, so deleting that window later finds no controller to end them.

use crate::backend::blockcontroller::durable_ssh::{let_its_session_go, valid_session_id, META_KEY_SESSION_ID};
use crate::backend::blockcontroller::META_KEY_CONNECTION;
use crate::backend::obj::{meta_get_string, Block};
use crate::backend::remote::conn::same_connection;
use crate::backend::remote::sessions::EndedDetached;
use crate::backend::storage::store::Store;
use crate::server::AppState;

/// The connection and session id `block_id` left on its host, unless another pane holds the same session, or the pane let it go
/// because it was opened somewhere else.
fn left_behind(store: &Store, block_id: &str) -> Option<(String, String)> {
    let held = |b: &Block| {
        let (conn, id) = (meta_get_string(&b.meta, META_KEY_CONNECTION, ""), meta_get_string(&b.meta, META_KEY_SESSION_ID, ""));
        (!conn.is_empty() && valid_session_id(&id)).then_some((conn, id))
    };
    let block = store.get::<Block>(block_id).ok().flatten()?;
    if let_its_session_go(&block.meta) {
        return None;
    }
    let (conn, id) = held(&block)?;
    let blocks = store.get_all::<Block>().ok()?;
    let shared = blocks.iter().filter(|b| b.oid != block_id).filter_map(held).any(|(c, i)| i == id && same_connection(&c, &conn));
    (!shared).then_some((conn, id))
}

/// `block_id` is being deleted and nothing runs in it: end the session it left on its host, if any. In the background and best
/// effort: ssh never asks anything here, and a session it can't end stays listed in Connectors > Remotes. One that somebody has
/// open somewhere else is theirs now: the host leaves it alone.
pub(crate) fn end_left_behind(state: &AppState, block_id: &str) {
    if crate::backend::blockcontroller::durable_ssh::app_exiting() {
        return;
    }
    let Some((conn, id)) = left_behind(&state.mstore, block_id) else { return };
    let path = crate::backend::tmux::path_override(Some(state.config_watcher.get_full_config().as_ref()), &conn);
    let block_id = block_id.to_string();
    tokio::spawn(async move {
        match crate::backend::remote::sessions::end_detached(&conn, &id, path.as_deref()).await {
            Ok(EndedDetached::NoHelper) => tracing::warn!(block_id = %block_id, session = %id, "could not end the remote session of a deleted pane: its host doesn't have this version's helper"),
            Ok(how) => tracing::info!(block_id = %block_id, session = %id, ?how, "the remote session of a deleted pane"),
            Err(e) => tracing::warn!(block_id = %block_id, session = %id, error = %e, "could not end the remote session of a deleted pane"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::blockcontroller::durable_ssh::META_KEY_LET_GO;

    #[tokio::test]
    async fn a_session_is_left_behind_by_the_one_pane_that_holds_it() {
        let state = crate::server::tests::test_state();
        let pane = |oid: &str, conn: &str, id: &str| {
            let mut b = Block { oid: oid.into(), ..Default::default() };
            b.meta.insert(META_KEY_CONNECTION.into(), serde_json::json!(conn));
            b.meta.insert(META_KEY_SESSION_ID.into(), serde_json::json!(id));
            state.mstore.insert(&mut b).unwrap();
        };
        pane("ends", "me@host", "amx-1");
        pane("shared-a", "me@host", "amx-2");
        pane("shared-b", "me@host", "amx-2");
        pane("local", "", "amx-3");
        pane("damaged", "me@host", "x; rm -rf ~");
        // Opened on another computer since: deleting the pane here must not end what runs there.
        pane("let-go", "me@host", "amx-4");
        // That was on the host the pane had before: what it holds on this one is its own.
        pane("moved", "me@host", "amx-5");
        for (id, on) in [("let-go", "me@host"), ("moved", "me@before")] {
            let mut gone = state.mstore.must_get::<Block>(id).unwrap();
            gone.meta.insert(META_KEY_LET_GO.into(), serde_json::json!(on));
            state.mstore.update(&mut gone).unwrap();
        }
        assert_eq!(left_behind(&state.mstore, "moved"), Some(("me@host".to_string(), "amx-5".to_string())));
        assert_eq!(left_behind(&state.mstore, "ends"), Some(("me@host".to_string(), "amx-1".to_string())));
        for id in ["shared-a", "local", "damaged", "let-go", "no-such-pane"] {
            assert_eq!(left_behind(&state.mstore, id), None, "{id}");
        }
    }
}
