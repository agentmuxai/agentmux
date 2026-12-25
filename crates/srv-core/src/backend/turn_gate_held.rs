// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Message verify` with no `msgid`: which messages hold a turn-gate mark (`turn_gate`), on the agent that asks and on the agents
//! it leads, so that nobody has to read logs to find where a mark comes from. AgentMux's own record only: the marks keep none
//! of a message's words. An agent the caller does not lead is not listed. A carried message names the agents it was carried
//! from, led or not, because that is how a mark's source is found: of those only the name is shown.

use super::leader_waiting::Env;
use super::reactive::sanitize::quote_in_system_note;
use super::turn_gate::{Holder, Mark};

const NOTHING: &str = "No message holds a mark on you or on an agent you lead.";
const HEADING: &str = "Messages that hold a mark on you or on an agent you lead. This is AgentMux's own record, with none of their words. A carried message ends when the marks it was carried from end.";

/// The answer for the agent `caller` (its uid) at `now_ms`: its own marked panes first, then those of the agents it leads, by
/// name, each with its messages, the oldest first. "Leads" is who reads the agent's waiting messages ([`Env::lead_of`]).
pub fn held(env: &dyn Env, caller: &str, now_ms: u64) -> String {
    // (not the caller's own, the agent's name, its pane, its mark)
    let mut shown: Vec<(bool, String, String, Mark)> = env
        .marks()
        .into_iter()
        .filter_map(|(block, mark)| {
            let (uid, name) = env.agent_in(&block)?;
            let own = uid.eq_ignore_ascii_case(caller);
            let listed = own || env.lead_of(&uid).is_some_and(|lead| lead.id.eq_ignore_ascii_case(caller));
            listed.then_some((!own, name, block, mark))
        })
        .collect();
    if shown.is_empty() {
        return NOTHING.to_string();
    }
    shown.sort_by(|a, b| (a.0, a.1.to_lowercase(), &a.2).cmp(&(b.0, b.1.to_lowercase(), &b.2)));
    let mut lines = vec![HEADING.to_string()];
    for (led, name, _, mark) in &shown {
        lines.push(format!("{}{}:", quote_in_system_note(name), if *led { "" } else { " (you)" }));
        lines.extend(mark.messages().iter().map(|message| line(env, message, now_ms)));
    }
    lines.join("\n")
}

/// One message. Its id and sender are what it claimed: neither can start a line of its own or read as a marker.
fn line(env: &dyn Env, message: &Holder, now_ms: u64) -> String {
    if message.msg_id.is_empty() {
        return "- more messages, not kept by id: only the person lifts these.".to_string();
    }
    format!(
        "- message {} from {}, trust {}, arrived {}: {}.",
        quote_in_system_note(&message.msg_id),
        quote_in_system_note(&message.from),
        quote_in_system_note(&message.trust),
        ago(now_ms, message.since_ms),
        origin(env, message, now_ms)
    )
}

/// Whether the message is the agent's own or carried, from which agents, and which of those ended and when.
fn origin(env: &dyn Env, message: &Holder, now_ms: u64) -> String {
    let name = |root: &str| env.agent_in(root).map_or_else(|| "an agent whose pane is gone".to_string(), |(_, name)| quote_in_system_note(&name));
    let standing = message.roots.iter().map(|root| name(root));
    let ended = message.ended.iter().filter(|e| !message.roots.contains(&e.root)).map(|e| format!("{} (mark ended {})", name(&e.root), ago(now_ms, e.at_ms)));
    let from: Vec<String> = standing.chain(ended).collect();
    match (message.roots.is_empty(), from.is_empty()) {
        (true, true) => "its own".to_string(),
        (true, false) => format!("its own now, carried before from {}", from.join(", ")),
        (false, _) => format!("carried from {}", from.join(", ")),
    }
}

/// How long before `now_ms` the moment `then_ms` was, in words; 0 is a moment that was not recorded.
fn ago(now_ms: u64, then_ms: u64) -> String {
    if then_ms == 0 {
        return "at a time not recorded".to_string();
    }
    let minutes = now_ms.saturating_sub(then_ms) / 60_000;
    let (count, unit) = match minutes {
        0 => return "just now".to_string(),
        1..=119 => (minutes, "minute"),
        120..=2879 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
#[path = "turn_gate_held_tests.rs"]
mod tests;
