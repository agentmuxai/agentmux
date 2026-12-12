// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where an imported or moved agent runs here (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER section 7.4, step F of the build).
//!
//! An agent keeps the runtime it had: a container agent arrives as a container agent and a native one as a native one. A change
//! of runtime is never implied: it takes the explicit `runtime` argument (`import`) or the signed offer's `runtime` (`move`),
//! which the person at the destination is shown. A container arrives with this computer's current agent image and its default
//! limits; its volume is made at its first start, and its Personal Memory goes into the record the container's memory folder is
//! filled from, as for any agent.

use super::AppState;

/// The runtime names on the wire.
pub(crate) const NATIVE: &str = "native";
pub(crate) const CONTAINER: &str = "container";

/// Where the agent will run, judged once by the caller: Docker is asked with an `await`, which the planning is not.
pub(crate) struct Where {
    pub container: bool,
    /// Whether a container can be made here, or why not. Only asked when `container`.
    pub docker: Result<(), String>,
}

impl Where {
    /// Where an agent runs when a container is not wanted: nothing to ask.
    pub(crate) fn native() -> Self {
        Self { container: false, docker: Ok(()) }
    }

    /// Where the agent will run here, asking the container runtime only when a container is wanted.
    pub(crate) async fn decide(state: &AppState, container: bool) -> Self {
        if !container {
            return Self::native();
        }
        Self { container, docker: state.container_manager.get_or_explain().await.map(|_| ()) }
    }

    /// What stops the agent running where it was asked to.
    pub(crate) fn blockers(&self, harness: &str) -> Vec<String> {
        let mut out = Vec::new();
        if !self.container {
            return out;
        }
        if let Err(why) = &self.docker {
            out.push(format!("it runs in a container, and this computer cannot make one: {why}"));
        }
        if !super::super::container::has_container_image(harness) {
            out.push(format!("it would run in a container, and there is no container build for {harness}, so a {harness} agent runs on the computer itself"));
        }
        out
    }

    pub(crate) fn name(&self) -> &'static str {
        name(self.container)
    }
}

pub(crate) fn name(container: bool) -> &'static str {
    if container { CONTAINER } else { NATIVE }
}

/// The definition's `agent_type`, `environment` and `container_image` for where the agent runs. A container gets this computer's
/// current agent image, never the source's: the image is the destination's to choose.
pub(crate) fn agent_type(container: bool) -> &'static str {
    if container { "container" } else { "host" }
}

pub(crate) fn environment(container: bool) -> &'static str {
    if container { "docker" } else { "" }
}

pub(crate) fn image(container: bool) -> String {
    if container { crate::backend::container::image::DEFAULT_AGENT_IMAGE.to_string() } else { String::new() }
}

/// Whether the agent runs in a container here: what `asked` says (`native`, `host` or `container`), else how the archive's
/// definition ran (`agent_type`).
pub(crate) fn wants_container(agent_type: &str, asked: Option<&str>) -> Result<bool, String> {
    match asked.map(str::trim).filter(|r| !r.is_empty()) {
        None => Ok(crate::backend::runtime_adapter::RuntimeKind::of_agent_type(agent_type).is_container()),
        Some("native" | "host") => Ok(false),
        Some("container") => Ok(true),
        Some(other) => Err(format!("runtime {other:?}: use native or container")),
    }
}

/// What the person at the destination reads of where the agent will run, in the words of the consent.
pub(crate) fn runs_line(runtime: &str) -> String {
    if runtime == CONTAINER {
        "in a container on this computer (its own volume; this computer's agent image and default limits)".to_string()
    } else {
        // The native sentence of the remote-view spec, section 5.1: a native agent is not boxed.
        "natively on this computer: a native agent runs commands on this computer, as this computer's user".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_keeps_its_runtime_unless_one_is_asked_for() {
        assert_eq!(wants_container("container", None), Ok(true));
        assert_eq!(wants_container("host", None), Ok(false));
        assert_eq!(wants_container("standalone", Some("")), Ok(false));
        assert_eq!(wants_container("host", Some("container")), Ok(true));
        assert_eq!(wants_container("container", Some("native")), Ok(false));
        assert_eq!(wants_container("container", Some("host")), Ok(false));
        assert!(wants_container("host", Some("vm")).is_err());
    }

    #[test]
    fn a_container_needs_docker_and_an_image_for_its_harness() {
        assert!(Where::native().blockers("codex").is_empty());
        let here = Where { container: true, docker: Ok(()) };
        assert!(here.blockers("claude").is_empty());
        assert!(here.blockers("codex").is_empty(), "Codex has a container build: its CLI is installed into the agent's volume");
        assert_eq!(here.blockers("gemini").len(), 1);
        let none = Where { container: true, docker: Err("Docker is not running".into()) };
        let said = none.blockers("claude");
        assert_eq!(said.len(), 1);
        assert!(said[0].contains("Docker is not running"));
    }

    #[test]
    fn the_consent_names_a_native_agent_for_what_it_is() {
        assert!(runs_line(NATIVE).contains("runs commands on this computer"));
        assert!(runs_line(CONTAINER).starts_with("in a container"));
    }
}
