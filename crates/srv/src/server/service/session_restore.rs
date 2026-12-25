// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Restore-on-relaunch (Feature 1 of
//! `docs/specs/SPEC_SESSION_RESTORE_AND_SAVED_LAYOUTS_2026_08_13.md`).
//!
//! A graceful window close today deliberately cascades a full delete of the
//! workspace/tabs/blocks (`e3a6f85c2`, wired to the last-window "main" case
//! by `4cbf856b7` — see `docs/retro/retro-pane-layout-restore-was-a-leak-not-a-feature-2026-08-13.md`),
//! so the next cold launch always finds `Client.windowids` empty and reseeds
//! the hardcoded default 3-pane layout (`window_create::default_three_pane_tree`).
//!
//! This module adds an independent, durable "what was open last" record —
//! written just before that destroy cascade runs (`window_close::handle_close_window`)
//! and consulted by the cold-launch path (`window_create::handle_create_window`)
//! before it falls back to the hardcoded seed. It deliberately does NOT touch
//! the destroy cascade itself (that fix is correct and must stay — orphaned
//! shell processes were the original bug) and does NOT reuse Pillar 1's
//! crash-reproject machinery (that's scoped to crash-only recovery from rows
//! a graceful close is specifically supposed to remove — see
//! `docs/specs/SPEC_PILLAR1_HOST_REPROJECT_DESIGN_2026_06_30.md` §3).
//!
//! Stored as a JSON blob under `Client.meta["session:last_topology"]` —
//! `Client` is already a durable singleton row with a generic `meta` sidecar
//! (the same "per-entity loosely-typed sidecar" pattern Pillar 1 Step 2 used
//! for floating-pane placement on `Block.meta`), so this needs no new
//! `StoreObj` type, table, or migration.

use crate::backend::storage::person_text;
use std::collections::HashMap;

use agentmux_common::ipc::{Command, Event};
use agentmux_common::LayoutNode;
use serde_json::{json, Value};

use crate::backend::obj::{Block, Client, LayoutState, Tab, Workspace};
use crate::backend::service::{WebCallType, WebReturnType};
use crate::backend::storage::store::Store;
use crate::server::AppState;

use super::reducer_helpers::{dispatch_to_reducer, seed_layout_via_reducer};

pub(crate) use crate::backend::session_snapshot::{load_last_session_snapshot, save_last_session_snapshot, SNAPSHOT_META_KEY};
pub(crate) use crate::backend::layout_file::{placeholder, placeholder_idx};
use crate::backend::layout_file::{hex_color, tab_color};

/// Read the given workspace's tabs/blocks/layout directly from the store and
/// build a durable, block-id-independent snapshot (real block ids are
/// replaced with positional placeholders — `CreateBlock` always assigns a
/// fresh id, so the snapshot can never reference one that will exist again).
/// Returns `None` for an empty/unknown workspace (nothing worth persisting).
pub(crate) fn snapshot_workspace(store: &Store, workspace_id: &str) -> Option<Value> {
    let workspace = store.get::<Workspace>(workspace_id).ok().flatten()?;
    let mut tabs = Vec::new();
    // Position of `workspace.activetabid` WITHIN the successfully-captured
    // `tabs` array (reagentx P2 on PR #2560: previously never captured at
    // all, so a restore always focused whichever tab `CreateTab`'s
    // first-tab-wins default left active — see `wcore/tab.rs`'s
    // `ws.activetabid.is_empty()` check). Same "index by position in the
    // list that actually survived" reasoning as blocks below: if the
    // originally-active tab is one that fails to load, this simply stays
    // `None` and restore falls back to whatever `CreateTab` leaves active.
    let mut active_tab_index: Option<usize> = None;
    // `pinnedtabids` is a legacy field (pinning was removed from AgentMux —
    // see `tab_lifecycle.rs`); a workspace the reducer hasn't touched yet
    // (e.g. straight out of `ensure_initial_data`) can still have its one
    // tab sitting there instead of in `tabids` until the next
    // `TabsReorderedBulk` event drains it. Read both so a snapshot taken
    // before that drain doesn't silently see zero tabs.
    for tab_id in workspace.pinnedtabids.iter().chain(workspace.tabids.iter()) {
        let Some(tab) = store.get::<Tab>(tab_id).ok().flatten() else {
            continue;
        };
        // Index by position WITHIN `blocks` (the successfully-loaded list),
        // not position within `tab.blockids` (the full original list) —
        // reviewer-caught bug (reagentx P2 on PR #2560): a single unreadable
        // block previously desynced every subsequent placeholder index
        // against restore's `new_block_ids` (built from the same
        // successfully-recreated count), silently misattributing later
        // blocks' layout positions. `blocks.len()` at insert time is always
        // this block's actual final position, skipped entries included or
        // not.
        let mut idx_by_block_id: HashMap<String, usize> = HashMap::new();
        let mut blocks = Vec::new();
        for block_id in &tab.blockids {
            let Some(block) = store.get::<Block>(block_id).ok().flatten() else {
                continue;
            };
            idx_by_block_id.insert(block_id.clone(), blocks.len());
            blocks.push(json!({ "meta": crate::backend::storage::private_meta::saved(&block.meta) }));
        }
        if blocks.is_empty() {
            continue;
        }
        let (rootnode, focusednodeid, magnifiednodeid) = if tab.layoutstate.is_empty() {
            (None, String::new(), String::new())
        } else {
            match store.get::<LayoutState>(&tab.layoutstate) {
                Ok(Some(layout)) => {
                    let rootnode = layout.rootnode.map(|mut tree| {
                        placeholderize(&mut tree, &idx_by_block_id);
                        tree
                    });
                    (rootnode, layout.focusednodeid, layout.magnifiednodeid)
                }
                _ => (None, String::new(), String::new()),
            }
        };
        if tab_id == &workspace.activetabid {
            active_tab_index = Some(tabs.len());
        }
        tabs.push(json!({
            "name": tab.name,
            "color": tab_color(&tab),
            "blocks": blocks,
            "rootnode": rootnode,
            "focusednodeid": focusednodeid,
            "magnifiednodeid": magnifiednodeid,
        }));
    }
    if tabs.is_empty() {
        return None;
    }
    let mut snapshot = json!({ "tabs": tabs, "active_tab_index": active_tab_index });
    // The workspace's name comes back with it (an older record has none).
    if !workspace.name.trim().is_empty() {
        snapshot["name"] = json!(workspace.name);
    }
    Some(snapshot)
}

/// [`snapshot_workspace`]'s shape for a workspace with no pane at all: its tabs, each holding none. `None` when it has
/// no tab, or a tab lists a pane (one that can't be read is not one that was closed).
pub(crate) fn snapshot_empty_workspace(store: &Store, workspace_id: &str) -> Option<Value> {
    let workspace = store.get::<Workspace>(workspace_id).ok().flatten()?;
    let mut tabs = Vec::new();
    for tab_id in workspace.pinnedtabids.iter().chain(workspace.tabids.iter()) {
        let tab = store.get::<Tab>(tab_id).ok().flatten()?;
        if !tab.blockids.is_empty() {
            return None;
        }
        tabs.push(json!({ "name": tab.name, "color": tab_color(&tab), "blocks": [] }));
    }
    if tabs.is_empty() {
        return None;
    }
    let mut snapshot = json!({ "tabs": tabs });
    if !workspace.name.trim().is_empty() {
        snapshot["name"] = json!(workspace.name);
    }
    Some(snapshot)
}

/// Replace every leaf's real block id (in `data.block_id`, `block_stack`,
/// `active_block_id`) with a positional placeholder, in place.
fn placeholderize(node: &mut LayoutNode, idx_by_block_id: &HashMap<String, usize>) {
    if let Some(data) = node.data.as_mut() {
        if let Some(&idx) = idx_by_block_id.get(&data.block_id) {
            data.block_id = placeholder(idx);
        }
        for id in data.block_stack.iter_mut() {
            if let Some(&idx) = idx_by_block_id.get(id.as_str()) {
                *id = placeholder(idx);
            }
        }
        if let Some(&idx) = idx_by_block_id.get(&data.active_block_id) {
            data.active_block_id = placeholder(idx);
        }
    }
    for child in node.children.iter_mut() {
        placeholderize(child, idx_by_block_id);
    }
}

/// Replace every leaf's positional placeholder with the freshly created block id of that position, in place.
/// `new_ids` has one slot per saved block; a placeholder whose slot is `None` (that pane did not come back) is left,
/// for [`drop_unrestored`] to take out.
fn resolve_placeholders(node: &mut LayoutNode, new_ids: &[Option<String>]) {
    if let Some(data) = node.data.as_mut() {
        if let Some(idx) = placeholder_idx(&data.block_id) {
            if let Some(real) = new_ids.get(idx).and_then(Option::as_ref) {
                data.block_id = real.clone();
            }
        }
        for id in data.block_stack.iter_mut() {
            if let Some(idx) = placeholder_idx(id) {
                if let Some(real) = new_ids.get(idx).and_then(Option::as_ref) {
                    *id = real.clone();
                }
            }
        }
        if let Some(idx) = placeholder_idx(&data.active_block_id) {
            if let Some(real) = new_ids.get(idx).and_then(Option::as_ref) {
                data.active_block_id = real.clone();
            }
        }
    }
    for child in node.children.iter_mut() {
        resolve_placeholders(child, new_ids);
    }
}

/// Take the panes that did not come back (the placeholders [`resolve_placeholders`] left) out of `node`: a pane tab
/// leaves its stack, and a leaf with none left leaves the tree. `false` when nothing of `node` is left.
fn drop_unrestored(node: &mut LayoutNode) -> bool {
    let Some(data) = node.data.as_mut() else {
        node.children.retain_mut(drop_unrestored);
        return !node.children.is_empty();
    };
    // Where the visible tab stood among those that came back: the tab now there is shown, else the one before it.
    let at = data.block_stack.iter().take_while(|id| **id != data.block_id).filter(|id| placeholder_idx(id).is_none()).count();
    data.block_stack.retain(|id| placeholder_idx(id).is_none());
    if placeholder_idx(&data.block_id).is_some() {
        let Some(next) = crate::backend::layout::next_visible_member(&data.block_stack, at, |_| true) else { return false };
        data.block_id = next.clone();
        data.active_block_id = next;
    }
    true
}

/// `tab`'s tree with the panes that came back in their places, and its focused and magnified leaf. `None` when the
/// tab has no tree, or nothing of it can be kept.
fn placed_layout(tab: &ReplayTab, slots: &[Option<String>]) -> Option<(LayoutNode, String, String)> {
    let mut tree = tab.rootnode.clone()?;
    resolve_placeholders(&mut tree, slots);
    let whole = slots.iter().all(Option::is_some);
    if !whole {
        if !drop_unrestored(&mut tree) {
            return None;
        }
        if let Err(e) = crate::backend::layout::balance_node(&mut tree) {
            tracing::warn!(error = %e, "restore: the layout without a missing pane is not valid");
            return None;
        }
    }
    let kept = |id: &str| {
        let there = whole || crate::backend::layout::find_node_by_id(&tree, id).is_some();
        if there { id.to_string() } else { String::new() }
    };
    let (focused, magnified) = (kept(&tab.focused), kept(&tab.magnified));
    Some((tree, focused, magnified))
}



/// Consume the durable "last session" record after a fully successful
/// restore (called only once `window_create::handle_create_window`'s final
/// window read-back succeeds — see that call site's comment for why not any
/// earlier). Best-effort, same as `save_last_session_snapshot`: a failure to
/// clear just means a future stray/misused restore call could replay this
/// snapshot again, which `client_windowids_empty`'s server-side check
/// (`handle_create_window`) already independently guards against — this is
/// defense in depth, not the only thing preventing duplicates.
pub(crate) fn clear_last_session_snapshot(store: &Store) {
    // Same `with_tx`-atomicity reasoning as `save_last_session_snapshot`
    // above (reagentx P1 on PR #2560) — this read-then-write was
    // previously two separate store calls.
    let result = store.with_tx(|tx| {
        let clients = tx.get_all::<Client>()?;
        let Some(mut client) = clients.into_iter().next() else {
            return Ok(());
        };
        if client.meta.remove(SNAPSHOT_META_KEY).is_none() {
            return Ok(()); // nothing to clear
        }
        tx.update(&mut client)?;
        Ok(())
    });
    if let Err(e) = result {
        tracing::warn!(
            error = %e,
            "session_restore: failed to clear last-session snapshot after restore"
        );
    }
}

fn find_error(events: &[Event]) -> Option<String> {
    events.iter().find_map(|e| match e {
        Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    })
}

async fn apply_and_publish(
    state: &AppState,
    events: &[Event],
) -> Result<(), String> {
    for ev in events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore) {
            return Err(format!("SQLite write failed: {}", e));
        }
    }
    Ok(())
}

/// Snapshot the current session WITHOUT tearing anything down.
///
/// This is the OS-shutdown flush point (`SPEC_CONTINUOUS_SESSION_PERSISTENCE_2026_09_08.md`
/// Phase 0). It exists because the only existing writer of the session
/// snapshot is `window_close.rs`, gated on the close that empties
/// `Client.windowids` — so a Windows restart, which terminates the process
/// without ever calling `CloseWindow`, has always left no snapshot at all and
/// lost the workspace. Verified against a real incident: the killed
/// instance's DB had `session:last_topology` absent, `windowids` still
/// populated, and 22 orphaned blocks.
///
/// Deliberately does NOT run `delete_workspace`. The OS is about to reclaim
/// every process anyway, and that saga's 5s-per-shell `KILL_GRACE_SECS` does
/// not fit inside the OS's shutdown budget (historically ~5s total, and
/// Windows kills apps that overstay it). Save, then let the process die.
///
/// Needs no window ids: srv already knows its own current topology, and
/// captures every live window (`session_windows`), so a restore after an OS
/// shutdown reconstructs exactly what a restore after a quit would have. The
/// host may say which windows it has open (arg 2), and a row it does not list
/// is then left out of the record.
///
/// The host's quit calls it too, with `for_quit` (arg 0) set, before it closes
/// any window: the record is then marked as a quit's, and the close that
/// empties `Client.windowids` keeps it (`session_windows::save_on_last_close`).
///
/// Idempotent and safe to call repeatedly: it overwrites the same
/// `Client.meta` key, and a single attempt here never retries or blocks on
/// failure, so a shutdown flush can never wedge the shutdown it is trying to
/// protect. That is a statement about *this call itself* staying fast and
/// single-shot, not about what it reports: unlike the clean-close path,
/// `save_last_session_snapshot`'s result here IS propagated into the
/// response (`success: false` on either an unbuildable snapshot or a failed
/// store write), because the caller — the cef-side shutdown hook — relies on
/// that to decide whether to re-arm for a genuine retry on the OS's own
/// second trigger.
pub(crate) async fn handle_save_session_snapshot(
    state: &AppState,
    call: &WebCallType,
) -> WebReturnType {
    let store = &state.mstore;
    let for_quit = crate::backend::service::get_optional_arg::<bool>(&call.args, 0)
        .ok()
        .flatten()
        .unwrap_or(false);
    // Arg 1 (default true): whether a quit's save also records the agents' background work. A Store
    // update's save is marked as a quit's (its closes keep the record) but is no quit until the app closes.
    let run_at_quit = crate::backend::service::get_optional_arg::<bool>(&call.args, 1).ok().flatten().unwrap_or(true);
    // Arg 2 (optional): the srv ids of the windows the host has open. A row not among them is no window
    // (`session_windows::snapshot_session_of`).
    let open: Option<std::collections::HashSet<String>> = crate::backend::service::get_optional_arg::<Vec<String>>(&call.args, 2)
        .ok()
        .flatten()
        .map(|ids| ids.into_iter().collect());
    let result = flush_snapshot(store, for_quit, open.as_ref());
    // A quit closes every pane, and with them what agents left running:
    // record it for their note, and let another AgentMux among it save its
    // own session first (`background_work`). After this session's own save.
    if for_quit && run_at_quit {
        crate::backend::background_work::at_quit().await;
    }
    result
}

/// Save the session now, for a quit or an OS shutdown.
fn flush_snapshot(store: &Store, for_quit: bool, open: Option<&std::collections::HashSet<String>>) -> WebReturnType {
    let why = if for_quit { "quit" } else { "OS shutdown" };
    if !super::session_windows::has_live_window(store) {
        // No client, no window, or no workspace — nothing to capture. Not an
        // error: a shutdown arriving before the first window exists is
        // ordinary, and reporting failure would only add noise to a path
        // that runs while the machine is going down.
        tracing::debug!("session_restore: {why} flush found no workspace to snapshot");
        return WebReturnType::success_empty();
    }

    // reagentx P1 on #3106: the cef-side client (helpers.rs) parses this
    // response's `success` field to decide whether to re-arm its
    // once-per-attempt flush latch for a genuine retry on
    // WM_ENDSESSION(TRUE). That only works if this handler actually reports
    // failure for an application-level failure — `snapshot_workspace`
    // returning `None`, or the store write inside
    // `save_last_session_snapshot` failing — not just for the transport-level
    // failures (connection refused/timeout) the client can already detect on
    // its own. Both paths below now propagate `success: false` instead of
    // this handler always claiming success once it started running.
    match super::session_windows::snapshot_session_of(store, for_quit, open) {
        Some(snapshot) => {
            let windows = snapshot["windows"].as_array().map_or(1, Vec::len);
            // The open workspace keeps the same record (`user_workspace`). Its
            // own result isn't reported: the session record below is what the
            // shutdown hook's retry is about.
            super::user_workspace::write_record_now(store, snapshot.clone());
            if save_last_session_snapshot(store, snapshot) {
                tracing::info!(windows, "session_restore: snapshot flushed for {why}");
                WebReturnType::success_empty()
            } else {
                // save_last_session_snapshot already logged the specific
                // store error (or the no-client case) at warn level; no need
                // to duplicate the detail here.
                WebReturnType::error("shutdown flush: snapshot built but the store write failed")
            }
        }
        None => {
            tracing::warn!("session_restore: {why} flush could not build a snapshot of any window");
            WebReturnType::error("shutdown flush: could not build a snapshot of any window")
        }
    }
}

/// The workspace backing the first of this client's live windows, if any:
/// the tests' bootstrapped session. The flush itself captures every live
/// window (`session_windows::snapshot_session`), skipping stale ids the same
/// way.
///
/// Walks `windowids` rather than only checking the first: the repo's own
/// restart/reprojection paths already tolerate a polluted `windowids` list
/// (a stale id whose `Window` row no longer exists, or whose `Window` row
/// exists but references a `Workspace` that's gone), so that state can and
/// does occur in real persisted data. Bailing out on the first entry alone
/// — whether it's missing outright or just points at a dead workspace —
/// would skip the flush entirely whenever that specific entry is stale, even
/// with a perfectly good workspace sitting at a later id (Codex P2 on
/// #3106's first fix, then again on the fix itself: the first pass only
/// checked that the `Window` row existed, not that its `workspaceid` still
/// resolved to a live `Workspace`).
#[cfg(test)]
fn current_workspace_id(store: &Store) -> Option<String> {
    let client = store.get_all::<Client>().ok()?.into_iter().next()?;
    client.windowids.iter().find_map(|window_id| {
        let window = store
            .get::<crate::backend::obj::Window>(window_id)
            .ok()
            .flatten()?;
        // A live Window row pointing at a dead Workspace is exactly the
        // shape `shutdown_flush_survives_a_missing_workspace` exercises for
        // a single window — here it must not stop the search, only rule out
        // this one candidate.
        store
            .get::<Workspace>(&window.workspaceid)
            .ok()
            .flatten()?;
        Some(window.workspaceid)
    })
}

/// One tab to rebuild: its blocks' meta, and a split tree whose leaves name
/// those blocks by position (`placeholder(i)` ↔ `blocks[i]`).
pub(crate) struct ReplayTab {
    pub name: String,
    pub color: Option<String>,
    pub blocks: Vec<Value>,
    pub rootnode: Option<LayoutNode>,
    pub focused: String,
    pub magnified: String,
    /// The tabs come from srv's own record of them: held text comes back, as possibly gone. A layout file's
    /// brings none.
    pub keep_held: bool,
}

/// A tab that `replay_tabs` actually rebuilt, with its blocks' new ids in
/// the order they were created.
pub(crate) struct ReplayedTab {
    pub tab_id: String,
    pub block_ids: Vec<String>,
}

/// Give a rebuilt tab its colour back. A failure is logged and the tab stays without one.
async fn set_tab_color(state: &AppState, tab_id: &str, color: &str, log_ctx: &str) -> Vec<Event> {
    let command = Command::UpdateTabMeta { tab_id: tab_id.to_string(), meta_patch: json!({ "tab:color": color }) };
    let events = dispatch_to_reducer(state, command).await;
    if find_error(&events).is_some() || apply_and_publish(state, &events).await.is_err() {
        tracing::warn!(tab_id = %tab_id, "{log_ctx}: the tab's colour couldn't be set");
        return Vec::new();
    }
    events
}

/// The person's stored text of a saved pane, as it comes back: a new block has none, so a restored one is given
/// it again, not to be sent by itself.
fn held_to_keep(tab: &ReplayTab, meta: &Value) -> Vec<(&'static str, Value)> {
    person_text::KEYS.iter().filter(|_| tab.keep_held).filter_map(|key| Some((*key, person_text::unsent(key, meta.get(*key)?)?))).collect()
}

fn keep_held_text(state: &AppState, block_id: &str, kept: Vec<(&str, Value)>, log_ctx: &str) {
    for (key, value) in kept {
        if let Err(e) = state.mstore.set_person_text(block_id, key, Some(value)) {
            tracing::warn!(error = %e, "{log_ctx}: held text of a restored pane was not kept");
        }
    }
}

/// A saved pane's meta as a new pane takes it: not an agent's, not a popup of a pane that no longer has this id, no
/// banner from before. A worker stays its leader's (SPEC_AGENT_WORKERS_2026_10_15.md §3.5): the mark names the leader's
/// definition, which a restore keeps, and dropping it would let the worker fork and free its leader's place.
fn as_new_pane(saved: &Value) -> Value {
    let mut meta = saved.clone();
    if let Some(obj) = meta.as_object_mut() {
        for key in crate::server::browser_owner::srv_only_keys() {
            if key != crate::server::app_api::agent_spawn::COACHED_BY_META_KEY {
                obj.remove(key);
            }
        }
    }
    meta
}

/// Rebuild `tabs` inside an existing workspace: per tab `CreateTab`, each
/// block `CreateBlock` (its saved meta), then `LayoutSetTree` with the tree's
/// placeholders resolved to the new block ids. Shared by restore-on-relaunch
/// (into a fresh workspace) and `layout.open` (into the current
/// window's) — `SPEC_LAYOUT_FILES_2026_09_25.md` §1.1.
///
/// Per-tab and per-block failures are logged and skipped, never fatal: a
/// partially-stale input still rebuilds everything else. The returned vector
/// is parallel to `tabs` (`None` = that tab didn't come back). Events are
/// applied to the store but **not published** — the caller does that.
pub(crate) async fn replay_tabs(
    state: &AppState,
    ws_id: &str,
    tabs: &[ReplayTab],
    log_ctx: &str,
) -> (Vec<Event>, Vec<Option<ReplayedTab>>) {
    let mut all_events = Vec::new();
    let mut replayed = Vec::with_capacity(tabs.len());
    // Incognito tabs in the replay get fresh jars, within the cap; tabs that
    // shared one still do.
    let mut fresh_jars = std::collections::HashMap::new();
    let jars_available = crate::server::browser_identity::jars_available(state);
    let profiles = crate::server::browser_identity::profile_ids();
    for tab in tabs {
        let tab_events = dispatch_to_reducer(
            state,
            Command::CreateTab { workspace_id: ws_id.to_string(), name: tab.name.clone() },
        )
        .await;
        if let Some(err) = find_error(&tab_events) {
            tracing::warn!(error = %err, "{log_ctx}: CreateTab failed — skipping this tab");
            replayed.push(None);
            continue;
        }
        if apply_and_publish(state, &tab_events).await.is_err() {
            tracing::warn!("{log_ctx}: CreateTab SQLite write failed — skipping this tab");
            replayed.push(None);
            continue;
        }
        let Some(tab_id) = tab_events.iter().find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        }) else {
            replayed.push(None);
            continue;
        };
        all_events.extend(tab_events);
        if let Some(color) = &tab.color {
            all_events.extend(set_tab_color(state, &tab_id, color, log_ctx).await);
        }

        let mut new_block_ids: Vec<String> = Vec::new();
        // By saved position: a pane that does not come back leaves a gap, so the rest keep their own places.
        let mut slots: Vec<Option<String>> = vec![None; tab.blocks.len()];
        for (at, meta) in tab.blocks.iter().enumerate() {
            let mut meta = as_new_pane(meta);
            if !crate::server::browser_identity::refresh_for_replay(&mut meta, &mut fresh_jars, jars_available, profiles.as_ref()) {
                continue;
            }
            let kept = held_to_keep(tab, &meta);
            let blk_events = dispatch_to_reducer(
                state,
                Command::CreateBlock { tab_id: tab_id.clone(), meta },
            )
            .await;
            if let Some(err) = find_error(&blk_events) {
                tracing::warn!(error = %err, "{log_ctx}: CreateBlock failed — skipping this block");
                continue;
            }
            if apply_and_publish(state, &blk_events).await.is_err() {
                tracing::warn!("{log_ctx}: CreateBlock SQLite write failed — skipping this block");
                continue;
            }
            if let Some(block_id) = blk_events.iter().find_map(|e| match e {
                Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                _ => None,
            }) {
                keep_held_text(state, &block_id, kept, log_ctx);
                slots[at] = Some(block_id.clone());
                new_block_ids.push(block_id);
            }
            all_events.extend(blk_events);
        }

        if new_block_ids.is_empty() && !tab.blocks.is_empty() {
            replayed.push(None);
            continue;
        }

        if let Some((tree, focused, magnified)) = placed_layout(tab, &slots) {
            if let Err(e) = seed_layout_via_reducer(state, &tab_id, tree, focused, magnified).await {
                tracing::warn!(tab_id = %tab_id, error = %e, "{log_ctx}: layout write failed — tab restored blank");
            }
        }
        replayed.push(Some(ReplayedTab { tab_id, block_ids: new_block_ids }));
    }
    (all_events, replayed)
}

/// Restore the last session: every window it holds (`session_windows::restore_all`).
/// The one returned is for the window being created. A cold start goes
/// through `user_workspace::restore_at_launch`, which tries this record among
/// the open workspace's.
#[cfg(test)]
pub(crate) async fn restore_last_session(
    state: &AppState,
) -> Result<Option<(String, Vec<Event>)>, String> {
    let Some(snapshot) = load_last_session_snapshot(&state.mstore) else {
        return Ok(None);
    };
    super::session_windows::restore_all(state, &snapshot).await
}

/// Attempt to replay the durable "last session" snapshot (if any) into a
/// fresh workspace: `CreateWorkspace` → per-tab `CreateTab` + per-block
/// `CreateBlock` (reusing each block's saved `meta`, so a restored agent pane
/// relaunches the same way opening a fresh one does) → `LayoutSetTree` with
/// the saved split tree (block ids remapped from placeholders to the newly
/// created ones).
///
/// Returns `Ok(None)` when there's nothing to restore (no snapshot, or every
/// tab in it failed to recreate) — the caller falls back to the hardcoded
/// default seed exactly as it did before this feature existed. Returns
/// `Err` only for a failure in the very first step (creating the workspace
/// itself); per-tab/per-block failures during replay are logged and skipped
/// rather than aborting the whole restore, so a partially-stale snapshot
/// (e.g. one tab's block meta no longer makes sense) still restores
/// everything else instead of failing shut.
pub(crate) async fn restore_workspace(
    state: &AppState,
    snapshot: &Value,
) -> Result<Option<(String, Vec<Event>)>, String> {
    let tabs_json = snapshot
        .get("tabs")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if tabs_json.is_empty() {
        return Ok(None);
    }

    let name = snapshot.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let ws_events = dispatch_to_reducer(state, Command::CreateWorkspace { name }).await;
    if let Some(err) = find_error(&ws_events) {
        return Err(format!("restore_last_session: CreateWorkspace failed: {}", err));
    }
    apply_and_publish(state, &ws_events).await?;
    let Some(ws_id) = ws_events.iter().find_map(|e| match e {
        Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
        _ => None,
    }) else {
        return Err("restore_last_session: CreateWorkspace produced no WorkspaceCreated event".into());
    };

    let replay = replay_tabs_of(snapshot);
    let (tab_events, replayed) = replay_tabs(state, &ws_id, &replay, "restore_last_session").await;
    let mut all_events = ws_events;
    all_events.extend(tab_events);
    let restored_any_tab = replayed.iter().any(Option::is_some);
    // Maps this tab's position in the ORIGINAL snapshot (`tabs_json`) to its
    // freshly-created id, for tabs that actually made it through restore —
    // resolves `active_tab_index` below by position among what survived,
    // not raw snapshot index (a tab that fails to restore must not desync
    // this lookup for every tab after it).
    let new_tab_ids_by_snapshot_index: HashMap<usize, String> = replayed
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.as_ref().map(|r| (i, r.tab_id.clone())))
        .collect();

    if !restored_any_tab {
        // Nothing actually came back (every tab's CreateTab/CreateBlock
        // failed) — compensate the now-empty workspace so we don't leave a
        // stray row behind, and let the caller fall back to the default seed.
        let comp = dispatch_to_reducer(
            state,
            Command::DeleteWorkspace { workspace_id: ws_id.clone(), force: false },
        )
        .await;
        let _ = apply_and_publish(state, &comp).await;
        super::reducer_helpers::publish_events(state, &comp);
        return Ok(None);
    }

    all_events.extend(restore_active_tab(state, &ws_id, snapshot, &new_tab_ids_by_snapshot_index).await);
    // A window rebuilt from its record (a new version's first start) has new contents: its slot follows.
    if let Some(old) = snapshot.get("workspaceid").and_then(|v| v.as_str()) {
        super::session_slots::renamed(&state.mstore, old, &ws_id);
    }
    Ok(Some((ws_id, all_events)))
}

/// The tabs of one saved window (`snapshot_workspace`'s shape), ready for
/// [`replay_tabs`].
pub(crate) fn replay_tabs_of(snapshot: &Value) -> Vec<ReplayTab> {
    let tabs_json = snapshot.get("tabs").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    tabs_json
        .iter()
        .map(|tab_json| ReplayTab {
            name: tab_json.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            color: tab_json.get("color").and_then(|v| v.as_str()).and_then(hex_color),
            blocks: tab_json
                .get("blocks")
                .and_then(|v| v.as_array())
                .map(|blocks| blocks.iter().map(|b| b.get("meta").cloned().unwrap_or(Value::Null)).collect())
                .unwrap_or_default(),
            rootnode: tab_json
                .get("rootnode")
                .filter(|v| !v.is_null())
                .and_then(|v| serde_json::from_value::<LayoutNode>(v.clone()).ok()),
            focused: tab_json.get("focusednodeid").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            // `magnifiednodeid` refers to a LayoutNode.id, not a block id —
            // like `focusednodeid`, it survives the snapshot round-trip
            // verbatim (only block ids are placeholder-remapped). Previously
            // never captured/passed at all (reagentx P2 on PR #2560), so a tab
            // closed with a pane magnified relaunched showing the full tree.
            magnified: tab_json.get("magnifiednodeid").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            keep_held: true,
        })
        .collect()
}

/// Make the snapshot's active tab (`active_tab_index`, a position in its
/// `tabs`) the workspace's active tab, given the new ids of the tabs that came
/// back by that position. Returns the applied events, unpublished.
///
/// Restore which tab was active (reagentx P2 on PR #2560: previously
/// never captured/restored at all — every relaunch focused whichever tab
/// `CreateTab`'s own first-tab-wins default (`wcore/tab.rs`) happened to
/// leave active, i.e. always the first). `None` (no index in the
/// snapshot, or that index's tab didn't survive restore) leaves that
/// default in place rather than erroring — an unset/stale active tab is
/// a cosmetic miss, not a reason to fail the whole restore.
pub(crate) async fn restore_active_tab(
    state: &AppState,
    ws_id: &str,
    snapshot: &Value,
    new_tab_ids_by_snapshot_index: &HashMap<usize, String>,
) -> Vec<Event> {
    let Some(active_snapshot_idx) = snapshot.get("active_tab_index").and_then(|v| v.as_u64()) else {
        return Vec::new();
    };
    let Some(new_active_tab_id) = new_tab_ids_by_snapshot_index.get(&(active_snapshot_idx as usize)) else {
        return Vec::new();
    };
    let active_events = dispatch_to_reducer(
        state,
        Command::SetActiveTab { workspace_id: ws_id.to_string(), tab_id: new_active_tab_id.clone() },
    )
    .await;
    if let Some(err) = find_error(&active_events) {
        tracing::warn!(error = %err, "restore_last_session: SetActiveTab failed — leaving default active tab");
        return Vec::new();
    }
    if apply_and_publish(state, &active_events).await.is_err() {
        tracing::warn!("restore_last_session: SetActiveTab SQLite write failed — leaving default active tab");
        return Vec::new();
    }
    active_events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::{dispatch_apply, seed_block, seed_tab, seed_workspace, seed_workspace_tab_block, test_state};

    #[tokio::test]
    async fn no_snapshot_means_nothing_to_load() {
        let state = test_state();
        assert!(load_last_session_snapshot(&state.mstore).is_none());
    }

    #[tokio::test]
    async fn a_restored_pane_keeps_held_messages_as_possibly_gone_and_a_layout_file_brings_none() {
        let state = test_state();
        let ws_id = dispatch_apply(&state, agentmux_common::ipc::Command::CreateWorkspace { name: "w".into() })
            .await
            .iter()
            .find_map(|e| match e {
                agentmux_common::ipc::Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        let held = json!({ "agentId": "ag", "proven": true, "messages": [{ "id": "m", "text": "hi", "heldAt": 1 }] });
        let record = json!({ "tabs": [{ "name": "t", "blocks": [{ "meta": { "view": "agent", "agentId": "ag", "agent:held_input": held } }] }] });
        let meta_of = |replayed: &[Option<ReplayedTab>]| {
            let id = replayed[0].as_ref().unwrap().block_ids[0].clone();
            state.mstore.must_get::<crate::backend::obj::Block>(&id).unwrap().meta
        };

        let (_, restored) = replay_tabs(&state, &ws_id, &replay_tabs_of(&record), "test").await;
        let message = meta_of(&restored)["agent:held_input"]["messages"][0].clone();
        assert_eq!((message["text"].as_str(), message["unconfirmed"].as_bool()), (Some("hi"), Some(true)));

        // As a layout file brings the same tabs.
        let mut tabs = replay_tabs_of(&record);
        tabs.iter_mut().for_each(|t| t.keep_held = false);
        let (_, opened) = replay_tabs(&state, &ws_id, &tabs, "test").await;
        assert!(!meta_of(&opened).contains_key("agent:held_input"));
    }

    #[tokio::test]
    async fn save_then_load_round_trips() {
        let state = test_state();
        let snap = json!({ "tabs": [{"name": "t", "blocks": [{"meta": {"view": "agent"}}]}] });
        save_last_session_snapshot(&state.mstore, snap.clone());
        assert_eq!(load_last_session_snapshot(&state.mstore), Some(snap));
    }

    #[tokio::test]
    async fn save_overwrites_prior_snapshot() {
        let state = test_state();
        save_last_session_snapshot(&state.mstore, json!({"tabs": [{"name": "old"}]}));
        save_last_session_snapshot(&state.mstore, json!({"tabs": [{"name": "new"}]}));
        let loaded = load_last_session_snapshot(&state.mstore).unwrap();
        assert_eq!(loaded["tabs"][0]["name"], "new");
    }

    #[tokio::test]
    async fn snapshot_workspace_captures_tab_and_block_meta() {
        let state = test_state();
        let (ws_id, _tab_id, _block_id) = seed_workspace_tab_block(
            &state,
            "w",
            "mytab",
            json!({ "view": "agent", "agent:name": "test-agent" }),
        )
        .await;

        let snap = snapshot_workspace(&state.mstore, &ws_id).expect("snapshot should be produced");
        let tabs = snap["tabs"].as_array().unwrap();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0]["name"], "mytab");
        let blocks = tabs[0]["blocks"].as_array().unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0]["meta"]["agent:name"], "test-agent");
    }

    #[tokio::test]
    async fn a_tabs_colour_is_in_the_snapshot_and_on_the_rebuilt_tab() {
        let state = test_state();
        let (ws_id, tab_id, _block_id) = seed_workspace_tab_block(&state, "w", "mytab", json!({ "view": "agent" })).await;
        let patch = json!({ "tab:color": "#3b82f6" });
        dispatch_apply(&state, Command::UpdateTabMeta { tab_id, meta_patch: patch }).await;

        let snap = snapshot_workspace(&state.mstore, &ws_id).expect("snapshot should be produced");
        assert_eq!(snap["tabs"][0]["color"], "#3b82f6");

        save_last_session_snapshot(&state.mstore, snap);
        let (new_ws_id, _events) = restore_last_session(&state).await.unwrap().expect("restore should recreate the tab");
        let workspace = state.mstore.get::<Workspace>(&new_ws_id).unwrap().unwrap();
        let tab = state.mstore.get::<Tab>(&workspace.tabids[0]).unwrap().unwrap();
        assert_eq!(tab.meta.get("tab:color").and_then(|v| v.as_str()), Some("#3b82f6"));
    }

    #[test]
    fn a_saved_colour_that_is_not_a_hex_colour_is_dropped() {
        let snap = json!({ "tabs": [
            { "name": "a", "color": "url(https://example.invalid/x)", "blocks": [] },
            { "name": "b", "color": "#fff", "blocks": [] },
        ] });
        let tabs = replay_tabs_of(&snap);
        assert_eq!(tabs[0].color, None);
        assert_eq!(tabs[1].color.as_deref(), Some("#fff"));
    }

    #[tokio::test]
    async fn snapshot_of_unknown_workspace_is_none() {
        let state = test_state();
        assert!(snapshot_workspace(&state.mstore, "no-such-workspace").is_none());
    }

    #[tokio::test]
    async fn restore_with_no_snapshot_returns_none() {
        let state = test_state();
        let result = restore_last_session(&state).await.unwrap();
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn round_trip_snapshot_then_restore_recreates_tabs_and_blocks() {
        let state = test_state();
        let ws_id = seed_workspace(&state, "w").await;
        let tab_id = seed_tab(&state, &ws_id, "mytab").await;
        let blk1 = seed_block(&state, &tab_id, json!({"view": "agent"})).await;
        let blk2 = seed_block(&state, &tab_id, json!({"view": "sysinfo"})).await;
        // Give the tab a real split layout referencing both blocks.
        let tree = agentmux_common::LayoutNode {
            id: "root".into(),
            flex_direction: agentmux_common::FlexDirection::Row,
            size: 10.0,
            children: vec![
                agentmux_common::LayoutNode {
                    id: "left".into(),
                    size: 5.0,
                    data: Some(agentmux_common::LayoutNodeData { block_id: blk1.clone(), ..Default::default() }),
                    ..Default::default()
                },
                agentmux_common::LayoutNode {
                    id: "right".into(),
                    size: 5.0,
                    data: Some(agentmux_common::LayoutNodeData { block_id: blk2.clone(), ..Default::default() }),
                    ..Default::default()
                },
            ],
            data: None,
            minimized: false,
            extra: Default::default(),
        };
        seed_layout_via_reducer(&state, &tab_id, tree, "left".into(), String::new())
            .await
            .unwrap();

        // Snapshot + save exactly like the close hook does.
        let snap = snapshot_workspace(&state.mstore, &ws_id).expect("snapshot should be produced");
        save_last_session_snapshot(&state.mstore, snap);

        // Restore into a brand-new workspace.
        let (new_ws_id, _events) = restore_last_session(&state)
            .await
            .unwrap()
            .expect("restore should recreate the tab");
        assert_ne!(new_ws_id, ws_id, "restore creates a NEW workspace, not the deleted one");

        let new_workspace = state.mstore.get::<Workspace>(&new_ws_id).unwrap().unwrap();
        assert_eq!(new_workspace.tabids.len(), 1);
        let new_tab = state.mstore.get::<Tab>(&new_workspace.tabids[0]).unwrap().unwrap();
        assert_eq!(new_tab.name, "mytab");
        assert_eq!(new_tab.blockids.len(), 2);

        let new_blk1 = state.mstore.get::<Block>(&new_tab.blockids[0]).unwrap().unwrap();
        assert_eq!(new_blk1.meta.get("view").and_then(|v| v.as_str()), Some("agent"));
        let new_blk2 = state.mstore.get::<Block>(&new_tab.blockids[1]).unwrap().unwrap();
        assert_eq!(new_blk2.meta.get("view").and_then(|v| v.as_str()), Some("sysinfo"));

        // Layout tree was restored with the NEW block ids, not the old ones
        // or leftover placeholders.
        let new_layout = state
            .mstore
            .get::<LayoutState>(&new_tab.layoutstate)
            .unwrap()
            .unwrap();
        let rootnode = new_layout.rootnode.expect("layout tree restored");
        let leaf_block_ids: Vec<String> = rootnode
            .children
            .iter()
            .filter_map(|c| c.data.as_ref().map(|d| d.block_id.clone()))
            .collect();
        assert_eq!(leaf_block_ids, vec![new_tab.blockids[0].clone(), new_tab.blockids[1].clone()]);
        assert!(!leaf_block_ids.iter().any(|id| id.starts_with("__snap_block_")));
    }

    // reagentx P2 on PR #2560: `LayoutState.magnifiednodeid` was never
    // captured/restored, so a tab closed with a pane magnified always
    // relaunched showing the full split tree instead of the magnified pane.
    #[tokio::test]
    async fn snapshot_and_restore_preserves_magnifiednodeid() {
        let state = test_state();
        let ws_id = seed_workspace(&state, "w").await;
        let tab_id = seed_tab(&state, &ws_id, "mytab").await;
        let blk1 = seed_block(&state, &tab_id, json!({"view": "agent"})).await;
        let blk2 = seed_block(&state, &tab_id, json!({"view": "sysinfo"})).await;
        let tree = agentmux_common::LayoutNode {
            id: "root".into(),
            flex_direction: agentmux_common::FlexDirection::Row,
            size: 10.0,
            children: vec![
                agentmux_common::LayoutNode {
                    id: "left".into(),
                    size: 5.0,
                    data: Some(agentmux_common::LayoutNodeData { block_id: blk1.clone(), ..Default::default() }),
                    ..Default::default()
                },
                agentmux_common::LayoutNode {
                    id: "right".into(),
                    size: 5.0,
                    data: Some(agentmux_common::LayoutNodeData { block_id: blk2.clone(), ..Default::default() }),
                    ..Default::default()
                },
            ],
            data: None,
            minimized: false,
            extra: Default::default(),
        };
        // "left" pane is magnified.
        seed_layout_via_reducer(&state, &tab_id, tree, "left".into(), "left".into())
            .await
            .unwrap();

        let snap = snapshot_workspace(&state.mstore, &ws_id).expect("snapshot should be produced");
        assert_eq!(snap["tabs"][0]["magnifiednodeid"], "left", "magnifiednodeid captured in snapshot");
        save_last_session_snapshot(&state.mstore, snap);

        let (new_ws_id, _events) = restore_last_session(&state).await.unwrap().unwrap();
        let new_workspace = state.mstore.get::<Workspace>(&new_ws_id).unwrap().unwrap();
        let new_tab = state.mstore.get::<Tab>(&new_workspace.tabids[0]).unwrap().unwrap();
        let new_layout = state.mstore.get::<LayoutState>(&new_tab.layoutstate).unwrap().unwrap();
        assert_eq!(
            new_layout.magnifiednodeid, "left",
            "magnifiednodeid restored — LayoutNode.id values aren't placeholder-remapped, \
             only block ids are, so this survives verbatim"
        );
    }

    // reagentx P2 on PR #2560: `Workspace.activetabid` was never
    // captured/restored, so a relaunch always focused the first tab
    // regardless of which was actually active at close.
    #[tokio::test]
    async fn snapshot_and_restore_preserves_active_tab_when_not_the_first() {
        let state = test_state();
        let ws_id = seed_workspace(&state, "w").await;

        // tab1 is created first (and would be the default active tab per
        // wcore/tab.rs's first-tab-wins rule) but tab2 is the one the user
        // actually left active.
        let tab1_id = seed_tab(&state, &ws_id, "tab-one").await;
        seed_block(&state, &tab1_id, json!({"view": "agent"})).await;

        let tab2_id = seed_tab(&state, &ws_id, "tab-two").await;
        seed_block(&state, &tab2_id, json!({"view": "sysinfo"})).await;

        dispatch_apply(
            &state,
            Command::SetActiveTab { workspace_id: ws_id.clone(), tab_id: tab2_id.clone() },
        )
        .await;
        let workspace_before = state.mstore.get::<Workspace>(&ws_id).unwrap().unwrap();
        assert_eq!(workspace_before.activetabid, tab2_id, "precondition: tab-two is active");

        let snap = snapshot_workspace(&state.mstore, &ws_id).expect("snapshot should be produced");
        assert_eq!(snap["active_tab_index"], 1, "active tab is the SECOND captured tab");
        save_last_session_snapshot(&state.mstore, snap);

        let (new_ws_id, _events) = restore_last_session(&state).await.unwrap().unwrap();
        let new_workspace = state.mstore.get::<Workspace>(&new_ws_id).unwrap().unwrap();
        assert_eq!(new_workspace.tabids.len(), 2);
        let new_tab2 = state.mstore.get::<Tab>(&new_workspace.tabids[1]).unwrap().unwrap();
        assert_eq!(new_tab2.name, "tab-two");
        assert_eq!(
            new_workspace.activetabid, new_tab2.oid,
            "the restored workspace's active tab is the NEW tab-two, not whichever \
             CreateTab's first-tab-wins default would otherwise leave active"
        );
    }

    /// A restored worker is still its leader's; a restored browser pane is
    /// no longer an agent's.
    #[tokio::test]
    async fn a_restored_worker_keeps_its_leaders_mark() {
        use crate::server::app_api::agent_spawn::COACHED_BY_META_KEY;
        use crate::server::browser_owner::OWNER_META_KEY;
        let state = test_state();
        let mark = json!({ "agent": "Lead", "id": "lead-def", "block_id": "lead-pane" });
        let meta = json!({ "view": "agent", COACHED_BY_META_KEY: mark, OWNER_META_KEY: "lead" });
        let (ws_id, _tab_id, _block_id) = seed_workspace_tab_block(&state, "w", "t", meta).await;
        let snap = snapshot_workspace(&state.mstore, &ws_id).unwrap();
        save_last_session_snapshot(&state.mstore, snap);

        let (new_ws_id, _) = restore_last_session(&state).await.unwrap().unwrap();
        let new_ws = state.mstore.get::<Workspace>(&new_ws_id).unwrap().unwrap();
        let new_tab = state.mstore.get::<Tab>(&new_ws.tabids[0]).unwrap().unwrap();
        let block = state.mstore.get::<Block>(&new_tab.blockids[0]).unwrap().unwrap();
        assert_eq!(block.meta.get(COACHED_BY_META_KEY), Some(&mark));
        assert!(block.meta.get(OWNER_META_KEY).is_none());
    }

    #[tokio::test]
    async fn restore_is_idempotent_source_snapshot_survives() {
        // A second restore attempt (e.g. the app crashed mid-restore and
        // relaunched again) must still find and replay the same snapshot —
        // restoring does not consume/clear it.
        let state = test_state();
        let (ws_id, _tab_id, _block_id) =
            seed_workspace_tab_block(&state, "w", "t", json!({"view": "agent"})).await;
        let snap = snapshot_workspace(&state.mstore, &ws_id).unwrap();
        save_last_session_snapshot(&state.mstore, snap);

        let (first_ws, _) = restore_last_session(&state).await.unwrap().unwrap();
        let (second_ws, _) = restore_last_session(&state).await.unwrap().unwrap();
        assert_ne!(first_ws, second_ws, "each restore call creates its own fresh workspace");
        assert!(state.mstore.get::<Workspace>(&first_ws).unwrap().is_some());
        assert!(state.mstore.get::<Workspace>(&second_ws).unwrap().is_some());
    }


    // --- Phase 0: OS-shutdown snapshot flush ---------------------------------
    // SPEC_CONTINUOUS_SESSION_PERSISTENCE_2026_09_08.md

    fn shutdown_call() -> WebCallType {
        WebCallType {
            service: "window".to_string(),
            method: "SaveSessionSnapshot".to_string(),
            args: vec![],
            uicontext: None,
        }
    }

    /// The workspace the shutdown flush will actually capture: the one behind
    /// the client's FIRST window. `test_state()` bootstraps a client, window,
    /// workspace and a default tab via `ensure_initial_data`, so this is the
    /// bootstrapped session rather than anything the test invents — which is
    /// the point, since it mirrors what a real running instance looks like.
    fn bootstrapped_workspace(state: &AppState) -> String {
        current_workspace_id(&state.mstore).expect("test_state seeds a live session")
    }

    /// The whole point of Phase 0: an OS shutdown captures the session even
    /// though `CloseWindow` never runs. Before this, a restart left
    /// `session:last_topology` absent and the workspace was lost — confirmed
    /// against a real incident (§1.1 of the spec), where the killed instance's
    /// DB had the key missing, `windowids` still populated, and 22 orphaned
    /// blocks.
    ///
    /// Asserts against the bootstrapped session rather than a test-built one:
    /// `ensure_initial_data` seeds the store directly, so the reducer has no
    /// knowledge of that workspace and reducer-routed `CreateTab` cannot add
    /// to it. That divergence is a property of the test harness, not of the
    /// shutdown path — and the bootstrapped session is a faithful stand-in for
    /// what a real instance has open.
    #[tokio::test]
    async fn shutdown_flush_writes_a_snapshot_without_a_close() {
        let state = test_state();
        let ws_id = bootstrapped_workspace(&state);
        let ws = state.mstore.get::<Workspace>(&ws_id).unwrap().unwrap();
        // Count BOTH lists: a workspace the reducer has not touched yet
        // (straight out of `ensure_initial_data`) still has its tab in the
        // legacy `pinnedtabids` until a `TabsReorderedBulk` drains it — which
        // is exactly why `snapshot_workspace` reads both (see its loop).
        let open_tabs = ws.pinnedtabids.len() + ws.tabids.len();
        assert!(open_tabs > 0, "precondition: the session has a tab open");
        assert!(
            load_last_session_snapshot(&state.mstore).is_none(),
            "precondition: nothing saved before the flush"
        );

        handle_save_session_snapshot(&state, &shutdown_call()).await;

        let snap = load_last_session_snapshot(&state.mstore)
            .expect("shutdown flush must persist a snapshot with no CloseWindow");
        let tabs = snap["tabs"].as_array().expect("snapshot carries a tabs array");
        assert_eq!(
            tabs.len(),
            open_tabs,
            "every open tab must be captured, not just the active one"
        );
    }

    /// Phase 0 must NOT tear down. The OS is about to reclaim everything, and
    /// `delete_workspace`'s per-shell grace does not fit the shutdown budget —
    /// running it would risk being killed mid-cascade for no benefit.
    #[tokio::test]
    async fn shutdown_flush_leaves_the_workspace_intact() {
        let state = test_state();
        let ws_id = bootstrapped_workspace(&state);
        let before = state.mstore.get::<Workspace>(&ws_id).unwrap().unwrap();

        handle_save_session_snapshot(&state, &shutdown_call()).await;

        let after = state
            .mstore
            .get::<Workspace>(&ws_id)
            .unwrap()
            .expect("shutdown flush must not delete the workspace");
        assert_eq!(
            (before.pinnedtabids, before.tabids),
            (after.pinnedtabids, after.tabids),
            "tabs must survive the flush untouched"
        );
    }

    /// Repeated flushes are safe. The cef-side hook dedupes process-wide, but
    /// both `WM_QUERYENDSESSION` and `WM_ENDSESSION` can fire, and a
    /// cancelled-then-real shutdown produces two rounds — so the server side
    /// must tolerate it rather than rely on the caller being careful.
    #[tokio::test]
    async fn shutdown_flush_is_idempotent() {
        let state = test_state();
        let _ = bootstrapped_workspace(&state);

        handle_save_session_snapshot(&state, &shutdown_call()).await;
        let first = load_last_session_snapshot(&state.mstore).unwrap();
        handle_save_session_snapshot(&state, &shutdown_call()).await;
        let second = load_last_session_snapshot(&state.mstore).unwrap();

        assert_eq!(first, second, "a second flush must not corrupt the snapshot");
    }

    /// Defensive path: the client's window points at a workspace that is gone.
    /// "Survives" means the handler returns promptly with no panic and no
    /// partial/corrupt write. Final reasoning, after two rounds of revision
    /// on #3106 (see git history if the "why" ever seems arbitrary):
    ///
    /// A single window whose workspace is dead is now caught by
    /// `current_workspace_id` itself (`shutdown_flush_skips_a_window_whose_
    /// workspace_is_gone`'s fix) — it's no longer "found a workspace id that
    /// then failed to snapshot," it's "found no live workspace among any
    /// window," the exact same bucket as
    /// `shutdown_flush_with_no_window_at_all_is_not_an_error`. Retrying a
    /// genuinely-deleted workspace can't produce a different outcome, so
    /// treating this as ordinary (not a failure worth the retry logic
    /// acting on) is correct, not a gap: the two tests are no longer "two
    /// sides of a fork," they're two different inputs that correctly
    /// converge on the same output.
    #[tokio::test]
    async fn shutdown_flush_survives_a_missing_workspace() {
        let state = test_state();
        let ws_id = bootstrapped_workspace(&state);
        state.mstore.delete::<Workspace>(&ws_id).unwrap();

        let ret = handle_save_session_snapshot(&state, &shutdown_call()).await;

        assert!(
            ret.error.is_none(),
            "no live workspace among any window is ordinary, not a failure"
        );
        assert!(
            load_last_session_snapshot(&state.mstore).is_none(),
            "nothing capturable means nothing written — not a partial snapshot"
        );
    }

    /// The failure path `handle_save_session_snapshot` actually exists to
    /// report (reagentx P1): `current_workspace_id` finds a genuinely live
    /// window+workspace, but `snapshot_workspace` still can't build anything
    /// from it — every tab it walked was skipped (here: a tab that lists
    /// blocks which can't be read, so it isn't an empty window either). Unlike the two
    /// tests above, this is NOT "nothing exists" — a real workspace is
    /// sitting right there — so this is exactly the "something existed but
    /// couldn't be captured" case the retry logic is meant to act on, and it
    /// must report failure.
    #[tokio::test]
    async fn shutdown_flush_reports_failure_when_the_workspace_has_no_capturable_tabs() {
        let state = test_state();
        let ws_id = bootstrapped_workspace(&state);
        let workspace = state.mstore.get::<Workspace>(&ws_id).unwrap().unwrap();
        for tab_id in workspace.pinnedtabids.iter().chain(workspace.tabids.iter()) {
            let tab = state.mstore.get::<Tab>(tab_id).unwrap().unwrap();
            for block_id in &tab.blockids {
                let _ = state.mstore.delete::<Block>(block_id);
            }
        }

        let ret = handle_save_session_snapshot(&state, &shutdown_call()).await;

        assert!(
            ret.error.is_some(),
            "a live workspace with nothing capturable in it must report failure, not silent success"
        );
        assert!(
            load_last_session_snapshot(&state.mstore).is_none(),
            "nothing capturable means nothing written — not a partial snapshot"
        );
    }

    /// A shutdown arriving before the first window exists at all (no
    /// client, or a client with no live window) is ordinary, not a failure —
    /// reporting error here would just be noise on every fresh launch that
    /// happens to shut down early. Same outcome and same reasoning as
    /// `shutdown_flush_survives_a_missing_workspace` now that
    /// `current_workspace_id` filters dead-workspace windows itself — kept
    /// as its own test anyway so a future change to either input shape is
    /// still checked independently.
    #[tokio::test]
    async fn shutdown_flush_with_no_window_at_all_is_not_an_error() {
        let state = test_state();
        let _ = bootstrapped_workspace(&state);
        let window_id = state
            .mstore
            .get_all::<Client>()
            .unwrap()
            .into_iter()
            .next()
            .unwrap()
            .windowids
            .first()
            .cloned()
            .expect("test_state seeds exactly one window");
        state
            .mstore
            .delete::<crate::backend::obj::Window>(&window_id)
            .unwrap();

        let ret = handle_save_session_snapshot(&state, &shutdown_call()).await;

        assert!(
            ret.error.is_none(),
            "no window to resolve a workspace from is ordinary, not a failure"
        );
        assert!(
            load_last_session_snapshot(&state.mstore).is_none(),
            "nothing was captured, so nothing should be written"
        );
    }

    /// reagentx/Codex P2 on #3106: `current_workspace_id` used to check only
    /// `windowids[0]` and give up entirely if that one row was stale, even
    /// with a perfectly good workspace behind a later entry. The repo's own
    /// restart/reprojection paths already tolerate a polluted `windowids`
    /// list, so this is real reachable state, not a hypothetical.
    #[tokio::test]
    async fn shutdown_flush_skips_a_stale_leading_window_id() {
        let state = test_state();
        let ws_id = bootstrapped_workspace(&state);

        // Prepend a window id with no backing Window row — the exact
        // "stale leading entry" shape the finding describes.
        let mut client = state
            .mstore
            .get_all::<Client>()
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        client
            .windowids
            .insert(0, "stale-window-id-no-row".to_string());
        state.mstore.update(&mut client).unwrap();

        let ret = handle_save_session_snapshot(&state, &shutdown_call()).await;

        assert!(
            ret.error.is_none(),
            "a stale leading window id must not fail the whole flush"
        );
        let snapshot = load_last_session_snapshot(&state.mstore)
            .expect("the live workspace behind the second window id must still be captured");
        let expected = snapshot_workspace(&state.mstore, &ws_id)
            .expect("the real workspace is independently snapshot-able");
        // The record holds every window; at its top level, the main one's.
        assert_eq!(
            super::super::session_windows::windows_of(&snapshot).len(),
            1,
            "only the live window is saved"
        );
        let mut top = snapshot;
        top.as_object_mut().unwrap().remove("windows");
        // It names the workspace, which the close keeps for the restore.
        assert_eq!(top.as_object_mut().unwrap().remove("workspaceid"), Some(json!(ws_id)));
        assert_eq!(
            top, expected,
            "must resolve to and capture the real workspace, not silently skip it"
        );
    }

    /// Codex's follow-up P2 on the fix above: a stale *entry* isn't only "no
    /// `Window` row at all" — a `Window` row can exist and be perfectly
    /// readable while its `workspaceid` points at a `Workspace` that's gone
    /// (exactly the single-window shape
    /// `shutdown_flush_survives_a_missing_workspace` exercises). The first
    /// pass at walking `windowids` only checked that the `Window` row
    /// existed, so it would accept that dead workspace id as the answer and
    /// stop, even with a live workspace behind a later window.
    #[tokio::test]
    async fn shutdown_flush_skips_a_window_whose_workspace_is_gone() {
        let state = test_state();
        let live_ws_id = bootstrapped_workspace(&state);

        let mut client = state
            .mstore
            .get_all::<Client>()
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let live_window_id = client
            .windowids
            .first()
            .cloned()
            .expect("test_state seeds exactly one window");

        // A second Window row, readable and legitimate, pointing at a
        // workspace id that was never created — indistinguishable from one
        // that existed and was later deleted, which is the real-world shape
        // this guards against.
        let mut dead_window = crate::backend::obj::Window {
            oid: "dead-window-with-deleted-workspace".to_string(),
            workspaceid: "workspace-that-was-deleted".to_string(),
            ..Default::default()
        };
        state.mstore.insert(&mut dead_window).unwrap();

        // Leading: the resolver must not stop here.
        client.windowids.insert(0, dead_window.oid.clone());
        state.mstore.update(&mut client).unwrap();

        let ret = handle_save_session_snapshot(&state, &shutdown_call()).await;

        assert!(
            ret.error.is_none(),
            "a dead-workspace window must not fail the whole flush when a live one follows"
        );
        let snapshot = load_last_session_snapshot(&state.mstore)
            .expect("the live workspace behind the second window must still be captured");
        let expected = snapshot_workspace(&state.mstore, &live_ws_id)
            .expect("the real workspace is independently snapshot-able");
        // The record holds every window; at its top level, the main one's.
        assert_eq!(
            super::super::session_windows::windows_of(&snapshot).len(),
            1,
            "only the live window is saved"
        );
        let mut top = snapshot;
        top.as_object_mut().unwrap().remove("windows");
        // It names the workspace, which the close keeps for the restore.
        assert_eq!(top.as_object_mut().unwrap().remove("workspaceid"), Some(json!(live_ws_id)));
        assert_eq!(
            top, expected,
            "must resolve to and capture the live workspace, not the dead one it's paired with"
        );
        // Sanity: prove the two windows really do disagree, so a bug that
        // silently ignored windowids order couldn't pass by accident.
        assert_ne!(live_window_id, dead_window.oid);
    }

    #[test]
    fn a_missing_visible_tab_gives_way_to_its_right_hand_neighbour() {
        let missing = placeholder(2);
        let mut pane = LayoutNode {
            id: "p".into(),
            data: Some(agentmux_common::LayoutNodeData {
                block_id: missing.clone(),
                active_block_id: missing.clone(),
                block_stack: vec![placeholder(0), "b".into(), missing, "d".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(drop_unrestored(&mut pane));
        let data = pane.data.unwrap();
        assert_eq!((data.block_id.as_str(), data.active_block_id.as_str()), ("d", "d"));
    }

    /// A pane that can't be recreated (a browser profile that is gone) leaves the layout: the panes saved after it
    /// keep their own places, and a magnify that named it is dropped.
    #[tokio::test]
    async fn a_pane_that_cannot_come_back_does_not_shift_the_panes_after_it() {
        let state = test_state();
        let ws_id = seed_workspace(&state, "w").await;
        let leaf = |id: &str, at: usize| LayoutNode {
            id: id.into(),
            size: 10.0,
            data: Some(agentmux_common::LayoutNodeData { block_id: placeholder(at), ..Default::default() }),
            ..Default::default()
        };
        let tab = ReplayTab {
            name: "t".into(),
            color: None,
            keep_held: false,
            blocks: vec![
                json!({"view": "term"}),
                json!({"view": "browser", "browser:identity": "profile:no-such-profile"}),
                json!({"view": "sysinfo"}),
            ],
            rootnode: Some(LayoutNode {
                id: "root".into(),
                flex_direction: agentmux_common::FlexDirection::Row,
                size: 10.0,
                children: vec![leaf("a", 0), leaf("b", 1), leaf("c", 2)],
                ..Default::default()
            }),
            focused: "c".into(),
            magnified: "b".into(),
        };

        let (_events, replayed) = replay_tabs(&state, &ws_id, &[tab], "test").await;

        let came_back = replayed[0].as_ref().expect("the tab comes back");
        assert_eq!(came_back.block_ids.len(), 2, "precondition: one pane was left out");
        let tab = state.mstore.get::<Tab>(&came_back.tab_id).unwrap().unwrap();
        let layout = state.mstore.get::<LayoutState>(&tab.layoutstate).unwrap().unwrap();
        let root = layout.rootnode.expect("the layout is written");
        let leaves: Vec<(String, String)> = root
            .children
            .iter()
            .map(|c| (c.id.clone(), c.data.as_ref().map(|d| d.block_id.clone()).unwrap_or_default()))
            .collect();
        let expected = vec![("a".to_string(), came_back.block_ids[0].clone()), ("c".to_string(), came_back.block_ids[1].clone())];
        assert_eq!(leaves, expected, "the third pane holds the third pane's new block");
        assert_eq!((layout.focusednodeid.as_str(), layout.magnifiednodeid.as_str()), ("c", ""));
    }
}
