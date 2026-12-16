// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Vault's routes for agents, declared with what is decided about each.

use super::route_table::declared_routes;
use super::{vault_code, vault_handlers, vault_import, vault_import_batch, vault_inspect, vault_rotate, vault_source, vault_tidy};

declared_routes! {
    /// The Vault for agents: entries' names, asking the person for a new one, and an entry whose
    /// value the Vault makes. Never a value back; the person's writes come only from the host
    /// (`routes.rs`, `/api/v1/host/vault`).
    pub(super) fn vault_routes, VAULT_ROUTES;
    GET "/api/v1/vault" => vault_handlers::handle_vault_list;
    POST "/api/v1/vault/list", Never => vault_handlers::handle_vault_list_for;
    POST "/api/v1/vault/generate", Always => vault_handlers::handle_vault_generate;
    POST "/api/v1/vault/history", Never => vault_handlers::handle_vault_history;
    POST "/api/v1/vault/import", Always => vault_import::handle_vault_import;
    POST "/api/v1/vault/import_batch", Always => vault_import_batch::handle_vault_import_batch;
    POST "/api/v1/vault/add_code", Always => vault_code::handle_vault_add_code;
    POST "/api/v1/vault/check", Always => vault_source::handle_vault_check;
    POST "/api/v1/vault/archive", Always => vault_tidy::handle_vault_archive;
    POST "/api/v1/vault/merge", Always => vault_tidy::handle_vault_merge;
    POST "/api/v1/vault/share", Always => vault_inspect::handle_vault_share;
    POST "/api/v1/vault/show", Never => vault_inspect::handle_vault_show;
    POST "/api/v1/vault/update", Always => vault_inspect::handle_vault_update;
    POST "/api/v1/vault/verify", Never => vault_inspect::handle_vault_verify;
    POST "/api/v1/vault/health", Never => vault_inspect::handle_vault_health;
    POST "/api/v1/vault/rotate", Always => vault_rotate::handle_vault_rotate;
    POST "/api/v1/vault/request", Always => vault_handlers::handle_vault_request;
    GET "/api/v1/vault/on_screen" => vault_handlers::handle_vault_on_screen;
}
