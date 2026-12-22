// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `pins.list` / `pins.forget` / `pins.adopt`: the keys and installs this
//! machine has pinned to the names of agents that speak to it from elsewhere
//! (the LAN name pin, and the WAN install pin), and the way to move one.
//!
//! A pin decides who may speak as an agent, so changing one needs proof. The
//! operator's own window, proven by the host, may change any of them. An agent's
//! connection may list the pins (fingerprints only) and `adopt` a refused LAN key,
//! but only when srv itself finds the key vouched for by the install that hosts the
//! agent (`lan_continuity`, SPEC_LAN_KEY_CONTINUITY_2026_10_29.md): the caller's
//! word counts for nothing. `forget` stays with the window: forgetting a pin makes
//! the next key shown for the name first-seen, which is exactly how an impostor
//! would get in, and it has no proof to ask for. Every change is logged to
//! `logs/pin-changes.log`, with who made it.
//! `forget` drops a pin so the next key or install shown for the name is
//! pinned; `adopt` pins the key or install that was last refused for it.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::json;

use super::*;
use crate::backend::rpc_types::{
    CommandPinsChangeData, CommandPinsListData, LanPinInfo, PinnedSendersResult, RefusedInstanceInfo, RefusedKeyInfo, WanPinInfo,
    COMMAND_PINS_ADOPT, COMMAND_PINS_FORGET, COMMAND_PINS_LIST,
};
use crate::server::caller::Caller;
use crate::server::reactive::lan_continuity::{self, fingerprint};
use crate::server::reactive::lan_refusals;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    super::service_ask::register(engine, state);
    let st = state.clone();
    engine.register_typed(COMMAND_PINS_LIST, move |_req: CommandPinsListData, ctx| {
        let state = st.clone();
        async move {
            // Fingerprints only, never a key: an agent may read them.
            if ctx.agent_id.is_empty() {
                operator(&ctx)?;
            }
            list(&state)
        }
    });

    let st = state.clone();
    engine.register_typed(COMMAND_PINS_FORGET, move |req: CommandPinsChangeData, ctx| {
        let state = st.clone();
        async move {
            operator(&ctx)?;
            change(&state, &req, Change::Forget, None)?;
            list(&state)
        }
    });

    let st = state.clone();
    engine.register_typed(COMMAND_PINS_ADOPT, move |req: CommandPinsChangeData, ctx| {
        let state = st.clone();
        async move {
            if ctx.agent_id.is_empty() {
                operator(&ctx)?;
                change(&state, &req, Change::Adopt, None)?;
            } else {
                agent_adopt(&state, &ctx, &req).await?;
            }
            list(&state)
        }
    });
}

/// `GET /api/v1/agent/pins` (the `Agents pins` action): what this machine has pinned to agent names, read-only, as the
/// person's pins screen lists it — a fingerprint of the pinned key or the pinned install's label, what was last refused
/// for the name, and when — never a key. An agent's own token is required: this is the same list the RPC `pins.list`
/// serves an agent's connection, so an agent can read what `ask_pin_change` must be asked with; the person reads the screen.
pub(crate) async fn handle_pins_list(State(state): State<AppState>, caller: Option<Extension<Caller>>) -> Response {
    if caller.as_deref().and_then(Caller::uid).is_none() {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "pins: this request carries no agent identity (X-Agent-Token): Agents pins is an agent's read of this machine's pins; the person reads the pins screen" })),
        )
            .into_response();
    }
    match list(&state) {
        Ok(pins) => Json(pins).into_response(),
        Err(message) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": message }))).into_response(),
    }
}

/// An agent's `adopt` of a refused LAN key: done only if the install that hosts the
/// agent vouches for it and this machine trusts that install, found by srv now. The
/// exception is a name with no pin yet: its first key can be accepted without a vouch
/// (there is no pin to move), and the acceptance is logged as the agent that made it.
async fn agent_adopt(state: &AppState, ctx: &RpcContext, req: &CommandPinsChangeData) -> Result<(), String> {
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    if req.kind != "lan" {
        return Err("pins: an agent adopts a LAN key only; an install pin needs the user's window".to_string());
    }
    let agent = req.agent_id.trim().to_lowercase();
    if agent.is_empty() {
        return Err("pins: no agent named".to_string());
    }
    let refused = lan_refusals::get(&agent).ok_or_else(|| format!("pins: no other key has been shown for {agent} since AgentMux started"))?;
    confirm_shown(req.expect.as_deref(), &fingerprint(&refused.key_b64), &agent)?;
    // A name with no pin yet: the key was shown and no trusted install vouched for it, so nothing was pinned.
    // Accepting it is a choice, the person's or an agent's, and is recorded as whoever made it.
    if state.mstore.lan_peer_pubkey_pin_since(&agent).map_err(|e| format!("pins: {e}"))?.is_none() {
        let shown = BASE64.decode(&refused.key_b64).map_err(|_| "pins: the refused key is not a key".to_string())?;
        if let Some(why) = lan_continuity::retired_reason(state, &agent, &shown) {
            return Err(format!("pins: not accepted: {why}"));
        }
        let held = state.mstore.lan_peer_pubkey_pin_get_or_set(&agent, &refused.key_b64).map_err(|e| format!("pins: {e}"))?;
        if held != refused.key_b64 {
            return Err(format!("pins: another key was pinned for {agent} in the meantime; look at it again"));
        }
        lan_refusals::clear(&agent);
        lan_continuity::audit(&json!({ "action": "first-pin", "kind": "lan", "agent": agent, "to": fingerprint(&held), "by": ctx.agent_id }));
        state.broker.publish_event::<crate::backend::mps_events::PinsChanged>(&(), vec![], 0);
        return Ok(());
    }
    let key = BASE64.decode(&refused.key_b64).map_err(|_| "pins: the refused key is not a key".to_string())?;
    lan_continuity::move_if_vouched(state, &agent, &key, refused.cert.as_ref(), &ctx.agent_id, true)
        .await
        .map(|_| ())
        .map_err(|why| format!("pins: not vouched for, so not accepted: {why}"))
}

fn operator(ctx: &RpcContext) -> Result<(), String> {
    ctx.operator_only("only the user lists or changes the keys and installs pinned to agent names")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Change {
    Forget,
    Adopt,
}

impl Change {
    fn as_str(self) -> &'static str {
        match self {
            Change::Forget => "forget",
            Change::Adopt => "adopt",
        }
    }
}

fn list(state: &AppState) -> Result<PinnedSendersResult, String> {
    let mut lan: Vec<LanPinInfo> = state
        .mstore
        .lan_peer_pins_list()
        .map_err(|e| format!("pins: could not read the LAN pins: {e}"))?
        .into_iter()
        .map(|(agent_id, key, pinned_at, uid_pins)| {
            let refused = lan_refusals::get(&agent_id)
                .filter(|r| r.key_b64 != key)
                .map(|r| refused_info(&r));
            let bound_to = state.mstore.lan_pin_installed(&agent_id).ok().flatten().map(|i| label(&i.host_hint, &i.instance_id));
            let review_id = super::pin_review::open_for("lan", &agent_id, "");
            LanPinInfo { key_fp: fingerprint(&key), agent_id, pinned_at, uid_pins, refused, bound_to, review_id }
        })
        .collect();
    // A name with no pin that showed a key nobody vouched for is listed with no pinned key (`key_fp` empty),
    // so the person can accept it once.
    let pinned: std::collections::HashSet<String> = lan.iter().map(|p| p.agent_id.to_lowercase()).collect();
    let mut first: Vec<LanPinInfo> = lan_refusals::all()
        .into_iter()
        .filter(|(name, _)| !pinned.contains(name))
        .map(|(agent_id, r)| LanPinInfo {
            agent_id,
            key_fp: String::new(),
            pinned_at: 0,
            uid_pins: 0,
            refused: Some(refused_info(&r)),
            bound_to: None,
            review_id: None,
        })
        .collect();
    first.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));
    lan.extend(first);
    let wan = match crate::backend::storage::wan_identity::global() {
        Some(wan) => wan
            .agent_instance_pins_list()
            .map_err(|e| format!("pins: could not read the WAN pins: {e}"))?
            .into_iter()
            .map(|p| WanPinInfo {
                instance: label(&p.host_hint, &p.instance_id),
                refused: p.conflict.map(|c| RefusedInstanceInfo {
                    instance: label(&c.host_hint, &c.instance_id),
                    last_seen_at: c.last_seen_at,
                    count: c.count as u32,
                    cause: Some("another_install_speaks".to_string()),
                }),
                review_id: super::pin_review::open_for("wan", &p.agent_id, &p.channel),
                agent_id: p.agent_id,
                channel: p.channel,
                pinned_at: p.pinned_at,
            })
            .collect(),
        None => Vec::new(),
    };
    Ok(PinnedSendersResult { lan, wan })
}

/// A refusal as the list shows it: fingerprint, when, how often, the sentence, the cause and what the pinned install says.
fn refused_info(r: &lan_refusals::Refusal) -> RefusedKeyInfo {
    RefusedKeyInfo {
        key_fp: fingerprint(&r.key_b64),
        last_seen_at: r.last_seen_at,
        count: r.count,
        why: r.why.clone(),
        cause: Some(r.cause.as_str().to_string()),
        host_says: r.host_says.map(|h| h.as_str().to_string()),
    }
}

pub(super) fn label(host_hint: &str, instance_id: &str) -> String {
    agentmux_common::jekt_sign::wan_instance_display_label(host_hint, instance_id)
}

/// A change the review path makes (`pin_review`): the agent that asked, the super agent that approved it (none when no super agent
/// reviewed it and the person's countdown was the check), and the request the change is the end of.
pub(super) struct Review<'a> {
    pub asker: &'a str,
    pub approver: Option<&'a str>,
    pub request_id: &'a str,
}

/// Changes one pin. `by` is the review that decided it (`pin_review`), and `None` when the person's own window makes the change:
/// the log says which, and for a reviewed change it names the agent that asked, the one that approved and that the countdown ended.
pub(super) fn change(state: &AppState, req: &CommandPinsChangeData, how: Change, by: Option<&Review>) -> Result<(), String> {
    let agent = req.agent_id.trim().to_lowercase();
    if agent.is_empty() {
        return Err("pins: no agent named".to_string());
    }
    let done = match req.kind.as_str() {
        "lan" => change_lan(state, &agent, how, req.expect.as_deref(), by)?,
        "wan" => change_wan(&agent, req.channel.as_deref().ok_or("pins: a WAN pin needs its channel")?, how, req.expect.as_deref())?,
        other => return Err(format!("pins: unknown kind {other:?} (lan or wan)")),
    };
    // Accepting the first key of a name that had no pin is a `first-pin`, as it is when an agent or a vouching install does it.
    let action = if how == Change::Adopt && req.kind == "lan" && done.0.is_none() { "first-pin" } else { how.as_str() };
    let mut entry = json!({ "action": action, "kind": req.kind, "agent": agent, "channel": req.channel, "from": done.0, "to": done.1, "by": by.map_or("operator", |r| r.asker) });
    if let Some(review) = by {
        entry["approved_by"] = json!(review.approver);
        entry["countdown"] = json!("ended");
    }
    lan_continuity::audit(&entry);
    state.broker.publish_event::<crate::backend::mps_events::PinsChanged>(&(), vec![], 0);
    super::pin_review::pin_changed(state, &req.kind, &agent, req.channel.as_deref().unwrap_or_default(), by.map(|r| r.request_id));
    Ok(())
}

/// What a change moved: the pin before and after, as screen labels.
type Moved = (Option<String>, Option<String>);

/// An adoption is of what the screen showed: `shown` must be the refused key or
/// install srv holds now, or something else was refused in between.
pub(super) fn confirm_shown(expect: Option<&str>, held: &str, agent: &str) -> Result<(), String> {
    match expect {
        Some(shown) if shown == held => Ok(()),
        Some(_) => Err(format!("pins: what was refused for {agent} has changed since the list; look at it again")),
        None => Err("pins: say which key or install is being accepted".to_string()),
    }
}

fn change_lan(state: &AppState, agent: &str, how: Change, expect: Option<&str>, by: Option<&Review>) -> Result<Moved, String> {
    let store_err = |e: crate::backend::storage::error::StoreError| format!("pins: {e}");
    match how {
        Change::Forget => {
            let old = state
                .mstore
                .lan_peer_pin_forget(agent)
                .map_err(store_err)?
                .ok_or_else(|| format!("pins: no LAN pin for {agent}"))?;
            lan_refusals::clear(agent);
            Ok((Some(fingerprint(&old)), None))
        }
        Change::Adopt => {
            let refused = lan_refusals::get(agent).ok_or_else(|| format!("pins: no other key has been shown for {agent} since AgentMux started"))?;
            confirm_shown(expect, &fingerprint(&refused.key_b64), agent)?;
            let old = state.mstore.lan_peer_pubkey_pin_replace(agent, &refused.key_b64).map_err(store_err)?;
            if let Some(old) = &old {
                let retired_by = by.map_or_else(|| "operator".to_string(), |r| format!("{}, after review and an unvetoed countdown", r.asker));
                lan_continuity::retire(state, agent, old, &retired_by);
            }
            lan_refusals::clear(agent);
            Ok((old.map(|k| fingerprint(&k)), Some(fingerprint(&refused.key_b64))))
        }
    }
}

fn change_wan(agent: &str, channel: &str, how: Change, expect: Option<&str>) -> Result<Moved, String> {
    let wan = crate::backend::storage::wan_identity::global().ok_or("pins: this install has no WAN identity")?;
    let store_err = |e: crate::backend::storage::error::StoreError| format!("pins: {e}");
    let pin = wan
        .agent_instance_pin_get(agent, channel)
        .map_err(store_err)?
        .ok_or_else(|| format!("pins: no WAN pin for {agent} on {channel}"))?;
    let from = Some(label(&pin.host_hint, &pin.instance_id));
    match how {
        Change::Forget => {
            wan.agent_instance_pin_forget(agent, channel).map_err(store_err)?;
            Ok((from, None))
        }
        Change::Adopt => {
            let c = pin.conflict.ok_or_else(|| format!("pins: no other install has spoken for {agent} on {channel}"))?;
            confirm_shown(expect, &label(&c.host_hint, &c.instance_id), agent)?;
            wan.agent_instance_pin_replace(agent, channel, &c.instance_id, &c.host_hint, agentmux_common::time::now_secs())
                .map_err(store_err)?;
            Ok((from, Some(label(&c.host_hint, &c.instance_id))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    async fn call(state: &AppState, ctx: Option<RpcContext>, command: &'static str, data: Value) -> (String, Option<Value>) {
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, state);
        if let Some(ctx) = ctx {
            engine.set_rpc_context(ctx);
        }
        engine.handle_message(RpcMessage { command: command.into(), reqid: "r".into(), data: Some(data), ..Default::default() });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
        (resp.error, resp.data)
    }

    #[tokio::test]
    async fn only_the_proven_operator_window_changes_pins_and_an_agent_only_adopts_with_proof() {
        let state = crate::server::tests::test_state();
        let forget = json!({ "kind": "lan", "agent_id": "maop" });
        for (command, data) in [(COMMAND_PINS_LIST, json!({})), (COMMAND_PINS_FORGET, forget.clone()), (COMMAND_PINS_ADOPT, forget.clone())] {
            let (unproven, _) = call(&state, None, command, data.clone()).await;
            assert!(unproven.starts_with("FORBIDDEN") && unproven.contains("isn't the AgentMux window"), "{command}: {unproven}");
        }
        let agent = || Some(RpcContext { agent_id: "AgentX".into(), ..Default::default() });
        // Forgetting a pin has no proof to ask for, so it stays with the window.
        let (err, _) = call(&state, agent(), COMMAND_PINS_FORGET, forget.clone()).await;
        assert!(err.starts_with("FORBIDDEN"), "{err}");
        // Listing is fingerprints only; adopting needs the vouch, and says what was missing.
        let (err, _) = call(&state, agent(), COMMAND_PINS_LIST, json!({})).await;
        assert_eq!(err, "");
        let (err, _) = call(&state, agent(), COMMAND_PINS_ADOPT, forget.clone()).await;
        assert!(!err.starts_with("FORBIDDEN") && err.contains("no other key has been shown"), "{err}");
        let (err, _) = call(&state, agent(), COMMAND_PINS_ADOPT, json!({ "kind": "wan", "agent_id": "maop", "channel": "stable" })).await;
        assert!(err.contains("LAN key only"), "{err}");
    }

    #[tokio::test]
    async fn an_agent_adopts_a_refused_lan_key_only_when_the_install_that_hosts_it_vouches() {
        use agentmux_common::jekt_sign::{generate_lan_keypair, WanKeyRecord};
        use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
        let state = crate::server::tests::test_state();
        let tmp = |name: &str| {
            let dir = tempfile::tempdir().unwrap();
            let wan = std::sync::Arc::new(crate::backend::storage::wan_identity::WanIdentityStore::open(&dir.path().join(name)).unwrap());
            (dir, wan)
        };
        let (_sdir, sender) = tmp("sender.db");
        let (_rdir, receiver) = tmp("receiver.db");
        let host = sender.instance_ensure("starpower").unwrap();
        receiver.instance_ensure("narko").unwrap();
        receiver.agent_instance_pin_get_or_set("clare", "stable", &host.instance_id, &host.host_hint, agentmux_common::time::now_secs()).unwrap();
        state.mstore.set_wan_identity(receiver);

        let (old, _) = generate_lan_keypair([1u8; 32]);
        let (new, _) = generate_lan_keypair([2u8; 32]);
        let (new_b64, old_b64) = (BASE64.encode(new), BASE64.encode(old));
        state.mstore.lan_peer_pubkey_pin_get_or_set("pinagent", &old_b64).unwrap();
        let install = crate::backend::storage::lan_peer_pin_installs::PinInstall { instance_id: host.instance_id.clone(), host_hint: host.host_hint.clone() };
        assert!(state.mstore.lan_pin_bind("pinagent", &old_b64, &install, agentmux_common::time::now_secs()).unwrap());
        let agent = || Some(RpcContext { agent_id: "AgentX".into(), ..Default::default() });
        let adopt = json!({ "kind": "lan", "agent_id": "pinagent", "expect": fingerprint(&new_b64) });

        // Refused with no certificate: not accepted, and the pin stays.
        lan_refusals::pin_mismatch_with("pinagent", &new_b64, None, Some("no certificate".into()));
        let (err, _) = call(&state, agent(), COMMAND_PINS_ADOPT, adopt.clone()).await;
        assert!(err.contains("not vouched for") && err.contains("no certificate"), "{err}");
        assert_eq!(state.mstore.lan_peer_pubkey_pin_load("pinagent").unwrap().as_deref(), Some(old_b64.as_str()));

        // Refused with the hosting install's certificate: accepted, and the audit line names the agent that asked.
        let vouch = WanKeyRecord::certify(&host.private_key, "pinagent", "lan", &new, &host.host_hint, agentmux_common::time::now_secs() + 5).unwrap();
        lan_refusals::pin_mismatch_with("pinagent", &new_b64, Some(vouch), None);
        let (err, _) = call(&state, agent(), COMMAND_PINS_ADOPT, adopt).await;
        assert_eq!(err, "");
        assert_eq!(state.mstore.lan_peer_pubkey_pin_load("pinagent").unwrap().as_deref(), Some(new_b64.as_str()));
        let audited = lan_continuity::AUDITED.lock().unwrap().iter().any(|e| e["agent"] == "pinagent" && e["by"] == "AgentX" && e["vouched_by"]["path"] == "pinned-instance");
        assert!(audited, "who accepted what, and why");
    }

    #[tokio::test]
    async fn an_agent_cannot_accept_a_retired_key_for_a_name_with_no_pin() {
        use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
        let state = crate::server::tests::test_state();
        let key = BASE64.encode([8u8; 32]);
        state.mstore.lan_retired_put("retiredname", &fingerprint(&key), 1_790_000_000, "operator").unwrap();
        lan_refusals::first_contact_with("retiredname", &key, None, None);
        let agent = || Some(RpcContext { agent_id: "AgentX".into(), ..Default::default() });
        let adopt = json!({ "kind": "lan", "agent_id": "retiredname", "expect": fingerprint(&key) });
        let (err, _) = call(&state, agent(), COMMAND_PINS_ADOPT, adopt).await;
        assert!(err.contains("was retired on"), "{err}");
        assert!(state.mstore.lan_peer_pubkey_pin_load("retiredname").unwrap().is_none(), "nothing was pinned");
    }

    #[tokio::test]
    async fn the_operator_lists_forgets_and_adopts_a_lan_pin() {
        let state = crate::server::tests::test_state();
        state.mstore.lan_peer_pubkey_pin_get_or_set("pinops", "key-a").unwrap();
        lan_refusals::pin_mismatch("pinops", "key-b");
        let op = || Some(RpcContext::operator_for_tests());

        let (err, data) = call(&state, op(), COMMAND_PINS_LIST, json!({})).await;
        assert_eq!(err, "");
        let lan = &data.unwrap()["lan"];
        let row = lan.as_array().unwrap().iter().find(|r| r["agent_id"] == "pinops").unwrap().clone();
        assert_eq!(row["key_fp"], fingerprint("key-a"));
        assert_eq!(row["refused"]["key_fp"], fingerprint("key-b"), "{row}");
        assert!(!row.to_string().contains("key-a"), "never the key itself: {row}");

        // Adopt what the screen showed: nothing, or another key, is refused.
        let (err, _) = call(&state, op(), COMMAND_PINS_ADOPT, json!({ "kind": "lan", "agent_id": "pinops" })).await;
        assert!(err.contains("say which key"), "{err}");
        lan_refusals::pin_mismatch("pinops", "key-c"); // something else is refused after the list was drawn
        let (err, _) = call(&state, op(), COMMAND_PINS_ADOPT, json!({ "kind": "lan", "agent_id": "pinops", "expect": fingerprint("key-b") })).await;
        assert!(err.contains("has changed since the list"), "{err}");
        assert_eq!(state.mstore.lan_peer_pubkey_pin_load("pinops").unwrap().as_deref(), Some("key-a"), "nothing moved");
        lan_refusals::pin_mismatch("pinops", "key-b");
        let (err, _) = call(&state, op(), COMMAND_PINS_ADOPT, json!({ "kind": "lan", "agent_id": "PinOps", "expect": fingerprint("key-b") })).await;
        assert_eq!(err, "");
        assert_eq!(state.mstore.lan_peer_pubkey_pin_load("pinops").unwrap().as_deref(), Some("key-b"));
        let (err, _) = call(&state, op(), COMMAND_PINS_ADOPT, json!({ "kind": "lan", "agent_id": "pinops" })).await;
        assert!(err.contains("no other key has been shown"), "{err}");

        let (err, _) = call(&state, op(), COMMAND_PINS_FORGET, json!({ "kind": "lan", "agent_id": "pinops" })).await;
        assert_eq!(err, "");
        assert!(state.mstore.lan_peer_pubkey_pin_load("pinops").unwrap().is_none());
        let (err, _) = call(&state, op(), COMMAND_PINS_FORGET, json!({ "kind": "lan", "agent_id": "pinops" })).await;
        assert!(err.contains("no LAN pin"), "{err}");
    }

    #[tokio::test]
    async fn a_request_for_nothing_sensible_is_refused() {
        let state = crate::server::tests::test_state();
        let op = || Some(RpcContext::operator_for_tests());
        let (err, _) = call(&state, op(), COMMAND_PINS_FORGET, json!({ "kind": "usb", "agent_id": "x" })).await;
        assert!(err.contains("unknown kind"), "{err}");
        let (err, _) = call(&state, op(), COMMAND_PINS_FORGET, json!({ "kind": "lan", "agent_id": "  " })).await;
        assert!(err.contains("no agent named"), "{err}");
        let (err, _) = call(&state, op(), COMMAND_PINS_FORGET, json!({ "kind": "wan", "agent_id": "x" })).await;
        assert!(err.contains("needs its channel") || err.contains("no WAN identity"), "{err}");
    }

    #[tokio::test]
    async fn a_name_with_no_pin_is_listed_with_its_first_key_and_the_person_or_an_agent_accepts_it_once() {
        use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
        let state = crate::server::tests::test_state();
        let key = BASE64.encode([4u8; 32]);
        lan_refusals::first_contact_with("pinfirst-a", &key, None, Some("the peer sent no certificate for the key".into()));
        let window = || Some(RpcContext::operator_for_tests());
        let (err, data) = call(&state, window(), COMMAND_PINS_LIST, json!({})).await;
        assert_eq!(err, "");
        let row = data.unwrap()["lan"].as_array().unwrap().iter().find(|p| p["agent_id"] == "pinfirst-a").cloned().expect("listed");
        assert_eq!((row["key_fp"].as_str(), row["pinned_at"].as_i64()), (Some(""), Some(0)), "nothing is pinned");
        assert_eq!(row["refused"]["key_fp"], fingerprint(&key));
        assert!(state.mstore.lan_peer_pubkey_pin_load("pinfirst-a").unwrap().is_none());

        // The window accepts what it was shown, and the name is pinned.
        let adopt = json!({ "kind": "lan", "agent_id": "pinfirst-a", "expect": fingerprint(&key) });
        let (err, _) = call(&state, window(), COMMAND_PINS_ADOPT, adopt).await;
        assert_eq!(err, "");
        assert_eq!(state.mstore.lan_peer_pubkey_pin_load("pinfirst-a").unwrap().as_deref(), Some(key.as_str()));
        let by_window = lan_continuity::AUDITED.lock().unwrap().iter().filter(|e| e["agent"] == "pinfirst-a" && e["action"] == "first-pin").count();
        assert_eq!(by_window, 1, "the window's accept of a first key is a first-pin line too");

        // An agent may accept a first key too (no vouching install is needed), recorded as the agent.
        let key_b = BASE64.encode([5u8; 32]);
        lan_refusals::first_contact_with("pinfirst-b", &key_b, None, None);
        let adopt_b = json!({ "kind": "lan", "agent_id": "pinfirst-b", "expect": fingerprint(&key_b) });
        let agent = || Some(RpcContext { agent_id: "AgentX".into(), ..Default::default() });
        let (err, _) = call(&state, agent(), COMMAND_PINS_ADOPT, adopt_b).await;
        assert_eq!(err, "");
        assert_eq!(state.mstore.lan_peer_pubkey_pin_load("pinfirst-b").unwrap().as_deref(), Some(key_b.as_str()));
        let audited = lan_continuity::AUDITED
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e["agent"] == "pinfirst-b" && e["action"] == "first-pin")
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(audited.len(), 1);
        assert_eq!(audited[0]["by"], "AgentX");
        assert!(lan_refusals::get("pinfirst-b").is_none(), "nothing left to accept");

        // What the screen showed must still be what is held: another key in between is refused.
        let key_c = BASE64.encode([6u8; 32]);
        lan_refusals::first_contact_with("pinfirst-c", &key_c, None, None);
        let stale = json!({ "kind": "lan", "agent_id": "pinfirst-c", "expect": "0000000000" });
        let (err, _) = call(&state, agent(), COMMAND_PINS_ADOPT, stale).await;
        assert!(err.contains("has changed since the list"), "{err}");
        assert!(state.mstore.lan_peer_pubkey_pin_load("pinfirst-c").unwrap().is_none());
    }

    /// `Agents pins`: an agent's token reads the same list the screen draws, fingerprints and refused values only; a
    /// request carrying only the instance key (the window, or a process that holds it) is refused.
    #[tokio::test]
    async fn an_agent_reads_the_pins_over_http_and_a_request_with_no_agent_identity_is_refused() {
        use axum::body::Body;
        use axum::http::{Method, Request, StatusCode};
        use ::tower::ServiceExt;

        let state = crate::server::tests::test_state();
        state.mstore.lan_peer_pubkey_pin_get_or_set("pinread", "key-a").unwrap();
        lan_refusals::pin_mismatch("pinread", "key-b");
        let token = crate::server::tests::token_for(&state, "pinreader");
        let app = crate::server::build_router(state.clone());

        let listed = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/agent/pins")
                    .header("X-AuthKey", "test-secret-key")
                    .header("X-Agent-Token", token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(listed.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(listed.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        let row = body["lan"].as_array().unwrap().iter().find(|r| r["agent_id"] == "pinread").cloned().expect("the pin is listed");
        assert_eq!(row["key_fp"], fingerprint("key-a"));
        assert_eq!(row["refused"]["key_fp"], fingerprint("key-b"), "{row}");
        assert!(!body.to_string().contains("key-a"), "never the key itself: {body}");

        let refused = app
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/agent/pins")
                    .header("X-AuthKey", "test-secret-key")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    }
}
