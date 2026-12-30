// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::{Tier, ControllerType, ProviderConfig};

// DeepSeek Harness (`dsh`): `dsh --profile acp` speaks ACP over stdio. A
// prerelease upstream (breaking changes promised), listed as a standard harness. It
// runs signed out until a prompt needs DEEPSEEK_API_KEY. Checked against
// 0.2.0-rc.2 on 2026-10-14 (SPEC_NINE_NEW_HARNESSES_2026_10_14.md §7.6) and read again at 0.2.2-rc.1 on
// 2026-11-08: the same ACP surface (`initialize` offers `sessionCapabilities.resume`, no `loadSession`,
// http MCP only), so a session is taken back with `session/resume` (blockcontroller/acp.rs).
// Its seeded profile still names the retired `deepseek-v4-flash` compatibility id at 0.2.2-rc.5 and 0.3.0-rc.2, while
// its model catalog offers `deepseek-flash` (DeepSeek V4.1 Flash) and `deepseek-v4-pro`: AgentMux writes
// `deepseek-flash` as the ACP profile's model default in the agent home's cordis.patch.yml
// (blockcontroller/acp_prelaunch.rs), leaving the harness's own model list (and the pro choice) intact.
pub(super) static DSH: ProviderConfig = ProviderConfig {
    id: "dsh",
    tier: Tier::FirstClass,
    cli_command: "dsh",
    controller_type: ControllerType::Acp,
    app_server: None,
    launch_args: &["--profile", "acp"],
    persistent_launch_args: None,
    resume_flag: None,
    session_id_field: "sessionId",
    styled_output_format: "acp",
    // Moves ~/.dsh: profiles, sessions, credentials. The session-log upload
    // is turned off by a patch in it (blockcontroller/acp_prelaunch.rs).
    // On Windows that pre-launch step fills an unset DSH_PERMISSION_MODE so
    // the shell can spawn: the restricted token makes Node refuse. A mode
    // already set is kept.
    auth_config_dir_env_var: "DSH_HOME",
    auth_dir_name: "dsh",
    history_native_subdir: None,
    auth_extra_env: &[("DSH_TELEMETRY_DISABLED", "1")],
    unset_env: &[],
    npm_package: "@deepseek-ai/dsh",
    pinned_version: super::pins::DSH,
    base_url_env_var: None,
    supported_vendors: &["deepseek"],
    startup_instructions_filename: Some("AGENTS.md"),
    native_instruction_sources: &["AGENTS.md", "CLAUDE.md"],
    native_instruction_dirs: &[],
};
