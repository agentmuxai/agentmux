// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::{ControllerType, ProviderConfig, Tier};

// Antigravity CLI (Google): `agy acp` speaks ACP over stdio (protocol version 1; loadSession, resume, list, fork, MCP over
// http). A closed binary that AgentMux neither bundles nor pins: it runs a copy the person installed, or one Google's own
// installer put in place at their request. Google's terms allow running the unmodified agy over its supported interfaces,
// such as a third-party UI over ACP; they do not allow using its sign-in or its models outside it, so its models are never
// in the route catalog. Its home is the machine's `~/.gemini`, as for the person's own use of it, so the sign-in of `agy login`
// is the one `agy acp` reads. (agy moves its home only by a flag, `--gemini-dir`, never a variable: an agent that holds a Gemini
// API key gets a folder of its own under the account's, `blockcontroller/agy_home.rs`.) `--disable-telemetry` is the flag
// `agy acp --help` lists.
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
    // Not a variable of agy's (it has none): AgentMux's own name for the account's Antigravity folder, which `agy_home` reads.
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
