// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the helper asks the server, behind a trait so its flow is tested without a network.

use agentmux_local_proof::sync::{Entry, LoopbackClient};

use super::browser;

/// The parts of the App health answer the tray uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    pub status: String,
    pub working: u64,
}

impl Health {
    pub fn from_json(v: &serde_json::Value) -> Health {
        Health {
            status: v["status"].as_str().unwrap_or("ok").to_string(),
            working: v["agents"]["working"].as_u64().unwrap_or(0),
        }
    }

    pub fn degraded(&self) -> bool {
        self.status == "degraded"
    }
}

/// A release download as `AppUpdateStatus.download` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateDownload {
    pub version: String,
    /// `downloading`, `unpacking`, `ready`, `failed`, `waiting` or `restarting`.
    pub state: String,
    pub error: Option<String>,
}

/// The parts of the App update-status answer the tray uses.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateStatus {
    /// `up-to-date`, `available`, `local-build` or `unknown`.
    pub state: String,
    pub latest: Option<String>,
    pub can_download: bool,
    pub download_blocked: Option<String>,
    pub download: Option<UpdateDownload>,
}

impl UpdateStatus {
    pub fn from_json(v: &serde_json::Value) -> UpdateStatus {
        let text = |x: &serde_json::Value| x.as_str().filter(|s| !s.is_empty()).map(str::to_string);
        let download = text(&v["download"]["version"]).and_then(|version| {
            let state = text(&v["download"]["state"])?;
            Some(UpdateDownload { version, state, error: text(&v["download"]["error"]) })
        });
        UpdateStatus {
            state: text(&v["state"]).unwrap_or_default(),
            latest: text(&v["latest"]).map(|s| s.trim_start_matches('v').to_string()),
            can_download: v["can_download"].as_bool().unwrap_or(false),
            download_blocked: text(&v["download_blocked"]),
            download,
        }
    }

    /// Whether a restart into this version is under way (`waiting` or `restarting`).
    pub fn updating_version(&self) -> Option<&str> {
        self.download
            .as_ref()
            .filter(|d| matches!(d.state.as_str(), "waiting" | "restarting"))
            .map(|d| d.version.as_str())
    }
}

/// What the server's `/auth/update` answer to `upgrade` means for the tray.
pub fn update_answer(v: &serde_json::Value) -> Result<(), String> {
    let answer = &v["answer"];
    match answer["result"].as_str().unwrap_or("") {
        "started" => Ok(()),
        "requested" => Err("The upgrade was requested; approve it in the page or run `agentmux update`.".to_string()),
        "unavailable" | "not_person" => Err(answer["message"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("Could not start the update.")
            .to_string()),
        "up_to_date" => Err(format!("Already up to date (v{}).", answer["current"].as_str().unwrap_or("?"))),
        _ => Err("Could not start the update.".to_string()),
    }
}

pub trait Auth: Send + Sync {
    fn sign_in_url(&self, code: &str) -> String;
    fn mint_code(&self) -> Result<String, String>;
    fn entry(&self, code: &str) -> Result<Entry, String>;
    fn answer(&self, code: &str, accept: bool) -> Result<bool, String>;
    fn health(&self) -> Result<Health, String>;
    fn update_status(&self) -> Result<UpdateStatus, String>;
    fn start_update(&self, version: &str) -> Result<(), String>;
    fn shutdown(&self) -> Result<bool, String>;
    fn open_browser(&self, url: &str) -> Result<(), String>;
}

/// The real server, over the signed local-proof channel: the key is read from the key file only to
/// prove the channel, never sent as a header or a query.
pub struct LoopbackAuth {
    client: LoopbackClient,
}

impl LoopbackAuth {
    pub fn connect(port: u16, key: &str) -> Result<LoopbackAuth, String> {
        Ok(LoopbackAuth { client: LoopbackClient::connect(port, key)? })
    }
}

impl Auth for LoopbackAuth {
    fn sign_in_url(&self, code: &str) -> String {
        self.client.sign_in_url(code)
    }

    fn mint_code(&self) -> Result<String, String> {
        self.client.mint_code()
    }

    fn entry(&self, code: &str) -> Result<Entry, String> {
        self.client.entry(code)
    }

    fn answer(&self, code: &str, accept: bool) -> Result<bool, String> {
        self.client.answer(code, accept)
    }

    fn health(&self) -> Result<Health, String> {
        self.client.health().map(|v| Health::from_json(&v))
    }

    fn update_status(&self) -> Result<UpdateStatus, String> {
        self.client.update_status().map(|v| UpdateStatus::from_json(&v))
    }

    fn start_update(&self, version: &str) -> Result<(), String> {
        let v = self.client.start_update(version)?;
        update_answer(&v)
    }

    fn shutdown(&self) -> Result<bool, String> {
        self.client.shutdown()
    }

    fn open_browser(&self, url: &str) -> Result<(), String> {
        browser::open_browser(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_reads_the_status_and_working_count() {
        let v = serde_json::json!({ "status": "degraded", "agents": { "working": 3 } });
        let h = Health::from_json(&v);
        assert_eq!(h, Health { status: "degraded".into(), working: 3 });
        assert!(h.degraded());
        assert!(!Health::from_json(&serde_json::json!({ "status": "ok" })).degraded());
        assert_eq!(Health::from_json(&serde_json::json!({})).working, 0);
    }

    #[test]
    fn update_status_reads_the_release_and_the_staged_download() {
        let v = serde_json::json!({
            "state": "available",
            "current": "0.60.88",
            "latest": "0.60.89",
            "can_download": true,
            "download": { "version": "0.60.89", "state": "ready", "waiting_for": 0 }
        });
        let s = UpdateStatus::from_json(&v);
        assert_eq!(s.state, "available");
        assert_eq!(s.latest.as_deref(), Some("0.60.89"));
        assert!(s.can_download);
        assert!(s.download_blocked.is_none());
        assert_eq!(s.download.as_ref().map(|d| d.state.as_str()), Some("ready"));
        assert!(s.updating_version().is_none());
        let waiting = serde_json::json!({
            "state": "available",
            "latest": "0.60.89",
            "can_download": true,
            "download": { "version": "0.60.89", "state": "waiting" }
        });
        assert_eq!(UpdateStatus::from_json(&waiting).updating_version(), Some("0.60.89"));
        let blocked = serde_json::json!({ "state": "available", "latest": "v0.60.89", "can_download": false, "download_blocked": "a service" });
        let s = UpdateStatus::from_json(&blocked);
        assert_eq!(s.latest.as_deref(), Some("0.60.89"));
        assert_eq!(s.download_blocked.as_deref(), Some("a service"));
        assert!(s.download.is_none());
        assert_eq!(UpdateStatus::from_json(&serde_json::json!({})), UpdateStatus::default());
    }

    #[test]
    fn the_update_answer_turns_a_refusal_into_its_reason() {
        assert_eq!(update_answer(&serde_json::json!({ "answer": { "result": "started", "version": "0.60.89" } })), Ok(()));
        assert_eq!(
            update_answer(&serde_json::json!({ "answer": { "result": "unavailable", "message": "run `agentmux update`" } })),
            Err("run `agentmux update`".to_string())
        );
        assert_eq!(
            update_answer(&serde_json::json!({ "answer": { "result": "not_person", "message": "not the person" } })),
            Err("not the person".to_string())
        );
        assert!(update_answer(&serde_json::json!({ "answer": { "result": "up_to_date", "current": "0.60.89" } })).unwrap_err().contains("0.60.89"));
        assert!(update_answer(&serde_json::json!({ "answer": { "result": "requested", "version": "0.60.89" } })).is_err());
        assert_eq!(update_answer(&serde_json::json!({})), Err("Could not start the update.".to_string()));
    }
}
