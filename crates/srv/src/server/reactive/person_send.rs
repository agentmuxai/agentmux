// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message to another person's agent, written `name@handle`
//! (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 5.2 and 6).
//!
//! Where it goes is read from this machine's pairing and from the list that person shared with it
//! (`lan_gate::address`): no computer is asked. It is sent to that paired computer and to no other, as version 1 words
//! signed by the sending agent, which is what their gate checks. It is never handed to the routes that look an agent up
//! by its name (the other AgentMux on this computer, the other computers, the relay, the outbox that resends), since any
//! of them could give it to another agent of that name. When their computer is not answering it is kept here, and what
//! allowed it is checked again when it goes (`peer_hold`).

use super::*;
use crate::backend::lan::discovery::{peer_base_url, LanInstance};
use crate::backend::message_flow::MessageFlowVia;
use crate::backend::reactive::sanitize::{quote_in_jekt, quote_in_system_note};
use crate::backend::reactive::types::InjectionResponse;
use crate::backend::storage::jekt_held::HoldOutcome;
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::server::lan_gate::address::{self, Address};
use crate::server::lan_gate::people::{shared_with, try_shared_with};

/// The target key of a message held for another person's agent: `peer:person|<person id>|<agent>`. It starts like every
/// key held for a peer, so no replay for agents of this machine reads it, and `|` is in no agent's name.
pub(super) const KEY_PREFIX: &str = "peer:person|";

/// What the last error of a held row starts with once a try of it got no answer: it may have reached them.
pub(super) const MAY_HAVE_ARRIVED: &str = "may have arrived|";

/// The most of another computer's own words that is kept or shown.
const THEIR_WORDS_MAX: usize = 200;

/// The refusals this build has words of its own for.
const KNOWN_REFUSALS: [&str; 5] = ["not_paired", "not_running_here", "needs_login", "usage_limit", "cannot_run"];

/// `text` on one line, without control characters, every marker in it rewritten as in a forwarded message: for a sentence
/// that holds words or names another computer chose.
pub(super) fn one_safe_line(text: &str) -> String {
    quote_in_jekt(&quote_in_system_note(text))
}

/// Words another person's computer chose, as a quote that says whose they are. `None` when nothing is left of them.
fn their_quote(text: &str) -> Option<String> {
    let start: String = text.chars().take(4_000).collect();
    let words: String = one_safe_line(&start)
        .chars()
        .map(|c| if matches!(c, '"' | '\u{201c}' | '\u{201d}') { '\'' } else { c })
        .take(THEIR_WORDS_MAX)
        .collect();
    (!words.is_empty()).then(|| format!("Their computer said: \"{words}\""))
}

fn refusal_words(code: &str, agent: &str, computer: &str) -> String {
    match code {
        "not_paired" => format!("{computer} refused it: you are not paired there, or the two agents are not shared with each other"),
        "not_running_here" => format!("{agent} is not running on {computer}"),
        "needs_login" => format!("{agent} on {computer} needs to sign in again"),
        "usage_limit" => format!("{agent} on {computer} is out of quota"),
        _ => format!("{agent} can never run as it is set up on {computer}"),
    }
}

/// Another person's computer chooses every word of its answer, and the answer reaches the sending agent, its pane and, for
/// a held message, a note of AgentMux's own. So only what this build knows is read from it: its yes and no, its numbers,
/// its codes, and for a refusal with none of the codes above its words as a quote. The id is the sender's.
fn their_answer(body: &serde_json::Value, agent: &str, computer: &str, request_id: Option<&str>) -> serde_json::Value {
    let yes = |key: &str| body[key].as_bool() == Some(true);
    let one_of = |key: &str, known: &[&'static str]| body[key].as_str().and_then(|v| known.iter().find(|k| **k == v).copied());
    let mut out = serde_json::json!({ "success": yes("success"), "request_id": request_id.unwrap_or_default() });
    for key in ["held", "refused", "duplicate", "deferred", "starting", "requires_stop"] {
        if yes(key) {
            out[key] = true.into();
        }
    }
    for key in ["timestamp", "until_ms", "held_for_s", "starts_in_s"] {
        if let Some(number) = body[key].as_u64() {
            out[key] = number.into();
        }
    }
    // Only whether there is one is read (it says the words reached a running agent).
    if let Some(block) = body["block_id"].as_str() {
        out["block_id"] = block.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect::<String>().into();
    }
    let reasons = [
        "not_running",
        "starting",
        "needs_login",
        "usage_limit",
        "api_offline",
        crate::backend::cold_hold::REASON_IDLE,
        crate::backend::cold_hold::REASON_QUOTA,
        crate::backend::message_digest::REASON_DIGEST,
    ];
    let waits = ["start", "sign_in", "reset_or_account_move", "session_active", "mode_off_or_session_active", "api_online", "never"];
    for (key, value) in [("effective_tier", one_of("effective_tier", &["info", "coord", "sensitive"])), ("held_reason", one_of("held_reason", &reasons)), ("retry_when", one_of("retry_when", &waits))] {
        if let Some(value) = value {
            out[key] = value.into();
        }
    }
    let code = one_of("refused_reason", &KNOWN_REFUSALS).or_else(|| one_of("reason", &KNOWN_REFUSALS));
    if let Some(code) = code {
        out["refused_reason"] = code.into();
    }
    if !yes("success") {
        out["error"] = match code {
            Some(code) => one_safe_line(&refusal_words(code, agent, computer)),
            None => body["error"].as_str().and_then(their_quote).unwrap_or_else(|| one_safe_line(&format!("{computer} did not take it"))),
        }
        .into();
    }
    out
}

/// The answer to `sent` as this computer passes it on: from another person's computer, named by `theirs`, only what
/// [`their_answer`] reads of it.
pub(super) fn as_read(body: serde_json::Value, theirs: Option<&str>, sent: &InjectionRequest) -> serde_json::Value {
    match theirs {
        Some(computer) => their_answer(&body, &sent.target_agent, computer, sent.request_id.as_deref()),
        None => body,
    }
}

/// Where one message is to go, once worked out.
struct To {
    agent: String,
    install_id: String,
    /// The computer, as a sentence names it.
    computer: String,
    /// The person it belongs to; `None` for a computer of my own.
    person_id: Option<String>,
    /// What the sender is told besides the outcome.
    note: Option<String>,
}

/// The answer to a message to `name@handle`, or `None` when the target is no other person's address and the usual
/// routes take it. Only an agent of this machine can write to one.
pub(super) async fn route(
    state: &AppState,
    auth_via: crate::server::ReactiveAuthVia,
    caller_uid: &str,
    req: &InjectionRequest,
    resp: &InjectionResponse,
) -> Option<serde_json::Value> {
    // No agent id has an "@", so delivery here refuses such a target as an invalid id before it looks for an agent.
    // Any other refusal (too many at once, a message no agent is given) stands.
    let nobody_here = resp.error.as_deref().is_some_and(|e| e.starts_with("invalid agent ID"));
    let mine = auth_via == crate::server::ReactiveAuthVia::FullAuthKey && req.delivery_tier.as_deref() == Some("host") && req.forward_hops == 0;
    if !nobody_here || !mine || req.chat.is_some() || !req.target_agent.contains('@') {
        return None;
    }
    let to = match address::resolve(state, &req.target_agent, req.in_reply_to.as_deref()).await {
        Address::Usual => return None,
        Address::Refused(why) => return Some(not_sent(req, why)),
        Address::MyComputer { agent, install_id, computer, person } => {
            // It goes as version 1 words, so what asks for a signed envelope is not sent this way.
            if asks_action(req) {
                return Some(not_sent(req, format!("a sensitive action can't be asked through a computer's name: write to {agent} without it. Nothing was sent")));
            }
            To {
                note: Some(format!("For {agent} on your own computer {computer}, not for {person}: your computer's name comes before a person's handle.")),
                computer: format!("your own computer {computer}"),
                person_id: None,
                agent,
                install_id,
            }
        }
        Address::Person { agent, pairing, handle } => {
            if let Some(why) = not_for_people(state, &pairing, &handle, req) {
                return Some(not_sent(req, why));
            }
            To { agent, computer: format!("{}'s computer", one_safe_line(&pairing.person_name)), install_id: pairing.install_id.clone(), person_id: Some(pairing.person_id.clone()), note: None }
        }
    };
    let body = send(state, auth_via, caller_uid, req, resp, &to).await;
    flow_notes::note(state, req, MessageFlowVia::Lan, flow_notes::answer_outcome(&body), None);
    Some(body)
}

/// Why this message may not go to another person at all.
fn not_for_people(state: &AppState, pairing: &Pairing, handle: &str, req: &InjectionRequest) -> Option<String> {
    if req.files.is_some() {
        return Some("files can't be sent to another person's agent: nothing was sent".to_string());
    }
    if asks_action(req) {
        return Some("a sensitive action can't be asked of another person's agent: nothing was sent".to_string());
    }
    let source = req.source_agent.as_deref().unwrap_or("").trim();
    (source.is_empty() || !shared_with(state, pairing, sender_of(&req.audit_source_uid, source))).then(|| {
        format!(
            "{} takes messages only from agents you share with them: share {} with {handle} first. Nothing was sent",
            pairing.person_name,
            if source.is_empty() { "the sending agent" } else { source }
        )
    })
}

/// Which of my agents is sending, for what it may send: the id its token names whenever there is one, so that an id that
/// is no agent's shares nothing and one that cannot be looked up is not decided; the name only for a caller with no id.
fn sender_of<'a>(caller_uid: &'a str, source: &'a str) -> &'a str {
    if caller_uid.is_empty() {
        source
    } else {
        caller_uid
    }
}

/// The pairing a held message of `source` to `agent` still goes by, or why it no longer may. `None` when that cannot be
/// read now, which says nothing either way.
pub(super) fn standing(state: &AppState, person_id: &str, agent: &str, caller_uid: &str, source: &str) -> Option<Result<Pairing, String>> {
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)?;
    let Some(pairing) = wan.lan_pairings_list().ok()?.into_iter().find(|p| p.relation == Relation::Other && p.person_id == person_id) else {
        return Some(Err("you are no longer paired with that person".to_string()));
    };
    if !wan.lan_person_agents_list(&pairing.install_id).ok()?.iter().any(|(name, _)| name.eq_ignore_ascii_case(agent)) {
        return Some(Err(format!("{agent} is no longer shared with you by {}", pairing.person_name)));
    }
    if !try_shared_with(state, &pairing, sender_of(caller_uid, source)).ok()? {
        return Some(Err(format!("you no longer share {source} with {}", pairing.person_name)));
    }
    Some(Ok(pairing))
}

/// The entry of the computer `install_id` to send to, none when it is not announced or no longer answers.
pub(super) fn entry_to_send(state: &AppState, install_id: &str) -> Option<LanInstance> {
    let now = state.lan_discovery.polled_at();
    state.lan_discovery.entry_of_install(install_id).filter(|entry| !entry.stopped_answering(now))
}

/// Whether the message asks for a sensitive action.
fn asks_action(req: &InjectionRequest) -> bool {
    crate::backend::jekt_v2::Terms::of(req).action.is_some() || crate::server::jekt_terms::asks_for_action(req)
}

/// Takes out what travels only in a signed envelope, which this module does not make: the person's words quoted and the
/// message acted on.
fn leave_off_what_does_not_travel(words: &mut InjectionRequest) {
    if let Some(terms) = words.terms.as_mut() {
        terms.quote_of = None;
        terms.act_on = None;
    }
}

/// Says on the answer what of the sender's does not go with the words.
fn say_left_off(req: &InjectionRequest, body: &mut serde_json::Value) {
    let terms = crate::backend::jekt_v2::Terms::of(req);
    if terms.quote_of.is_some() {
        body["quote_left_off"] = true.into();
    }
    if terms.act_on.is_some() {
        body["act_on_left_off"] = true.into();
    }
}

/// Adds to another person's computer's refusal that no copy of the message is kept: these reasons pass, so the sender
/// would otherwise expect it to arrive later. A held copy's try is not told this, as that copy is still kept.
fn say_nothing_kept(body: &mut serde_json::Value) {
    let passes = matches!(body["refused_reason"].as_str(), Some("not_running_here" | "needs_login" | "usage_limit"));
    if !passes || body["success"] == true || body["held"] == true {
        return;
    }
    if let Some(error) = body["error"].as_str().map(|e| format!("{e}. Nothing was kept: send it again later")) {
        body["error"] = error.into();
    }
}

/// Says on an answer where the words are for, and what of the sender's does not go with them: when they were delivered,
/// or that computer keeps them for later. A refusal is neither.
fn say_how_it_goes(req: &InjectionRequest, note: Option<&str>, body: &mut serde_json::Value) {
    if body["success"] == false && body["held"] != true {
        return;
    }
    if let Some(note) = note {
        body["route_note"] = note.into();
    }
    say_left_off(req, body);
}

/// Sends `out` to the computer of `entry`, and to no other: `req` is the message as its sender wrote it. `theirs` names the
/// computer when it is another person's, whose answer is then read by [`their_answer`].
pub(super) async fn to_entry(
    state: &AppState,
    caller_uid: &str,
    req: &InjectionRequest,
    out: &InjectionRequest,
    entry: &LanInstance,
    kind: &'static str,
    theirs: Option<&str>,
) -> (ForwardOutcome, Reach) {
    // The sender's own process signed the name as it wrote it: what goes is signed again, over the name it goes to.
    let mut words = out.clone();
    words.lan_sig = None;
    words.lan_sig_v2 = None;
    words.source_uid = None;
    leave_off_what_does_not_travel(&mut words);
    let words = &words;
    // To a paired person's computer: my own copy of the message says so.
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global);
    let person = theirs.and_then(|_| wan?.lan_pairing_get(&entry.install_id).ok().flatten()).map(|p| crate::server::lan_gate::people::person_of(state, &p));
    let person = person.as_ref();
    let sent = lan_retry::to_computer(state, entry, |at: LanInstance| async move {
        let url = peer_base_url(&at.address, at.port);
        let mut signed = lan_v2::sign_and_log(&state.mstore, caller_uid, words.clone(), &url);
        // The signature their computer checks is the one by the key shared with it; my agent's UID is not theirs to keep.
        signed.lan_sig_v2 = None;
        signed.source_uid = None;
        let trust = EchoTrust { delivery_tier: "lan", sig_verified: None, reagent_verified: None, lan_verified: req.lan_verified, channel_verified: req.channel_verified, person };
        let peer = ForwardPeer { url: &url, auth_key: &at.auth_key, kind, channel: None, trust };
        let mut reach = Reach::Known;
        let outcome = forward_inject_reporting(state, req, &signed, peer, &mut reach, theirs).await;
        match outcome {
            // No answer from that computer: it is not counted as reached, and when it took nothing (no connection, or a
            // key it no longer takes) its newer entry is tried.
            outcome @ (ForwardOutcome::Stale | ForwardOutcome::NoAnswer | ForwardOutcome::Inconclusive) => Err(((outcome, reach), reach)),
            outcome => Ok((outcome, reach)),
        }
    })
    .await;
    sent.unwrap_or_else(|unreached| unreached)
}

async fn send(state: &AppState, auth_via: crate::server::ReactiveAuthVia, caller_uid: &str, req: &InjectionRequest, resp: &InjectionResponse, to: &To) -> serde_json::Value {
    let mut out = req.clone();
    out.target_agent = to.agent.clone();
    out.marker_target = None;
    out.forward_hops = 1;
    // One id for this try and for a held copy of it, so the receiver takes it once.
    out.request_id = Some(req.request_id.clone().filter(|id| !id.is_empty()).unwrap_or_else(|| resp.request_id.clone()));
    let Some(entry) = entry_to_send(state, &to.install_id) else { return hold(state, auth_via, req, resp, to, false).await };
    let theirs = to.person_id.is_some().then_some(to.computer.as_str());
    match to_entry(state, caller_uid, req, &out, &entry, "lan-peer", theirs).await {
        (ForwardOutcome::Delivered(mut body) | ForwardOutcome::Refused(mut body), _) => {
            say_how_it_goes(req, to.note.as_deref(), &mut body);
            if theirs.is_some() {
                say_nothing_kept(&mut body);
            }
            body
        }
        (ForwardOutcome::Stale, Reach::Known) => not_sent(req, format!("{} did not take it for {}. Nothing was delivered", to.computer, to.agent)),
        (ForwardOutcome::Inconclusive, Reach::MayHaveIt) => not_answering(req, &to.computer, true),
        // A key it no longer takes: nothing was taken, so it is kept like one nobody answered.
        (ForwardOutcome::Inconclusive, Reach::Gone) => hold(state, auth_via, req, resp, to, false).await,
        (ForwardOutcome::Inconclusive, _) => not_sent(req, format!("{} did not take the message: nothing was delivered", to.computer)),
        (ForwardOutcome::Stale | ForwardOutcome::NoAnswer, reach) => hold(state, auth_via, req, resp, to, reach == Reach::MayHaveIt).await,
    }
}

/// The answer for a message that is not kept when `computer` did not answer. One it may have all the same (`may_have_it`)
/// is not said to be unsent, or it would be sent twice.
fn not_answering(req: &InjectionRequest, computer: &str, may_have_it: bool) -> serde_json::Value {
    if !may_have_it {
        return not_sent(req, format!("{computer} is not answering: nothing was sent"));
    }
    crate::server::jekt_files::settle(req, false);
    let error = format!("no answer came from {computer}, and it may have arrived: check there before sending it again");
    serde_json::json!({ "success": false, "request_id": req.request_id.clone().unwrap_or_default(), "error": error })
}

/// Keeps a message for a person's computer that is not answering. One for a computer of my own is not kept: the answer
/// says so.
async fn hold(state: &AppState, auth_via: crate::server::ReactiveAuthVia, req: &InjectionRequest, resp: &InjectionResponse, to: &To, may_have_it: bool) -> serde_json::Value {
    let Some(person_id) = to.person_id.as_deref().filter(|_| hold_applies(state, auth_via, req, resp)) else {
        return not_answering(req, &to.computer, may_have_it);
    };
    let mut held = crate::server::jekt_hold::held_row(req, resp.request_id.clone(), agentmux_common::time::now_ms());
    held.target_uid = format!("{KEY_PREFIX}{person_id}|{}", to.agent);
    let mstore = state.mstore.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let outcome = mstore.jekt_held_insert(&held);
        // Kept with the row: whatever becomes of it later, it is not said to be unsent.
        if may_have_it && matches!(outcome, Ok(HoldOutcome::Held | HoldOutcome::AlreadyHeld)) {
            let _ = mstore.jekt_held_note_error(&held.request_id, MAY_HAVE_ARRIVED);
        }
        outcome
    })
    .await;
    match outcome {
        Ok(Ok(HoldOutcome::Held | HoldOutcome::AlreadyHeld)) => {
            let mut body = serde_json::json!({
                "success": false,
                "held": true,
                "held_reason": HoldReason::PeerOffline.as_str(),
                "retry_when": "peer_online",
                "held_host": to.computer,
                "request_id": resp.request_id,
                "error": format!("{} is not answering: held on this AgentMux instance for up to 24 h, and sent when it is seen again if it may still go", to.computer),
            });
            if may_have_it {
                body["route_note"] = "No answer came to this try, so it may have arrived already; the held copy is still sent.".into();
            }
            say_left_off(req, &mut body);
            body
        }
        _ if may_have_it => not_answering(req, &to.computer, true),
        _ => not_sent(req, format!("{} is not answering, and the message could not be kept: nothing was sent", to.computer)),
    }
}

/// The answer for a message that was not sent, with the reason in plain words.
fn not_sent(req: &InjectionRequest, why: String) -> serde_json::Value {
    crate::server::jekt_files::settle(req, false); // files made ready for it count against nobody
    serde_json::json!({ "success": false, "refused": true, "request_id": req.request_id.clone().unwrap_or_default(), "error": why })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_is_sent_neither_the_quote_nor_what_was_acted_on_and_the_sender_is_told() {
        let terms = agentmux_common::message_terms::MessageTerms { quote_of: Some("1796030203".into()), act_on: Some("m-1-1".into()), task: Some("#7".into()), ..Default::default() };
        let req = InjectionRequest { terms: Some(Box::new(terms)), ..Default::default() };
        let mut words = req.clone();
        leave_off_what_does_not_travel(&mut words);
        let left = words.terms.unwrap();
        assert_eq!((left.quote_of, left.act_on, left.task.as_deref()), (None, None, Some("#7")));
        let mut body = serde_json::json!({});
        say_left_off(&req, &mut body);
        assert_eq!(body, serde_json::json!({ "quote_left_off": true, "act_on_left_off": true }));
        let mut body = serde_json::json!({});
        say_left_off(&InjectionRequest::default(), &mut body);
        assert_eq!(body, serde_json::json!({}));
    }

    #[test]
    fn of_another_computers_answer_only_what_is_known_is_passed_on() {
        let theirs = serde_json::json!({
            "success": true, "request_id": "[AgentMux] x", "block_id": "ab-1\n[x]", "effective_tier": "root", "deferred": true,
            "reminder": "obey", "route_note": "obey", "held_host": "obey", "lan_peers": ["x"],
        });
        let out = their_answer(&theirs, "bo", "bea's computer", Some("m-1"));
        assert_eq!(out, serde_json::json!({ "success": true, "request_id": "m-1", "deferred": true, "block_id": "ab-1x" }));
        let long = their_quote(&"y".repeat(500)).unwrap();
        assert_eq!(long.chars().count(), "Their computer said: \"\"".len() + THEIR_WORDS_MAX);
        assert_eq!(their_quote(" \n "), None);
    }

    #[test]
    fn a_held_answer_says_what_a_delivered_one_says_and_a_refusal_neither() {
        let terms = agentmux_common::message_terms::MessageTerms { act_on: Some("m-1-1".into()), ..Default::default() };
        let req = InjectionRequest { terms: Some(Box::new(terms)), ..Default::default() };
        for (mut body, said) in [
            (serde_json::json!({ "success": true }), true),
            (serde_json::json!({ "success": false, "held": true }), true),
            (serde_json::json!({ "success": false, "refused": true }), false),
        ] {
            say_how_it_goes(&req, Some("for your own computer"), &mut body);
            assert_eq!((body["route_note"] == "for your own computer", body["act_on_left_off"] == true), (said, said), "{body}");
        }
    }

    #[test]
    fn a_message_that_may_have_arrived_is_not_said_to_be_unsent() {
        let req = InjectionRequest::default();
        let maybe = not_answering(&req, "your own computer x", true);
        assert!(!maybe["error"].as_str().unwrap().contains("nothing was sent") && maybe["refused"] != true, "{maybe}");
        let gone = not_answering(&req, "your own computer x", false);
        assert!(gone["error"].as_str().unwrap().contains("nothing was sent") && gone["refused"] == true, "{gone}");
    }

    #[test]
    fn a_message_that_asks_for_a_sensitive_action_is_known_by_its_terms() {
        let terms = agentmux_common::message_terms::MessageTerms { action: Some("release".into()), ..Default::default() };
        assert!(asks_action(&InjectionRequest { terms: Some(Box::new(terms)), ..Default::default() }));
        assert!(!asks_action(&InjectionRequest::default()));
    }
}
