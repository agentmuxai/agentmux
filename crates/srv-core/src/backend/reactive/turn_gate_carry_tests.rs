// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a delivery does with the sender's mark (`turn_gate_send`): a message of work from an agent that needs the person marks its
//! recipient with the same root, and every message it sends says so in its marker.

use std::sync::{Arc, Mutex};

use agentmux_common::message_terms::MessageTerms;

use super::handler::Handler;
use super::types::InjectionRequest;
use crate::backend::turn_gate;

fn uid_of(block: &str) -> String {
    format!("uid-of-{block}")
}

fn world(blocks: &[&str]) -> (Handler, Arc<Mutex<Vec<String>>>) {
    let mut h = Handler::new();
    for block in blocks {
        h.register_agent_full(&format!("Agent {block}"), block, None, 0, None, Some(uid_of(block).as_str()), "test").unwrap();
    }
    let sent = Arc::new(Mutex::new(Vec::new()));
    let sent2 = sent.clone();
    h.set_input_sender(Arc::new(move |_: &str, bytes: &[u8]| {
        sent2.lock().unwrap().push(String::from_utf8_lossy(bytes).to_string());
        Ok(())
    }));
    h.set_uid_identity_confirmer(Arc::new(|block: &str| Some(uid_of(block))));
    (h, sent)
}

fn from_to(h: &mut Handler, from: &str, to: &str, terms: Option<MessageTerms>, in_reply_to: Option<&str>) -> bool {
    let req = InjectionRequest {
        target_agent: uid_of(to),
        source_agent: Some(format!("agent-{from}")),
        audit_source_uid: uid_of(from),
        message: format!("please look at {to}"),
        request_id: Some(format!("carry-{from}-{to}")),
        terms: terms.map(Box::new),
        in_reply_to: in_reply_to.map(str::to_string),
        ..Default::default()
    };
    let r = h.inject_message(req);
    assert!(r.success, "{:?}", r.error);
    true
}

fn said_marked(sent: &Arc<Mutex<Vec<String>>>) -> bool {
    sent.lock().unwrap().iter().any(|text| text.contains("SENDER_MARKED=1"))
}

#[tokio::test]
async fn a_message_of_work_from_a_marked_agent_marks_its_recipient_with_the_same_root_and_says_who_sent_it() {
    let (mut h, sent) = world(&["carry-a", "carry-b", "carry-c"]);
    turn_gate::mark("carry-a", "the-origin", "network-claimed", "m-0", agentmux_common::time::now_ms_u64());
    from_to(&mut h, "carry-a", "carry-b", None, None);
    assert_eq!(turn_gate::mark_of("carry-b").expect("the recipient is marked").roots, ["carry-a"]);
    assert!(said_marked(&sent), "the marker says its sender needs the person");
    // The recipient passes the work on: the same root, so one answer at the root lifts all three.
    from_to(&mut h, "carry-b", "carry-c", None, None);
    assert_eq!(turn_gate::mark_of("carry-c").unwrap().roots, ["carry-a"]);
    assert!(turn_gate::clear("carry-a"));
    assert!(["carry-a", "carry-b", "carry-c"].iter().all(|b| turn_gate::mark_of(b).is_none()));
}

#[tokio::test]
async fn a_report_a_reply_and_a_message_from_an_agent_that_is_not_marked_carry_nothing() {
    let (mut h, sent) = world(&["carry-d", "carry-e", "carry-f", "carry-g", "carry-h"]);
    turn_gate::mark("carry-d", "the-origin", "network-claimed", "m-1", agentmux_common::time::now_ms_u64());
    let status = MessageTerms { kind: Some("status".to_string()), ..Default::default() };
    from_to(&mut h, "carry-d", "carry-e", Some(status), None);
    assert!(turn_gate::mark_of("carry-e").is_none(), "a status report");
    assert!(said_marked(&sent), "but its marker still says who sent it");
    from_to(&mut h, "carry-d", "carry-f", None, Some("an-earlier-message"));
    assert!(turn_gate::mark_of("carry-f").is_none(), "a reply");
    sent.lock().unwrap().clear();
    from_to(&mut h, "carry-g", "carry-h", None, None);
    assert!(turn_gate::mark_of("carry-h").is_none(), "an agent that is not marked");
    assert!(!said_marked(&sent));
}

#[tokio::test]
async fn a_marked_recipient_may_answer_the_agent_that_wrote_to_it_and_its_own_mark_is_kept() {
    let (mut h, _sent) = world(&["carry-i", "carry-j"]);
    turn_gate::mark("carry-j", "its-own-origin", "unverified", "m-2", agentmux_common::time::now_ms_u64());
    from_to(&mut h, "carry-i", "carry-j", None, None);
    let kept = turn_gate::mark_of("carry-j").unwrap();
    assert_eq!((kept.from.as_str(), kept.roots.len()), ("its-own-origin", 0), "it was marked by a message of its own");
    assert_eq!(crate::backend::turn_gate_send::row_of("carry-j", &crate::backend::turn_gate_send::Facts { target: "agent-carry-i", files: false, carries_work: false, is_lead: false }, 5), None);
}
