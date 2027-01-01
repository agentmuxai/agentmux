// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The drone query `peer_agents`: which agents on the person's other computers are not as they should be, and each
//! computer's steward. Asks the `agents.status` op a peer already answers, so an older peer needs no change.
//!
//! Only an install this computer trusts as the person's own is asked, and another's is not listed. Every list is
//! flat (a drone's expressions cannot reach into a list of lists) and bounded, and a computer that gave no answer,
//! or not all of one, is listed with why.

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
/// The most instances on the network looked at to find the person's own.
const MAX_INSTANCES: usize = 256;
/// A long fleet answers in pages (`agents.status` cuts one by count and by bytes).
const MAX_PAGES: usize = 12;
const MAX_LISTED: usize = 50;
const MAX_NAME: usize = 80;

/// A computer's rows, and whether they are all it has.
#[derive(Default)]
struct Listed {
    rows: Vec<Value>,
    whole: bool,
}

impl Listed {
    /// Takes in one page of `agents.status`. `Some` is the offset to ask from next.
    fn add(&mut self, result: &Value) -> Result<Option<u64>, &'static str> {
        let rows = result.pointer("/answer/agents").and_then(Value::as_array).ok_or("bad_answer")?;
        let total = result.pointer("/answer/page/total").and_then(Value::as_u64).ok_or("bad_answer")?;
        self.rows.extend(rows.iter().cloned());
        let have = self.rows.len() as u64;
        self.whole = have >= total;
        Ok((!self.whole && !rows.is_empty()).then_some(have))
    }
}

/// What came of asking one computer: what it listed, or why there is nothing.
type Heard = Result<Listed, &'static str>;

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

/// Whether the instance is the person's own: `None` when it is not, and `Err` when that could not be told now.
async fn own(state: &AppState, peer: &LanInstance) -> Option<Result<(), &'static str>> {
    use crate::backend::lan::gate::PeerState;
    use crate::server::reactive::lan_continuity::REVOKED;
    if peer.install_id.is_empty() {
        return None;
    }
    let check = crate::server::lan_gate::classify::classify(state, &peer.install_id);
    let Ok(found) = tokio::time::timeout(ASK_FOR, check).await else {
        return Some(Err("unproven"));
    };
    match found.state {
        PeerState::Account | PeerState::PairedOwn | PeerState::Legacy => Some(Ok(())),
        PeerState::PairedPerson => None,
        // With no reason given it is simply not one of theirs; with one, the check itself failed.
        PeerState::Unpaired if found.why.is_empty() || found.why == REVOKED => None,
        PeerState::Unpaired => Some(Err("unproven")),
    }
}

/// Every page of one computer's agents.
async fn ask(state: &AppState, slug: Option<&str>, peer: &LanInstance) -> Heard {
    let Some(slug) = slug else { return Err("not_asked") };
    let mut listed = Listed::default();
    let mut offset = 0;
    for _ in 0..MAX_PAGES {
        let call = super::send::call_peer_if_sent(state, slug, peer, OP, json!({ "offset": offset }), REASON);
        let answer = match tokio::time::timeout(ASK_FOR, call).await {
            Err(_) => return Err("no_answer"),
            Ok(Err(_)) => return Err("not_asked"),
            Ok(Ok(answer)) if answer.status == OpStatus::Done => answer.result,
            Ok(Ok(answer)) => return Err(why_not(&answer)),
        };
        match listed.add(&answer)? {
            Some(next) => offset = next,
            None => break,
        }
    }
    Ok(listed)
}

/// Whether a seat names the steward, for a computer where nobody holds the duty (`agent_seat::is_steward`'s rule).
fn says_steward(row: &Value) -> bool {
    ["/seat/qualifier", "/seat/area"].iter().any(|at| row.pointer(at).and_then(Value::as_str).is_some_and(|s| s.to_lowercase().contains("steward")))
}

/// One computer's rows, read loosely: a newer AgentMux may add states this one does not have.
fn read_rows(computer: &Computer, rows: &[Value], problems: &mut Vec<Value>, stewards: &mut Vec<Value>) {
    let holds = |row: &Value| row.pointer("/seat/steward").and_then(Value::as_bool) == Some(true);
    let held = rows.iter().any(holds);
    for row in rows {
        let text = |at: &str| row.pointer(at).and_then(Value::as_str).unwrap_or("");
        let (name, state) = (short(text("/name")), short(text("/runtime/state")));
        if name.is_empty() || state.is_empty() {
            continue;
        }
        let up = matches!(state.as_str(), "idle" | "working" | "waiting_on_user");
        let wanted = text("/runtime/desired") == "running";
        if holds(row) || (!held && says_steward(row)) {
            stewards.push(json!({ "host": computer.host, "channel": computer.channel, "agent": name, "state": state, "up": up }));
        }
        if matches!(state.as_str(), "error" | "signed_out") || (state == "stopped" && wanted) {
            let seat = short(text("/seat/qualifier"));
            let mut problem = json!({ "host": computer.host, "channel": computer.channel, "agent": name, "state": state, "seat": seat });
            let detail = short(text("/runtime/detail"));
            if !detail.is_empty() {
                problem["detail"] = json!(detail);
            }
            problems.push(problem);
        }
    }
}

fn answer_of(asked: Vec<(Computer, Heard)>, mut cut: bool) -> Value {
    let (mut computers, mut unread, mut problems, mut stewards) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (computer, heard) in asked {
        let why = match heard {
            Ok(listed) => {
                read_rows(&computer, &listed.rows, &mut problems, &mut stewards);
                (!listed.whole).then_some("partial")
            }
            Err(why) => Some(why),
        };
        let mut row = json!({ "host": computer.host, "channel": computer.channel, "version": computer.version, "read": why.is_none() });
        if let Some(why) = why {
            cut |= why == "partial";
            row["why"] = json!(why);
            unread.push(json!({ "host": computer.host, "channel": computer.channel, "why": why }));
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
    let own_addresses = crate::backend::lan::listeners::cached_local_addresses();
    let peers = crate::backend::swarm_remote::lan_sections(&state.lan_discovery.get_instances(), &own_addresses);
    let checks = peers.into_iter().take(MAX_INSTANCES).map(|(_, peer)| async move {
        let proven = own(state, &peer).await;
        proven.map(|proven| (proven, peer))
    });
    let mut ours: Vec<_> = futures_util::future::join_all(checks).await.into_iter().flatten().collect();
    ours.sort_by(|a, b| (a.1.hostname.to_lowercase(), &a.1.channel).cmp(&(b.1.hostname.to_lowercase(), &b.1.channel)));
    let cut = ours.len() > MAX_COMPUTERS;
    let asks = ours.into_iter().take(MAX_COMPUTERS).map(|(proven, peer)| {
        let slug = slug.clone();
        async move {
            let heard = match proven {
                Ok(()) => ask(state, slug.as_deref(), &peer).await,
                Err(why) => Err(why),
            };
            (Computer { host: short(&peer.hostname), channel: short(&peer.channel), version: short(&peer.version) }, heard)
        }
    });
    Ok(answer_of(futures_util::future::join_all(asks).await, cut))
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

    fn page(rows: Vec<Value>, total: usize) -> Value {
        json!({ "answer": { "agents": rows, "page": { "total": total } } })
    }

    fn listed(pages: &[Value]) -> Heard {
        let mut listed = Listed::default();
        for one in pages {
            listed.add(one)?;
        }
        Ok(listed)
    }

    fn names(got: &Value, list: &str) -> Vec<String> {
        got[list].as_array().unwrap().iter().map(|p| p["agent"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn lists_what_is_wrong_and_the_steward_and_who_did_not_answer() {
        let rows = vec![
            row("up", "idle", "running", true),
            row("parked", "stopped", "stopped", false),
            row("lost", "stopped", "running", false),
            row("out", "signed_out", "stopped", false),
            row("broke", "error", "running", false),
            row("new", "a_state_from_later", "running", false),
        ];
        let got = answer_of(vec![(computer("one"), listed(&[page(rows, 6)])), (computer("two"), Err("no_answer"))], false);
        assert_eq!(names(&got, "problems"), ["lost", "out", "broke"], "a stopped agent nobody wants running is no problem");
        assert_eq!(names(&got, "stewards"), ["up"]);
        assert_eq!(got["unread"], json!([{ "host": "two", "channel": "stable", "why": "no_answer" }]), "what cannot be read is never read as fine");
        assert_eq!((got["count"].clone(), got["truncated"].clone()), (json!(2), json!(false)));
    }

    #[test]
    fn reads_every_page_and_says_which_computer_was_not_read_whole() {
        let mut all = Listed::default();
        assert_eq!(all.add(&page(vec![row("a", "idle", "running", false)], 2)), Ok(Some(1)));
        assert_eq!(all.add(&page(vec![row("b", "error", "running", false)], 2)), Ok(None));
        assert!(all.whole);
        let cut = listed(&[page(vec![row("c", "error", "running", false)], 300)]);
        let got = answer_of(vec![(computer("one"), Ok(all)), (computer("two"), cut)], false);
        assert_eq!(names(&got, "problems"), ["b", "c"]);
        assert_eq!(got["unread"], json!([{ "host": "two", "channel": "stable", "why": "partial" }]));
        assert_eq!((got["computers"][1]["read"].clone(), got["truncated"].clone()), (json!(false), json!(true)));
        assert_eq!(listed(&[json!({})]).err(), Some("bad_answer"));
    }

    #[test]
    fn a_seat_that_names_the_steward_counts_only_where_nobody_holds_the_duty() {
        let named = json!({ "name": "named", "seat": { "qualifier": "worker", "area": "Host Steward duties" }, "runtime": { "state": "stopped", "desired": "running" } });
        let got = answer_of(vec![(computer("one"), listed(&[page(vec![named.clone()], 1)]))], false);
        assert_eq!(names(&got, "stewards"), ["named"]);
        let got = answer_of(vec![(computer("one"), listed(&[page(vec![named, row("holder", "idle", "running", true)], 2)]))], false);
        assert_eq!(names(&got, "stewards"), ["holder"]);
    }
}
