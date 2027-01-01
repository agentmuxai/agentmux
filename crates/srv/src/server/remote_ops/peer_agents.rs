// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The drone query `peer_agents`: which agents on the person's other computers are not as they should be, and each
//! computer's steward. Asks the `agents.status` op a peer already answers, so an older peer needs no change.
//!
//! Only an install this computer trusts as the person's own is asked. Every list is flat (a drone's expressions
//! cannot reach into a list of lists) and bounded, and a computer that gave no answer is listed with why.

use std::time::Duration;

use serde_json::{json, Value};

use super::op::{OpStatus, RemoteOpResult};
use super::AppState;
use crate::backend::lan::discovery::LanInstance;

const OP: &str = "agents.status";
const REASON: &str = "check its agents for a drone";
/// How long one computer gets to answer, and how long the check that it is the person's own may take.
const ASK_FOR: Duration = Duration::from_secs(4);
const MAX_COMPUTERS: usize = 32;
const MAX_LISTED: usize = 50;
const MAX_NAME: usize = 80;

/// What came of asking one computer: its answer's `result`, or why there is none.
type Heard = Result<Value, &'static str>;

struct Computer {
    host: String,
    channel: String,
    version: String,
}

/// Text another computer sent: one line, cut.
fn short(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(MAX_NAME).collect()
}

fn why_not(answer: &RemoteOpResult) -> &'static str {
    match answer.refused_reason.as_deref() {
        Some("unknown_op" | "peer_cannot_do_remote_ops") => "outdated",
        Some("stale_request") => "clock",
        Some("busy" | "in_progress" | "signed_before_restart") => "no_answer",
        Some(_) => "refused",
        None if answer.status == OpStatus::Refused => "refused",
        None => "no_answer",
    }
}

async fn ask(state: &AppState, slug: Option<&str>, peer: &LanInstance) -> Heard {
    if peer.install_id.is_empty() {
        return Err("unproven");
    }
    let trust = crate::server::reactive::lan_continuity::instance_trust(state, &peer.install_id);
    if !matches!(tokio::time::timeout(ASK_FOR, trust).await, Ok(Ok(_))) {
        return Err("unproven");
    }
    let Some(slug) = slug else { return Err("not_asked") };
    match tokio::time::timeout(ASK_FOR, super::send::call_peer_if_sent(state, slug, peer, OP, json!({}), REASON)).await {
        Err(_) => Err("no_answer"),
        Ok(Err(_)) => Err("not_asked"),
        Ok(Ok(answer)) if answer.status == OpStatus::Done => Ok(answer.result),
        Ok(Ok(answer)) => Err(why_not(&answer)),
    }
}

/// One computer's rows, read loosely: a newer AgentMux may add states this one does not have.
fn read_rows(computer: &Computer, result: &Value, problems: &mut Vec<Value>, stewards: &mut Vec<Value>) -> Result<bool, &'static str> {
    let rows = result.pointer("/answer/agents").and_then(Value::as_array).ok_or("bad_answer")?;
    for row in rows {
        let text = |at: &str| row.pointer(at).and_then(Value::as_str).unwrap_or("");
        let (name, state) = (short(text("/name")), short(text("/runtime/state")));
        if name.is_empty() || state.is_empty() {
            continue;
        }
        let up = matches!(state.as_str(), "idle" | "working" | "waiting_on_user");
        let wanted = text("/runtime/desired") == "running";
        let seat = short(text("/seat/qualifier"));
        if row.pointer("/seat/steward").and_then(Value::as_bool) == Some(true) || seat == "steward" {
            stewards.push(json!({ "host": computer.host, "channel": computer.channel, "agent": name, "state": state, "up": up }));
        }
        if matches!(state.as_str(), "error" | "signed_out") || (state == "stopped" && wanted) {
            let mut problem = json!({ "host": computer.host, "channel": computer.channel, "agent": name, "state": state, "seat": seat });
            let detail = short(text("/runtime/detail"));
            if !detail.is_empty() {
                problem["detail"] = json!(detail);
            }
            problems.push(problem);
        }
    }
    let count = |at: &str| result.pointer(at).and_then(Value::as_u64).unwrap_or(0);
    Ok(count("/answer/page/total") > count("/answer/page/returned"))
}

fn answer_of(asked: Vec<(Computer, Heard)>) -> Value {
    let (mut computers, mut unread, mut problems, mut stewards) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut cut = false;
    for (computer, heard) in asked {
        let read = heard.and_then(|result| read_rows(&computer, &result, &mut problems, &mut stewards));
        let mut row = json!({ "host": computer.host, "channel": computer.channel, "version": computer.version, "read": read.is_ok() });
        match read {
            Ok(more) => cut |= more,
            Err(why) => {
                row["why"] = json!(why);
                unread.push(json!({ "host": computer.host, "channel": computer.channel, "why": why }));
            }
        }
        computers.push(row);
    }
    let problem_count = problems.len();
    cut |= problem_count > MAX_LISTED || stewards.len() > MAX_LISTED;
    problems.truncate(MAX_LISTED);
    stewards.truncate(MAX_LISTED);
    json!({ "count": computers.len(), "computers": computers, "unread": unread, "problem_count": problem_count, "problems": problems, "stewards": stewards, "truncated": cut })
}

/// Asks every computer of the person's own on the network, all at once.
pub(crate) async fn read(state: &AppState) -> Result<Value, String> {
    if !super::enabled(state) {
        return Err("app query: asking other computers is turned off on this one".to_string());
    }
    let slug = super::fleet_sync::signer(state);
    let own = crate::backend::lan::listeners::cached_local_addresses();
    let peers = crate::backend::swarm_remote::lan_sections(&state.lan_discovery.get_instances(), &own);
    let asks = peers.into_iter().take(MAX_COMPUTERS).map(|(_, peer)| {
        let (state, slug) = (state.clone(), slug.clone());
        async move {
            let heard = ask(&state, slug.as_deref(), &peer).await;
            (Computer { host: short(&peer.hostname), channel: short(&peer.channel), version: short(&peer.version) }, heard)
        }
    });
    let mut asked = futures_util::future::join_all(asks).await;
    asked.sort_by(|a, b| (a.0.host.to_lowercase(), &a.0.channel).cmp(&(b.0.host.to_lowercase(), &b.0.channel)));
    Ok(answer_of(asked))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(host: &str) -> Computer {
        Computer { host: host.into(), channel: "stable".into(), version: "0.60.105".into() }
    }

    fn row(name: &str, state: &str, desired: &str, steward: bool) -> Value {
        json!({ "name": name, "seat": { "qualifier": "worker", "steward": steward }, "runtime": { "state": state, "desired": desired } })
    }

    #[test]
    fn lists_what_is_wrong_and_every_steward_and_who_did_not_answer() {
        let rows = json!([
            row("up", "idle", "running", true),
            row("parked", "stopped", "stopped", false),
            row("lost", "stopped", "running", false),
            row("out", "signed_out", "stopped", false),
            row("broke", "error", "running", true),
            row("new", "a_state_from_later", "running", false),
        ]);
        let answered = json!({ "answer": { "agents": rows, "page": { "total": 6, "returned": 6 } } });
        let got = answer_of(vec![(computer("one"), Ok(answered)), (computer("two"), Err("no_answer")), (computer("three"), Ok(json!({})))]);
        let names: Vec<&str> = got["problems"].as_array().unwrap().iter().map(|p| p["agent"].as_str().unwrap()).collect();
        assert_eq!(names, ["lost", "out", "broke"], "a stopped agent nobody wants running is no problem");
        assert_eq!((got["stewards"][0]["up"].clone(), got["stewards"][1]["up"].clone()), (json!(true), json!(false)));
        let unread: Vec<(&str, &str)> = got["unread"].as_array().unwrap().iter().map(|u| (u["host"].as_str().unwrap(), u["why"].as_str().unwrap())).collect();
        assert_eq!(unread, [("two", "no_answer"), ("three", "bad_answer")], "what cannot be read is never read as fine");
        assert_eq!((got["count"].clone(), got["truncated"].clone()), (json!(3), json!(false)));
    }

    #[test]
    fn says_when_a_computer_has_more_agents_than_it_sent() {
        let answered = json!({ "answer": { "agents": [], "page": { "total": 300, "returned": 200 } } });
        assert_eq!(answer_of(vec![(computer("one"), Ok(answered))])["truncated"], json!(true));
    }
}
