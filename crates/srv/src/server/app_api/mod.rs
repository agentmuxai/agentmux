// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! MuxAPI — high-level commands for programmatic control of AgentMux.
//!
//! These commands orchestrate multiple low-level operations (CreateBlock, SetMeta,
//! ControllerResync) behind stable, intent-based interfaces. Callers express what
//! they want ("open an agent pane with AgentX"), not how to do it.

use std::sync::Arc;

use base64::Engine;
use serde_json::json;

use crate::backend::blockcontroller;
use crate::backend::obj::{self, Block, Tab, Workspace, MetaMapType};
use crate::backend::providers;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::*;
use crate::backend::session_archive;
use crate::backend::storage::store::{Store, AgentContent, AgentDefinition, AgentInstance};
use crate::backend::storage::identities::IdentityAccount;
use crate::backend::storage::bundles::Bundle;

use super::AppState;

pub(crate) mod agent_attach;
mod editor_pick;
#[cfg(test)]
mod agent_config_parity_tests;
pub(crate) mod agent_lifecycle;
pub(crate) mod agent_mute_quiet;
pub(crate) mod agent_supervisor;
pub(crate) mod agent_watch;
pub(crate) mod agents_selection;
#[cfg(test)]
mod agent_attach_tests;
#[cfg(test)]
mod agent_one_pane_tests;
pub(crate) mod agent_block;
pub(crate) mod agent_reconcile;
pub(crate) mod agent_config_render;
pub(crate) mod agent_open;
mod agent_open_steps;
#[cfg(test)]
#[path = "tests/agent_open_steps_tests.rs"]
mod agent_open_steps_tests;
#[cfg(test)]
#[path = "tests/agent_open_shared_folder_tests.rs"]
mod agent_open_shared_folder_tests;
pub(crate) mod agent_open_many;
pub(crate) mod agent_open_remote;
/// Re-exported for `server/mod.rs`'s `POST /api/v1/agent/open` handler (the
/// `OpenAgent` MCP tool's backing route) — the HTTP surface must share the
/// RPC path's exact implementation, including its AGENT_OPEN_LOCKS TOCTOU
/// serialization. See REPORT_AGENT_OPEN_API_GAP_2026_09_06.md.
pub(crate) use agent_open::open_agent_impl;
/// The `Agents` `spawn` action's route (SPEC_AGENT_WORKERS_2026_10_15.md).
pub(crate) mod agent_migrate_ids;
pub(crate) mod agent_rotate_token;
pub(crate) mod agent_seats;
pub(crate) mod agent_export;
pub(crate) mod agent_retire;
pub(crate) mod agent_handover;
pub(crate) mod agent_move;
mod agent_move_archive;
pub(crate) mod agent_rename;
pub(crate) mod agent_definition;
pub(crate) mod agent_model;
mod agent_harness_pick;
mod agent_muse_pick;
mod agent_model_choice;
mod agent_runtime_pick;
pub(crate) mod agent_spend;
pub(crate) mod agent_routes;
pub(crate) mod agent_history_reclaim;
pub(crate) mod workspace_stop;
pub(crate) mod agent_spawn;
// pub(crate): `server/mod.rs`'s `/agentmux/agent/stop` handler (the
// cross-channel bulk-stop forward target,
// SPEC_FLEET_BULK_STOP_CROSS_CHANNEL_2026_08_22.md) calls
// `stop_one_agent_block` directly — same function `fleet_bulk_stop_impl`
// already uses for a LOCAL target, reused rather than duplicated for a
// forwarded one.
pub(crate) mod agent_context;
pub(crate) mod agent_env;
pub(crate) mod agent_io;
pub(crate) mod agent_define;
pub(crate) mod container_caches;
pub(crate) mod container_limits;
pub(crate) mod container_update;
/// Re-exported so the human-facing creation/edit RPC handlers
/// (`server::agent_handlers::template`/`core`) can reuse the same
/// vendor-base-url validation `agent.define` already uses, instead of
/// duplicating it.
pub(crate) use agent_define::{check_provider_unchanged, check_volumes, validate_vendor_base_url};
// pub(crate): `server/mod.rs`'s `POST /api/v1/agent/pane/close` handler (the
// `ClosePane` MCP tool's backing route) calls `pane::handle_close_pane`
// directly, same as `fleet`'s exposure just below.
pub(crate) mod pane;
pub(crate) mod floater_place;
pub(crate) mod agent_tab_default;
pub(crate) mod agent_own_tab;
#[cfg(test)]
#[path = "tests/agent_tab_default_tests.rs"]
mod agent_tab_default_tests;
mod pane_open_tab;
mod open_updates;
mod pane_open_steps;
#[cfg(test)]
#[path = "tests/pane_open_steps_tests.rs"]
mod pane_open_steps_tests;
#[cfg(test)]
#[path = "tests/pane_meta_tests.rs"]
mod pane_meta_tests;
mod pane_singleton;
// pub(crate): `server/mod.rs`'s `POST /api/v1/agent/dev_server/register`
// handler (the `RegisterDevServer` MCP tool's backing route) calls
// `dev_server::handle_register_dev_server` directly, same pattern as
// `pane`'s `handle_close_pane` just above.
pub(crate) mod dev_server;
// pub(crate): `agentmux-mcp doctor`'s routes, in `routes.rs`.
pub(crate) mod mcp_health;
// pub(crate): the viewer feed reads transcripts through `read_range`.
pub(crate) mod blockfile;
mod open_tail;
pub(crate) mod session;
mod identity;
#[cfg(test)]
pub(crate) use identity::{identity_account_upsert, link_account, IdentityAccountUpsertReq};
pub(crate) mod bundle;
mod memory;
pub(crate) mod dream_exec;
pub(crate) mod dream_offers;
pub(crate) mod dream_metrics;
pub(crate) mod dream_groups_view;
pub(crate) mod dream_pollination;
pub(crate) mod dream_target;
pub(crate) mod dream_undo;
pub(crate) mod dream_history;
pub(crate) mod dream_global_run;
pub(crate) mod dream_lessons;
pub(crate) mod dream_all;
pub(crate) mod dream_routing;
pub(crate) mod dream_run;
mod dream_harness_call;
pub(crate) mod dream_route_test;
pub(crate) mod dream_run_record;
pub(crate) mod dream_scope;
pub(crate) mod dream_trust_wire;
pub(crate) mod dream_walk;
pub(crate) mod dream_triggers;
pub(crate) mod person_activity;
mod global_memory;
// MuxAPI bodies live with the submodule that registers them; these
// re-exports keep every `app_api::…` path unchanged.
pub use pane::{open_pane};
mod pane_tabs;
pub(crate) use pane_tabs::{activate_tab, move_tab, move_tabs, remove_tab};
pub use agent_define::{allocate_agent_workdir};
pub(crate) use agent_define::{agent_define_core};
pub(crate) use identity::{identity_self_accounts_impl, identity_account_validate_stored_impl};
pub(crate) use bundle::{bundle_list_impl, bundle_get_impl, bundle_self_get_impl};
pub(crate) use bundle::SelfOwner;
pub(crate) use global_memory::GlobalMemoryWriteProvenance;
pub(crate) use memory::MemoryWriteProvenance;
pub(crate) use memory::{
    memory_diff_impl, memory_history_impl, memory_history_search_impl, memory_list_filtered_impl, memory_list_impl,
    memory_read_impl, memory_revert_impl, memory_write_impl, MemoryListFilter,
};
pub(crate) use global_memory::{append_to_global_order, deleted_since, name_taken, removed_global_entries, global_memory_write_impl, global_memory_write_inner, global_memory_write_with_reach_impl, global_memory_reach_impl, global_memory_reaches, GlobalListFilter, global_memory_list_impl, global_memory_read_impl, global_memory_remove_impl, global_memory_history_impl, global_memory_diff_impl, bundle_version_diff, global_memory_revert_impl};
mod skill;
mod mcp;
mod mcp_actor;
mod bookmarks;
mod browser_profiles;
mod browser_grants;
// pub(crate): `routes.rs`'s `GET /api/v1/agent/pins` handler (the `Agents pins` action) calls its `handle_pins_list`,
// which reuses the `pins.list` RPC's own list.
pub(crate) mod pins;
mod contacts;
pub(crate) mod workspace_import;
pub(crate) use browser_profiles::ensure_agent_profile as browser_ensure_agent_profile;
pub(crate) use browser_profiles::list as browser_profiles_list;
mod layout;
mod other_build_layouts;
mod browser_start_page;
mod voice;
pub(crate) mod fleet;
pub(crate) mod stop_rule;
mod fleet_check_limits;
mod fleet_forward;
mod fleet_pacing;
mod fleet_result;
mod supervisor;
mod attachments;
pub(crate) mod connections;
pub(crate) mod aws_credentials;
pub(crate) mod aws_grants;
pub(crate) mod github_token;
pub(crate) mod pr_merge;
pub(crate) mod workflow_grant;
pub(crate) mod push_scan;
pub(crate) mod app_update;
mod host_facts;
pub(crate) mod desktop;
pub(crate) mod desktop_group;
pub(crate) mod lan_computers;
pub(crate) mod viewer;
pub(crate) mod away;
pub(crate) mod away_connector;
pub(crate) mod away_session;
mod input_history;
mod presence;
pub(crate) mod client_terms;
pub(crate) mod folder_overlap;
pub(crate) mod folder_overlap_ask;
pub(crate) mod pin_ask;
pub(crate) mod pin_checks;
pub(crate) mod pin_review;
pub(crate) mod service_ask;
pub(crate) mod service_notice;
pub(crate) mod message_receipt;
pub(crate) mod agent_quit;
pub(crate) mod remote_pane_view;
pub(crate) mod remote_panes;
pub(crate) mod tower_pane;
mod gpu_panel;
pub(crate) mod record_read;
mod blockstats;
mod history_agents;
pub(in crate::server) mod audit_query;
mod history_usage;
mod sent_files;
mod shells;
pub(crate) mod kanban;
mod kanban_audit;
mod kanban_decide;
mod kanban_tokens;
mod kanban_rollup;
pub(crate) mod kanban_counts;
pub(crate) mod factory_actions;
pub(crate) mod factory_edit;
pub(crate) mod factory_gates;
pub(crate) mod factory_line;
pub(crate) mod factory_setup;
pub(crate) mod factory_operate;
pub(crate) mod factory_waiting;
pub(crate) mod factory_starts;
pub(crate) mod factory_staff;
mod jobs;
mod jobs_edit;
pub(in crate::server) mod jobs_widget;
pub(crate) mod runs;
pub(crate) mod connectivity;
pub(crate) mod layout_intent;

/// Register all MuxAPI handlers on the RPC engine.
pub fn register_app_api_handlers(engine: &Arc<WshRpcEngine>, state: &AppState) {
    agent_open::register(engine, state);
    agent_io::register(engine, state);
    agent_define::register(engine, state);
    pane::register(engine, state);
    blockfile::register(engine, state);
    open_tail::register(engine, state);
    session::register(engine, state);
    identity::register(engine, state);
    bundle::register(engine, state);
    memory::register(engine, state);
    skill::register(engine, state);
    mcp::register(engine, state);
    bookmarks::register(engine, state);
    browser_profiles::register(engine, state);
    crate::server::browser_signin_offer::register(engine, state);
    crate::server::browser_signin_fill::register(engine, state);
    crate::server::browser_signin_list::register(engine, state);
    crate::server::browser_signup::register(engine, state);
    crate::server::browser_signin::register(engine);
    pins::register(engine, state);
    contacts::register(engine, state);
    workspace_import::register(engine, state);
    browser_grants::register(engine, state);
    layout::register(engine, state);
    other_build_layouts::register(engine, state);
    layout_intent::register(engine, state);
    browser_start_page::register(engine, state);
    voice::register(engine, state);
    fleet::register(engine, state);
    supervisor::register(engine, state);
    attachments::register(engine, state);
    lan_computers::register(engine, state);
    sent_files::register(engine, state);
    connections::register(engine, state);
    crate::server::tmux_mirrors::register(engine, state);
    viewer::register(engine, state);
    away::register(engine, state);
    input_history::register(engine, state);
    app_update::register(engine, state);
    desktop::register(engine, state);
    presence::register(engine, state);
    client_terms::register(engine, state);
    folder_overlap::register(engine, state);
    agent_quit::register(engine, state);
    tower_pane::register(engine, state);
    remote_panes::register(engine, state);
    gpu_panel::register(engine, state);
    blockstats::register(engine, state);
    history_agents::register(engine, state);
    audit_query::register(engine, state);
    history_usage::register(engine, state);
    shells::register(engine, state);
    kanban::register(engine, state);
    factory_setup::register(engine, state);
    factory_line::register(engine, state);
    host_facts::register(engine, state);
    jobs::register(engine, state);
    jobs_edit::register(engine, state);
    runs::register(engine, state);
    crate::server::account_episodes::register(engine, state);
    crate::server::jekt_held_summary::register(engine, state);
    crate::server::jekt_install_card::register(engine, state);
    crate::server::prep::register(engine, state);
    agent_model::register(engine, state);
    agent_model_choice::register(engine, state);
    agent_spend::register(engine, state);
    connectivity::register(engine);
}

#[cfg(test)]
#[path = "tests/global_memory_impl_tests.rs"]
mod global_memory_impl_tests;
#[cfg(test)]
#[path = "tests/global_memory_version_impl_tests.rs"]
mod global_memory_version_impl_tests;
#[cfg(test)]
#[path = "tests/memory_version_impl_tests.rs"]
mod memory_version_impl_tests;
#[cfg(test)]
#[path = "tests/memory_error_kind_tests.rs"]
mod memory_error_kind_tests;
#[cfg(test)]
#[path = "tests/global_memory_error_kind_tests.rs"]
mod global_memory_error_kind_tests;
#[cfg(test)]
#[path = "tests/global_memory_stamp_tests.rs"]
mod global_memory_stamp_tests;
#[cfg(test)]
#[path = "tests/owner_error_kind_tests.rs"]
mod owner_error_kind_tests;
#[cfg(test)]
#[path = "tests/accounts_error_kind_tests.rs"]
mod accounts_error_kind_tests;

// ---------------------------------------------------------------------------
// Shared helpers used by submodules (via `use super::*`)
// ---------------------------------------------------------------------------
/// If the agent's GLOBAL transcript zone (`agent:<defId>:current`) has
/// `output`, return `(global_store, agent_zone)` — preferred even when this
/// channel's local `output` is non-empty. Returns `None` when the block isn't
/// agent-anchored or is archived, there's no global store, or the global zone
/// is empty — callers then read the per-channel store keyed by `block_id`.
///
/// Only the agent `output` stream is globalized; every other file stays local.
pub(super) fn global_output_source(
    _per_channel: &Arc<crate::backend::storage::filestore::FileStore>,
    global: &Option<Arc<crate::backend::storage::filestore::FileStore>>,
    mstore: &Arc<crate::backend::storage::store::Store>,
    block_id: &str,
    filename: &str,
) -> Option<(Arc<crate::backend::storage::filestore::FileStore>, String)> {
    if filename != crate::backend::agent_session::OUTPUT_FILE {
        return None;
    }
    let gfs = global.as_ref()?;
    let block = mstore.get::<Block>(block_id).ok().flatten()?;
    let archived = block
        .meta
        .get(crate::backend::session_archive::META_SESSION_ARCHIVED_AT)
        .and_then(|v| v.as_i64())
        .map(|v| v > 0)
        .unwrap_or(false);
    if archived {
        return None;
    }
    let zone = crate::backend::agent_session::agent_zone_for_block_meta(&block.meta)?;
    // A zone found corrupt is not read again in this process: the per-channel
    // copy answers (`damage`).
    if crate::backend::transcript::damage::is_damaged(&zone) {
        return None;
    }
    match gfs.stat(&zone, filename) {
        Ok(Some(ref wf)) if wf.size > 0 => Some((gfs.clone(), zone)),
        Err(e) => {
            crate::backend::transcript::damage::note_corrupt(&zone, "tail read", &e);
            None
        }
        _ => None,
    }
}

/// Whether the shared-store zone of the agent `block_id` belongs to was found corrupt in this
/// process. The block's history reads then come from its own copy, which holds only what this
/// block wrote, so the pane tells the user earlier history may be missing.
pub(super) fn history_damaged(mstore: &Arc<crate::backend::storage::store::Store>, block_id: &str) -> bool {
    let Some(block) = mstore.get::<Block>(block_id).ok().flatten() else { return false };
    let archived = block
        .meta
        .get(crate::backend::session_archive::META_SESSION_ARCHIVED_AT)
        .and_then(|v| v.as_i64())
        .is_some_and(|v| v > 0);
    !archived
        && crate::backend::agent_session::agent_zone_for_block_meta(&block.meta)
            .is_some_and(|zone| crate::backend::transcript::damage::is_damaged(&zone))
}

/// Exact non-blank line count of the `output` file in `zone`, computed via the
/// same streaming index builder `read_range` uses (so the two endpoints always
/// agree). Returns `Some(0)` for an empty file, `None` on read failure.
///
/// Reuses `output.idx` when its `covered_size` header already matches the
/// current `output` size — same freshness check
/// `register_blockfile_read_range` (`blockfile.rs`) already does — instead of
/// unconditionally rescanning the entire history on every call. Without this,
/// every pane open for an agent with any global-zone history pays a full
/// O(history size) rescan even when nothing has changed since the index was
/// last built.
pub(super) fn global_zone_line_count(
    gfs: &Arc<crate::backend::storage::filestore::FileStore>,
    zone: &str,
) -> Option<u64> {
    use crate::backend::blockcontroller::shell::{extend_output_idx, output_index};

    // `output` and its index from one database snapshot: sizes, header and
    // generation label of the same moment, whatever another srv instance is
    // writing to this shared zone (Codex on #3634).
    let view = output_index(gfs, zone)?;
    if view.output_size == 0 {
        return Some(0);
    }
    if let Some(lines) = view.fresh_lines {
        return Some(lines);
    }

    // Stale or missing. `extend_output_idx` scans only the appended bytes when
    // it can anchor on the existing index, and falls back to a full rebuild
    // when it can't (missing, unreadable, no entries, another generation's, or
    // `output` shrank).
    //
    // The count must stay EXACT. Returning a stale one instead was tried and
    // is wrong: this feeds `useHistoryPagination`'s tail window
    // (`offset = total - PAGE_SIZE`), so an undercount silently drops the most
    // recent history on reopen — codex P1 on PR #2838. Only the COST of
    // keeping it exact was ever negotiable, which is what the incremental scan
    // buys: `output` grows continuously for a live agent, so "stale" is the
    // steady state, and a 30-second line-count poll was driving a full
    // O(file-size) rescan every time — 37 rebuilds in 19 minutes on a 759 MB
    // transcript, mean 3168 ms, ~10% permanent duty cycle. See
    // docs/reports/REPORT_AGENT_PANE_LOAD_RENDER_ARCHITECTURE_2026_08_27.md §5.
    extend_output_idx(gfs, zone)
}

/// Resolve a tab ID: use the provided one, or fall back to the first workspace's active tab.
pub(super) fn resolve_tab_id(mstore: &Store, explicit: Option<&str>) -> Result<String, String> {
    if let Some(tid) = explicit {
        return Ok(tid.to_string());
    }

    // Fall back to first workspace's active tab
    let workspaces: Vec<Workspace> = mstore.get_all::<Workspace>()
        .map_err(|e| format!("agent.open: list workspaces: {e}"))?;

    for ws in &workspaces {
        if !ws.activetabid.is_empty() {
            return Ok(ws.activetabid.clone());
        }
        if let Some(first_tab) = ws.tabids.first() {
            return Ok(first_tab.clone());
        }
    }

    Err("no tabs found in any workspace".to_string())
}

/// Find an existing agent block in a tab by agent ID.
pub(super) fn find_agent_block(mstore: &Store, tab_id: &str, agent_id: &str) -> Result<Option<Block>, String> {
    let tab: Tab = mstore.must_get(tab_id)
        .map_err(|e| format!("TAB_NOT_FOUND: {e}"))?;

    for block_id in &tab.blockids {
        if let Ok(Some(block)) = mstore.get::<Block>(block_id) {
            let block_agent_id = obj::meta_get_string(&block.meta, "agentId", "");
            // The agent's history reader carries its `agentId` but is not its pane.
            if block_agent_id == agent_id && !obj::is_history_reader(&block.meta) {
                return Ok(Some(block));
            }
        }
    }
    Ok(None)
}

/// Find which tab a given block currently belongs to, by scanning every
/// tab's `blockids`. Needed because `resolve_tab_id` only resolves an
/// explicit tab_id or "the active tab" — neither answers "which tab is MY
/// OWN block in," which a caller passing its own block id (e.g. an MCP
/// tool's `split_reference_block_id`) actually needs.
pub(super) fn resolve_tab_id_for_block(mstore: &Store, block_id: &str) -> Result<String, String> {
    let tabs: Vec<Tab> = mstore.get_all::<Tab>()
        .map_err(|e| format!("resolve_tab_id_for_block: list tabs: {e}"))?;
    for tab in tabs {
        if tab.blockids.iter().any(|b| b == block_id) {
            return Ok(tab.oid);
        }
    }
    Err(format!("resolve_tab_id_for_block: block {block_id} not found in any tab"))
}

/// An Editor pane found in a tab for an agent's open to reuse.
pub(super) struct EditorFound {
    pub block: Block,
    /// It is a background tab of a multi-tab pane: srv switches the pane to it before queueing the
    /// file, because a tab that is not showing is not mounted and so would never take the file.
    pub needs_activation: bool,
    /// Why this one, for the log.
    pub why: &'static str,
}

/// An Editor the open names, `block_id` (the `Pane` open `target_id`), in `tab_id`: it must be an Editor on
/// `connection` that the tab holds.
pub(super) fn editor_block_named(mstore: &Store, tab_id: &str, block_id: &str, connection: &str) -> Result<EditorFound, String> {
    let tab: Tab = mstore.must_get(tab_id).map_err(|e| format!("TAB_NOT_FOUND: {e}"))?;
    let block = mstore
        .get::<Block>(block_id)
        .ok()
        .flatten()
        .filter(|b| obj::meta_get_string(&b.meta, "view", "") == "editor")
        .ok_or_else(|| format!("INVALID_ARG: {block_id} is not an Editor pane; target_id takes a block_id from layout whose view is editor"))?;
    if !same_pane_connection(&obj::meta_get_string(&block.meta, "connection", ""), connection) {
        return Err(format!("INVALID_ARG: {block_id} is an Editor on another connection than the file's"));
    }
    let layout = mstore.must_get::<obj::LayoutState>(&tab.layoutstate).map_err(|e| format!("TAB_NOT_FOUND: {e}"))?;
    Ok(EditorFound { needs_activation: editor_pick::needs_activation(&layout, block_id), block, why: "named by the caller" })
}

/// Find the Editor-view block in `tab_id` an agent's open should reuse, on `connection` (its meta
/// `connection`; absent and `local` are this computer), if any. Direct sibling of `find_agent_block`
/// above, checking `meta.view == "editor"` instead of `meta.agentId`. An editor on another
/// connection is never it: its reads and saves go there (remote terminals spec §6.3).
///
/// With several, [`editor_pick::choose`] decides, from the pane that asked (`caller`): one the tab
/// shows ([`shown_block_ids`]) wins, then the nearest to the caller. When none is on screen, any
/// Editor the tab holds does: a minimized pane, a background tab of a pane stack, or a pane behind a
/// magnified one. The open then shows it (`showBlockWithoutFocus`, when the editor takes the file),
/// instead of making a second Editor pane because the first was out of sight.
pub(super) fn find_editor_block(mstore: &Store, tab_id: &str, connection: &str, caller: Option<&str>) -> Result<Option<EditorFound>, String> {
    let tab: Tab = mstore.must_get(tab_id)
        .map_err(|e| format!("TAB_NOT_FOUND: {e}"))?;
    let Ok(layout) = mstore.must_get::<obj::LayoutState>(&tab.layoutstate) else {
        return Ok(None);
    };
    let Some(root) = &layout.rootnode else { return Ok(None) };
    let editors: Vec<Block> = member_block_ids(root)
        .iter()
        .filter_map(|id| mstore.get::<Block>(id).ok().flatten())
        .filter(|block| {
            obj::meta_get_string(&block.meta, "view", "") == "editor"
                && same_pane_connection(&obj::meta_get_string(&block.meta, "connection", ""), connection)
        })
        .collect();
    let ids: Vec<String> = editors.iter().map(|b| b.oid.clone()).collect();
    let Some(pick) = editor_pick::choose(&layout, caller, &ids) else { return Ok(None) };
    Ok(editors.into_iter().find(|b| b.oid == pick.block_id).map(|block| EditorFound {
        needs_activation: editor_pick::needs_activation(&layout, &block.oid),
        block,
        why: pick.why,
    }))
}

/// Every block a layout holds: each pane's whole stack, shown or not.
fn member_block_ids(root: &agentmux_common::LayoutNode) -> Vec<String> {
    fn walk(node: &agentmux_common::LayoutNode, out: &mut Vec<String>) {
        if node.children.is_empty() {
            if let Some(data) = &node.data {
                if data.block_stack.is_empty() {
                    if !data.block_id.is_empty() {
                        out.push(data.block_id.clone());
                    }
                } else {
                    out.extend(data.block_stack.iter().cloned());
                }
            }
            return;
        }
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

/// The blocks a tab's layout shows: each pane's active member (the tab
/// in front of its stack), leaving out minimized panes, and every pane
/// but the magnified one while one is magnified. A file pushed into an
/// editor the user can't see would look like nothing happened
/// (SPEC_AGENT_PANE_TOOL_PEEK_ON_LINE_AND_MD_OPEN_IN_EDITOR_2026_10_11.md §2.2).
pub(super) fn shown_block_ids(layout: &obj::LayoutState) -> Vec<String> {
    fn walk(node: &agentmux_common::LayoutNode, magnified: &str, out: &mut Vec<String>) {
        if crate::backend::layout::is_effectively_minimized(node) {
            return;
        }
        if node.children.is_empty() {
            if let Some(data) = &node.data {
                if !data.block_id.is_empty() && (magnified.is_empty() || magnified == node.id) {
                    out.push(data.block_id.clone());
                }
            }
            return;
        }
        for child in &node.children {
            walk(child, magnified, out);
        }
    }
    let mut out = Vec::new();
    if let Some(root) = &layout.rootnode {
        walk(root, &layout.magnifiednodeid, &mut out);
    }
    out
}

/// Whether two panes' connections are one: absent and `local` are this
/// computer; otherwise the same host however it is spelled.
pub(super) fn same_pane_connection(a: &str, b: &str) -> bool {
    let norm = |c: &str| {
        let c = c.trim();
        if c.is_empty() || c == "local" { String::new() } else { c.to_string() }
    };
    let (a, b) = (norm(a), norm(b));
    if a.is_empty() || b.is_empty() {
        return a == b;
    }
    crate::backend::remote::conn::same_connection(&a, &b)
}

// ---------------------------------------------------------------------------
// S1 enforcement helper
// ---------------------------------------------------------------------------

/// S1: the caller may only act on itself.
///
/// `ctx.agent_id` is stamped at `bus:register` and is the agent's slug;
/// `req_agent_id` is whatever the request named. Both are compared **as
/// canonical `db_agents.id`s** when they are not already byte-identical, so a
/// caller that authenticates with its slug and names itself by id (or by a
/// differently-cased slug) is recognised as itself.
///
/// **Both sides resolve, or neither does.** Phase 4 of
/// `SPEC_CANONICAL_AGENT_ID_MIGRATION_2026_09_21.md` §6 proposed stamping the
/// resolved id into `RpcContext` at registration instead, and flags the hazard
/// itself: resolving one side of this equality while the other stays a slug
/// silently denies **every** caller, turning an authz boundary into a
/// permanent outage that no test of the allow path would catch. Resolving both
/// here, at the single point of comparison, has no such window — there is no
/// deploy ordering in which one side has migrated and the other has not.
///
/// The byte-equality fast path is deliberate and load-bearing: it is the
/// overwhelmingly common case, it costs no store lookup, and it makes this
/// function's behaviour for existing callers *identical* to the pre-migration
/// version. Resolution only ever runs where the old code would already have
/// returned `FORBIDDEN`, so this can admit calls that used to be rejected but
/// can never reject one that used to be admitted.
///
/// Admitting more is safe here precisely because resolution is per-input and
/// fails closed: two different inputs resolve to one id only when they name
/// one agent, and an ambiguous slug (two agents, one slug) resolves to
/// `Err` on both sides — so a collision denies rather than granting.
///
/// A failed resolution is reported as `agent_id mismatch`, never "no such
/// agent": whether some other agent exists is not something an unauthorised
/// caller should be able to probe through this boundary.
/// Takes the store rather than `&AppState` because the handlers do not agree
/// on what they capture — some clone the whole state into the closure, others
/// clone `mstore` alone — and a borrowed `&AppState` cannot escape into a
/// `'static` future.
pub(crate) fn check_s1(
    store: &crate::backend::storage::store::Store,
    ctx: &RpcContext,
    req_agent_id: &str,
) -> Result<(), String> {
    check_s1_resolved(store, &ctx.agent_id, req_agent_id)
}

/// `check_s1`'s decision over plain strings, so it can be tested without
/// constructing an `RpcContext`.
fn check_s1_resolved(
    store: &crate::backend::storage::store::Store,
    ctx_agent_id: &str,
    req_agent_id: &str,
) -> Result<(), String> {
    if ctx_agent_id.is_empty() {
        return Err("FORBIDDEN: unauthenticated agent connection".to_string());
    }
    if ctx_agent_id == req_agent_id {
        return Ok(());
    }
    let mismatch = || "FORBIDDEN: agent_id mismatch".to_string();
    let caller = crate::backend::agent_resolve::resolve_agent_id(store, ctx_agent_id)
        .map_err(|_| mismatch())?;
    let target =
        crate::backend::agent_resolve::resolve_agent_id(store, req_agent_id).map_err(|_| mismatch())?;
    if caller != target {
        return Err(mismatch());
    }
    Ok(())
}

/// Resolve an S1-authenticated agent id (the slug — AGENTMUX_AGENT_ID /
/// bus:register id, e.g. "Agent3") to the agent's DEFINITION id, which is
/// what `db_agent_identity_links.agent_id` stores (== `AgentDefinition.id`;
/// see `identity/resolver/inject.rs::resolve_bindings_for_instance`).
///
/// Every link-table operation reached from MuxAPI must go through
/// this: MuxAPI callers authenticate with the slug, but writing the slug
/// into the link table either trips the per-channel schema's
/// `FOREIGN KEY (agent_id) REFERENCES db_agents(id)` (v30, #3088 — was
/// `db_agent_definitions(id)`; a definition id still always satisfies it,
/// since every definition has a `db_agents` mirror at the same id) (loud
/// "FOREIGN KEY constraint failed" — the id_store fallback path when the
/// 0011 shared-store backfill hasn't applied), or — on the shared store,
/// whose links table carries no agent_id FK — silently writes a row keyed
/// by slug that the resolver (which reads by definition id) can never
/// match. Reads have the mirror-image bug: listing links by slug always
/// returns empty, so ownership checks reject and unlinks no-op.
///
/// A caller that already holds a definition id passes through unchanged
/// (verified against `agent_def_get`), so internal non-S1 callers of the
/// shared `*_impl` helpers stay valid.
pub(super) fn resolve_agent_definition_id(
    state: &AppState,
    agent_id: &str,
) -> Result<String, String> {
    // The three tiers this used to spell out inline (db_agents by slug, then
    // by id, then the registry) are now `agent_resolve`'s, shared with
    // `resolve_agent_uuid`. The registry tier in particular is load-bearing and
    // was won the hard way — reagentx P1 on PR #2428 (round 4): the common case
    // is a live agent with no `db_agents` row at all (launching an agent does
    // not create one), so `identity.self.accounts`/`IdentityAccounts` stayed
    // live-broken for registry-only agents even after `instance_get_by_slug`
    // existed. See `agent_resolve::resolve_agent_id`.
    crate::backend::agent_resolve::resolve_agent_id(&state.mstore, agent_id)
}

// Current unix time in milliseconds (0 if the clock is before the epoch).
pub(super) use agentmux_common::time::now_ms;

/// Parse + validate a saved per-agent `ui:zoom` content blob for seeding a new
/// agent block's `term:zoom`. Returns `Some(z)` only for a parseable,
/// non-default (≠ 1.0), in-[0.5, 2.0] zoom (the range the frontend enforces in
/// term.tsx); anything else (default, out of range, garbage) returns `None` so
/// the new block opens at the default 1.0. See SPEC_AGENT_ZOOM_PERSISTENCE §4.2.
pub(super) fn parse_seed_zoom(raw: &str) -> Option<f64> {
    let z = raw.trim().parse::<f64>().ok()?;
    if (z - 1.0).abs() > f64::EPSILON && (0.5..=2.0).contains(&z) {
        Some(z)
    } else {
        None
    }
}

#[cfg(test)]
#[path = "tests/cross_channel_tests.rs"]
mod cross_channel_tests;


#[cfg(test)]
#[path = "tests/pane_open_reducer_tests.rs"]
mod pane_open_reducer_tests;

#[cfg(test)]
#[path = "tests/floater_open_tests.rs"]
mod floater_open_tests;

#[cfg(test)]
#[path = "tests/open_updates_tests.rs"]
mod open_updates_tests;

#[cfg(test)]
#[path = "tests/stop_agents_tests.rs"]
mod stop_agents_tests;

#[cfg(test)]
#[path = "tests/agent_zoom_seed_tests.rs"]
mod agent_zoom_seed_tests;

#[cfg(test)]
#[path = "tests/bundle_upsert_input_tests.rs"]
mod bundle_upsert_input_tests;

// SPEC_AGENT_PANE_HISTORY_ALIGNMENT_2026_08_05.md follow-up: `PresetGet`
// self-mode (backed by `bundle_self_get_impl`) only ever checked the local
// `db_agents` table via `instance_get_by_slug`. A live agent that only
// exists in the global named-agent registry (the common case — launching
// an agent does not create a `db_agents` row, see issue #1836, already
// handled the same way by `native_memory_handlers::memory_dir_for_agent`)
// fell through to `instance: None` and silently returned the generic
// blank/vanilla preset, with nothing to distinguish it from an agent that
// genuinely has no bundle bound. Confirmed live against a real registry-only
// agent named "AgentY": `PresetGet` returned `is_blank: true` even though
// the registry's own `memory_id` was set.
#[cfg(test)]
#[path = "tests/bundle_self_get_registry_fallback_tests.rs"]
mod bundle_self_get_registry_fallback_tests;

#[cfg(test)]
#[path = "tests/identity_self_accounts_tests.rs"]
mod identity_self_accounts_tests;

#[cfg(test)]
#[path = "tests/s1_tests.rs"]
mod s1_tests;

#[cfg(test)]
#[path = "tests/self_owner_tests.rs"]
mod self_owner_tests;

#[cfg(test)]
#[path = "tests/agent_io_open_wire_tests.rs"]
mod agent_io_open_wire_tests;

#[cfg(test)]
#[path = "tests/agent_send_tests.rs"]
mod agent_send_tests;

#[cfg(test)]
#[path = "tests/block_transcript_write_tests.rs"]
mod block_transcript_write_tests;
