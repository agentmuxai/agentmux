// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::{ControllerType, ProviderConfig, Tier};

// Antigravity CLI (Google): `agy acp` speaks ACP over stdio (protocol version 1; loadSession, resume, list, fork, MCP over
// http). A closed binary that AgentMux neither bundles nor pins: it runs a copy the person installed, or one Google's own
// installer put in place at their request. Google's terms allow running the unmodified agy over its supported interfaces,
// such as a third-party UI over ACP; they do not allow using its sign-in or its models outside it, so its models are never
// in the route catalog. Its home (`--gemini-dir`, a flag: no variable moves it) is the account's, set at launch from
// `AGENTMUX_AGY_HOME` (`acp_prelaunch::agy_args`). `--disable-telemetry` is the flag `agy acp --help` lists.
pub(super) static AGY: ProviderConfig = ProviderConfig {
    id: "agy",
    tier: Tier::FirstClass,
    cli_command: "agy",
    controller_type: ControllerType::Acp,
    app_server: None,
    launch_args: &["acp", "--disable-telemetry"],
    persistent_launch_args: None,
    resume_flag: None,
    session_id_field: "sessionId",
    styled_output_format: "acp",
    // Not a variable of agy's: AgentMux's own name for the account's Antigravity folder, turned into `--gemini-dir` at launch.
    auth_config_dir_env_var: "AGENTMUX_AGY_HOME",
    auth_dir_name: "agy",
    history_native_subdir: None,
    auth_extra_env: &[],
    unset_env: &[],
    npm_package: "",
    pinned_version: "",
    base_url_env_var: None,
    supported_vendors: &["google"],
    // agy reads AGENTS.md and GEMINI.md as always-on rules.
    startup_instructions_filename: Some("AGENTS.md"),
    native_instruction_sources: &["AGENTS.md", "GEMINI.md"],
    native_instruction_dirs: &[],
};
