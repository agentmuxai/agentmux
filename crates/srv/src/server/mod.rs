// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

pub(crate) mod cli_handlers;
mod keychain_probe;
mod tmux_host;
#[cfg(test)]
mod tmux_host_tests;
pub(crate) mod tmux_mirrors;
#[cfg(test)]
mod tmux_mirrors_tests;
mod file_icons;
pub(crate) mod hook_handlers;
mod files;
pub(crate) mod app_api;
pub(crate) mod account_episodes;
pub(crate) mod prep;
// `pub` so `bootstrap::install_agent_turn_delivery` can reach `run_agent_turn`
// to start a turn outside the RPC path.
pub mod agent_resources;
pub mod agent_handlers;
mod agent_acting_guard;
mod agent_intro_start;
mod agent_only;
mod api_error;
pub(crate) mod dispatch_guard;
mod http_action;
pub(crate) mod agent_move_here;
pub(crate) mod carried_messages;
pub(crate) mod leaving_pane;
pub(crate) mod left_running;
mod left_running_note;
pub(crate) mod lan_computers;
pub(crate) mod lan_gate;
pub(crate) mod lan_pairing;
pub(crate) mod lan_retry;
pub(crate) mod lan_viewer_offer;
pub(crate) mod lan_watch;
pub(crate) mod quiet_remote;
pub(crate) mod quit_holds;
pub(crate) mod messaging_health;
pub(crate) mod agent_takeover;
mod pane_binding;
mod pane_commands;
pub(crate) mod people;
pub(crate) mod people_atlas;
// Read-only file and folder sharing (People PR 5): the serving core, with no transport yet, so nothing calls it.
#[allow(dead_code)]
pub(crate) mod people_editor;
#[allow(dead_code)]
pub(crate) mod people_editor_path;
pub(crate) mod people_audit;
pub(crate) mod people_pairings;
mod agent_config_guard;
mod editor_handlers;
pub(crate) mod outside_files;
mod picker_config;
mod fs_handlers;
// Moved down to `identity/auth_dirs.rs` so the core does not reach up into `server`; the old path resolves.
pub(crate) use crate::identity::auth_dirs as identity_auth_dirs;
mod identity_auth_container;
mod identity_auth_container_claude;
mod identity_auth_persist;
mod identity_auth_spawn;
pub(crate) mod held_input;
pub(crate) mod identity_handlers;
pub mod install_handlers;
mod omarchy_handlers;
mod install_task;
#[cfg(all(test, unix))]
mod install_task_tests;
mod lsp_handlers;
pub(crate) mod mcp_folder_notice;
mod system_install_handlers;
mod uninstall_handlers;
mod messagebus;
// pub(crate): muxbus::cloud_subscriber (the WAN delivery path) calls
// resolve_transcript_request_tier_fields directly — see that function's
// own doc comment for why.
mod hold_reason;
pub(crate) mod reactive;
mod history_search;
mod forward;
mod name_resolution;
pub(crate) mod caller;
pub(crate) mod agent_self_keys;
pub(crate) mod agent_folder_open;
pub(crate) mod agent_media_files;
pub(crate) mod link_file_check;
pub(crate) mod container_pane_snapshot;
pub(crate) mod streamed_browser;
pub(crate) mod files_root;
mod container_workspace;
mod model_gateway_bedrock;
mod model_gateway_handlers;
mod model_gateway_key;
mod model_gateway_own;
mod model_oneshot;
pub(crate) mod judge_route;
pub(crate) mod compact_backstop;
pub(crate) mod spend_watch;
pub(crate) mod spend_watch_dsh;
mod startup_file_at_start;
pub(crate) mod startup_refresh;
mod factory_rules_notes;
mod container_tool_chunk;
mod container_compaction_started;
pub(crate) mod jekt_held;
pub(crate) mod jekt_held_summary;
pub(crate) mod jekt_hold;
pub(crate) mod jekt_queued;
mod undelivered;
pub(crate) mod jekt_inbox;
pub(crate) mod jekt_waiting_route;
pub(crate) mod jekt_endpoint;
pub(crate) mod jekt_start;
mod lead_desk;
pub(crate) mod controller_backstop;
pub(crate) mod agent_lifecycle;
pub(crate) mod agent_cancelled;
pub(crate) mod agent_memory_limit;
pub(crate) mod agent_wanted_running;
pub(crate) mod restart_resume;
pub(crate) mod availability_view;
mod privacy_notice;
/// What each agent runs on and is doing now, for `Agents list`, `Agents status` and the Swarm.
pub(crate) mod live_facts;
pub(crate) mod agent_runtime;
pub(crate) mod registry_reconcile;
pub(crate) mod start_rate;
pub(crate) mod jekt_cold;
mod jekt_digest;
mod limit_probe;
/// A person's words to an agent out of quota: kept, checked, sent when it can work (task #2648).
mod person_hold;
/// `Identity` action `check_limits`: look again now at the agents out of quota (task #2648).
mod limit_check_api;
pub(crate) mod jekt_files;
pub(crate) mod jekt_ack;
pub(crate) mod jekt_exchange;
pub(crate) mod jekt_install_card;
pub(crate) mod jekt_receipt_out;
pub(crate) mod jekt_terms;
pub(crate) mod jekt_standing;
pub(crate) mod muxbus_hooks;
pub(crate) mod jekt_cloud;
pub(crate) mod jekt_body;
pub(crate) use crate::backend::jekt_seal;
mod jekt_echo;
pub(crate) mod jekt_entry;
pub(crate) mod bridge_wait;
pub(crate) mod actor;
pub(crate) mod remote_ops;
pub(crate) mod signin_notice;
mod bus_frames;
pub(crate) mod service;
mod shell_handlers;
mod tool_handlers;
mod providers_handlers;
mod voice;
pub(crate) mod attachments;
pub(crate) mod local_proof;
pub(crate) mod confirm_peer;
pub(crate) mod local_session;
pub(crate) mod local_session_account;
pub(crate) mod local_session_file;
pub(crate) mod local_session_health;
pub(crate) mod local_session_routes;
pub(crate) mod local_session_update;
pub(crate) mod peer_process;
pub(crate) mod token_origin;
pub(crate) mod grant_origin;
mod ui_cache;
mod favicon;
pub(crate) mod mux_obj_bridge;
mod websocket;
pub(crate) mod ws_stall;
mod pane_caller;
mod ws_register;
mod window_credential;
mod channel_policy;
pub(crate) mod turn_gate_layer;
mod cli_stub;
pub(crate) mod turn_gate_tasks;
mod cli_version;
mod ws_resync;
mod drone_agent;
mod factory_agent;
mod drone_run_on;
pub(crate) mod drone_approval_handlers;
pub(crate) mod drone_access_handlers;
pub(crate) mod drone_fire;
pub(crate) mod drone_host_run;
pub(crate) mod drone_handlers;
pub(crate) mod drone_payload;
pub(crate) mod drone_replay;
pub(crate) mod drone_resume;
pub(crate) mod drone_turn_on;
pub(crate) mod drone_template_handlers;
pub(crate) mod drone_triggers;
pub(crate) mod cron;
mod cron_one_step;
pub(crate) mod cron_authority;
pub(crate) mod job_actions;
pub(crate) mod job_caps;
pub(crate) mod jobs_remote_stop;
pub(crate) mod quit_question;
pub(crate) mod work_queue;
pub(crate) mod work_boards;
pub(crate) mod work_done;
pub(crate) mod work_epics;
mod work_media;
pub(crate) mod work_tasks;
// The Kanban's remote operations (tasks.enqueue, tasks.list), served through remote_ops.
mod work_remote;
mod work_delegate;
mod work_act;
pub(crate) mod sensitive_handlers;
mod messaging_handlers;
mod muxbus_handlers;
mod muxspect_browsers;
mod muxspect_conversations;
mod muxspect_find;
mod muxspect_handlers;
mod muxspect_instances;
pub(crate) mod muxspect_memory;
pub(crate) mod transcript_tail;
mod coord_channel_handlers;
mod bulletin_handlers;
pub(crate) mod chat_drones;
pub(crate) mod chat_handlers;
pub(crate) mod chat_lan;
pub(crate) mod chat_system;
mod assistant_agent;
mod chat_agent;
mod chat_bridge;
mod quota_mode_handler;
pub(crate) mod agent_status_handlers;
mod work_claims_handlers;
pub(crate) mod work_facts_handlers;
mod containers_handler;
mod message_flow_handler;
mod message_stats_handler;
mod pr_flow_handler;
mod reviews_handler;
mod task_flow_handler;
mod task_flow_notes;
pub(crate) mod memory_launch_cost;
pub(crate) mod native_memory_diff;
mod dreams_handlers;
mod notifications_handlers;
mod lan_firewall_handlers;
mod native_memory_adopt_handlers;
pub(crate) mod native_memory_handlers;
pub(crate) mod native_memory_versions;
pub(crate) mod memory_delivery_handlers;
mod notify_handlers;
pub(crate) mod browser_actions;
pub(crate) mod browser_agent_calls;
pub(crate) mod browser_allowlist;
pub(crate) mod browser_agent_downloads;
pub(crate) mod browser_attention;
pub(crate) mod browser_bypass;
pub(crate) mod browser_bypass_routes;
pub(crate) mod browser_canvas_card;
pub(crate) mod browser_close_route;
pub(crate) mod browser_click_approval;
pub(crate) mod browser_dialog;
pub(crate) mod browser_payment_pass;
pub(crate) mod browser_permission;
pub(crate) mod browser_find;
pub(crate) mod browser_locate;
pub(crate) mod browser_look;
pub(crate) mod browser_attached;
pub(crate) mod browser_handoff_reason;
pub(crate) mod browser_handoffs;
pub(crate) mod browser_waiting;
pub(crate) mod browser_hibernation;
pub(crate) mod browser_hidden_pane;
pub(crate) mod browser_open_probe;
pub(crate) mod browser_open_size;
pub(crate) mod browser_host_sync;
pub(crate) mod browser_identity;
pub(crate) mod browser_owner;
pub(crate) mod browser_signed_in;
pub(crate) mod browser_same_site;
pub(crate) mod browser_pane_gone;
pub(crate) mod pane_openers;
pub(crate) mod pane_measure;
pub(crate) mod pane_place;
pub(crate) mod pane_dock;
pub(crate) mod unsaved_editor;
pub(crate) mod pane_pin;
pub(crate) mod browser_pane_records;
pub(crate) mod browser_scroll;
pub(crate) mod browser_zoom;
pub(crate) mod browser_sessions;
pub(crate) mod browser_session_close;
pub(crate) mod browser_popup;
pub(crate) mod browser_control;
pub(crate) mod browser_retake;
pub(crate) mod browser_powers;
pub(crate) mod browser_pause_all;
pub(crate) mod browser_site_permissions;
pub(crate) mod browser_standing;
pub(crate) mod browser_terminal;
pub(crate) mod browser_chooser;
pub(crate) mod browser_press;
pub(crate) mod browser_terminal_line;
pub(crate) mod browser_uploads;
pub(crate) mod host_http;
pub(crate) mod external_host;
pub(crate) mod host_control;
pub(crate) mod operator_proof;
pub(crate) mod screenshot_redact;
pub(crate) mod ui_handlers;
pub(crate) mod ui_handoff_handlers;
pub(crate) mod ui_popup_handlers;
pub(crate) mod ui_record;
pub(crate) mod ui_shortcuts;
pub(crate) mod zoom;
pub(crate) mod debug_attach;
mod debug_attach_processes;
pub(crate) mod agent_notify;
pub(crate) mod zoom_browser;
pub(crate) mod widget_access_handlers;
mod widget_agent_details;
pub(crate) mod widget_agent_handlers;
pub(crate) mod vault_ask;
pub(crate) mod vault_agent_grant;
pub(crate) mod drone_vault;
pub(crate) mod needs_key;
pub(crate) mod vault_handlers;
pub(crate) mod vault_import;
pub(crate) mod vault_import_batch;
pub(crate) mod vault_inspect;
pub(crate) mod vault_code;
pub(crate) mod vault_tidy;
/// The DeepSeek key from a Headless page: the person's own confirmed browser, the one Vault write it may make.
pub(crate) mod vault_person_key;
pub(crate) mod prompt_realm;
pub(crate) mod vault_place_hold;
/// An agent's change of the cloud address, held for review.
pub(crate) mod gateway_change;
pub(crate) mod vault_prompt_share;
pub(crate) mod vault_rotate;
mod vault_routes;
pub(crate) mod move_in_agent;
pub(crate) mod move_in_handlers;
pub(crate) mod move_in_ongoing;
pub(crate) mod move_in_ready;
mod move_in_routes;
pub(crate) mod move_in_undo;
pub(crate) mod move_in_vault;
pub(crate) mod move_in_watch;
pub(crate) mod assistant;
pub(crate) mod vault_source;
pub(crate) mod browser_caller_lookup;
pub(crate) mod browser_capture;
pub(crate) mod browser_capture_card;
mod browser_capture_code;
mod browser_capture_read;
mod browser_capture_shape;
pub(crate) mod browser_vault_fill;
pub(crate) mod browser_signin_offer;
pub(crate) mod browser_signin;
pub(crate) mod browser_code_fresh;
pub(crate) mod browser_signin_code;
pub(crate) mod browser_passkey;
pub(crate) mod browser_signin_shot;
pub(crate) mod browser_account;
pub(crate) mod browser_change;
pub(crate) mod browser_signin_fill;
pub(crate) mod browser_signin_list;
pub(crate) mod browser_signup;
pub(crate) mod google_handlers;
pub(crate) mod shell_secrets;
pub(crate) mod widget_handlers;
pub(crate) mod pack_handlers;
pub(crate) mod job_template_handlers;

#[cfg(test)]
mod incognito_disk_tests;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
#[path = "tests/sender_claims_tests.rs"]
mod sender_claims_tests;
#[cfg(test)]
#[path = "tests/api_error_status_tests.rs"]
mod api_error_status_tests;
#[cfg(test)]
#[path = "tests/agent_status_tests.rs"]
mod agent_status_tests;
#[cfg(test)]
#[path = "tests/folder_overlap_tests.rs"]
mod folder_overlap_tests;
#[cfg(test)]
#[path = "tests/model_gateway_tests.rs"]
mod model_gateway_tests;
#[cfg(test)]
#[path = "tests/model_oneshot_tests.rs"]
mod model_oneshot_tests;
#[cfg(test)]
#[path = "tests/judge_route_tests.rs"]
mod judge_route_tests;
#[cfg(test)]
#[path = "tests/key_route_gateway_tests.rs"]
mod key_route_gateway_tests;
#[cfg(test)]
#[path = "tests/bedrock_gateway_tests.rs"]
mod bedrock_gateway_tests;
#[cfg(test)]
#[path = "tests/own_server_gateway_tests.rs"]
mod own_server_gateway_tests;
#[cfg(test)]
#[path = "tests/gateway_bound_peer_tests.rs"]
mod gateway_bound_peer_tests;
#[cfg(test)]
#[path = "tests/http_skill_tests.rs"]
mod http_skill_tests;
#[cfg(test)]
#[path = "tests/http_skill_error_tests.rs"]
mod http_skill_error_tests;
#[cfg(test)]
#[path = "tests/peer_veto_tests.rs"]
mod peer_veto_tests;
#[cfg(test)]
#[path = "tests/mcp_actor_tests.rs"]
mod mcp_actor_tests;
#[cfg(test)]
#[path = "tests/mcp_origin_tests.rs"]
mod mcp_origin_tests;
#[cfg(test)]
#[path = "tests/person_only_ws_tests.rs"]
mod person_only_ws_tests;
#[cfg(test)]
#[path = "tests/chat_window_only_tests.rs"]
mod chat_window_only_tests;
#[cfg(test)]
#[path = "tests/quit_window_only_tests.rs"]
mod quit_window_only_tests;
#[cfg(test)]
#[path = "tests/rpc_attribution_tests.rs"]
mod rpc_attribution_tests;
#[cfg(test)]
#[path = "tests/http_action_tests.rs"]
mod http_action_tests;
#[cfg(test)]
#[path = "tests/route_audience_tests.rs"]
mod route_audience_tests;
#[cfg(test)]
mod rpc_schema_export;

use std::sync::Arc;

use axum::{
    body::Body,
    extract::{Extension, Query, Request, State},
    http::{header, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Json, Response},
    routing::{delete, get, patch, post},
    Router,
};
use agentmux_common::secret_eq::secret_eq;
use serde_json::json;
use tower_http::cors::{Any, CorsLayer};

use crate::backend::eventbus::EventBus;
use crate::backend::lan::discovery::LanDiscoveryController;
use crate::backend::lsp::LspSupervisor;
use crate::backend::messagebus::MessageBus;
use crate::backend::reactive::{Poller, ReactiveHandler};
use crate::backend::storage::filestore::FileStore;
use crate::backend::blockcontroller;
use crate::backend::storage::store::Store;
use crate::backend::history::HistoryService;
use crate::backend::subagent_watcher::SubagentWatcher;
use crate::backend::wconfig;
use crate::backend::mps::Broker;
use agentmux_common::api_types::{
    PaneTitleRequest, PtyShellCreateRequest, PtyShellCreateResponse, PtyShellInputRequest,
    PtyShellInputResponse, PtyShellReadRequest, PtyShellReadResponse, PtyShellResizeRequest,
    PtyShellResizeResponse, PtyShellStatusRequest,
    PtyShellStatusResponse, PtyShellStopRequest, PtyShellStopResponse, ShellCreateRequest,
    ShellCreateResponse, ShellInputFailure, ShellInputRequest, ShellInputResponse,
    ShellStatusRequest, ShellStatusResponse, ShellStopRequest, TabActivateRequest, TabNameRequest,
    TabNewRequest, WindowFocusRequest, WindowNameRequest, WorkspaceNameRequest, WpsPublishRequest,
};

// ---- AppState ----

mod state;
mod route_table;
mod routes;
mod http_health;
mod old_versions_handlers;
mod http_fleet;
mod http_viewer;
mod http_viewer_attachments;
mod http_viewer_computer_pair;
mod http_viewer_computers;
mod http_viewer_history;
mod http_viewer_input;
mod http_viewer_sysinfo;
mod http_viewer_terminal;
mod http_shell;
mod http_pty_shell;
mod http_open;
pub(crate) mod capture_mask_route;
pub(crate) mod deeplink_guard;
pub(crate) mod deeplink_os;
mod http_app_api;
mod http_self;
mod http_skill;
mod http_naming;
mod http_file_rename;
mod http_layout;
mod auth;
pub use state::*;
pub use routes::*;
pub use http_viewer::build_viewer_router;
use api_error::ApiError;
use http_health::*;
use http_fleet::*;
pub(crate) use http_shell::*;
use http_pty_shell::*;
use http_open::*;
use http_app_api::*;
use http_self::*;
use http_skill::*;
use http_naming::*;
use http_file_rename::*;
use http_layout::*;
pub(crate) use auth::*;
