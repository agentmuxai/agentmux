// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0


pub mod agent_admission;
pub mod agent_folders;
pub mod chat;
pub mod open_here_mark;
pub mod agent_route;
pub mod session_snapshot;
pub mod sockets;
pub mod agent_grants;
pub mod json_keep;
pub mod agent_line;
pub mod agent_retire_rules;
pub mod agent_seat;
pub mod agent_availability;
pub mod agent_status;
pub mod agent_state;
pub mod attachments;
pub mod agent_backdrop;
pub mod agent_color;
pub mod palette;
pub mod account_availability;
pub mod account_usage;
pub mod jekt_held_summary;
pub mod agent_env;
pub mod agy_signin;
pub mod gemini_signin;
pub mod agy_vertex;
pub mod run_identity;
pub mod endpoint_notice;
pub mod agent_runtime_state;
pub mod install_events;
pub mod signin_link_event;
pub mod agent_config;
pub mod startup_fit;
pub mod git_exclude;
pub mod agent_outside_files;
pub mod agent_skill_files;
pub mod agent_registry_lookup;
pub mod agent_resolve;
pub mod name_resolution;
pub mod reserved_names;
pub mod identity_spawn;
pub mod in_session_work;
pub mod work_store_handle;
pub mod agent_archive;
pub mod agent_move;
pub mod agent_session;
pub mod blockcontroller;
pub mod bash_background;
pub mod claudeai_connectors;
pub mod cli_messaging;
pub mod cli_native;
pub mod bookmarks_store;
pub mod browser_profiles_store;
pub mod layout_file;
pub mod browser_start_page;
pub mod user_widgets;
pub mod user_attention;
pub mod user_sync;
pub mod widget;
pub mod pack;
pub mod workspace_copy;
pub mod job_templates;
pub mod vault;
pub mod build_cache;
pub mod build_cache_service;
pub mod build_slot_idle;
pub mod record;
pub mod record_carry;
pub mod record_flags;
pub mod record_notice;
pub mod panic_watch;
pub mod disk_notice;
pub mod delivered_record;
pub mod disk_encryption;
pub mod old_versions;
pub mod old_versions_service;
pub mod bundle_conversation;
pub mod bundle_export;
pub mod bundle_import;
pub mod bundle_import_skill_text;
pub mod bundle_use;
pub mod bundle_widgets;
pub mod bundle_validate;
pub mod background_task_container_sweep;
pub mod background_task_exit;
pub mod background_task_feed;
pub mod background_task_pid;
pub mod background_task_sweep;
pub mod desktop_gate;
pub mod dock_snapshot;
pub mod factory;
pub mod factory_reminders;
pub mod factory_rules;
pub mod fleet_feed;
pub mod fleet_source;
pub mod conn_info;
#[cfg(target_os = "macos")]
pub mod macos_signature;
#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub mod ssh_from_here;
pub mod instance_registry;
pub mod narrated_events;
pub mod pending_background_pids;
pub mod pin_seen;
pub mod agent_mcp_flag;
pub mod claude_project_settings;
mod json_cut;
pub mod mcp_config_file;
pub mod folder_overlap;
pub mod folder_overlap_asks;
pub mod service_asks;
pub mod mcp_folder_rule;
pub mod mcp_health;
pub mod mcp_health_meta;
pub mod message_origin;
pub mod mcp_json_identity;
pub mod mcp_launch;
pub mod mcp_observed;
pub mod mcp_probe;
pub mod mcp_rewrite;
pub mod mcp_selftest;
pub mod mcp_seed;
/// Phase E.4.B Phase 4 — pure layout-tree helpers (Rust port of layoutTree.ts).
pub mod layout;
pub mod project_instructions;
/// Omarchy on this computer: its agents, shared instructions and skills (read-only, Linux only).
pub mod local_models;
pub mod omarchy;
pub mod agent_runtime;
/// The latest `agentruntime` event of each pane, readable without subscribing (the live facts).
pub mod agent_runtime_container;
pub mod agent_runtime_latest;
mod codex_turn_sandbox;
/// A short name for a model id ("Sonnet 5.5").
pub mod model_label;
/// Move in: discovery and the read-only inventory of a person's other agent tools.
pub mod move_in;
pub mod agent_context_usage;
pub mod agent_api_retry;
pub mod provider_sessions;
pub mod container_sessions;
pub mod providers;
pub mod providers_custom;
pub mod harness_manifest;
pub mod cli_download;
pub mod cli_uv;
pub mod cli_install;
pub mod cli_saved_path;
pub mod claude_native_bin;
pub mod cli_prune;
pub mod cli_uninstall;
#[cfg(test)]
pub(crate) mod cli_test_fixtures_tests;
pub mod cli_notice;
pub mod startup_files;
pub mod confined_read;
pub mod workdir_fs;
pub mod model_catalog;
pub mod codex_models;
pub mod harness_options;
pub mod config_watcher_fs;
pub mod editor_file_watcher;
pub mod editor_probe;
pub mod editor_lines;
pub mod editor_search;
pub mod editor_search_text;
pub mod file_icons;
pub mod files_watcher;
pub mod fs_ops;
pub mod fs_watch;
pub mod media_file_watcher;
pub mod docsite;
pub mod eventbus;
pub mod agent_intro;
pub mod agent_seed;
pub mod global_recipient;
pub mod operator_config_seed;
pub mod history;
pub mod slug_migration;
pub mod host_agent_files;
pub mod host_grant;
pub mod host_facts;
pub mod git_program_settings;
pub mod host_os;
pub mod lan;
pub mod lsp;
pub mod message_flow;
pub mod pr_flow;
pub mod pr_latest;
pub mod reviews;
pub mod task_flow;
pub mod messagebus;
pub mod notify;
pub mod oref;
pub mod process_identity;
pub mod process_tracker;
pub mod reactive;
pub mod remote;
pub mod registry_reconcile;
pub mod resume_preflight;
pub mod rpc;
pub mod rpc_types;
pub mod schema;
pub mod service;
pub mod session_archive;
pub mod settings_consent;
pub mod history_changed;
pub mod history_registry;
pub mod history_usage;
pub mod session_backfill;
pub mod claude_layout;
pub(crate) mod cleanup_hold;
pub mod container_task_probe;
/// Where AgentMux compacts an agent on an ACP harness.
pub mod compact_point;
pub mod context_reading;
pub mod dsh_balance;
pub mod dsh_key;
pub mod dsh_spend;
pub mod usage_of;
pub mod token_ledger;
pub mod token_cause;
pub mod continuity;
pub mod continuity_facts;
pub mod continuity_handoff;
pub mod continuity_relocate;
pub mod continuity_sections;
pub mod continuity_segments;
pub mod audit_activity;
pub mod session_total;
pub mod audit_live;
pub mod audit_query;
pub mod learned_skills;
pub mod memory;
pub mod agent_bundle_sidecar;
pub mod continuity_state;
/// Skills that ship with AgentMux, seeded into the catalog once.
pub mod builtin_skills;
/// Reading a skill from a folder, a git repository or a URL, for import.
pub mod computer_use_skill;
/// The version of an application on this computer, found from the executable names a computer-use skill lists.
pub mod app_version;
pub mod skill_catalog;
pub mod skill_file;
pub mod skill_command;
pub mod skill_import;
pub mod skill_slugs;
/// What of Personal Memory fits in a delivery, and what the agent is told about the rest.
pub mod shellexec;
pub mod transcript;
pub mod transcript_backfill;
pub mod blocking;
pub mod gh_guard;
pub mod gpu;
pub mod publish_guard;
pub mod shared_folder_hooks;
pub mod account_login_guard;
pub mod login_confine;
pub mod pane_env;
pub mod posix_shell;
pub mod shellintegration;
pub mod shellintegration_prune;
pub mod shells;
/// tmux control mode: the protocol parser, the commands and a client without I/O.
pub mod tmux_control;
/// tmux reach layer (B0): find tmux on a connection, check its version, run one command on a
/// socket, name sockets, quote an argument (docs/specs/SPEC_TMUX_SUPPORT_2026_12_05.md §3).
pub mod tmux;
pub mod swarm_cloud;
pub mod swarm_remote;
pub mod sampler;
// The commit attribution that uses it is Windows-only; the logic is tested everywhere.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub mod own_instance;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub mod commit_owner;
pub mod stall_load;
pub mod stall_probe;
pub mod stall_watch;
pub mod thread_roles;
pub mod net_counters;
pub mod sysinfo;
mod sysinfo_data_volume;
pub mod blockstats_detail;
pub mod tower;
pub mod toolchain;
pub mod remote_panes;
pub mod tool_calls;
pub mod update;
pub mod agent_image_digest;
pub mod upgrade_notice;
pub mod background_set;
pub mod background_work;
pub mod upgrade_request;
pub mod storage;
pub mod subagent_watcher;
pub mod supervisor;
pub mod turn_failed;
pub mod user_stop;
pub mod viewer;
pub mod text_encoding;
pub mod base;
pub mod obj;
pub mod wconfig;
pub mod wcore;
pub mod mps;
pub mod mem_census;
pub mod mps_events;
mod mps_failure;
pub mod osc_extractor;
pub mod tool_store;
pub mod packaged_tools;
pub mod agent_env_scope;
pub mod spawn_env;
pub mod agent_tools;
pub mod container;
pub mod container_status;
pub mod runtime_adapter;
pub mod route_audience;
pub mod audience;
pub mod registry_probe;
pub mod cron;
pub mod jobs;
pub mod dev_proxy;
pub mod dev_keepalive;
pub mod dev_relay;
pub mod shell_node;
pub mod work_facts;
/// The Kanban's reminders and PR links (SPEC_WARDEN_KANBAN_2026_10_20.md).
pub mod kanban;
pub mod task_media;
/// The wake at an out-of-quota agent's reset (SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §7).
pub mod limit_wake;
/// One clean turn on an account clears the limit of its other panes (task #2648).
pub mod limit_evidence;
/// Model routes and the gateway that carries an agent's model traffic (SPEC_AGENT_MODEL_ROUTES_ANY_MODEL_SPAWN_AND_SWITCH_2026_11_06.md).
pub mod model_gateway;
/// Which model a Claude agent's sub-agents run on (SPEC_SUBAGENT_MODELS_2026_10_25.md).
pub mod subagent_model;
/// An agent accepting or sending back a task in Review.
pub mod kanban_delegate;
/// The `agents:always_available` setting (SPEC_ALWAYS_AVAILABLE_AGENTS_2026_10_27.md).
pub mod always_available;
/// The operations the super agent reviews (SPEC_SUPER_AGENT_2026_10_25.md).
pub mod sensitive_ops;
/// The requests for those operations and what became of them.
pub mod sensitive_requests;
/// What a restart does to those left open, and the note to the agents that asked.
pub mod sensitive_restart;
pub mod shutdown_events;
pub mod sweep_stats;
pub mod teardown_hooks;
pub mod work_claims;
pub mod prompt_events;
pub mod people_events;
pub mod people_audit;
pub mod person_zone;
pub mod drone_run_event;
pub mod drone_cancel;
pub mod drone_decision;
pub mod drone_approval;
pub mod drone_wait;
/// Replies that say nothing are not sent (SPEC_CHEAPER_FLEET_MESSAGING_2026_10_30.md).
pub mod ack_policy;
pub mod exchange_limit;
pub mod jekt_seal;
pub mod jekt_sender;
pub mod jekt_card;
pub mod jekt_chain;
pub mod jekt_chain_open;
pub mod jekt_dedup;
pub mod jekt_delivered;
pub mod jekt_wait_panel;
pub mod leader_waiting;
pub mod jekt_local;
pub mod jekt_outbox;
pub mod jekt_receipts;
pub mod jekt_quotes;
pub mod jekt_service_send;
pub mod jekt_services;
pub mod jekt_v2;
pub mod contact_requests;
pub mod lan_seal;
/// Quota mode, a fleet setting (SPEC_CHEAPER_FLEET_MESSAGING_2026_10_30.md section 5).
pub mod quota_mode;
/// How a bulletin reads to its receiver (SPEC_CHEAPER_FLEET_MESSAGING_2026_10_30.md).
pub mod bulletin;
/// Countdowns that go ahead on silence: the margin after 0:00, and a new one when srv stood still.
pub mod countdown;
/// Holding a routine message for an agent whose session has gone cold (SPEC_JEKT_HOLD_FOR_COLD_SESSIONS_2026_10_25.md).
pub mod cold_hold;
/// The message digest: statuses that need no answer wait for a warm, idle agent and go together.
pub mod message_digest;
/// Google connectors: Calendar, Drive and Gmail for agents, called by srv.
pub mod google;
/// A model route out of credits (HTTP 402): every agent on it is stopped, and each lead is told once.
pub mod route_credits;
/// Whoever sent a message is told if its turn then died of a retryable failure with nothing to redeliver it.
pub mod sender_failure_note;
/// What a leader is told about why a worker's turn failed, and what happens next.
pub mod worker_failure_note;
/// A leader hears when its workers (and the agents that hold its tasks) fail, stop or wait on a question.
pub mod worker_notes;
pub mod quiet_watch;
/// The quiet note sent to a lead on another machine, and what the lead's machine accepts of it.
pub mod quiet_remote;
pub mod urgent_asks;
/// A turn marked by a message that needs the person cannot make dangerous calls until the person answers.
pub mod turn_gate;
/// What the person sees of that, and the answers they give: the calls that wait, Allow once, Don't allow, Clear the mark.
pub mod turn_gate_panel;
pub mod turn_gate_rows;
pub mod turn_gate_send;
pub mod note_outbox;

pub use oref::ORef;
