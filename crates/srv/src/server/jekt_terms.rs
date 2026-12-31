// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! Where a message is made, its sender's machine settles what the agent asked of it (kind, reply, times, task, thread) and
//! refuses one that breaks the Jekt v2 draft (section 7.3), whoever the recipient is.

use crate::backend::jekt_v2::{settle, Terms};
use crate::backend::reactive::handler::LookupOutcome;
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::reactive::ReactiveHandler;

/// Whether `req` is a message an agent here is sending, first hop (the one place the rules are enforced).
pub(super) fn made_here(auth_via: super::auth::ReactiveAuthVia, req: &InjectionRequest) -> bool {
    auth_via == super::auth::ReactiveAuthVia::FullAuthKey && req.forward_hops == 0 && req.delivery_tier.as_deref() == Some("host")
}

/// Settle `req`'s terms and make `req.reply` say what the message asks for, so the marker, the reply check and the envelope
/// agree; `Err` is the reason the draft does not allow it.
fn apply(req: &mut InjectionRequest) -> Result<(), String> {
    let terms = Terms::of(req);
    let (_, reply) = settle(&terms)?;
    let expires_in = terms.expires_in;
    // A quote is refused here, before anything is sent, when this machine did not hear the person say it (draft 8.3 step 1).
    if let (Some(source), Some(quote_of)) = (req.source_agent.as_deref(), terms.quote_of) {
        crate::backend::jekt_quotes::find(source, quote_of, agentmux_common::time::now_secs())?;
    }
    // A message sent on the strength of another, or asking for a sensitive action, is refused here unless its chain can be made (Jekt 2.2).
    if let Some(source) = req.source_agent.as_deref() {
        crate::backend::jekt_chain::check_terms(source, &terms, agentmux_common::time::now_secs())?;
    }
    // `optional` is what a v1 message means by saying nothing: it stays unsaid.
    if reply.as_str() != "optional" || req.reply.is_some() {
        req.reply = Some(reply.as_str().to_string());
    }
    // `expires_in` counts from now, so it holds for a message kept here for later too. An earlier deadline stands.
    if let Some(secs) = expires_in {
        let at = agentmux_common::time::now_ms().saturating_add((secs as i64).saturating_mul(1000));
        req.expires_at_ms = Some(req.expires_at_ms.map_or(at, |sent| sent.min(at)));
    }
    Ok(())
}

/// How many seconds the message is kept from `began_ms` (when its send started), when its own deadline ends before the 24 hours
/// a held one is kept. Only `expires_at_ms` counts: it is what a held copy stores. Terms that were not applied to it say nothing.
pub(super) fn own_deadline_s(req: &InjectionRequest, began_ms: i64) -> Option<u64> {
    let secs = u64::try_from((req.expires_at_ms? - began_ms) / 1000).unwrap_or(0);
    (secs < (agentmux_common::jekt_windows::HELD_TTL_MS / 1000) as u64).then_some(secs)
}

/// A held answer, or one whose copy is also held here, says the sender's own deadline ([`own_deadline_s`]) and not the hold's
/// 24 hours: `held_for_s` for a client that writes its own words, and in the reason.
pub(super) fn say_deadline(answer: &mut serde_json::Value, own_s: Option<u64>) {
    let holds = answer.get("held").and_then(serde_json::Value::as_bool) == Some(true) || answer.get("held_copy_host").is_some();
    // A resend is not stored: the copy that stands keeps its own deadline, which the hold put on the answer.
    let own_s = match answer.get("duplicate_of") {
        Some(_) => answer.get("held_for_s").and_then(serde_json::Value::as_u64),
        None => own_s,
    };
    let Some(secs) = own_s.filter(|_| holds) else { return };
    let window = agentmux_common::jekt_windows::held_window_words(secs);
    let why = answer.get("error").and_then(serde_json::Value::as_str).map(|why| why.replace("up to 24 h", &format!("up to {window}")));
    if let Some(why) = why {
        answer["error"] = why.into();
    }
    answer["held_for_s"] = secs.into();
}

/// Refuse a message whose kind, reply, times, task or thread the draft does not allow; otherwise make `req.reply` say what
/// the message asks for, so the marker, the reply check and the envelope agree. A message from another host is left as it came.
pub(super) fn settle_terms(auth_via: super::auth::ReactiveAuthVia, req: &mut InjectionRequest) -> Option<serde_json::Value> {
    let source = req.source_agent.clone().filter(|s| !s.is_empty() && s != "cron")?;
    if !made_here(auth_via, req) {
        return None;
    }
    match apply(req) {
        Ok(()) => None,
        Err(why) => {
            tracing::info!(source = %source, target = %req.target_agent, "reactive inject: refusing a message that breaks the Jekt v2 rules");
            Some(serde_json::json!({
                "success": false,
                "refused": true,
                "error": format!("Not sent: {why}."),
                "request_id": req.request_id.clone().unwrap_or_default(),
            }))
        }
    }
}

/// The answer to send back for a message that is not sent: nothing reaches the receiver, and a quote or a sensitive action is never
/// sent as plain words.
pub(super) fn refused_answer(req: &InjectionRequest, why: &str) -> serde_json::Value {
    serde_json::json!({
        "success": false,
        "refused": true,
        "error": format!("Not sent: {why}."),
        "request_id": req.request_id.clone().unwrap_or_default(),
    })
}

/// A quote or a link names its receiver, and the next link is signed with the receiver's own id. So a message that carries one, to
/// an agent defined here and named another way (a display name, a former name), is addressed by that id before anything signs it:
/// the envelope's receiver and what is signed are then the same. Left as typed when the name stands for no agent here or for more
/// than one, and when the id would reach another pane than the typed name does (`same_receiver`).
pub(super) fn address_by_id(
    store: &crate::backend::storage::store::Store,
    handler: &ReactiveHandler,
    auth_via: super::auth::ReactiveAuthVia,
    req: &mut InjectionRequest,
) {
    let terms = Terms::of(req);
    let signs_the_receiver = terms.quote_of.is_some() || terms.act_on.is_some() || terms.action.is_some();
    if !signs_the_receiver || !made_here(auth_via, req) {
        return;
    }
    let found = |name: &str| store.agent_defs_for_target(name).unwrap_or_default().into_iter().filter(|d| d.is_seeded == 0).collect::<Vec<_>>();
    let mut defs = found(&req.target_agent);
    if defs.is_empty() {
        defs = found(&agentmux_common::slug::agent_route_name(&req.target_agent));
    }
    if let [def] = defs.as_slice() {
        let renames = !def.slug.is_empty() && !def.slug.eq_ignore_ascii_case(&req.target_agent);
        if renames && same_receiver(handler, &req.target_agent, &def.id, &def.slug) {
            req.target_agent = def.slug.clone();
        }
    }
}

/// Whether the id delivers where the typed name does: no running pane holds the name, or the one that holds it is this agent's
/// own (renamed, or running under its display name) and holds the id too.
fn same_receiver(handler: &ReactiveHandler, typed: &str, uid: &str, slug: &str) -> bool {
    if !handler.has_live_name(typed) {
        return true;
    }
    let own = handler.block_for_uid(uid);
    let on_own = |name: &str| matches!(handler.lookup_by_name(name), LookupOutcome::One(reg) if Some(&reg.block_id) == own.as_ref());
    on_own(typed) && on_own(slug)
}

/// What a message made here carries to its receiver (`backend::jekt_local`): the person's words it quotes and the chain it acts on,
/// signed with this install's key and checked as an envelope's are, so a receiver on this machine sees `QUOTE=` and `CHAIN=` as a
/// receiver on another machine does. A message to another machine is made over again for it (`lan_v2`, `jekt_body`) from the same
/// terms.
///
/// Only the agent the caller's token names may ask for them: the words are this machine's record of what the person typed to
/// `source_agent`, and a name the caller merely wrote in the message (`actor::uid_owns_name`, as for `wan_signer`) must not be able to
/// borrow another agent's. A message that asks for a quote, a chain or a sensitive action from a caller that does not own its sender
/// is refused, never sent as plain words. `Some` is the answer to send back.
pub(super) fn attach_attested(
    store: &crate::backend::storage::store::Store,
    caller_uid: &str,
    auth_via: super::auth::ReactiveAuthVia,
    req: &mut InjectionRequest,
) -> Option<serde_json::Value> {
    if !made_here(auth_via, req) {
        return None;
    }
    let terms = Terms::of(req);
    if terms.quote_of.is_none() && terms.act_on.is_none() && terms.action.is_none() {
        return None;
    }
    // A message that names no sender, or a fire of the scheduler, owns no name: it carries no person's words either.
    let source = req.source_agent.clone().unwrap_or_default();
    if caller_uid.is_empty() || !super::actor::uid_owns_name(store, caller_uid, &source) {
        tracing::info!(target = %req.target_agent, "reactive inject: refusing a quote or sensitive action from a caller that is not the sender it names");
        return Some(refused_answer(req, "a quote or a sensitive action goes only from the agent your token names, and the sender is not this caller"));
    }
    let msgid = match req.request_id.as_deref() {
        Some(id) if !id.is_empty() => id.to_string(),
        _ => {
            let id = uuid::Uuid::new_v4().to_string();
            req.request_id = Some(id.clone());
            id
        }
    };
    let seed = crate::backend::storage::wan_identity::global()
        .and_then(|w| w.instance_ensure(&crate::backend::reactive::registry::local_host_label()).ok())
        .map(|instance| instance.private_key);
    match crate::backend::jekt_local::delivery_for(req, &msgid, seed.as_ref().map(|s| s.as_slice()), agentmux_common::time::now_secs()) {
        Ok(Some(delivery)) => {
            req.v2 = Some(delivery);
            None
        }
        Ok(None) => None,
        Err(why) => {
            tracing::info!(target = %req.target_agent, "reactive inject: refusing a message whose quote or chain cannot be attested");
            Some(refused_answer(req, &why))
        }
    }
}

/// Whether `req` is a message with the person's words behind a sensitive action: on the sender's machine its own terms say so, and
/// on the receiver's the envelope it opened does (a received message carries no terms).
pub(super) fn asks_for_action(req: &InjectionRequest) -> bool {
    let Some(delivery) = req.v2.as_ref() else { return false };
    Terms::of(req).action.is_some() || delivery.chain.as_ref().is_some_and(|chain| chain.action.is_some())
}

/// The answer for a message that asks for a sensitive action when it would be kept for later (the agent is away, signed out, out of
/// quota or its API is offline). What the person typed rides the delivery and is not kept with a held message, so a replay would show
/// the action as plain words: it is refused instead, and the sender sends it again when the agent is working. `None` for any other message.
pub(super) fn refuse_hold_of_action(req: &InjectionRequest) -> Option<serde_json::Value> {
    if !asks_for_action(req) {
        return None;
    }
    Some(refused_answer(
        req,
        "the agent cannot take it now, and a message that asks for a sensitive action is not kept for later because the person's words would not go with it: send it again when the agent is working",
    ))
}

/// Whether `req` asks a question that needs an answer: such a message may be sent in reply to one that wanted no reply (draft 7.3 item 1).
pub(super) fn needs_an_answer(req: &InjectionRequest) -> bool {
    req.terms.as_deref().and_then(|t| t.kind.as_deref()) == Some("question") && req.reply.as_deref() == Some("required")
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::message_terms::MessageTerms;

    fn request(kind: Option<&str>, reply: Option<&str>) -> InjectionRequest {
        InjectionRequest {
            target_agent: "jack-target".into(),
            source_agent: Some("jack-sender".into()),
            delivery_tier: Some("host".into()),
            terms: kind.map(|k| Box::new(MessageTerms { kind: Some(k.to_string()), ..Default::default() })),
            reply: reply.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn a_kind_that_wants_no_reply_makes_the_message_say_so() {
        let mut info = request(Some("info"), None);
        assert!(apply(&mut info).is_ok());
        assert_eq!(info.reply.as_deref(), Some("none"));
        let mut plain = request(None, None);
        assert!(apply(&mut plain).is_ok());
        assert_eq!(plain.reply, None, "an ordinary message still says nothing about a reply");
        let mut question = request(Some("question"), None);
        assert!(apply(&mut question).is_ok());
        assert_eq!(question.reply.as_deref(), Some("required"));
        assert!(needs_an_answer(&question));
        assert!(!needs_an_answer(&request(Some("question"), Some("optional"))));
    }

    #[test]
    fn a_message_breaking_a_rule_is_refused_with_the_reason() {
        let mut bad = request(Some("info"), None);
        bad.terms.as_mut().unwrap().reply_within = Some(30);
        assert!(apply(&mut bad).unwrap_err().contains("reply_within"));
        let mut long = request(None, None);
        long.terms = Some(Box::new(MessageTerms { expires_in: Some(crate::backend::jekt_v2::MAX_LIFETIME_SECS + 1), ..Default::default() }));
        assert!(apply(&mut long).is_err());
    }

    #[test]
    fn only_a_message_made_here_is_held_to_the_rules() {
        let req = request(None, None);
        assert!(made_here(super::super::auth::ReactiveAuthVia::FullAuthKey, &req));
        let mut hopped = request(None, None);
        hopped.forward_hops = 1;
        assert!(!made_here(super::super::auth::ReactiveAuthVia::FullAuthKey, &hopped));
    }

    #[test]
    fn a_quote_of_words_this_machine_did_not_hear_is_refused_before_anything_is_sent() {
        let now = agentmux_common::time::now_secs();
        crate::backend::jekt_quotes::record("jack-sender", "person", "ship it", now - 30);
        let asked = |id: String| {
            let mut req = request(None, None);
            req.terms = Some(Box::new(MessageTerms { quote_of: Some(id), ..Default::default() }));
            req
        };
        assert!(apply(&mut asked((now - 30).to_string())).is_ok(), "a message the person typed to this agent can be quoted");
        for (unfounded, why) in [((now - 31).to_string(), "no message your person typed to you"), ("ship it".to_string(), "number after TS=")] {
            let refused = apply(&mut asked(unfounded)).unwrap_err();
            assert!(refused.contains(why), "{refused}");
        }
    }

    fn store_with_sender_a() -> crate::backend::storage::store::Store {
        let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
        for (uid, slug) in [("uid-quote-a", "quote-agent-a"), ("uid-quote-b", "quote-agent-b")] {
            let mut def = crate::backend::storage::agents::test_agent_def(uid, slug, "claude", "agent", 1, "");
            def.slug = slug.into();
            store.agent_def_insert(&mut def).unwrap();
        }
        store
    }

    fn quoting(source: &str, action: Option<&str>) -> InjectionRequest {
        let now = agentmux_common::time::now_secs();
        crate::backend::jekt_quotes::record("quote-agent-b", "person", "release it", now - 30);
        let mut req = request(None, None);
        req.source_agent = Some(source.into());
        req.terms = Some(Box::new(MessageTerms { quote_of: Some((now - 30).to_string()), action: action.map(str::to_string), ..Default::default() }));
        req
    }

    #[test]
    fn a_caller_cannot_quote_the_words_a_person_typed_to_another_agent() {
        let store = store_with_sender_a();
        let via = super::super::auth::ReactiveAuthVia::FullAuthKey;
        // The caller is agent A, the message names agent B (who has the person's words on record), with and without an action.
        for action in [Some("release"), None] {
            let mut req = quoting("quote-agent-b", action);
            let refused = attach_attested(&store, "uid-quote-a", via, &mut req).expect("refused");
            assert_eq!(refused["refused"], true);
            assert!(refused["error"].as_str().unwrap().contains("not this caller"), "{refused}");
            assert!(req.v2.is_none(), "nothing was attested");
        }
        // A caller with no agent token (a full key alone) names no sender it owns.
        let mut anon = quoting("quote-agent-b", Some("release"));
        assert!(attach_attested(&store, "", via, &mut anon).is_some());
        assert!(anon.v2.is_none());
    }

    #[test]
    fn expires_in_is_the_deadline_of_a_message_kept_here_too() {
        let asked = |sent: Option<i64>| {
            let mut req = request(None, None);
            req.terms = Some(Box::new(MessageTerms { expires_in: Some(600), ..Default::default() }));
            req.expires_at_ms = sent;
            assert!(settle_terms(super::super::auth::ReactiveAuthVia::FullAuthKey, &mut req).is_none());
            req
        };
        let before = agentmux_common::time::now_ms();
        let row = super::super::jekt_hold::held_row(&asked(None), "r-expires".into(), before);
        let at = row.sender_expires_at_ms.expect("the held row has the deadline");
        assert!((before + 600_000..=agentmux_common::time::now_ms() + 600_000).contains(&at), "{at}");
        assert_eq!(asked(Some(before + 1_000)).expires_at_ms, Some(before + 1_000), "an earlier one stands");
    }

    #[test]
    fn the_agent_the_token_names_is_not_refused_for_owning_its_name() {
        let store = store_with_sender_a();
        let mut req = quoting("quote-agent-b", None);
        // Owner: it passes the owner check (this test host has no instance key, so a bare quote goes as words, unrefused).
        assert!(attach_attested(&store, "uid-quote-b", super::super::auth::ReactiveAuthVia::FullAuthKey, &mut req).is_none());
    }

    #[test]
    fn a_message_with_no_quote_or_chain_needs_no_owner() {
        let store = store_with_sender_a();
        let mut plain = request(None, None);
        assert!(attach_attested(&store, "", super::super::auth::ReactiveAuthVia::FullAuthKey, &mut plain).is_none());
    }

    #[test]
    fn a_sensitive_action_is_refused_rather_than_kept_for_later_without_its_words() {
        let mut action = request(None, None);
        action.terms = Some(Box::new(MessageTerms { action: Some("release".into()), ..Default::default() }));
        assert!(refuse_hold_of_action(&action).is_none(), "nothing was attested: the send itself was refused earlier");
        action.v2 = Some(crate::backend::jekt_v2::Delivery { kind: "work", reply: "optional", priority: "normal", expires: None, due: None, quote: None, service: None, order: None, chain: None });
        let refused = refuse_hold_of_action(&action).expect("refused");
        assert_eq!(refused["refused"], true);
        assert!(refused["error"].as_str().unwrap().contains("not kept for later"), "{refused}");
        let mut quoting = request(None, None);
        quoting.terms = Some(Box::new(MessageTerms { quote_of: Some("1".into()), ..Default::default() }));
        quoting.v2 = action.v2.clone();
        assert!(refuse_hold_of_action(&quoting).is_none(), "a bare quote is kept as words, as before");
    }

    #[test]
    fn a_sensitive_action_a_receiver_opened_from_an_envelope_is_refused_too() {
        use crate::backend::jekt_v2::{Chained, Delivery};
        let received = |action: Option<&'static str>| {
            let mut req = request(None, None);
            req.v2 = Some(Delivery {
                kind: "work",
                reply: "optional",
                priority: "normal",
                expires: None,
                due: None,
                quote: None,
                service: None,
                order: None,
                chain: Some(Box::new(Chained { status: "verified", path: "mira>agent-a>agenty".into(), raw: serde_json::json!({}), root: None, action })),
            });
            req
        };
        assert!(received(Some("deploy")).terms.is_none(), "a received message carries no terms of its own");
        let refused = refuse_hold_of_action(&received(Some("deploy"))).expect("refused");
        assert_eq!(refused["refused"], true);
        assert!(refuse_hold_of_action(&received(None)).is_none(), "a chain with no action is kept as before");
    }

    #[test]
    fn a_quote_to_an_agent_here_under_another_name_is_addressed_by_its_id() {
        let store = crate::backend::storage::store::Store::open_in_memory().unwrap();
        for (uid, name, slug) in [("uid-lead", "Lead Dev #2", "lead-dev-2-x"), ("uid-twin-a", "Twin Bot", "twin-a"), ("uid-twin-b", "Twin-Bot", "twin-b")] {
            let mut def = crate::backend::storage::agents::test_agent_def(uid, name, "claude", "agent", 1, "");
            def.slug = slug.into();
            store.agent_def_insert(&mut def).unwrap();
        }
        let via = super::super::auth::ReactiveAuthVia::FullAuthKey;
        let quote_of = || Some(Box::new(MessageTerms { quote_of: Some("1800000000".into()), ..Default::default() }));
        let nobody = ReactiveHandler::new();
        // The agent's own pane, running under its display name (as after a rename) and its id.
        let own = ReactiveHandler::new();
        own.register_agent_full("Lead-Dev-2", "block-lead", None, 1, Some("lead-dev-2-x"), Some("uid-lead"), "test").unwrap();
        // Another pane holds the name.
        let other = ReactiveHandler::new();
        other.register_agent_full("Lead-Dev-2", "block-other", None, 1, None, Some("uid-other"), "test").unwrap();
        let addressed = |target: &str, terms: Option<Box<MessageTerms>>, running: &ReactiveHandler, hops: u8| {
            let mut req = InjectionRequest { target_agent: target.into(), terms, forward_hops: hops, ..request(None, None) };
            address_by_id(&store, running, via, &mut req);
            req.target_agent
        };
        for name in ["Lead-Dev-2", "Lead Dev #2"] {
            assert_eq!(addressed(name, quote_of(), &nobody, 0), "lead-dev-2-x", "{name}");
        }
        let action = Some(Box::new(MessageTerms { action: Some("deploy".into()), ..Default::default() }));
        assert_eq!(addressed("Lead-Dev-2", action, &nobody, 0), "lead-dev-2-x");
        assert_eq!(addressed("Lead-Dev-2", quote_of(), &own, 0), "lead-dev-2-x");
        // Left as typed: two agents of that name, none here, no quote or chain, another pane holding the name, and not a first hop.
        assert_eq!(addressed("Twin-Bot", quote_of(), &nobody, 0), "Twin-Bot");
        assert_eq!(addressed("elsewhere-agent", quote_of(), &nobody, 0), "elsewhere-agent");
        assert_eq!(addressed("Lead-Dev-2", None, &own, 0), "Lead-Dev-2");
        assert_eq!(addressed("Lead-Dev-2", quote_of(), &other, 0), "Lead-Dev-2");
        assert_eq!(addressed("Lead-Dev-2", quote_of(), &nobody, 1), "Lead-Dev-2");
    }

    #[test]
    fn a_message_that_names_no_sender_cannot_ask_for_a_quote_or_a_sensitive_action() {
        let store = store_with_sender_a();
        let via = super::super::auth::ReactiveAuthVia::FullAuthKey;
        for (source, caller) in [(None, "uid-quote-a"), (Some("cron"), "uid-quote-a"), (None, "")] {
            let mut req = quoting("quote-agent-b", Some("release"));
            req.source_agent = source.map(str::to_string);
            let refused = attach_attested(&store, caller, via, &mut req).expect("refused");
            assert_eq!(refused["refused"], true, "{source:?} {caller}");
            assert!(req.v2.is_none());
        }
    }

    /// A held answer says how long the message is really kept: the sender's `expires_in` when it ends before the hold does.
    #[tokio::test]
    async fn a_held_answer_says_the_senders_deadline_when_it_is_sooner() {
        use tower::ServiceExt;
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::agents::test_agent_def("uid-away", "away-agent", "claude", "agent", 1, "");
        def.slug = "away-agent".into();
        state.mstore.agent_def_insert(&mut def).unwrap();
        let send = |source: Option<&'static str>, message: &'static str, expires_in: u64| {
            let state = state.clone();
            async move {
                let body = serde_json::json!({ "target_agent": "away-agent", "source_agent": source, "message": message, "reply": "none", "terms": { "expires_in": expires_in } });
                // The global handler's rate limiter is shared by every test (10/s): an attempt it refused is sent again.
                for _ in 0..25 {
                    let request = axum::http::Request::builder()
                        .method("POST")
                        .uri("/agentmux/reactive/inject")
                        .header("X-AuthKey", "test-secret-key")
                        .header("Content-Type", "application/json")
                        .body(axum::body::Body::from(body.to_string()))
                        .unwrap();
                    let response = crate::server::build_router(state.clone()).oneshot(request).await.unwrap();
                    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
                    let answer = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap();
                    if answer["error"] != "rate limit exceeded" {
                        return answer;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                }
                panic!("still rate limited");
            }
        };
        let short = send(Some("sender"), "hi", 60).await;
        let kept = short["held_for_s"].as_u64().unwrap_or_default();
        assert!(short["held"] == true && (60..=65).contains(&kept), "{short}");
        let why = short["error"].as_str().unwrap();
        assert!(why.contains(&format!("up to {kept} seconds")) && !why.contains("24 h"), "{why}");
        // A later deadline than the hold, and terms that are not applied (no sender): the message is kept the 24 hours, and says so.
        for (source, message, expires_in) in [(Some("sender"), "later", 172_800), (None, "no sender", 60)] {
            let answer = send(source, message, expires_in).await;
            assert!(answer["held_for_s"].is_null() && answer["error"].as_str().unwrap().contains("up to 24 h"), "{answer}");
        }
        // The same words again are not held twice: the answer says the deadline of the copy that stands, not the resend's.
        let again = send(Some("sender"), "hi", 172_800).await;
        let left = again["held_for_s"].as_u64().unwrap_or_default();
        assert!(again["duplicate_of"].is_string() && (30..=65).contains(&left), "{again}");
        assert!(again["error"].as_str().unwrap().contains(&format!("up to {left} seconds")), "{again}");
        let sooner = send(Some("sender"), "later", 60).await;
        assert!(sooner["duplicate_of"].is_string() && sooner["held_for_s"].is_null(), "{sooner}");
        assert!(sooner["error"].as_str().unwrap().contains("up to 24 h"), "{sooner}");
    }
}
