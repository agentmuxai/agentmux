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

pub trait Auth: Send + Sync {
    fn sign_in_url(&self, code: &str) -> String;
    fn mint_code(&self) -> Result<String, String>;
    fn entry(&self, code: &str) -> Result<Entry, String>;
    fn answer(&self, code: &str, accept: bool) -> Result<bool, String>;
    fn health(&self) -> Result<Health, String>;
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
}
