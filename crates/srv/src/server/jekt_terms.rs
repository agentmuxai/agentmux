// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! Where a message is made, its sender's machine settles what the agent asked of it (kind, reply, times, task, thread) and
//! refuses one that breaks the Jekt v2 draft (section 7.3), whoever the recipient is.

use crate::backend::jekt_v2::{settle, Terms};
use crate::backend::reactive::types::InjectionRequest;

/// Whether `req` is a message an agent here is sending, first hop (the one place the rules are enforced).
fn made_here(auth_via: super::auth::ReactiveAuthVia, req: &InjectionRequest) -> bool {
    auth_via == super::auth::ReactiveAuthVia::FullAuthKey && req.forward_hops == 0 && req.delivery_tier.as_deref() == Some("host")
}

/// Settle `req`'s terms and make `req.reply` say what the message asks for, so the marker, the reply check and the envelope
/// agree; `Err` is the reason the draft does not allow it.
fn apply(req: &mut InjectionRequest) -> Result<(), String> {
    let terms = Terms::of(req);
    let (_, reply) = settle(&terms)?;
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
    Ok(())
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

/// What a message made here carries to its receiver (`backend::jekt_local`): the person's words it quotes and the chain it acts on,
/// signed with this install's key and checked as an envelope's are, so a receiver on this machine sees `QUOTE=` and `CHAIN=` as a
/// receiver on another machine does. A message to another machine is made over again for it (`lan_v2`, `jekt_body`) from the same
/// terms. `Err` is the answer to send back: a message that asks for a sensitive action is never sent as plain words.
pub(super) fn attach_attested(auth_via: super::auth::ReactiveAuthVia, req: &mut InjectionRequest) -> Option<serde_json::Value> {
    if !req.source_agent.as_deref().is_some_and(|s| !s.is_empty() && s != "cron") || !made_here(auth_via, req) {
        return None;
    }
    let terms = Terms::of(req);
    if terms.quote_of.is_none() && terms.act_on.is_none() && terms.action.is_none() {
        return None;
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
            Some(serde_json::json!({
                "success": false,
                "refused": true,
                "error": format!("Not sent: {why}."),
                "request_id": msgid,
            }))
        }
    }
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
}
