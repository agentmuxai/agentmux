// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents open` with `host` and `view: true` (`POST /api/v1/agent/open_view`): puts a pane over an agent of another
//! computer on the caller's own window, through the same path `pane.open` takes for the caller (an agent's pane goes in
//! a tab of its own group, without the person's focus). The pane opens watching: a block's meta can't turn driving on
//! (driving is a person's click in the pane, remote-pane-drive.ts), so an agent can put a view on its person's screen
//! and never drive it (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §6, D4).
//!
//! Only a computer this one is paired with can be shown: pairing is the person's act (the Swarm's pairing panel).

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::backend::tower::peers::{Peer, Peers};

use super::AppState;

/// The route's body: the computer as `Agents list` names it (`name`, or `name/channel` when it runs several AgentMux
/// instances) and the agent on it.
#[derive(Debug, Deserialize)]
pub(crate) struct OpenViewReq {
    pub host: String,
    pub agent: String,
    /// The caller's own pane, as `pane.open` takes it: the view goes in that pane's tab (`handle_pane_open` checks it
    /// against the caller's token and replaces one that is not its own).
    #[serde(default)]
    pub block_id: Option<String>,
}

/// The paired computer `host` names: its name (any case) and, when given, its channel. Several of one name are
/// refused with what tells them apart, never guessed.
fn computer_named<'a>(computers: &'a [Peer], host: &str) -> Result<&'a Peer, String> {
    let (name, channel) = match host.trim().split_once('/') {
        Some((name, rest)) => (name.trim(), Some(rest.split('/').next().unwrap_or("").trim())),
        None => (host.trim(), None),
    };
    if name.is_empty() {
        return Err("Agents open view: name the computer in host".to_string());
    }
    let found: Vec<&Peer> = computers
        .iter()
        .filter(|p| p.computer && p.hostname.trim().eq_ignore_ascii_case(name))
        .filter(|p| channel.map_or(true, |c| c.is_empty() || p.channel.eq_ignore_ascii_case(c)))
        .collect();
    // Pairings made by a computer's list go before older ones by link that could not be told to be the same computer.
    let listed: Vec<&Peer> = found.iter().copied().filter(|p| !p.install_id.is_empty()).collect();
    let found = if listed.is_empty() { found } else { listed };
    match found.as_slice() {
        [] => Err(format!(
            "Agents open view: this computer is not paired with {name}. Its person pairs it from the Fleet pane (click one of its agents and paste the host's pairing link); nothing is shown until then."
        )),
        [one] => Ok(one),
        several => {
            let channels: Vec<&str> = several.iter().map(|p| p.channel.as_str()).collect();
            Err(format!("Agents open view: {name} is paired more than once ({}); say which with host \"{name}/<channel>\".", channels.join(", ")))
        }
    }
}

/// The block meta of a pane over `agent` of the paired computer `computer`: the same the Swarm's click gives it
/// (open-remote-pane.ts), and nothing that says driving. `provider` is the agent's provider as its feed named it: the
/// pane reads its transcript in that provider's format, so a pane that didn't know it would read a Codex or Gemini
/// agent's lines as Claude's.
fn view_meta(computer: &str, agent: &str, provider: Option<&str>) -> crate::backend::obj::MetaMapType {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("view".into(), json!("agent"));
    meta.insert("agentId".into(), json!(format!("remote:{computer}:{agent}")));
    meta.insert("remote:computer".into(), json!(computer));
    meta.insert("remote:agent".into(), json!(agent));
    meta.insert("agentName".into(), json!(agent));
    // A provider this build doesn't know has no format to give: the pane reads it as the default.
    if let Some((provider, config)) = provider.and_then(|p| crate::backend::providers::get_provider(p).map(|c| (p, c))) {
        meta.insert("agentProvider".into(), json!(provider));
        meta.insert("agentOutputFormat".into(), json!(config.styled_output_format));
    }
    meta
}

/// How long the open waits for the agent's feed to say which provider it is. A computer that is slow or away costs this
/// much, and the pane opens anyway (it shows "reconnecting" and reads the default format until it is open).
const PROVIDER_WAIT: std::time::Duration = std::time::Duration::from_secs(4);

/// The provider of `agent` on the paired computer `peer_id`, from the first snapshot of its feed, which is closed again
/// (the pane opens its own). None when the feed said nothing in time or ended.
async fn provider_of(peer_id: &str, agent: &str) -> Option<String> {
    let panes = crate::backend::remote_panes::pane::Panes::global();
    let pane = panes.open(peer_id, agent).ok()?;
    let deadline = tokio::time::Instant::now() + PROVIDER_WAIT;
    let found = loop {
        let facts = pane.facts();
        if !facts.provider.is_empty() {
            break Some(facts.provider);
        }
        let ended = matches!(facts.connection, Some(crate::backend::remote_panes::pane::Connection::Ended { .. }));
        if ended || tokio::time::Instant::now() >= deadline {
            break None;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    panes.close(peer_id, agent);
    found
}

fn refused(status: StatusCode, error: String) -> Response {
    (status, Json(json!({ "error": error }))).into_response()
}

/// `POST /api/v1/agent/open_view`.
pub(crate) async fn handle_agent_open_view(
    State(state): State<AppState>,
    grant: Option<axum::Extension<crate::backend::container::credential::ContainerGrant>>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<OpenViewReq>,
) -> Response {
    let agent = req.agent.trim();
    if agent.is_empty() {
        return refused(StatusCode::BAD_REQUEST, "Agents open view: name the agent in agent_id".to_string());
    }
    let computers = Peers::global().computers();
    let computer = match computer_named(&computers, &req.host) {
        Ok(c) => c,
        Err(e) => return refused(StatusCode::BAD_REQUEST, e),
    };
    let provider = provider_of(&computer.id, agent).await;
    let cmd = crate::backend::rpc_types::CommandPaneOpenData {
        view: "agent".to_string(),
        meta: Some(view_meta(&computer.id, agent, provider.as_deref())),
        split_reference_block_id: req.block_id.as_deref().map(str::trim).filter(|b| !b.is_empty()).map(str::to_string),
        ..Default::default()
    };
    // The same route as any pane an agent opens: its placement, its tab, no focus taken, and the person told.
    // A container agent's open takes this route too: the meta is srv's own, so its snapshot step (for files) is not asked.
    crate::server::http_open::open_pane_for(state, grant, caller, cmd, true).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(id: &str, hostname: &str, channel: &str, computer: bool) -> Peer {
        Peer {
            id: id.into(),
            hostname: hostname.into(),
            host: "192.0.2.2".into(),
            port: 1,
            fingerprint: String::new(),
            device_id: String::new(),
            paired_ms: 0,
            computer,
            channel: channel.into(),
            install_id: String::new(),
        }
    }

    #[test]
    fn a_computer_is_found_by_its_name_in_any_case_and_only_if_it_was_paired_to_watch() {
        let all = [peer("a", "Atrium", "stable", true), peer("t", "Tower", "stable", false)];
        assert_eq!(computer_named(&all, "atrium").unwrap().id, "a");
        // A Tower peer is not a computer to watch: nothing is shown of it.
        assert!(computer_named(&all, "Tower").unwrap_err().contains("not paired"));
        assert!(computer_named(&all, "greenroom").unwrap_err().contains("not paired"));
        assert!(computer_named(&all, "  ").unwrap_err().contains("name the computer"));
    }

    #[test]
    fn two_instances_of_one_host_are_told_apart_by_channel_never_guessed() {
        let all = [peer("s", "Atrium", "stable", true), peer("d", "Atrium", "dev", true)];
        let err = computer_named(&all, "Atrium").unwrap_err();
        assert!(err.contains("paired more than once") && err.contains("stable") && err.contains("dev"), "{err}");
        assert_eq!(computer_named(&all, "Atrium/dev").unwrap().id, "d");
        assert_eq!(computer_named(&all, "Atrium/stable/install").unwrap().id, "s");
        assert!(computer_named(&all, "Atrium/nightly").unwrap_err().contains("not paired"));
    }

    #[test]
    fn a_pairing_made_by_the_list_goes_before_an_older_one_by_link_of_the_same_name() {
        let by_list = |id: &str, install: &str| Peer { install_id: install.into(), ..peer(id, "Atrium", "stable", true) };
        let all = [peer("link", "Atrium", "stable", true), by_list("list", "i-1")];
        assert_eq!(computer_named(&all, "Atrium").unwrap().id, "list");
        assert_eq!(computer_named(&all, "Atrium/stable").unwrap().id, "list");
        // Two listed computers of one name stay two: never guessed between.
        let two = [by_list("one", "i-1"), by_list("two", "i-2")];
        assert!(computer_named(&two, "Atrium").unwrap_err().contains("paired more than once"));
    }

    #[test]
    fn the_pane_it_opens_names_the_computer_and_agent_and_says_nothing_of_driving() {
        let meta = view_meta("c1", "Korp", None);
        assert_eq!(meta["view"], json!("agent"));
        assert_eq!(meta["agentId"], json!("remote:c1:Korp"));
        assert_eq!(meta["remote:computer"], json!("c1"));
        assert_eq!(meta["remote:agent"], json!("Korp"));
        assert!(meta.keys().all(|k| !k.contains("driv") && !k.contains("send")), "{:?}", meta.keys().collect::<Vec<_>>());
        assert!(!meta.contains_key("agentProvider"), "no provider is known: the pane reads the default");
    }

    #[test]
    fn the_agents_provider_gives_the_pane_its_transcript_format() {
        let codex = view_meta("c1", "Pell", Some("codex"));
        assert_eq!(codex["agentProvider"], json!("codex"));
        assert_eq!(codex["agentOutputFormat"], json!("codex-json"));
        let claude = view_meta("c1", "Korp", Some("claude"));
        assert_eq!(claude["agentOutputFormat"], json!("claude-stream-json"));
        // A provider this build doesn't know is not guessed at.
        assert!(!view_meta("c1", "X", Some("no-such-provider")).contains_key("agentOutputFormat"));
    }

    /// A container agent holds a grant, which sends a file open through a snapshot step that refuses every view but
    /// the file ones. A view srv built itself from a paired computer is not a file: it skips that step.
    #[tokio::test]
    async fn a_container_agent_may_open_a_view_srv_built_but_not_one_it_wrote() {
        use crate::server::http_open::open_pane_for;
        let grant = || {
            Some(axum::Extension(crate::backend::container::credential::ContainerGrant {
                block_id: "no-such-block".into(),
                agent_token: None,
            }))
        };
        let view = || crate::backend::rpc_types::CommandPaneOpenData {
            view: "agent".to_string(),
            meta: Some(view_meta("c1", "Korp", None)),
            ..Default::default()
        };
        let state = crate::server::tests::test_state();
        let written = open_pane_for(state.clone(), grant(), None, view(), false).await;
        assert_eq!(written.status(), StatusCode::FORBIDDEN, "a request the container wrote still goes through the snapshot step");
        let built = open_pane_for(state, grant(), None, view(), true).await;
        assert_ne!(built.status(), StatusCode::FORBIDDEN, "the view srv built is not turned away as a file open");
    }
}
