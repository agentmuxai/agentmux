// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux update` (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md section 5): with a server running it asks that server;
//! with none it does the upgrade itself.

use super::*;
use crate::client::cmd_client;

/// `update`: with a server running, it does the upgrade (it asks the server, which does it and which decides whether this run is
/// the person's own); without one it does it itself, unless it was run in an agent's terminal (`in_an_agents_terminal`).
pub(super) fn cmd_update(paths: &DataPaths, args: &[String], check: bool, in_an_agents_terminal: bool) -> i32 {
    let before = running(paths).map(|s| s.pid);
    let code = update(paths, args, check, in_an_agents_terminal);
    // A run that changed nothing leaves the same server, which had its line when it was started.
    if let Some(now) = running(paths).filter(|s| Some(s.pid) != before) {
        logout_note::say(paths, now.pid);
    }
    code
}

fn update(paths: &DataPaths, args: &[String], check: bool, in_an_agents_terminal: bool) -> i32 {
    if running(paths).is_none() {
        return match winsvc_cli::service_target(&paths.channel) {
            Some((_, port, _)) if winsvc_cli::is_the_services_own_copy(&paths.channel) => cmd_update_service(paths, args, port, check, in_an_agents_terminal),
            // Another install's service of this channel is asked, as it always was.
            Some(_) => cmd_client(paths, "update", args),
            None => cmd_update_without_server(paths, args, check, in_an_agents_terminal),
        };
    }
    cmd_client(paths, "update", args)
}

/// A Windows service: its program folder is an administrator's, so the release is staged in the person's own folder (the same
/// downloads and checks), and the installed program's `service update --from` does the rest, as an administrator, with the copy it
/// makes of the staged release. Like the run with no server it is the person's own: from an agent's terminal it only looks (`--check`).
fn cmd_update_service(paths: &DataPaths, args: &[String], port: u16, check: bool, in_an_agents_terminal: bool) -> i32 {
    if in_an_agents_terminal && !check {
        warn!("this ran inside an agent's terminal and the service's upgrade needs the person at the terminal (and Windows' approval), so nothing was changed. The person runs `agentmux update` in their own terminal.");
        return 1;
    }
    let srv = match exe_dir().and_then(|d| find_srv_in(&d, None)) {
        Ok(srv) => srv,
        Err(e) => return fail(&e),
    };
    match run_update_offline(paths, &srv, port, args) {
        Ok(s) if s.code() == Some(agentmux_common::headless_upgrade::OFFLINE_STAGED_SERVICE_EXIT) => hand_to_service_update(paths),
        Ok(s) => s.code().unwrap_or(3),
        Err(e) => fail(&format!("cannot run {}: {e}", srv.display())),
    }
}

/// The release staged for the service (the folder `update --offline` named), given to the service's installed program. The name of
/// the folder is only a hint: the installed program takes it only from the updates folder and installs what it verifies.
fn hand_to_service_update(paths: &DataPaths) -> i32 {
    use agentmux_common::headless_upgrade::{SERVICE_STAGED_FILE, SERVICE_STAGING_DIR};
    let named = paths.data_dir.join("updates").join(SERVICE_STAGING_DIR).join(SERVICE_STAGED_FILE);
    let Some(folder) = std::fs::read_to_string(&named).ok().map(|s| PathBuf::from(s.trim())).filter(|p| p.is_absolute()) else {
        return fail("the release was staged, but where is not recorded. Run `agentmux update` again.");
    };
    tell!("Staged in {}. Installing it as the service (Windows asks for administrator approval).", folder.display());
    winsvc_cli::update_from_staged(&paths.channel, &folder)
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
