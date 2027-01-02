// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::{Tier, ControllerType, ProviderConfig};

// Hermes Agent (Nous Research): `hermes acp` speaks ACP over stdio and logs to stderr only
// (SPEC_HERMES_AGENT_HARNESS_2026_12_09.md). Not on npm: AgentMux installs the pinned PyPI wheel and its hash-locked
// dependencies into a private Python environment through its own `uv` (`cli_uv::UV_SPECS`), and a copy the person
// installed is found on PATH or in `known_install_paths`. The gateway, messaging platforms, cron and Kanban of Hermes
// are never started: only `hermes acp` runs.
pub(super) static HERMES: ProviderConfig = ProviderConfig {
    id: "hermes",
    tier: Tier::FirstClass,
    cli_command: "hermes",
    controller_type: ControllerType::Acp,
    app_server: None,
    launch_args: &["acp"],
    persistent_launch_args: None,
    resume_flag: None,
    session_id_field: "sessionId",
    styled_output_format: "acp",
    // Moves ~/.hermes: .env, config.yaml, skills, the session database and the sign-in.
    auth_config_dir_env_var: "HERMES_HOME",
    auth_dir_name: "hermes",
    history_native_subdir: None,
    // The pin holds: no install of optional packages at run time (the first start of a pip install runs pip for them).
    auth_extra_env: &[("HERMES_DISABLE_LAZY_INSTALLS", "1")],
    unset_env: &[],
    npm_package: "",
    pinned_version: super::pins::HERMES,
    base_url_env_var: None,
    supported_vendors: &["hermes"],
    // Not checked against a real session yet: the build's live check settles that Hermes loads AGENTS.md from the folder
    // it runs in.
    startup_instructions_filename: Some("AGENTS.md"),
    native_instruction_sources: &["AGENTS.md"],
    native_instruction_dirs: &[],
};
