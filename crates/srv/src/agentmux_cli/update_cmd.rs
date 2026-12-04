// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux update` (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md section 5): with a server running it asks that server;
//! with none it does the upgrade itself.

use super::*;

/// `update`: with a server running, it does the upgrade (it asks the server, which does it and which decides whether this run is
/// the person's own); without one it does it itself, unless it was run in an agent's terminal (`in_an_agents_terminal`).
pub(super) fn cmd_update(paths: &DataPaths, args: &[String], check: bool, in_an_agents_terminal: bool) -> i32 {
    if running(paths).is_none() && winsvc_cli::service_target(&paths.channel).is_none() {
        return cmd_update_without_server(paths, args, check, in_an_agents_terminal);
    }
    cmd_client(paths, "update", args)
}

/// No server runs, so no agent does either, and there is no server to ask whether this run is the person's own. A run in an
/// agent's terminal (a desktop's, say) is not: it only looks (`--check`). The person's own run asks and downloads in
/// `agentmux-srv update --offline`, which leaves the plan, and the switch is carried out here: this program is the version
/// that is being replaced, as the helper is.
fn cmd_update_without_server(paths: &DataPaths, args: &[String], check: bool, in_an_agents_terminal: bool) -> i32 {
    if in_an_agents_terminal && !check {
        warn!("this ran inside an agent's terminal and no server is running to ask the person through, so nothing was changed. The person runs `agentmux update` in their own terminal.");
        return 1;
    }
    let bin_dir = match exe_dir() {
        Ok(d) => d,
        Err(e) => return fail(&e),
    };
    let Some(base) = bin_dir.parent().and_then(Path::parent).map(Path::to_path_buf) else {
        tell!("{}", uninstall::update_text(&paths.channel, DEFAULT_CHANNEL));
        return 0;
    };
    let srv = match find_srv_in(&bin_dir, None) {
        Ok(srv) => srv,
        Err(e) => return fail(&e),
    };
    let port = settings::read(&paths.instance_dir).map_or(settings::DEFAULT_PORT, |s| s.port);
    match run_update_offline(paths, &srv, port, args) {
        Ok(s) if s.code() == Some(agentmux_common::headless_upgrade::OFFLINE_STAGED_EXIT) => {
            upgrade_apply::run_here(paths, &base.join(upgrade_apply::UPGRADE_DIR).join(upgrade_apply::PLAN_FILE))
        }
        Ok(s) => s.code().unwrap_or(3),
        Err(e) => fail(&format!("cannot run {}: {e}", srv.display())),
    }
}
