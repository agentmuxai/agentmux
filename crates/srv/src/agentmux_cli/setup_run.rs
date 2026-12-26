// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux setup`, as it is done: the checks, the questions ([`super::setup::plan`] decides what the answers come to), then
//! the settings, the start-at-login service, the server and the browser, with the words each step says. Split from `main.rs`,
//! which has the commands it calls.

use super::*;
use crate::client::cmd_client;

/// What setup starts from: the kept settings, else a first run's choices (`settings::read_for_setup`). Refused when a damaged
/// file leaves where secrets were kept unknown and there is nobody to ask (`settings::store_unknown`).
fn starting_settings(paths: &DataPaths, args: &setup::SetupArgs) -> Result<(settings::Settings, Option<String>), String> {
    let secrets = paths.state_dir.join("secrets");
    let ran = !settings::channel_never_ran(&paths.instance_dir, &paths.data_dir, &secrets, KEY_FILE_NAME);
    // Only a channel no server has run on takes the first run's store, so a server that has been using the default keeps its
    // store (through an upgrade too), and the secrets it holds are still found. A server kept apart in a folder of its own
    // (`--home`) keeps its secrets in files there, whatever the machine has: the keychain is the person's, one for every server
    // on the machine.
    let never_ran = settings::first_run_applies(data_home_override().is_some(), !ran);
    let damaged = settings::is_damaged(&paths.instance_dir);
    let files_hold = std::fs::read_dir(&secrets).is_ok_and(|mut entries| entries.next().is_some());
    let start = settings::read_for_setup(&paths.instance_dir, never_ran, args.secret_store, || {
        settings::store_to_start_from(files_hold, data_home_override().is_some(), || settings::first_run_store(args.srv_bin.as_deref()))
    })?;
    match settings::store_unknown(damaged, ran, files_hold, args.secret_store, setup::asks(args), start.0.secret_store) {
        Some(why) => Err(why),
        None => Ok(start),
    }
}

pub(super) fn cmd_setup(paths: &DataPaths, args: &setup::SetupArgs) -> i32 {
    if args.check {
        return super::first_run::command(paths, args.json, &args.goal);
    }
    let (current, files_because) = match starting_settings(paths, args) {
        Ok(s) => s,
        Err(e) => return fail(&e),
    };
    println!("Checking this computer");
    let checks = said(doctor::evaluate(&facts(paths, args.port.unwrap_or(current.port), args.srv_bin.as_deref(), args.web_dir.as_deref())));
    for line in doctor::lines(&checks) {
        println!("  {}", line.replace('\n', "\n  "));
    }
    if doctor::failed(&checks) {
        println!();
        warn!("fix the failures above, then run `agentmux setup` again.");
        return 1;
    }
    if let Some(refusal) = service_elsewhere(paths, "`setup` would replace or remove it") {
        return fail(&refusal);
    }
    let service_installed = service_here(paths).is_some();
    let asking = setup::asks(args);
    if asking {
        println!("\nA few questions. Press Enter to take the answer in brackets.");
    }
    let settings_file = paths.settings_file();
    let current_lan = reach::read(&paths.channel, &settings_file, |k| std::env::var(k).ok()).lan;
    let plan = match setup::plan(args, &current, service::manager().is_some(), service_installed, current_lan, &mut setup::Terminal) {
        Ok(p) => p,
        Err(e) => {
            println!();
            warn!("setup: {e}");
            return 2;
        }
    };
    if let Err(e) = answers_allowed(paths, args, current.secret_store, &plan.settings) {
        println!();
        warn!("setup: {e}");
        return 2;
    }
    println!("\nSetting up");
    // The one step here that can fail on what the person's own files hold comes first, while the server still runs.
    if let Some(on) = plan.lan.filter(|on| *on != current_lan) {
        if let Err(e) = set_lan(&settings_file, on) {
            return fail(&format!("cannot change the local network setting: {e}"));
        }
        println!("  Local network: {}.", if on { "on, other AgentMux computers here can find this one" } else { "off" });
    }
    // The server stops first, so the new choices and the service take effect at its next start. With none running there is
    // nothing to say.
    if plan.start && state::read(&paths.instance_dir).is_some() {
        println!("  Stopping the running server first, so the new choices take effect.");
        let code = cmd_stop(paths, false);
        if code != 0 {
            return code;
        }
    }
    if let Err(e) = settings::write(&paths.instance_dir, &plan.settings) {
        return fail(&format!("cannot write the settings: {e}"));
    }
    println!("  Port {}. Secrets are kept in {}.", plan.settings.port, if plan.settings.secret_store == settings::SecretStore::Keychain { "the keychain" } else { "owner-only files" });
    let home = match user_home() {
        Ok(h) => h,
        Err(e) => return fail(&e),
    };
    let left_undone = match apply_service(paths, &home, args, &plan, asking) {
        Ok(left) => left,
        Err(code) => return code,
    };
    let mut open_code = 0;
    if plan.start {
        println!();
        let start = setup_server_args(args);
        let code = cmd_start(paths, &start);
        if code != 0 {
            return code;
        }
        if plan.open {
            println!();
            open_code = cmd_client(paths, "open", &[]);
        }
    }
    say_what_happens_next(paths, &plan, open_code, files_because.as_deref());
    if open_code != 0 {
        open_code
    } else if left_undone {
        1
    } else {
        0
    }
}

/// What setup refuses once the answers are in, before anything is changed or stopped.
fn answers_allowed(paths: &DataPaths, args: &setup::SetupArgs, from: settings::SecretStore, to: &settings::Settings) -> Result<(), String> {
    if let Some(refusal) = port_refusal(to.port, running(paths).map(|s| [s.web_port, s.ws_port])) {
        return Err(refusal);
    }
    store_change_allowed(paths, args, from, to.secret_store)
}

/// The refusal for a port another program holds, asked before setup changes or stops anything: one typed as an answer has
/// not been looked at yet (#51461). `ours` are the running server's own two ports.
fn port_refusal(port: u16, ours: Option<[u16; 2]>) -> Option<String> {
    (doctor::port_free_for(port, ours) == Some(false)).then(|| format!("{}. Nothing was changed.", winsvc_plan::port_taken(port, "agentmux setup --port <port>")))
}

/// `network:lan_discovery` in the settings file this server reads, set in place: the file's comments and layout stay, and
/// the desktop app, which reads the same setting, sees the change.
fn set_lan(file: &Path, on: bool) -> Result<(), agentmux_common::settings_file::UpdateError> {
    const TEMPLATE: &str = include_str!("../../../../settings-template.jsonc");
    agentmux_common::settings_file::update(file, TEMPLATE, |values| {
        values.insert("network:lan_discovery".to_string(), serde_json::Value::Bool(on));
    })
}

/// [`setup::check_store_change`] for the server of `paths`: whether one has run there, and whether its secrets folder
/// holds anything.
fn store_change_allowed(paths: &DataPaths, args: &setup::SetupArgs, from: settings::SecretStore, to: settings::SecretStore) -> Result<(), String> {
    let secrets = paths.state_dir.join("secrets");
    let ran = !settings::channel_never_ran(&paths.instance_dir, &paths.data_dir, &secrets, KEY_FILE_NAME);
    let files_hold = std::fs::read_dir(&secrets).is_ok_and(|mut entries| entries.next().is_some());
    setup::check_store_change(args, from, to, ran, files_hold, &mut setup::Terminal)
}

/// The service step: install it, or remove it. `Ok(true)` when something asked for was left undone (the person has been told, and
/// the server still starts); `Err(code)` when setup cannot go on.
fn apply_service(paths: &DataPaths, home: &Path, args: &setup::SetupArgs, plan: &setup::Plan, asking: bool) -> Result<bool, i32> {
    // What did not go as asked, which the server's start does not stop: the exit code says so after everything else is done.
    let mut left_undone = false;
    if plan.service {
        match set_up_service(paths, home, asking) {
            Ok(Some(file)) => {
                println!("  The service is installed ({}): AgentMux starts at every login.", file.display());
                // A start says it by itself, and only to a person it holds for.
                if cfg!(target_os = "linux") && !plan.start {
                    println!("  To keep it running with no one logged in: loginctl enable-linger $USER");
                }
                // launchd starts an agent as it loads it (RunAtLoad), where systemd's enable leaves the unit stopped: with
                // --no-start the agent is unloaded again (its file stays, so the next login loads it).
                if !plan.start && cfg!(target_os = "macos") {
                    let _ = service::control(home, &paths.channel, "stop");
                }
            }
            Ok(None) => left_undone = args.service,
            Err(e) => return Err(fail(&e)),
        }
    } else {
        match service::remove(home, &paths.channel) {
            Ok(Some(file)) => println!("  The service is removed ({}): AgentMux no longer starts at login.", file.display()),
            Ok(None) => {}
            Err(e) => {
                // The server still starts: a service that could not be removed is said, and the exit code says it.
                println!("\n  The start-at-login service could not be removed: {e}\n");
                left_undone = true;
            }
        }
    }
    Ok(left_undone)
}

/// The closing block: how to open AgentMux, and where things are.
fn say_what_happens_next(paths: &DataPaths, plan: &setup::Plan, open_code: i32, files_because: Option<&str>) {
    println!("\nWhat happens next");
    // The keychain is what a first run takes wherever one works: files are said, with why, so no one finds out later.
    if let Some(why) = files_because.filter(|_| plan.settings.secret_store == settings::SecretStore::File) {
        tell!("  Secrets are kept in owner-only files, because {why}. `agentmux setup --secret-store keychain` chooses the keychain.");
    }
    if plan.open && open_code != 0 {
        tell!("  The browser step did not finish. Run `agentmux open` to try again, or `agentmux open --print` to get a line to open in your own browser (a server you reached over ssh has no screen to open one on).");
    } else if !plan.start {
        tell!("  Start it with `agentmux start`, then open it in your browser with `agentmux open`.");
    } else if !plan.open {
        tell!("  Open it in your browser any time with `agentmux open`.");
    } else {
        tell!("  To open it in your browser again, run `agentmux open`.");
    }
    // The choices that decide who can reach this computer are the desktop app's, and are said plainly, so no one finds out later.
    println!("  Who can reach this computer:");
    for line in reach::lines(&reach::read(&paths.channel, &paths.settings_file(), |k| std::env::var(k).ok()), &paths.settings_file()) {
        println!("    {line}");
    }
    tell!("  Models sign in where their command-line tools do: run the tool (for example `claude`) in a terminal pane once.");
    println!("  This server's settings, log, workspaces and windows are in:\n    {}", paths.instance_dir.display());
    tell!(
        "  Your agents, their memory, tasks, accounts and history are in the shared folder:\n    {}\n  It is common to every AgentMux on this machine. To keep this server apart from them, run it with `agentmux --home <folder> setup`.",
        paths.home_dir.display()
    );
}

/// Install the start-at-login service. `Ok(Some(file))`: it is installed. `Ok(None)`: it was not, the person has been told why and
/// how to put it right, and setup goes on without it (the server still starts). `Err`: something that stops setup.
fn set_up_service(paths: &DataPaths, home: &Path, asking: bool) -> Result<Option<PathBuf>, String> {
    let exe = match stable_exe() {
        Ok(exe) => exe,
        Err(e) => {
            println!("\nStart at every login was not set up.\n  {e}\n\nGoing on without it. The server still starts now.");
            return Ok(None);
        }
    };
    // On Windows the login task runs the program as the person, so a folder others can change is refused. A profile can carry an
    // entry for an account that no longer exists, which every folder inside it then inherits: offer to fix this folder.
    // Not a program outside the profile: the install refuses it whatever its permissions, and the folder is not theirs to change.
    let problem = service::task_program_in_profile(&exe, home).then(|| service::folder_problem(&exe)).flatten();
    if let Some(problem) = problem {
        println!("\n{}", service::folder_problem_words(&problem));
        let fixed = asking && {
            let mut terminal = setup::Terminal;
            setup::Ask::yes_no(&mut terminal, "Fix the folder's permissions now?\n  Only you, the system and the administrators will be able to use it. Nothing else changes.", true)
                && match service::fix_program_folder(&exe) {
                    Ok(()) if service::folder_problem(&exe).is_none() => {
                        println!("\n  The folder's permissions are fixed.\n");
                        true
                    }
                    Ok(()) => {
                        println!("\n  The permissions were changed, but another account can still open the folder.");
                        false
                    }
                    Err(e) => {
                        println!("\n  The permissions could not be changed: {e}");
                        false
                    }
                }
        };
        if !fixed {
            println!("\nTo fix the folder yourself, run this in a terminal, then run `agentmux setup` again:\n  {}", service::folder_fix_command(&problem));
            println!("\nGoing on without start at login. The server still starts now.");
            return Ok(None);
        }
    }
    match service::install(home, &exe, &paths.channel, &state::log_path(&paths.instance_dir), data_home_override().as_deref()) {
        Ok(file) => Ok(Some(file)),
        Err(e) => {
            // Whatever stopped the install, the server still starts: setup does not end with a one-line error and nothing running.
            println!("\nStart at every login was not set up.\n  {e}\n\nGoing on without it. The server still starts now.");
            Ok(None)
        }
    }
}

/// The flags of `setup` that name where the server's parts are.
fn setup_server_args(args: &setup::SetupArgs) -> ServerArgs {
    ServerArgs { srv_bin: args.srv_bin.clone(), web_dir: args.web_dir.clone(), ..ServerArgs::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(file: &Path) -> Option<bool> {
        Some(reach::read("stable", file, |_| None).lan)
    }

    #[test]
    fn the_local_network_is_set_in_place_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(&file, "// my settings\n{\n    \"term:fontsize\": 17\n}\n").unwrap();
        set_lan(&file, true).unwrap();
        assert_eq!(setting(&file), Some(true));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("// my settings") && text.contains("\"term:fontsize\": 17"), "the file's own lines stay: {text}");
        set_lan(&file, false).unwrap();
        assert_eq!(setting(&file), Some(false));
    }

    #[test]
    fn a_missing_settings_file_is_made_and_a_broken_one_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config").join("settings.json");
        set_lan(&file, true).unwrap();
        assert_eq!(setting(&file), Some(true));
        let broken = dir.path().join("broken.json");
        std::fs::write(&broken, "{ not json").unwrap();
        assert!(set_lan(&broken, true).is_err());
        assert_eq!(std::fs::read_to_string(&broken).unwrap(), "{ not json", "a file with a mistake in it is not replaced");
    }

    /// A port typed at setup's question is looked at before anything is stopped or saved (#51461).
    #[test]
    fn a_port_another_program_holds_is_refused_and_the_servers_own_are_not() {
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let taken = held.local_addr().unwrap().port();
        let words = port_refusal(taken, Some([7380, 7381])).expect("another program holds it");
        assert!(words.contains(&taken.to_string()) && words.contains("Nothing was changed"), "{words}");
        assert_eq!(port_refusal(7380, Some([7380, 7381])), None, "the running server's own ports");
    }
}
