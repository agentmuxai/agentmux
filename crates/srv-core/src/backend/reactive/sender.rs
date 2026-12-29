//! Whether a jekt's sender name can be shown as an agent's.
//!
//! AgentMux's own senders (`cron`, `loop`, `github-consumer`, ...) are reserved agent names. A message that came in
//! over the LAN or the WAN and is not signed by AgentMux's own relay could carry any of them, so there such a name is
//! shown the way a name that is no agent id is shown: with a leading `?` and no reply hint.

use super::sanitize::validate_agent_id;
use crate::backend::reserved_names;

/// True when `name` may be shown, and replied to, as an agent id. `reagent_verified` is the relay's signature check
/// (`Some(true)` for a message AgentMux's own consumers signed).
pub fn is_shown_as_agent(name: &str, delivery_tier: &str, reagent_verified: Option<bool>) -> bool {
    if !validate_agent_id(name) {
        return false;
    }
    let from_afar = matches!(delivery_tier, "lan" | "wan");
    // Another computer's own sender name is no agent's, but it is what its fleet broadcasts come under, and it is shown as it is.
    !(from_afar && reagent_verified != Some(true) && reserved_names::word_in(name).is_some())
}

/// The address another person's agent is shown and answered by, `name@handle`, when the message arrived under it.
/// `handle` is that of the pairing the message came by, and `name` the sender whose signature was checked, which must be
/// an agent's: the address is put together again from the two, and any other text is no address.
pub(super) fn person_address(source_agent: Option<&str>, handle: &str, reagent_verified: Option<bool>) -> Option<String> {
    let name = source_agent?.strip_suffix(handle)?.strip_suffix('@')?;
    is_shown_as_agent(name, "lan", reagent_verified).then(|| format!("{name}@{handle}"))
}

/// The line under a message from another person's agent that says how to answer it. `msg_id` goes with the answer, so it
/// reaches the person the message came from whatever their handle is by then.
pub(super) fn person_reply_hint(address: &str, msg_id: &str, reply_none: bool) -> String {
    if reply_none {
        return "Reply: none — the sender asked for no reply".to_string();
    }
    let answering = if msg_id.is_empty() { String::new() } else { format!(", in_reply_to \"{msg_id}\"") };
    format!("Reply: mcp__agentmux__Message (action \"send\", to \"{address}\"{answering}), not a built-in SendMessage")
}

#[cfg(test)]
mod tests {
    use crate::backend::message_origin::OriginRelation;
    use crate::backend::reactive::sanitize::{jekt_origin, Marker};
    use crate::backend::reactive::types::{InjectionRequest, LanPerson};
    use super::*;

    #[test]
    fn a_reserved_name_from_afar_without_the_relay_signature_is_not_shown_as_an_agent() {
        for tier in ["lan", "wan"] {
            for name in ["cron", "github-consumer", "Muxreview", "cr0n", "operator", "swarm-2"] {
                assert!(!is_shown_as_agent(name, tier, None), "{name} over {tier}");
                assert!(!is_shown_as_agent(name, tier, Some(false)), "{name} over {tier}");
            }
        }
    }

    #[test]
    fn the_relay_signature_and_the_host_keep_the_names_working() {
        assert!(is_shown_as_agent("github-consumer", "wan", Some(true)));
        assert!(is_shown_as_agent("cron", "host", None));
        assert!(is_shown_as_agent("loop", "channel", None));
    }

    #[test]
    fn an_ordinary_sender_is_unchanged() {
        for tier in ["host", "channel", "lan", "wan"] {
            assert!(is_shown_as_agent("agentx", tier, None), "{tier}");
        }
        assert!(!is_shown_as_agent("not an id", "host", None));
    }

    fn origin_of(from: &str, tier: &str, relay_signed: Option<bool>) -> crate::backend::message_origin::MessageOrigin {
        use super::super::types::InjectionRequest;
        let req = InjectionRequest { source_agent: Some(from.to_string()), reagent_verified: relay_signed, ..Default::default() };
        super::super::sanitize::jekt_origin(&req, "coord", tier, "msg-1", 1_000)
    }

    #[test]
    fn the_stored_origin_keeps_the_claimed_sender_marked_as_unproven() {
        use crate::backend::blockcontroller::health::TriggerKind;
        for tier in ["lan", "wan"] {
            for name in ["github-consumer", "cron", "Muxreview"] {
                let origin = origin_of(name, tier, None);
                assert_eq!(origin.from.as_deref(), Some(format!("?{name}").as_str()), "{name} over {tier}");
                assert_eq!(origin.kind, TriggerKind::Agent, "an unproven {name} is never the kind its name implies");
            }
        }
        let odd = origin_of("not an id", "host", None);
        assert_eq!(odd.from.as_deref(), Some("?not_an_id"));
    }

    #[test]
    fn a_proven_or_ordinary_sender_is_stored_under_its_own_name() {
        use crate::backend::blockcontroller::health::TriggerKind;
        assert_eq!(origin_of("github-consumer", "wan", Some(true)).from.as_deref(), Some("github-consumer"));
        assert_eq!(origin_of("github-consumer", "wan", Some(true)).kind, TriggerKind::Service);
        assert_eq!(origin_of("cron", "host", None).kind, TriggerKind::Schedule);
        assert_eq!(origin_of("agentx", "wan", None).from.as_deref(), Some("agentx"));
    }

    fn bea() -> LanPerson {
        LanPerson { id: "loc:bbbbbbbbbbbbbbbb".into(), name: "Bea".into(), handle: "bea".into(), relation: OriginRelation::Other, paired: true }
    }

    /// A message over the LAN named `from`, from `person` when the gate found one.
    fn arrived(from: &str, person: Option<LanPerson>) -> InjectionRequest {
        InjectionRequest {
            source_agent: Some(from.into()),
            target_agent: "ada".into(),
            delivery_tier: Some("lan".into()),
            lan_person: person,
            ..Default::default()
        }
    }

    fn shown(req: &InjectionRequest) -> (String, String, Option<String>) {
        let marker = Marker::from_request(req, "hello", "coord", false, "m-1").wrap();
        let from = marker.split_once(" FROM=").and_then(|(_, rest)| rest.split_once(' ')).map(|(from, _)| from.to_string()).unwrap();
        let reply = marker.lines().find(|l| l.starts_with("Reply: ")).unwrap().to_string();
        (from, reply, jekt_origin(req, "coord", "lan", "m-1", 1).from)
    }

    #[test]
    fn a_proven_persons_agent_is_shown_and_recorded_by_the_address_that_answers_it() {
        let (from, reply, recorded) = shown(&arrived("bo@bea", Some(bea())));
        assert_eq!(from, "bo@bea");
        assert!(reply.contains("to \"bo@bea\", in_reply_to \"m-1\""), "{reply}");
        assert_eq!(recorded.as_deref(), Some("bo@bea"));
    }

    #[test]
    fn a_persons_agent_that_wants_no_reply_is_offered_none() {
        let mut req = arrived("bo@bea", Some(bea()));
        req.reply = Some("none".into());
        let (from, reply, _) = shown(&req);
        assert_eq!(from, "bo@bea");
        assert!(!reply.contains("mcp__agentmux__Message"), "{reply}");
    }

    #[test]
    fn a_name_with_an_at_sign_is_not_taken_for_a_persons_agent() {
        let mine = arrived("bo@bea", None);
        let mut proven = arrived("bo@bea", None);
        proven.lan_verified = Some(true);
        let local = InjectionRequest { delivery_tier: None, ..arrived("bo@bea", None) };
        let mut failed = arrived("bo@bea", Some(bea()));
        failed.lan_verified = Some(false);
        // Proven as Bea's, but the name it signed as is no agent's, or is one of AgentMux's own.
        let doubled = arrived("bo@cal@bea", Some(bea()));
        let elsewhere = arrived("bo@cal", Some(bea()));
        let reserved = arrived("cron@bea", Some(bea()));
        for req in [&mine, &proven, &local, &failed, &doubled, &elsewhere, &reserved] {
            let (from, reply, _) = shown(req);
            assert!(from.starts_with('?'), "{from}");
            assert_eq!(reply, "Reply: not available — the sender is not an agent id", "{from}");
        }
    }
}
