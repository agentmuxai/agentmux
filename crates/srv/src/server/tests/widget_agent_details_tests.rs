// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::{json, Value};

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;

fn keys(v: &Value) -> Vec<&str> {
    let mut k: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    k.sort_unstable();
    k
}

const ROW_KEYS: [&str; 10] = ["computer", "id", "kind", "line", "name", "plan", "seat", "spend", "state", "tasks"];

/// A discovery row as `host_agent_rows` builds it, with fields a widget must not see.
fn row(uid: &str, name: &str, block: &str) -> Value {
    json!({
        "name": name, "id": uid, "definition_id": uid, "working_directory": "C:/Users/someone/private-folder",
        "addressable": true, "block_id": block,
        "seat": { "role": "worker", "qualifier": null, "area": "docs", "lead": { "id": "uid-lead", "name": "Lead" }, "also_leads": [{ "id": "Far@other", "name": null }] },
        "spend": { "spent_usd": 1.25, "cap_usd": 10.0, "stopped": false, "requests": 7, "source": "the model gateway", "account": { "balance": "private-balance" } },
        "availability": { "state": "working", "usage": { "seven_day": { "used_percent": 55.0, "resets_at_ms": 2_000, "age_ms": 5 } } },
        "runtime": { "state": "waiting_on_user", "block_id": block, "provider": "claude", "detail": "private-detail" },
        "a_field_added_later": "private-later",
    })
}

fn block_with(st: &crate::server::AppState, meta: &[(&str, Value)]) -> String {
    let mut block = Block::default();
    block.oid = uuid::Uuid::new_v4().to_string();
    for (k, v) in meta {
        block.meta.insert((*k).into(), v.clone());
    }
    st.mstore.insert(&mut block).unwrap();
    block.oid
}

#[tokio::test]
async fn a_row_has_the_named_fields_and_nothing_of_what_was_said_or_where() {
    let st = test_state();
    let mut def = test_agent_def("uid-docs", "Docs #2", "claude", "host", 1, "");
    def.slug = "docs-2".into();
    st.mstore.agent_def_insert(&mut def).unwrap();
    let block = block_with(
        &st,
        &[
            (live_phrase::META_PHRASE, json!("Rewriting the install page")),
            (live_phrase::META_PHRASE_AT, json!(1_000)),
            (live_phrase::META_PHRASE_STATE, json!("working")),
            (live_phrase::META_PHRASE_SRC, json!(live_phrase::SRC_AGENT)),
            (crate::ambient::title::META_TITLE, json!("private title from the conversation")),
            (crate::backend::agent_line::META_OSC_TITLE, json!("private terminal title")),
        ],
    );
    let out = agents_here(&st, &[row("uid-docs", "Docs #2", &block)], true);
    let a = &out[0];
    assert_eq!(keys(a), ROW_KEYS);
    assert_eq!((a["id"].as_str(), a["name"].as_str(), a["state"].as_str()), (Some("docs-2"), Some("Docs #2"), Some("waiting")));
    assert_eq!(a["seat"], json!({ "role": "worker", "qualifier": null, "area": "docs", "leads": ["Lead", "Far@other"] }));
    assert_eq!(a["line"], json!({ "text": "Rewriting the install page", "state": "working", "at": 1_000 }));
    assert_eq!(a["spend"], json!({ "todayUsd": 1.25, "capUsd": 10.0, "stopped": false }));
    let text = out.iter().map(Value::to_string).collect::<String>();
    assert!(!text.contains("private"), "{text}");
    assert!(!text.contains(&block), "a pane's id is not a widget's: {text}");
}

#[tokio::test]
async fn an_agent_with_only_a_generated_title_has_no_line() {
    let st = test_state();
    let block = block_with(&st, &[(crate::ambient::title::META_TITLE, json!("Fixing the login page for the client"))]);
    let out = agents_here(&st, &[row("uid-x", "X", &block)], false);
    assert_eq!(out[0]["line"], Value::Null);
}

#[test]
fn what_nobody_counted_is_null_and_not_zero() {
    assert_eq!(spend(&Value::Null), Value::Null);
    assert_eq!(seat(&Value::Null), Value::Null);
    assert_eq!(seat(&json!({ "role": "leader", "lead": null }))["leads"], json!([]), "reports to the person");
}

#[test]
fn an_accounts_name_is_there_only_when_it_was_granted() {
    let account = Account { key: "claude:0123456789abcdef".into(), label: "Work plan".into() };
    let usage = json!({ "seven_day": { "used_percent": 55.0, "resets_at_ms": 2_000, "observed_at_ms": 1_000, "age_ms": 5 } });
    let without = plan(1, None, &usage);
    assert_eq!(without, json!({ "account": 1, "windows": [{ "name": "seven_day", "usedPercent": 55.0, "resetsAt": 2_000, "observedAt": 1_000 }] }));
    let with = plan(1, Some(&account), &usage);
    assert_eq!(with["accountName"], "Work plan");
    assert!(!with.to_string().contains("0123456789abcdef"), "never the account's id: {with}");
    assert_eq!(plan(2, None, &Value::Null)["windows"], json!([]), "an account with no reading");
    let undated = plan(1, None, &json!({ "seven_day": { "used_percent": 55.0 } }));
    assert_eq!(undated["windows"][0]["observedAt"], Value::Null, "a reading nobody dated: unknown, not now");
}

#[test]
fn another_computers_agent_has_a_name_a_state_and_a_seat_and_the_rest_is_unknown() {
    let peer: LanInstance = serde_json::from_value(json!({
        "instance_id": "default", "hostname": "other-box", "version": "0.60.94", "address": "192.0.2.7", "port": 29700,
        "agents": ["Far", "Quiet"], "first_seen": 1, "last_seen": 2, "other_ttl_secs": 4500,
        "agent_status": { "far": "signed_out" },
        "agent_lines": { "far": "private line from the other computer" },
        "agent_accounts": { "far": "claude:0123456789abcdef" },
        "agent_seats": { "far": { "role": "worker", "qualifier": null, "area": "tests", "lead": { "id": "Lead@here", "name": "Lead@here" } } },
    }))
    .unwrap();
    let out = peer_rows(&peer);
    assert_eq!(keys(&out[0]), ROW_KEYS);
    assert_eq!((out[0]["id"].as_str(), out[0]["computer"].as_str(), out[0]["state"].as_str()), (Some("far@other-box"), Some("other-box"), Some("signed_out")));
    assert_eq!(out[0]["seat"]["leads"], json!(["Lead@here"]));
    assert_eq!((&out[0]["tasks"], &out[0]["spend"], &out[0]["plan"]), (&Value::Null, &Value::Null, &Value::Null));
    assert_eq!(out[1]["state"], "stopped");
    let text = json!(out).to_string();
    for hidden in ["private", "192.0.2.7", "29700", "0123456789abcdef"] {
        assert!(!text.contains(hidden), "{hidden} in {text}");
    }
}

/// A computer on the network with one agent, named after it.
fn computer(n: u8, name: &str, install_id: &str) -> LanInstance {
    serde_json::from_value(json!({
        "instance_id": "default", "hostname": name, "version": "0.60.97", "address": format!("192.0.2.{n}"), "port": 29700,
        "agents": [format!("on-{name}")], "first_seen": 1, "last_seen": 2, "other_ttl_secs": 4500, "install_id": install_id,
    }))
    .unwrap()
}

#[tokio::test]
async fn only_the_persons_own_computers_are_listed() {
    use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
    let st = test_state();
    let dir = tempfile::tempdir().unwrap();
    let wan = std::sync::Arc::new(crate::backend::storage::wan_identity::WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    st.mstore.set_wan_identity(wan.clone());
    let install = |who: &str| format!("{who}-{}", uuid::Uuid::new_v4());
    let (own, person, stranger) = (install("own"), install("person"), install("stranger"));
    for (id, relation) in [(&own, Relation::Own), (&person, Relation::Other)] {
        wan.lan_pairing_put(&Pairing {
            install_id: id.clone(),
            public_key: String::new(),
            host_hint: String::new(),
            person_id: format!("loc:{id}"),
            person_name: "Pat".into(),
            nickname: String::new(),
            relation,
            made: Made::Code,
            paired_at: 1,
            last_seen_at: 1,
            seal: String::new(),
        })
        .unwrap();
    }
    st.lan_discovery.seed_peers_for_test(vec![
        computer(1, "own-box", &own),
        computer(2, "pats-box", &person),
        computer(3, "strange-box", &stranger),
        computer(4, "nameless-box", ""),
    ]);
    let all = details(&st, true).await.unwrap();
    let elsewhere: Vec<(&str, &str)> = all["agents"].as_array().unwrap().iter().filter_map(|a| Some((a["computer"].as_str()?, a["name"].as_str()?))).collect();
    assert_eq!(elsewhere, [("own-box", "on-own-box")]);
}

#[tokio::test]
async fn computers_are_asked_about_side_by_side_and_not_again_on_every_call() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let ids = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<BTreeSet<_>>();
    let (asked, all_here) = (AtomicUsize::new(0), tokio::sync::Barrier::new(3));
    // Answers only once all three questions are out, so asking one after another would never end.
    let together = |id: String| {
        asked.fetch_add(1, Ordering::SeqCst);
        let all_here = &all_here;
        async move {
            all_here.wait().await;
            id != "stranger"
        }
    };
    let alone = |_: String| {
        asked.fetch_add(1, Ordering::SeqCst);
        async { true }
    };
    let (mut judged, start) = (Judged::new(), Instant::now());
    let three = ids(&["laptop", "desk", "stranger"]);
    let first = tokio::time::timeout(Duration::from_secs(5), own_installs(&mut judged, three.clone(), start, together)).await.expect("asked side by side");
    assert_eq!((first, asked.load(Ordering::SeqCst)), (ids(&["desk", "laptop"]), 3));

    // Again a moment later: nobody is asked, and a "no" is kept like a "yes".
    let again = own_installs(&mut judged, three.clone(), start + JUDGED_FOR / 2, alone).await;
    assert_eq!((again, asked.load(Ordering::SeqCst)), (ids(&["desk", "laptop"]), 3));

    // One that has just appeared is asked about alone; later all of them are.
    own_installs(&mut judged, ids(&["laptop", "new"]), start + JUDGED_FOR / 2, alone).await;
    assert_eq!(asked.load(Ordering::SeqCst), 4);
    let later = own_installs(&mut judged, three.clone(), start + JUDGED_FOR * 2, alone).await;
    assert_eq!((later, asked.load(Ordering::SeqCst)), (three, 7));
}

#[test]
fn an_assistant_is_shown_without_its_vendors_text() {
    let a = assistant_row(&json!({
        "agent_id": "assistant:c1", "name": "Claude (c1)", "status": "paused", "board": "b", "status_line": "private vendor text",
        "seat": { "role": "worker", "lead": null },
    }));
    assert_eq!(keys(&a), ROW_KEYS);
    assert_eq!((a["kind"].as_str(), a["state"].as_str()), (Some("assistant"), Some("paused")));
    assert!(!a.to_string().contains("private"), "{a}");
}

#[tokio::test]
async fn every_agent_of_this_computer_is_listed_running_or_not() {
    let st = test_state();
    let mut def = test_agent_def("uid-still", "Still", "claude", "host", 1, "");
    st.mstore.agent_def_insert(&mut def).unwrap();
    let all = details(&st, false).await.unwrap();
    let still = all["agents"].as_array().unwrap().iter().find(|a| a["name"] == "Still").expect("a stopped agent is listed").clone();
    assert_eq!((still["state"].as_str(), still["computer"].as_str(), &still["tasks"]), (Some("stopped"), None, &json!([])));
}
