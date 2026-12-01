// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The canary test of docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.3:
//! values seeded into an agent's transcript on the host never reach a paired viewer, over the real pinned listener
//! (`two_srv`), in the feed's snapshot or in a later append. Each canary is made up for the test: a Vault value srv
//! handed to the agent's process, an environment value srv holds secret (the agent's token), an attachment's host
//! path, a hidden memory re-delivery, a token-shaped string in a tool's output, and a picture's bytes in a person's
//! message. What the host's own pane shows around them still arrives, one line per line.

use serde_json::json;

use super::two_srv::{start_host, start_viewer, Seeded};
use crate::backend::attachments::prompt::{BLOCK_CLOSE, BLOCK_OPEN};
use crate::backend::memory::delivery::REINJECTION_SIGNATURE;

const ID: &str = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";

/// The made-up values, each unique to one run so another test's registrations can't hide a leak.
struct Canaries {
    vault: String,
    env: String,
    folder: String,
    memory: String,
    token: String,
    picture: String,
}

impl Canaries {
    fn new() -> Self {
        let run = uuid::Uuid::new_v4().simple().to_string();
        Self {
            vault: format!("vaultCanary{run}"),
            env: format!("envCanary{run}"),
            folder: format!("hostFolderCanary{run}"),
            memory: format!("memoryCanary{run}"),
            token: ["ghp_", "tokenCanary", &run].concat(),
            picture: format!("pictureCanary{run}"),
        }
    }

    fn all(&self) -> [&str; 6] {
        [&self.vault, &self.env, &self.folder, &self.memory, &self.token, &self.picture]
    }

    /// The lines a session might hold, one canary or more in each, and the words around them a viewer still gets.
    fn lines(&self) -> Vec<String> {
        let tool = |text: String| json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": text }] } }).to_string();
        let attached = format!(
            "here it is\n{BLOCK_OPEN}\nThe user attached 1 image.\n1. shot.png — C:\\Users\\{}\\.agentmux\\attachments\\derived\\c0\\{ID}.v1-e2000.send.png\n{BLOCK_CLOSE}",
            self.folder
        );
        let memory = format!("<system-reminder>\n{REINJECTION_SIGNATURE}\n# Personal\n{}\n</system-reminder>\n", self.memory);
        vec![
            tool(format!("vault says {} (visible words)", self.vault)),
            tool(format!("AGENTMUX_TOKEN={}\n", self.env)),
            json!({ "type": "user", "message": { "role": "user", "content": [
                { "type": "text", "text": attached },
                { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": self.picture } },
            ] } })
            .to_string(),
            json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": memory }] } }).to_string(),
            tool(format!("$ cat .env\nGH_TOKEN={}\n", self.token)),
            // Right after a line break: in the line's JSON the token follows `\n`, which a word test would read as
            // part of the word.
            tool(format!("$ gh auth token\n{}\n", self.token)),
        ]
    }

    /// What srv learns as secret when it hands the values out: after the lines were written, so the feed withholds
    /// them on the way out, not the writer on the way in.
    fn register(&self, agent: &Seeded) {
        crate::backend::transcript::withhold::hold(&format!("vault:{}", agent.block_id), &self.vault, None);
        crate::backend::transcript::withhold::hold(&format!("token:{}", agent.block_id), &self.env, None);
    }

    fn assert_none_in(&self, what: &str, data: &serde_json::Value) {
        let text = data.to_string();
        for canary in self.all() {
            assert!(!text.contains(canary), "{what} leaked a canary ({canary}): {text}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn no_canary_reaches_a_paired_viewer_in_the_snapshot_or_an_append() {
    let host = start_host();
    let viewer = start_viewer(&host);
    let agent = host.seed_agent("two-srv-canary");
    let canaries = Canaries::new();
    for line in canaries.lines() {
        host.append(&agent, &line);
    }
    canaries.register(&agent);

    let device = viewer.pair(&host, "laptop").await.unwrap();
    let mut feed = viewer.open_feed(&device, &agent.name).await.unwrap();
    let (event, _, snapshot) = feed.next_event().await.expect("the snapshot");
    assert_eq!(event, "snapshot");
    canaries.assert_none_in("the snapshot", &snapshot);
    let lines = snapshot["lines"].as_array().unwrap();
    assert_eq!(lines.len(), canaries.lines().len(), "a line is replaced, never dropped");
    let text = snapshot.to_string();
    assert!(text.contains("visible words") && text.contains("here it is"), "the words around a canary arrive: {text}");
    assert!(text.contains(&format!("{ID}.v1-e2000.send.png")), "the attachment keeps its id: {text}");
    assert!(text.contains("amx_withheld"), "the memory re-delivery is replaced: {text}");

    // The same lines paged back as history.
    let path = format!("/agentmux/viewer/agents/{}/history?before={}:{}", agent.name, snapshot["gen"].as_str().unwrap(), lines.len());
    let history: serde_json::Value = viewer.get(&device, &path).await.unwrap().json().await.unwrap();
    assert_eq!(history["lines"].as_array().map(Vec::len), Some(lines.len()), "{history}");
    canaries.assert_none_in("a history page", &history);

    // The same lines written while the viewer watches.
    for line in canaries.lines() {
        host.append(&agent, &line);
    }
    let mut appended = 0;
    while appended < canaries.lines().len() {
        let (event, _, data) = feed.next_event().await.expect("the appends");
        if event != "append" {
            continue;
        }
        canaries.assert_none_in("an append", &data);
        appended += data["lines"].as_array().map_or(0, Vec::len);
    }
}
