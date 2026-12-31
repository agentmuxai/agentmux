// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent's container is made with besides its mounts: its network mode, the name `host.docker.internal`, the
//! capabilities it does not get, and that no process in it can gain privileges.

use std::collections::HashMap;

use bollard::models::{ContainerInspectResponse, HostConfig, Mount};

/// The capabilities an agent container does not get. `NET_RAW` is the one that lets a process in it forge another
/// container's address on the shared network, and `NET_ADMIN` the one that lets it change its own (an address, a route, a
/// filter): what a gateway token is bound to is the address the container really has (`listener`, `gateway_fwd`), so neither is
/// left to a container. The rest of Docker's default set stays, as agents build and run things in them.
pub(crate) const AGENT_CAP_DROP: &[&str] = &["NET_RAW", "NET_ADMIN"];
/// The option that stops a process in an agent's container from gaining privileges through a setuid binary or a file capability. The
/// agent images run as a user that is not root and have no tool that needs it.
const NO_NEW_PRIVILEGES: &str = "no-new-privileges";
/// The label a container made with [`NO_NEW_PRIVILEGES`] carries. A runtime that does not list the option back would otherwise
/// have its container replaced at every start.
const NO_NEW_PRIVILEGES_LABEL: &str = "ai.agentmux.no-new-privileges";
/// What an existing container must already drop to be kept. `NET_ADMIN` is not in Docker's default set, so a container made
/// before it was named here lacks it already; recreating every agent's container for a name in a list would only stop its work.
const DRIFT_REQUIRED: &[&str] = &["NET_RAW"];

/// The host config of an agent's container: its mounts, no host network or privileged mode, the name `host.docker.internal`
/// resolvable, [`AGENT_CAP_DROP`] dropped, and no gaining of privileges.
pub(super) fn agent_host_config(mounts: Vec<Mount>) -> HostConfig {
    HostConfig {
        mounts: Some(mounts),
        // Security: no host network, no privileged mode.
        network_mode: Some("bridge".to_string()),
        // Lets the container reach agentmux-srv via `host.docker.internal` (`run_agent_turn`/`agent_io`
        // rewrite AGENTMUX_LOCAL_URL to it, #2939). Docker Desktop resolves the name itself; `host-gateway`
        // is what makes it resolve on native Linux's default bridge network. A no-op where it already does.
        extra_hosts: Some(vec!["host.docker.internal:host-gateway".to_string()]),
        cap_drop: Some(AGENT_CAP_DROP.iter().map(|c| c.to_string()).collect()),
        security_opt: Some(vec![NO_NEW_PRIVILEGES.to_string()]),
        ..Default::default()
    }
}

/// The labels a new agent container is made with: the agent it belongs to, and that it was made with [`NO_NEW_PRIVILEGES`].
pub(super) fn agent_container_labels(container_name: &str) -> Option<HashMap<String, String>> {
    let mut labels = super::status_source::agent_labels(container_name).unwrap_or_default();
    labels.insert(NO_NEW_PRIVILEGES_LABEL.to_string(), "1".to_string());
    Some(labels)
}

/// Whether an existing container was made with [`NO_NEW_PRIVILEGES`]. Docker cannot set it on a container that exists, so a container
/// made without it is recreated when it is started again (`container_drift`), never while it runs: a running agent keeps its work, and
/// its container is replaced at the next start. Inspect data with no `HostConfig` says nothing, and the container is left alone.
pub(super) fn keeps_no_new_privileges(details: &ContainerInspectResponse) -> bool {
    let Some(host_config) = details.host_config.as_ref() else { return true };
    if details.config.as_ref().and_then(|c| c.labels.as_ref()).is_some_and(|l| l.contains_key(NO_NEW_PRIVILEGES_LABEL)) {
        return true;
    }
    host_config.security_opt.as_deref().unwrap_or_default().iter().any(|o| o.trim().eq_ignore_ascii_case(NO_NEW_PRIVILEGES) || o.trim().eq_ignore_ascii_case("no-new-privileges:true"))
}

/// What Docker's inspect alone settles about [`DRIFT_REQUIRED`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NetRaw {
    /// Listed as dropped, and nothing in the answer gives it back.
    Dropped,
    /// Added back, or the container is privileged.
    Held,
    /// Not listed as dropped. Podman lists drops against its own default set, which has no `NET_RAW`, so a container
    /// that never had it looks like this there: only Podman's own inspect can say (`podman_caps`).
    Unlisted,
}

/// Whether `list` names `want`, itself or as one of `ALL`, with or without `CAP_`.
fn names(list: &[String], want: &str) -> bool {
    list.iter().any(|cap| {
        let cap = cap.to_ascii_uppercase();
        let cap = cap.strip_prefix("CAP_").unwrap_or(&cap);
        cap == want || cap == "ALL"
    })
}

/// Reads Docker's inspect answer. Docker cannot drop a capability from a container that exists, so one made before the
/// drop is recreated, as for the mounts and `extra_hosts` (`container_drift`).
pub(super) fn net_raw(details: &ContainerInspectResponse) -> NetRaw {
    let Some(host_config) = details.host_config.as_ref() else { return NetRaw::Unlisted };
    let added = host_config.cap_add.as_deref().unwrap_or_default();
    if host_config.privileged == Some(true) || DRIFT_REQUIRED.iter().any(|want| names(added, want)) {
        return NetRaw::Held;
    }
    let dropped = host_config.cap_drop.as_deref().unwrap_or_default();
    if DRIFT_REQUIRED.iter().all(|want| names(dropped, want)) {
        NetRaw::Dropped
    } else {
        NetRaw::Unlisted
    }
}

/// Whether the capability sets stated for a container lack [`DRIFT_REQUIRED`]. The bounding set is the limit on what
/// anything in the container can get, as root or not, so it has to be stated. Podman states no effective set for a
/// container run as a user other than root; one that is stated has to lack it too.
pub(super) fn sets_lack_net_raw(bounding: Option<&[String]>, effective: Option<&[String]>) -> bool {
    let has = |set: &[String]| DRIFT_REQUIRED.iter().any(|want| names(set, want));
    bounding.is_some_and(|set| !has(set)) && !effective.is_some_and(has)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_container_drops_net_raw_and_stays_unprivileged() {
        let host = agent_host_config(Vec::new());
        assert_eq!(host.cap_drop, Some(vec!["NET_RAW".to_string(), "NET_ADMIN".to_string()]));
        assert!(host.cap_add.is_none(), "nothing is added back");
        assert!(host.pid_mode.is_none() && host.ipc_mode.is_none() && host.userns_mode.is_none(), "no host namespace");
        assert_ne!(host.privileged, Some(true));
        assert_eq!(host.network_mode.as_deref(), Some("bridge"));
        assert!(host.extra_hosts.unwrap_or_default().iter().any(|h| h == "host.docker.internal:host-gateway"));
    }

    #[test]
    fn an_agent_container_cannot_gain_privileges_and_one_made_without_it_is_known() {
        assert_eq!(agent_host_config(Vec::new()).security_opt, Some(vec!["no-new-privileges".to_string()]));
        let with = |opts: Option<Vec<&str>>| ContainerInspectResponse {
            host_config: Some(HostConfig { security_opt: opts.map(|o| o.into_iter().map(String::from).collect()), ..Default::default() }),
            ..Default::default()
        };
        assert!(!keeps_no_new_privileges(&with(None)), "an older container has none");
        assert!(!keeps_no_new_privileges(&with(Some(vec!["seccomp=unconfined"]))), "another option is not this one");
        assert!(keeps_no_new_privileges(&with(Some(vec!["no-new-privileges"]))));
        assert!(keeps_no_new_privileges(&with(Some(vec!["seccomp=unconfined", "no-new-privileges:true"]))));
        assert!(keeps_no_new_privileges(&ContainerInspectResponse::default()), "no host config in the answer: left alone");
        // A runtime that does not list the option back: what a new container is made with still says it has it.
        let mut made = with(None);
        made.config = Some(bollard::models::ContainerConfig { labels: agent_container_labels("agentmux-a1"), ..Default::default() });
        assert!(keeps_no_new_privileges(&made), "kept, not replaced at every start");
    }

    #[test]
    fn docker_s_answer_says_dropped_only_when_the_drop_is_listed_and_not_undone() {
        let with = |cap_drop: Option<Vec<&str>>| ContainerInspectResponse {
            host_config: Some(HostConfig { cap_drop: cap_drop.map(|c| c.into_iter().map(String::from).collect()), ..Default::default() }),
            ..Default::default()
        };
        assert_eq!(net_raw(&with(None)), NetRaw::Unlisted, "an older container drops nothing");
        assert_eq!(net_raw(&with(Some(vec!["MKNOD"]))), NetRaw::Unlisted, "another capability is not this one");
        assert_eq!(net_raw(&with(Some(vec!["NET_RAW"]))), NetRaw::Dropped);
        assert_eq!(net_raw(&with(Some(vec!["CAP_NET_RAW", "MKNOD"]))), NetRaw::Dropped);
        assert_eq!(net_raw(&with(Some(vec!["ALL"]))), NetRaw::Dropped, "dropping everything includes it");
        assert_eq!(net_raw(&ContainerInspectResponse::default()), NetRaw::Unlisted, "no host config proves nothing");
    }

    /// The gateway's per-container guarantee rests on two things about an agent's container: it cannot take another's address
    /// (no `NET_RAW`, no `NET_ADMIN`), and it cannot reach the container runtime to make a container of its own on the
    /// agents network. AgentMux mounts no runtime socket into one.
    #[test]
    fn an_agent_container_is_given_no_runtime_socket_and_cannot_change_its_network() {
        use crate::backend::container::{cli_dir_mount, mounts::agent_home_mounts, ContainerMountSpec};
        let spec = ContainerMountSpec {
            claude_config_host_dir: Some("/home/u/.claude-acct".to_string()),
            workspace_host_dir: Some("/home/u/work".to_string()),
            ..Default::default()
        };
        let mut mounts = agent_home_mounts("agentmux-a1", &spec);
        mounts.push(cli_dir_mount("agentmux-a1"));
        assert!(!mounts.is_empty());
        let host = agent_host_config(mounts);
        for m in host.mounts.as_deref().unwrap_or_default() {
            for side in [m.source.as_deref().unwrap_or(""), m.target.as_deref().unwrap_or("")] {
                let side = side.to_ascii_lowercase();
                assert!(!side.contains("docker.sock") && !side.contains("podman.sock") && !side.contains("containerd.sock") && !side.ends_with("/run") && !side.ends_with("/var/run"), "{side}");
            }
        }
        assert!(host.binds.is_none(), "every mount is listed above");
        for cap in ["NET_RAW", "NET_ADMIN"] {
            assert!(AGENT_CAP_DROP.contains(&cap), "{cap}");
        }
        assert!(host.privileged != Some(true) && host.network_mode.as_deref() != Some("host"));
    }
}
