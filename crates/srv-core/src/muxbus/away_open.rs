// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away: the cloud's word that a browser is waiting for one of the account's computers. It arrives on the connection
//! `cloud_subscriber` already holds and names a session and a computer, nothing else; srv's connector decides whether to join.

use std::sync::OnceLock;

use serde::Deserialize;
use tokio::sync::broadcast;

/// The body of the cloud's `remote.session.open`: a paired browser asks to watch an agent on one of the account's computers.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AwayOpen {
    pub session_id: String,
    pub computer_id: String,
}

fn channel() -> &'static broadcast::Sender<AwayOpen> {
    static OPENS: OnceLock<broadcast::Sender<AwayOpen>> = OnceLock::new();
    OPENS.get_or_init(|| broadcast::channel(16).0)
}

/// Pass one on. With nobody listening it is dropped: the browser stops waiting on its own.
pub fn announce(open: AwayOpen) {
    let _ = channel().send(open);
}

pub fn listen() -> broadcast::Receiver<AwayOpen> {
    channel().subscribe()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_the_clouds_field_names() {
        let open: AwayOpen = serde_json::from_str(r#"{"type":"remote.session.open","sessionId":"s","computerId":"c"}"#).unwrap();
        assert_eq!(open, AwayOpen { session_id: "s".to_string(), computer_id: "c".to_string() });
    }

    #[tokio::test]
    async fn a_listener_hears_what_is_announced_after_it_began() {
        let mut heard = listen();
        let open = AwayOpen { session_id: "s".to_string(), computer_id: "c".to_string() };
        announce(open.clone());
        let got = tokio::time::timeout(std::time::Duration::from_secs(1), heard.recv()).await.expect("heard").unwrap();
        assert_eq!(got, open);
    }
}
