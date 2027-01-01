// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Notices on unusual use (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md §4.3). A use
//! of a secret by an agent never waits for the person; the person is shown, afterwards and quietly, the uses that stand out:
//! an agent's **first use** of an entry, a **burst** of uses of one entry, and a use from **another host** than the entry's
//! earlier uses. They are read from the Vault's record when asked for, so there is no second list to keep right, and a
//! notice holds no value: an agent, an entry, a time and a host. The person's "This is fine" hides one kind of notice about
//! one agent and entry up to that moment; the next unusual use shows again. Only the host's person-facing calls read or
//! answer them; no agent tool does.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::history::agent_of;
use crate::backend::storage::store::Store;

/// How far back notices are shown: a week.
pub const WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Uses of one entry that make a burst, and the time they happen in.
pub const BURST_USES: usize = 8;
pub const BURST_MS: i64 = 10 * 60 * 1000;

pub const FIRST: &str = "first";
pub const BURST: &str = "burst";
pub const HOST: &str = "host";

/// One notice: what stood out, who did it, on which entry, when, and for a host notice which host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub kind: &'static str,
    pub agent: String,
    pub entry_id: String,
    pub label: String,
    pub at: i64,
    /// The other host, for a host notice; the number of uses, for a burst; empty for a first use.
    pub detail: String,
}

/// The notices of the last week that the person has not said are fine, newest first.
pub fn list(store: &Store, now: i64) -> Result<Vec<Notice>, String> {
    let since = now - WINDOW_MS;
    // Keep enough context before the display window for a burst whose anchor is
    // inside the window to straddle its boundary.
    let uses = store.vault_agent_use_lines(since - BURST_MS).map_err(|e| e.to_string())?;
    let earlier_hosts = store.vault_agent_use_hosts_before(since).map_err(|e| e.to_string())?;
    let mut out: Vec<Notice> = Vec::new();
    for first in store.vault_first_uses(since).map_err(|e| e.to_string())? {
        out.push(Notice { kind: FIRST, agent: agent_of(&first.actor).to_string(), entry_id: first.entry_id, label: first.label, at: first.at, detail: String::new() });
    }
    let mut by_entry: BTreeMap<String, Vec<&crate::backend::storage::vault_notice::UseLine>> = BTreeMap::new();
    for u in &uses {
        by_entry.entry(u.entry_id.clone()).or_default().push(u);
    }
    let mut hosts_before: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (entry_id, host) in earlier_hosts {
        hosts_before.entry(entry_id).or_default().insert(host);
    }
    for (entry_id, lines) in &by_entry {
        if let Some((at, n)) = latest_burst(lines.iter().map(|l| l.at)).filter(|(at, _)| *at >= since) {
            let line = lines.iter().find(|line| line.at == at).expect("burst anchor comes from these lines");
            out.push(Notice { kind: BURST, agent: agent_of(&line.actor).to_string(), entry_id: entry_id.clone(), label: line.label.clone(), at, detail: n.to_string() });
        }
        for (line, host) in new_hosts(lines.iter().copied().filter(|line| line.at >= since), hosts_before.remove(entry_id).unwrap_or_default()) {
            out.push(Notice { kind: HOST, agent: agent_of(&line.actor).to_string(), entry_id: entry_id.clone(), label: line.label.clone(), at: line.at, detail: host });
        }
    }
    let fines = store.vault_notice_fines().map_err(|e| e.to_string())?;
    out.retain(|n| !fines.iter().any(|(a, e, k, host, at)| *a == n.agent && *e == n.entry_id && k == n.kind && (n.kind != HOST || host == &n.detail) && *at >= n.at));
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.agent.cmp(&b.agent)));
    Ok(out)
}

/// The person's "This is fine" for one kind of notice about `agent` and `entry_id`.
pub fn fine(store: &Store, agent: &str, entry_id: &str, kind: &str, detail: &str, now: i64) -> Result<(), String> {
    if ![FIRST, BURST, HOST].contains(&kind) {
        return Err(format!("no notice kind {kind:?}"));
    }
    let agent = agent_of(agent.trim());
    if agent.is_empty() || entry_id.is_empty() {
        return Err("say which agent and which entry".into());
    }
    let host = if kind == HOST {
        let host = detail.trim();
        if host.is_empty() {
            return Err("say which host is fine".into());
        }
        host
    } else {
        ""
    };
    store.vault_notice_fine_set(agent, entry_id, kind, host, now).map_err(|e| e.to_string())
}

/// The latest time `BURST_USES` or more of `times` (oldest first) fall inside `BURST_MS`, with how many do there.
fn latest_burst(times: impl Iterator<Item = i64>) -> Option<(i64, usize)> {
    let times: Vec<i64> = times.collect();
    let mut best = None;
    let mut start = 0;
    let mut in_burst = false;
    for end in 0..times.len() {
        while times[end] - times[start] > BURST_MS {
            start += 1;
        }
        let n = end - start + 1;
        if n >= BURST_USES {
            if !in_burst {
                best = Some((times[end], n));
                in_burst = true;
            }
        } else {
            in_burst = false;
        }
    }
    best
}

/// The first use from each host not seen in the entry's earlier record, each as that use and host.
fn new_hosts<'a>(lines: impl Iterator<Item = &'a crate::backend::storage::vault_notice::UseLine>, mut seen: BTreeSet<String>) -> Vec<(&'a crate::backend::storage::vault_notice::UseLine, String)> {
    let mut found = Vec::new();
    for line in lines.filter(|line| !line.host.is_empty()) {
        if !seen.insert(line.host.clone()) {
            continue;
        }
        if seen.len() > 1 {
            found.push((line, line.host.clone()));
        }
    }
    found
}
