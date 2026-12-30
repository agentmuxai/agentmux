// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent asking to upgrade AgentMux: `RequestUpgrade`
//! (`docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md` §5.1, phase 4).
//!
//! A restart stops every agent and interrupts the user, and an agent can be
//! prompt-injected, so an agent's word alone never starts one:
//! - the user's own turn asked for it (`self_quit::gate_upgrade`: as for
//!   `QuitSelf`, but a Swarm broadcast doesn't count):
//!   the upgrade starts — the release is downloaded if it isn't yet, then
//!   AgentMux restarts once every agent has finished its turn;
//! - anything else is a sensitive request (`server/sensitive_handlers.rs`): the
//!   super agent decides, the person can veto the countdown, and the agent is
//!   told each step as an `[AgentMux]` note. When the countdown ends,
//!   `sagas/sensitive_runners.rs` starts the same upgrade.
//!
//! The prompt every window used to show for the second case is gone; `answer`,
//! `list` and `UpgradeRequest` below only serve any left from before.
//!
//! Either way the restart is already decided by then, so the launcher asks
//! nothing more (`crates/launcher/src/upgrade_restart.rs`), and only a release
//! the update check found, verified against GitHub's checksum, is installed:
//! the agent can't name a file or a URL.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::backend::mps::Broker;
use crate::backend::storage::store::Store;
use crate::backend::update::check::{self, AppUpdateStatus};

/// How long the flow waits for the download before giving up.
const DOWNLOAD_WAIT: Duration = Duration::from_secs(15 * 60);

/// An agent's request waiting for the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct UpgradeRequest {
    pub id: String,
    /// The agent that asked, by name.
    pub agent: String,
    pub reason: String,
    /// The release it would install.
    pub version: String,
    #[ts(type = "number")]
    pub asked_ms: u64,
    /// The asking agent's pane, to tell it the answer.
    #[serde(skip)]
    #[ts(skip)]
    pub block_id: String,
}

/// `app:upgraderequests`: the agents' upgrade requests waiting for the user.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct UpgradeRequestsEvent {
    pub requests: Vec<UpgradeRequest>,
}

/// The user's answer, relayed by the host (`POST /api/v1/host/upgrade_request`).
#[derive(Debug, Clone, Deserialize)]
pub struct UpgradeRequestAnswer {
    pub id: String,
    /// The release the prompt showed: Upgrade now installs only that one.
    pub version: String,
    /// Upgrade now (true) or Later (false).
    pub accept: bool,
}

/// What `RequestUpgrade` answers the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Outcome {
    /// The user's own turn asked: the upgrade is under way. `stopping`: what
    /// agents left running that the restart stops (`background_work`).
    Started {
        version: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        stopping: Vec<String>,
    },
    /// Asked for like any sensitive operation (`Sensitive`): the super agent decides, the person
    /// can veto the countdown. `review` says whom it went to; the agent hears the rest as notes.
    Requested { version: String, id: String, review: String },
    UpToDate { current: String },
    /// Nothing this AgentMux can install itself; `url` is where the user can.
    Unavailable { message: String, #[serde(skip_serializing_if = "Option::is_none")] url: Option<String> },
}

/// The release a request may install, or why there is none. `wanted` is the
/// version the agent named, if any: only the latest release can be installed.
pub fn installable(status: &AppUpdateStatus, wanted: Option<&str>) -> Result<String, Outcome> {
    match status.state.as_str() {
        "available" => {}
        "up-to-date" => return Err(Outcome::UpToDate { current: status.current.clone() }),
        "local-build" => {
            return Err(Outcome::Unavailable {
                message: "this is a development build (`task dev`), which runs from source; it doesn't upgrade itself".into(),
                url: status.url.clone(),
            })
        }
        _ => {
            return Err(Outcome::Unavailable {
                message: "AgentMux couldn't learn which release is the latest (GitHub didn't answer); try again in a few minutes".into(),
                url: None,
            })
        }
    }
    let latest = status.latest.clone().unwrap_or_default();
    // The rule the rest of the path rests on, stated here too: a release at or below this build is
    // not an upgrade, whoever built the status (a feed can name one after a pull, a stale copy or a
    // channel change). Only a person's explicit rollback replaces an install with an older one, and
    // an agent's request is not that (task #49105).
    if !crate::backend::update::check::is_newer(&latest, &status.current) {
        tracing::info!(
            offered = %latest,
            running = %status.current,
            "upgrade request: {latest} is not newer than {}; not installing it",
            status.current
        );
        return Err(Outcome::UpToDate { current: status.current.clone() });
    }
    if let Some(floor) = &status.install_first {
        return Err(Outcome::Unavailable {
            message: format!(
                "this AgentMux ({}) is older than {latest} can upgrade from; the user installs {floor} first, then upgrades",
                status.current
            ),
            url: Some(format!("https://github.com/agentmuxai/agentmux/releases/tag/v{floor}")),
        });
    }
    // A restart into an earlier release is under way (the check found a
    // newer one since): that one goes first.
    if let Some(d) = status.download.as_ref().filter(|d| matches!(d.state.as_str(), "waiting" | "restarting")) {
        if d.version != latest {
            return Err(Outcome::Unavailable {
                message: format!("AgentMux is already restarting into {}; ask again once it has", d.version),
                url: None,
            });
        }
    }
    if let Some(w) = wanted.map(|w| w.trim().trim_start_matches('v')).filter(|w| !w.is_empty()) {
        if w != latest {
            return Err(Outcome::Unavailable {
                message: format!("only the latest release, {latest}, can be installed"),
                url: status.url.clone(),
            });
        }
    }
    if !status.can_download {
        return Err(Outcome::Unavailable {
            message: format!(
                "this AgentMux ({}) can't upgrade itself to {latest} yet; the user can download it from the release page",
                status.install
            ),
            url: status.url.clone(),
        });
    }
    // Every request comes through here. The person's own press of the button does not: that one waits and asks them.
    if crate::identity::linux_keyring::is_locked() {
        return Err(Outcome::Unavailable { message: crate::backend::update::restart::KEYRING_LOCKED.into(), url: None });
    }
    Ok(latest)
}

static PENDING: Mutex<Vec<UpgradeRequest>> = Mutex::new(Vec::new());
static ASKING: Mutex<Option<crate::backend::user_attention::Asking>> = Mutex::new(None);

fn pending() -> std::sync::MutexGuard<'static, Vec<UpgradeRequest>> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The requests waiting for the user (`app.upgrade-requests`).
pub fn list() -> Vec<UpgradeRequest> {
    pending().clone()
}

fn publish(broker: &Arc<Broker>, mstore: &Arc<Store>) {
    let requests = list();
    let mut asking = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    *asking = requests.first().map(|r| {
        crate::backend::user_attention::Asking::start(
            broker,
            mstore,
            "",
            "upgrade",
            &format!("{} asks to upgrade AgentMux to {}", r.agent, r.version),
        )
    });
    drop(asking);
    broker
        .publish_event::<crate::backend::mps_events::AppUpgradeRequests>(&UpgradeRequestsEvent { requests }, vec![], 0);
}

/// Tell the agent in `block_id` something, as an `[AgentMux]` note.
pub(crate) fn tell(block_id: &str, text: &str) {
    let handler = crate::backend::reactive::get_global_handler();
    let Some(target) = handler
        .list_agents()
        .into_iter()
        .find(|r| r.block_id == block_id)
        .map(|r| r.uid.unwrap_or(r.agent_id))
    else {
        tracing::info!(block_id, "upgrade request: the asking agent isn't running to be told");
        return;
    };
    if let Err(e) = handler.deliver_system_note(&target, text) {
        tracing::info!(block_id, error = %e, "upgrade request: note not delivered");
    }
}

/// The user's answer to request `id`, for the release the prompt showed
/// (relayed by the host: `POST /api/v1/host/upgrade_request`). Upgrade now
/// answers every request for that release, since there is one AgentMux to
/// upgrade; if the update check has found a newer release since, it installs
/// nothing and the agent is told to ask again.
pub fn answer(broker: &Arc<Broker>, mstore: &Arc<Store>, id: &str, version: &str, accept: bool) -> Result<(), String> {
    // The person's click: a locked keyring is said to them, and the request is left to be answered after the unlock.
    if accept && crate::identity::linux_keyring::is_locked() {
        return Err(crate::backend::update::restart::KEYRING_LOCKED.into());
    }
    let latest = check::current_status().latest.unwrap_or_default();
    let (answered, stale): (Vec<UpgradeRequest>, bool) = {
        let mut p = pending();
        let Some(pos) = p.iter().position(|r| r.id == id && r.version == version) else {
            return Err("that upgrade request was already answered".into());
        };
        if accept && version == latest {
            let (same, other): (Vec<_>, Vec<_>) = std::mem::take(&mut *p).into_iter().partition(|r| r.version == version);
            *p = other;
            (same, false)
        } else {
            (vec![p.remove(pos)], accept)
        }
    };
    publish(broker, mstore);
    if stale {
        for r in &answered {
            tell(
                &r.block_id,
                &format!(
                    "[AgentMux] AgentMux has learned of a newer release ({latest}) since you asked to upgrade to {}; nothing was installed. Ask again if it's still wanted.",
                    r.version
                ),
            );
        }
        return Err(format!("a newer release, {latest}, came out since this request; nothing was installed"));
    }
    for r in &answered {
        let text = if accept {
            format!(
                "[AgentMux] The user approved upgrading AgentMux to {}. It downloads now, then AgentMux restarts after every agent finishes its turn; your session resumes afterwards.",
                r.version
            )
        } else {
            format!("[AgentMux] The user chose not to upgrade AgentMux to {} for now.", r.version)
        };
        tell(&r.block_id, &text);
    }
    if accept {
        start_upgrade(version.to_string(), answered.into_iter().map(|r| r.block_id).collect());
    }
    Ok(())
}

/// The user's own turn started the upgrade to `version`: requests for it
/// that were waiting are answered by that, and their agents told so.
pub fn resolve_started(broker: &Arc<Broker>, mstore: &Arc<Store>, version: &str) -> Vec<String> {
    let resolved: Vec<UpgradeRequest> = {
        let mut p = pending();
        let (same, other): (Vec<_>, Vec<_>) = std::mem::take(&mut *p).into_iter().partition(|r| r.version == version);
        *p = other;
        same
    };
    if resolved.is_empty() {
        return Vec::new();
    }
    publish(broker, mstore);
    for r in &resolved {
        tell(
            &r.block_id,
            &format!("[AgentMux] The user asked for the upgrade to {version} themselves; it is under way. Your request is answered by that."),
        );
    }
    resolved.into_iter().map(|r| r.block_id).collect()
}

/// Download `version` if it isn't yet, then restart once every agent has
/// finished its turn (the restart is already decided, so the launcher asks
/// nothing more). Only while
/// `version` is still the latest release: the download and restart take the
/// latest, so a newer one appearing meanwhile stops the flow. The agents in
/// `askers` (their panes) are told if it stops short, and why.
pub fn start_upgrade(version: String, askers: Vec<String>) {
    start_upgrade_with(version, askers, false);
}

/// [`start_upgrade`], with `now`: the restart does not wait for agents to finish their turns (Restart now).
pub fn start_upgrade_with(version: String, askers: Vec<String>, now: bool) {
    tokio::spawn(async move {
        let stop = |why: &str| {
            tracing::info!(version = %version, why, "upgrade request: stopped");
            for block_id in &askers {
                tell(block_id, &format!("[AgentMux] The upgrade to {version} stopped: {why}. Ask again if it's still wanted."));
            }
        };
        let still_latest = |s: &AppUpdateStatus| s.latest.as_deref() == Some(version.as_str());
        let ready = |s: &AppUpdateStatus| {
            s.download.as_ref().is_some_and(|d| d.version == version && d.state == "ready")
        };
        let busy = |s: &AppUpdateStatus| {
            s.download.as_ref().is_some_and(|d| matches!(d.state.as_str(), "waiting" | "restarting"))
        };
        let status = check::current_status();
        if let Some(d) = status.download.as_ref().filter(|_| busy(&status)) {
            // This release's restart is already under way; another's goes first.
            if d.version != version {
                stop(&format!("AgentMux is already restarting into {}", d.version));
            }
            return;
        }
        let newer = |s: &AppUpdateStatus| format!("a newer release, {}, came out", s.latest.clone().unwrap_or_default());
        if !still_latest(&status) {
            return stop(&newer(&status));
        }
        if !ready(&status) {
            if let Err(e) = crate::backend::update::download::start() {
                return stop(&format!("the download couldn't start ({e})"));
            }
            let deadline = tokio::time::Instant::now() + DOWNLOAD_WAIT;
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let s = check::current_status();
                if !still_latest(&s) {
                    return stop(&newer(&s));
                }
                if ready(&s) {
                    break;
                }
                if let Some(d) = s.download.as_ref().filter(|d| d.state == "failed") {
                    return stop(&format!("the download failed ({})", d.error.clone().unwrap_or_default()));
                }
                if s.download.is_none() || tokio::time::Instant::now() >= deadline {
                    return stop("the download didn't finish");
                }
            }
        }
        let s = check::current_status();
        if !still_latest(&s) {
            return stop(&newer(&s));
        }
        if let Err(e) = crate::backend::update::restart::start(now, askers.clone()) {
            stop(&format!("the restart couldn't start ({e})"));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(state: &str, can_download: bool) -> AppUpdateStatus {
        AppUpdateStatus {
            state: state.into(),
            current: "0.59.26".into(),
            latest: Some("0.59.27".into()),
            url: Some("https://github.com/agentmuxai/agentmux/releases/tag/v0.59.27".into()),
            notes: None,
            published_at: None,
            checked_ms: 1,
            install: if can_download { "windows-portable" } else { "windows-setup" }.into(),
            asset: None,
            can_download,
            download_blocked: None,
            download: None,
            install_first: None,
            behind: Vec::new(),
            upgrade_notice: None,
            rev: 0,
        }
    }

    #[test]
    fn only_the_latest_release_an_install_can_take_is_installable() {
        assert_eq!(installable(&status("available", true), None), Ok("0.59.27".into()));
        assert_eq!(installable(&status("available", true), Some("v0.59.27")), Ok("0.59.27".into()));
        assert!(matches!(
            installable(&status("available", true), Some("0.59.25")),
            Err(Outcome::Unavailable { .. })
        ));
        assert_eq!(installable(&status("up-to-date", true), None), Err(Outcome::UpToDate { current: "0.59.26".into() }));
        // An install AgentMux can't upgrade itself gets the release page.
        let Err(Outcome::Unavailable { message, url }) = installable(&status("available", false), None) else {
            panic!("expected unavailable")
        };
        assert!(message.contains("windows-setup"), "{message}");
        assert!(url.unwrap().ends_with("v0.59.27"));
        for state in ["local-build", "unknown"] {
            assert!(matches!(installable(&status(state, true), None), Err(Outcome::Unavailable { .. })), "{state}");
        }
        // A restart into an earlier release is under way: that one goes first.
        let mut busy = status("available", true);
        busy.download = Some(crate::backend::update::check::DownloadStatus {
            version: "0.59.26".into(),
            state: "restarting".into(),
            received: 1,
            total: 1,
            error: None,
            folder: None,
            installer: None,
            waiting_for: 0,
            waiting_on: Vec::new(),
            stopping: Vec::new(),
            not_confirmed_at: None,
            not_confirmed: None,
            ready_at: None,
        });
        let Err(Outcome::Unavailable { message, .. }) = installable(&busy, None) else { panic!("expected unavailable") };
        assert!(message.contains("already restarting into 0.59.26"), "{message}");
        // A locked keyring (Linux): a request is refused, saying what to do first.
        crate::identity::linux_keyring::fake::set_locked(true);
        let refused = installable(&status("available", true), None);
        crate::identity::linux_keyring::fake::set_locked(false);
        let Err(Outcome::Unavailable { message, .. }) = refused else { panic!("expected unavailable") };
        assert!(message.contains("unlock the keyring first"), "{message}");
        // Older than the release upgrades from: the floor version first.
        let mut old = status("available", false);
        old.install_first = Some("0.58.0".into());
        let Err(Outcome::Unavailable { message, url }) = installable(&old, None) else { panic!("expected unavailable") };
        assert!(message.contains("installs 0.58.0 first"), "{message}");
        assert!(url.unwrap().ends_with("/v0.58.0"));
    }

    #[test]
    fn a_request_for_an_older_or_equal_release_is_refused_whatever_the_status_says() {
        // A status whose state says "available" but whose release isn't newer (a stale status, or a
        // feed that named an older release): the request must not become an install.
        for (current, latest) in [("0.59.27", "0.59.26"), ("0.59.27", "0.59.27"), ("0.60.10", "0.60.10-rc1")] {
            let mut s = status("available", true);
            s.current = current.into();
            s.latest = Some(latest.into());
            assert_eq!(
                installable(&s, None),
                Err(Outcome::UpToDate { current: current.into() }),
                "{latest} vs {current}"
            );
            assert_eq!(
                installable(&s, Some(latest)),
                Err(Outcome::UpToDate { current: current.into() }),
                "{latest} vs {current}, asked by name"
            );
        }
    }

    #[test]
    fn upgrade_now_with_a_locked_keyring_says_so_and_keeps_the_request() {
        let request = UpgradeRequest { id: "locked-1".into(), agent: "a".into(), reason: "r".into(), version: "0.59.27".into(), asked_ms: 1, block_id: "b".into() };
        pending().push(request);
        crate::identity::linux_keyring::fake::set_locked(true);
        let store = Arc::new(Store::open_in_memory().unwrap());
        let said = answer(&Arc::new(Broker::new()), &store, "locked-1", "0.59.27", true);
        crate::identity::linux_keyring::fake::set_locked(false);
        assert_eq!(said.unwrap_err(), crate::backend::update::restart::KEYRING_LOCKED);
        assert!(list().iter().any(|r| r.id == "locked-1"), "still waiting for an answer");
        pending().retain(|r| r.id != "locked-1");
    }

    #[test]
    fn outcomes_read_as_the_tool_expects() {
        let r = serde_json::to_value(Outcome::Requested { version: "0.59.27".into(), id: "r2".into(), review: "the super agent has been asked".into() }).unwrap();
        assert_eq!(r, serde_json::json!({ "status": "requested", "version": "0.59.27", "id": "r2", "review": "the super agent has been asked" }));
        let v = serde_json::to_value(Outcome::Unavailable { message: "m".into(), url: None }).unwrap();
        assert_eq!(v, serde_json::json!({ "status": "unavailable", "message": "m" }));
    }
}
