// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux setup --check`: what this computer has for the first run, and what each thing the person wants to do first still
//! needs, as a list of steps with a status each (docs/specs/SPEC_FIRST_RUN_GUIDED_SETUP_2026_12_03.md, section 7: the fresh-machine
//! run reads this list instead of scraping a screen). It asks nothing and changes nothing. [`evaluate`] judges facts and has a test
//! for each rule; [`gather`] is the only part that looks at the machine.

use std::path::Path;

use agentmux_common::win32::NoWindow;
use clap::ValueEnum;
use serde::Serialize;

use super::doctor::{on_path, parse_version, NODE_MIN};

/// What the person wants to do first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Goal {
    /// Run an agent on this computer: git, Node and npm.
    Agent,
    /// Run agents in containers: a container engine that answers.
    Container,
}

/// Where a step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    /// Not on this computer.
    Missing,
    /// On this computer, older than what is needed.
    TooOld,
    /// On this computer, and it does not answer (a container engine that is installed and not running).
    NotWorking,
    /// Not enough free space for what the goal downloads.
    LowDisk,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    /// A fixed name the test script matches on: `git`, `node`, `npm`, `container_engine`, `disk`.
    pub id: &'static str,
    pub goal: Goal,
    pub status: Status,
    /// What was found, or what is wrong, in a sentence.
    pub detail: String,
    /// What to do about it, when there is something to do.
    pub fix: Option<String>,
}

/// What the machine had when asked. `None` is "not there" (or, for the engine, "not asked").
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub git: Option<String>,
    pub node: Option<String>,
    pub npm: Option<String>,
    /// `Ok(the engine in use)`, or `Err((what to tell the person, whether something was found that does not work))`.
    pub engine: Option<Result<String, (String, bool)>>,
    pub free_bytes: Option<u64>,
}

const GIB: u64 = 1024 * 1024 * 1024;
/// Free space a goal needs before it starts downloading: the harness CLIs and their packages; the agent image and what it unpacks.
const AGENT_DISK: u64 = 2 * GIB;
const CONTAINER_DISK: u64 = 10 * GIB;

fn step(id: &'static str, goal: Goal, status: Status, detail: impl Into<String>, fix: Option<&str>) -> Step {
    Step { id, goal, status, detail: detail.into(), fix: fix.map(str::to_string) }
}

/// The steps the goals need, in the order they are done.
pub fn evaluate(facts: &Facts, goals: &[Goal]) -> Vec<Step> {
    let mut out = Vec::new();
    if goals.contains(&Goal::Agent) {
        out.extend(agent_steps(facts));
    }
    if goals.contains(&Goal::Container) {
        out.push(match &facts.engine {
            Some(Ok(label)) => step("container_engine", Goal::Container, Status::Ok, label.clone(), None),
            Some(Err((why, true))) => step("container_engine", Goal::Container, Status::NotWorking, why.clone(), Some("start Docker Desktop (or your container engine), then run this again")),
            Some(Err((why, false))) => step("container_engine", Goal::Container, Status::Missing, why.clone(), Some("install Docker Desktop or Podman, then run this again")),
            None => step("container_engine", Goal::Container, Status::Missing, "not asked", None),
        });
    }
    let (need, goal) = if goals.contains(&Goal::Container) { (CONTAINER_DISK, Goal::Container) } else { (AGENT_DISK, Goal::Agent) };
    if !goals.is_empty() {
        out.push(match facts.free_bytes {
            Some(free) if free < need => step("disk", goal, Status::LowDisk, format!("{} GB free, the goal needs about {} GB", free / GIB, need / GIB), Some("free some space, then run this again")),
            Some(free) => step("disk", goal, Status::Ok, format!("{} GB free", free / GIB), None),
            None => step("disk", goal, Status::Ok, "free space not known", None),
        });
    }
    out
}

/// git, Node and npm, for running an agent on this computer.
fn agent_steps(facts: &Facts) -> Vec<Step> {
    let git = match &facts.git {
        Some(v) => step("git", Goal::Agent, Status::Ok, format!("git {v}"), None),
        None => step("git", Goal::Agent, Status::Missing, "git is not on this computer", Some("install git (git-scm.com, or your package manager), then run this again")),
    };
    let node = match facts.node.as_deref().map(|v| (v.trim_start_matches('v'), parse_version(v), parse_version(NODE_MIN))) {
        None => step("node", Goal::Agent, Status::Missing, "Node.js is not on this computer", Some(&format!("install Node.js {NODE_MIN} or newer (nodejs.org, or your package manager), then run this again"))),
        Some((v, Some(have), Some(need))) if have < need => step(
            "node",
            Goal::Agent,
            Status::TooOld,
            format!("Node.js {v} is older than the {NODE_MIN} that is the least any agent needs"),
            Some(&format!("install Node.js {NODE_MIN} or newer, then run this again")),
        ),
        Some((v, _, _)) => step("node", Goal::Agent, Status::Ok, format!("Node.js {v}"), None),
    };
    let npm = match &facts.npm {
        Some(v) => step("npm", Goal::Agent, Status::Ok, format!("npm {v}"), None),
        None => step("npm", Goal::Agent, Status::Missing, "npm is not on this computer (it comes with Node.js)", Some("install Node.js, which brings npm, then run this again")),
    };
    vec![git, node, npm]
}

/// Is every step done?
pub fn ready(steps: &[Step]) -> bool {
    steps.iter().all(|s| s.status == Status::Ok)
}

/// `git --version` and the like: the first word of the first line that starts with a digit (after a `v`).
fn version_of(program: &str) -> Option<String> {
    if !on_path(program.trim_end_matches(".cmd")) {
        return None;
    }
    let out = std::process::Command::new(program).arg("--version").no_window().stdin(std::process::Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let word = text.lines().next()?.split_whitespace().find(|w| w.trim_start_matches('v').chars().next().is_some_and(|c| c.is_ascii_digit()))?;
    Some(word.trim_start_matches('v').to_string())
}

/// The nearest folder at or above `dir` that exists, whose volume is the one the install would use.
fn existing_ancestor(dir: &Path) -> &Path {
    dir.ancestors().find(|d| d.exists()).unwrap_or(dir)
}

/// Whether a container engine's program or app is on this computer, running or not. A stopped engine on Linux or macOS has no socket
/// at any path the server looks at, which reads as "not found", so its install is looked for on its own: an installed engine that
/// is not running is a step to start it, not one to install it.
fn engine_installed() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<std::path::PathBuf> = std::env::split_paths(&path).collect();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(std::path::PathBuf::from);
    let program_files = std::env::var_os("ProgramFiles").map(std::path::PathBuf::from);
    engine_installed_in(&dirs, &usual_places(home.as_deref(), program_files.as_deref()), &|p| p.exists())
}

/// The places a container engine's program or app is installed to besides a folder on the PATH.
fn usual_places(home: Option<&std::path::Path>, program_files: Option<&std::path::Path>) -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let mut places: Vec<PathBuf> = ["/Applications/Docker.app", "/Applications/Podman Desktop.app", "/opt/podman/bin/podman", "/usr/local/bin/docker", "/usr/bin/docker", "/usr/bin/podman", "/snap/bin/docker"]
        .iter()
        .map(PathBuf::from)
        .collect();
    if let Some(home) = home {
        places.push(home.join("Applications/Docker.app"));
        places.push(home.join(".rd/bin/docker"));
    }
    if let Some(pf) = program_files {
        places.push(pf.join("Docker/Docker/Docker Desktop.exe"));
        places.push(pf.join("RedHat/Podman/podman.exe"));
    }
    places
}

/// [`engine_installed`] over the folders and places it is given, with `exists` saying what is there.
fn engine_installed_in(dirs: &[std::path::PathBuf], places: &[std::path::PathBuf], exists: &dyn Fn(&std::path::Path) -> bool) -> bool {
    let named = |dir: &std::path::Path, name: &str| exists(&dir.join(name)) || exists(&dir.join(format!("{name}.exe")));
    dirs.iter().any(|d| ["docker", "podman"].iter().any(|n| named(d, n))) || places.iter().any(|p| exists(p))
}

/// Look for a container engine the way the server does, and say what it found.
fn look_for_engine() -> Result<String, (String, bool)> {
    use agentmux_srv_core::backend::container::runtime;
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| (format!("cannot look for a container engine: {e}"), false))?;
    rt.block_on(runtime::connect(&runtime::Env::from_process()))
        .map(|c| c.label())
        .map_err(|m| (m.message(), m.tried.iter().any(|t| !t.why.starts_with("not found")) || engine_installed()))
}

/// Look at this machine for what `goals` ask.
pub fn gather(paths: &crate::DataPaths, goals: &[Goal]) -> Facts {
    Facts {
        git: version_of("git"),
        node: super::doctor::node_version(),
        npm: version_of(if cfg!(windows) { "npm.cmd" } else { "npm" }),
        engine: goals.contains(&Goal::Container).then(look_for_engine),
        free_bytes: agentmux_common::disk_space::volume_free_total_bytes(existing_ancestor(&paths.instance_dir)).map(|(free, _)| free),
    }
}

/// `agentmux setup --check [--json] [--goal ...]`: the steps for the goals (the agent goal when none is named), as lines or as
/// JSON. 0 when every step is done, 1 when something is left.
pub fn command(paths: &crate::DataPaths, json: bool, goals: &[Goal]) -> i32 {
    let goals: Vec<Goal> = if goals.is_empty() { vec![Goal::Agent] } else { goals.to_vec() };
    let steps = evaluate(&gather(paths, &goals), &goals);
    let ok = ready(&steps);
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": ok,
                "version": super::VERSION,
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "goals": goals,
                "steps": steps,
                // Id to status, flat, for a script that has no JSON tool (a machine with nothing on it).
                "statuses": steps.iter().map(|s| (s.id, s.status)).collect::<std::collections::BTreeMap<_, _>>(),
            })
        );
    } else {
        for s in &steps {
            let mark = if s.status == Status::Ok { "ok  " } else { "todo" };
            println!("{mark} {:<17} {}", s.id, s.detail);
            if let Some(fix) = &s.fix {
                println!("     {fix}");
            }
        }
    }
    if ok {
        0
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_there() -> Facts {
        Facts { git: Some("2.43.0".into()), node: Some("v22.1.0".into()), npm: Some("10.2.0".into()), engine: None, free_bytes: Some(50 * GIB) }
    }

    fn status_of(steps: &[Step], id: &str) -> Status {
        steps.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("no step {id}")).status
    }

    #[test]
    fn a_machine_with_everything_the_agent_goal_needs_is_ready() {
        let steps = evaluate(&all_there(), &[Goal::Agent]);
        assert_eq!(steps.iter().map(|s| s.id).collect::<Vec<_>>(), ["git", "node", "npm", "disk"], "in the order they are done");
        assert!(ready(&steps), "{steps:?}");
    }

    #[test]
    fn a_bare_machine_has_every_tool_to_do() {
        let steps = evaluate(&Facts { free_bytes: Some(50 * GIB), ..Default::default() }, &[Goal::Agent]);
        assert_eq!((status_of(&steps, "git"), status_of(&steps, "node"), status_of(&steps, "npm")), (Status::Missing, Status::Missing, Status::Missing));
        assert!(!ready(&steps));
        assert!(steps.iter().filter(|s| s.status != Status::Ok).all(|s| s.fix.is_some()), "each open step says what to do");
    }

    #[test]
    fn an_old_node_is_too_old_and_a_new_one_is_not() {
        let old = evaluate(&Facts { node: Some("v18.20.4".into()), ..all_there() }, &[Goal::Agent]);
        assert_eq!(status_of(&old, "node"), Status::TooOld);
        let edge = evaluate(&Facts { node: Some(format!("v{NODE_MIN}")), ..all_there() }, &[Goal::Agent]);
        assert_eq!(status_of(&edge, "node"), Status::Ok, "the least Node the panel asks for is enough");
    }

    #[test]
    fn an_engine_that_is_installed_but_not_running_is_found_by_its_program_or_app() {
        use std::path::{Path, PathBuf};
        let there = |paths: &'static [&'static str]| move |p: &Path| paths.iter().any(|q| Path::new(q) == p);
        let dirs = vec![PathBuf::from("/usr/bin"), PathBuf::from("/home/me/.local/bin")];
        let places = usual_places(Some(Path::new("/home/me")), None);
        assert!(!engine_installed_in(&dirs, &places, &there(&[])), "nothing there: install it");
        assert!(engine_installed_in(&dirs, &places, &there(&["/usr/bin/docker"])), "a docker program on the PATH");
        assert!(engine_installed_in(&dirs, &places, &there(&["/home/me/.local/bin/podman"])), "podman on the PATH");
        assert!(engine_installed_in(&dirs, &places, &there(&["/Applications/Docker.app"])), "the Docker Desktop app on a Mac, whose engine is stopped");
        assert!(engine_installed_in(&dirs, &places, &there(&["/home/me/Applications/Docker.app"])), "in the person's own Applications");
        assert!(engine_installed_in(&dirs, &places, &there(&["/usr/bin/docker.exe"])), "a Windows name");
        assert!(!engine_installed_in(&dirs, &places, &there(&["/usr/bin/dockerd-notes"])), "a file that only starts with the name is no engine");
        let windows = usual_places(None, Some(Path::new("C:/Program Files")));
        assert!(engine_installed_in(&[], &windows, &there(&["C:/Program Files/Docker/Docker/Docker Desktop.exe"])));
        // What a stopped engine means for the step: installed and not answering reads as "start it", not "install it".
        let stopped = evaluate(&Facts { engine: Some(Err(("Docker is installed and not running".into(), true))), ..all_there() }, &[Goal::Container]);
        assert_eq!(status_of(&stopped, "container_engine"), Status::NotWorking);
    }

    #[test]
    fn the_container_goal_needs_an_engine_that_answers_and_not_git() {
        let none = evaluate(&Facts { engine: Some(Err(("Container agents need Docker or Podman, and none answered.".into(), false))), ..all_there() }, &[Goal::Container]);
        assert_eq!(none.iter().map(|s| s.id).collect::<Vec<_>>(), ["container_engine", "disk"]);
        assert_eq!(status_of(&none, "container_engine"), Status::Missing);
        let stopped = evaluate(&Facts { engine: Some(Err(("Docker Desktop is not running".into(), true))), ..all_there() }, &[Goal::Container]);
        assert_eq!(status_of(&stopped, "container_engine"), Status::NotWorking);
        let up = evaluate(&Facts { engine: Some(Ok("Docker Desktop at npipe".into())), ..all_there() }, &[Goal::Container]);
        assert!(ready(&up), "{up:?}");
    }

    #[test]
    fn the_container_goal_asks_for_more_disk_than_the_agent_goal() {
        let tight = Facts { free_bytes: Some(5 * GIB), ..all_there() };
        assert_eq!(status_of(&evaluate(&tight, &[Goal::Agent]), "disk"), Status::Ok);
        let with_engine = Facts { engine: Some(Ok("Docker".into())), ..tight };
        assert_eq!(status_of(&evaluate(&with_engine, &[Goal::Container]), "disk"), Status::LowDisk);
    }

    #[test]
    fn both_goals_make_both_lists_and_no_goal_makes_none() {
        let both = evaluate(&Facts { engine: Some(Ok("Docker".into())), ..all_there() }, &[Goal::Agent, Goal::Container]);
        assert_eq!(both.iter().map(|s| s.id).collect::<Vec<_>>(), ["git", "node", "npm", "container_engine", "disk"]);
        assert!(evaluate(&all_there(), &[]).is_empty());
    }

    #[test]
    fn the_json_names_are_the_ones_the_test_script_reads() {
        let s = step("node", Goal::Agent, Status::TooOld, "old", None);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!((v["id"].as_str(), v["goal"].as_str(), v["status"].as_str()), (Some("node"), Some("agent"), Some("too_old")));
        assert_eq!(serde_json::to_value(Status::NotWorking).unwrap(), "not_working");
        assert_eq!(serde_json::to_value(Status::LowDisk).unwrap(), "low_disk");
    }

    #[test]
    fn the_statuses_are_flat_so_a_shell_script_can_read_them() {
        let steps = evaluate(&Facts { node: None, ..all_there() }, &[Goal::Agent]);
        let flat: std::collections::BTreeMap<_, _> = steps.iter().map(|s| (s.id, s.status)).collect();
        assert_eq!(serde_json::to_string(&flat).unwrap(), r#"{"disk":"ok","git":"ok","node":"missing","npm":"ok"}"#);
    }
}
