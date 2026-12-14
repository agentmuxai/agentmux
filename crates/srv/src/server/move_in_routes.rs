// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Move in's routes, declared with what is decided about each: the dry run writes its own plan, so it
//! is recorded; reading the stores and the last plan changes nothing.

use super::move_in_agent;
use super::move_in_handlers;
use super::route_table::declared_routes;

declared_routes! {
    /// Move in, the dry run half: the stores this build knows, a read-only inventory, and the last one's
    /// report. A dry run writes only its own plan under the AgentMux data directory. The agent action route
    /// is served to every agent (native or container) by the host that holds the histories (§15).
    pub(super) fn move_in_routes, MOVE_IN_ROUTES;
    POST "/api/v1/agent/move-in", Always => move_in_agent::handle_move_in_action;
    POST "/api/v1/move-in/stores", Never => move_in_handlers::handle_stores;
    POST "/api/v1/move-in/inventory", Always => move_in_handlers::handle_inventory;
    POST "/api/v1/move-in/ingest", Always => move_in_handlers::handle_ingest;
    POST "/api/v1/move-in/domains", Always => move_in_handlers::handle_domains;
    POST "/api/v1/move-in/domains/edit", Always => move_in_handlers::handle_domains_edit;
    POST "/api/v1/move-in/team", Always => move_in_handlers::handle_team;
    POST "/api/v1/move-in/team/edit", Always => move_in_handlers::handle_team_edit;
    POST "/api/v1/move-in/create", Always => move_in_handlers::handle_create;
    POST "/api/v1/move-in/dream", Always => move_in_handlers::handle_dream;
    POST "/api/v1/move-in/dream/action", Always => move_in_handlers::handle_dream_action;
    POST "/api/v1/move-in/dreams", Always => move_in_handlers::handle_dreams;
    POST "/api/v1/move-in/undo", Always => move_in_handlers::handle_undo;
    POST "/api/v1/move-in/vault/action", Always => super::move_in_vault::handle_vault_action;
    POST "/api/v1/move-in/ongoing", Always => super::move_in_ongoing::handle_ongoing;
    POST "/api/v1/move-in/status", Never => move_in_handlers::handle_status;
}
