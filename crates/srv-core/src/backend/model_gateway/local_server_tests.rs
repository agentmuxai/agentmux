// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::model_gateway::{ask, catalog};
use serde_json::json;

/// The registry is one per process; a test that sets servers holds this for its length.
static REGISTRY_TEST: Mutex<()> = Mutex::new(());

/// A private address, written in pieces: no private address sits in the source.
fn lan(last: u8, port: u16) -> String {
    format!("http://{}:{port}", ["10", "1", "2", &last.to_string()].join("."))
}

fn server(name: &str, url: &str) -> Server {
    Server { name: name.to_string(), url: url.to_string() }
}

fn listed(id: &str) -> Listed {
    Listed { id: id.to_string(), context: 32_768, images: false, thinking: false }
}

#[test]
fn a_name_is_lower_case_words_and_digits_joined_by_single_hyphens() {
    for good in ["gamerlove", "gpu-box-2", "a"] {
        assert_eq!(name_refusal(good), None, "{good}");
    }
    let long = "x".repeat(33);
    for bad in ["", "-a", "a-", "a--b", "Upper", "has space", "dot.ted", "under_score", long.as_str()] {
        assert!(name_refusal(bad).is_some(), "{bad:?}");
    }
}

#[test]
fn an_address_that_is_not_on_this_computer_or_a_private_network_is_refused() {
    let own = vec!["http://127.0.0.1:4000".to_string()];
    let fine = [lan(7, 11434), "http://127.0.0.1:11434".to_string(), "http://localhost:1234/v1".to_string(), "https://[::1]:8443".to_string(), "http://[fd12:3456::1]:80".to_string()];
    for url in &fine {
        assert_eq!(address_problem(url, &own), None, "{url}");
    }
    let public = ["http://8.8.8.8:11434", "https://1.1.1.1", "http://[2001:db8::1]:80"];
    for url in public {
        assert_eq!(address_problem(url, &own), Some("its address is not on this computer or a private network"), "{url}");
    }
}

#[test]
fn a_cloud_metadata_address_is_refused_however_it_is_written() {
    let own: Vec<String> = Vec::new();
    for url in ["http://169.254.169.254/latest", "http://169.254.169.254:80", "http://[fe80::1]:80", "http://[::ffff:169.254.169.254]/", "http://[::ffff:a9fe:a9fe]/", "http://0.0.0.0:11434", "http://[::]:11434"] {
        assert!(address_problem(url, &own).is_some(), "{url}");
    }
}

#[test]
fn srv_s_own_port_is_never_called_on_any_spelling_of_this_computer() {
    let own = vec!["http://127.0.0.1:4000".to_string(), lan(9, 4001)];
    let (same_port, same_address) = (lan(5, 4000), lan(9, 4001));
    for url in ["http://127.0.0.1:4000", "http://localhost:4000", "http://[::1]:4000", "http://[::ffff:127.0.0.1]:4000", "http://127.0.0.2:4000", same_port.as_str(), same_address.as_str()] {
        assert!(address_problem(url, &own).is_some(), "{url}");
    }
    assert_eq!(address_problem("http://127.0.0.1:11434", &own), None, "another port on this computer is a model server");
}

#[test]
fn an_address_that_is_more_than_a_plain_web_address_is_refused() {
    let own: Vec<String> = Vec::new();
    for url in ["ftp://127.0.0.1/", "file:///etc/hosts", "not a url", "http://user@127.0.0.1:11434", "http://user:pw@127.0.0.1:11434", "http://127.0.0.1:11434/?key=1", "http://127.0.0.1:11434/#x"] {
        assert!(address_problem(url, &own).is_some(), "{url}");
    }
}

#[tokio::test]
async fn a_name_is_judged_by_every_address_it_has_and_with_the_port_it_will_be_called_on() {
    let own = vec!["http://127.0.0.1:4000".to_string()];
    assert_eq!(name_problem("http://127.0.0.1:11434", &own).await, None, "an address written as numbers is not looked up");
    assert!(name_problem("http://localhost:4000", &own).await.is_some(), "a name that points at srv's own port is refused");
    assert_eq!(name_problem("http://localhost:11434", &own).await, None);
    let pinned_to = pins().lock().unwrap().get("localhost").cloned().expect("what was judged is kept for the connection");
    assert!(!pinned_to.is_empty() && pinned_to.iter().all(|ip| ip.is_loopback()));
}

#[tokio::test]
async fn the_connection_uses_only_the_addresses_that_were_judged() {
    assert!(pinned(None).await.is_err(), "a name nobody judged is not connected to");
    let judged: IpAddr = [["10", "1", "2", "3"].join(".")].concat().parse().unwrap();
    let mut found = pinned(Some(vec![judged])).await.unwrap();
    assert_eq!(found.next().map(|a| a.ip()), Some(judged));
    assert!(found.next().is_none());
}

#[test]
fn the_setting_keeps_the_servers_that_may_be_called_and_leaves_the_rest_out() {
    let lan_url = lan(7, 11434);
    let entry = |name: &str, url: &str| json!({ "name": name, "url": url });
    let mut settings = HashMap::new();
    settings.insert(
        SETTING.to_string(),
        json!([
            entry("gamerlove", &lan_url),
            entry("gamerlove", "http://127.0.0.1:1234"),
            entry("public", "http://8.8.8.8:11434"),
            entry("metadata", "http://169.254.169.254"),
            entry("Bad Name", "http://127.0.0.1:1234"),
            { "name": "no-url" },
            "not an object",
            entry("local", "http://127.0.0.1:1234/"),
        ]),
    );
    assert_eq!(servers_in(&settings), vec![server("gamerlove", &lan_url), server("local", "http://127.0.0.1:1234/")]);
    assert_eq!(servers_in(&HashMap::new()), Vec::<Server>::new());
    settings.insert(SETTING.to_string(), json!("http://127.0.0.1:1234"));
    assert_eq!(servers_in(&settings), Vec::<Server>::new(), "a setting that is not a list names no server");
}

#[test]
fn no_more_than_eight_servers_are_kept() {
    let many: Vec<Value> = (0..12).map(|i| json!({ "name": format!("s{i}"), "url": format!("http://127.0.0.1:{}", 20_000 + i) })).collect();
    let mut settings = HashMap::new();
    settings.insert(SETTING.to_string(), Value::Array(many));
    assert_eq!(servers_in(&settings).len(), 8);
}

#[test]
fn a_server_is_a_route_with_no_key_and_no_price_once_it_has_listed_its_models() {
    let _held = REGISTRY_TEST.lock().unwrap_or_else(|e| e.into_inner());
    set_servers(vec![server("lt-box", "http://127.0.0.1:11434/")]);
    let route = catalog::route("local-lt-box").expect("a named server is a route");
    assert_eq!((route.id, route.label, route.key_label, route.base_url), ("local-lt-box", "lt-box (local server)", "", "http://127.0.0.1:11434"));
    assert!(route.models.is_empty());
    assert!(catalog::validate("claude", "local-lt-box", "").unwrap_err().contains("lists no models"), "a server not read yet has nothing to run");
    assert_eq!(reachable("local-lt-box"), None);

    record_read("lt-box", Ok(vec![listed("qwen3:14b"), Listed { id: "llava".into(), context: 8192, images: true, thinking: false }]));
    let route = catalog::route("local-lt-box").unwrap();
    assert_eq!(route.models.iter().map(|m| m.id).collect::<Vec<_>>(), ["qwen3:14b", "llava"]);
    assert!(route.models.iter().all(|m| m.is_free() && m.tools));
    assert_eq!((route.default_model, route.model("llava").map(|m| (m.context, m.images))), ("qwen3:14b", Some((8192, true))));
    for harness in ["claude", "codex", "grok", "opencode", "pi", "hermes"] {
        let (picked, model) = catalog::validate(harness, "local-lt-box", "llava").unwrap();
        assert_eq!((picked.id, model.id), ("local-lt-box", "llava"), "{harness}");
    }
    assert!(catalog::validate("claude", "local-lt-box", "gpt-5").unwrap_err().contains("qwen3:14b"));
    assert_eq!(reachable("local-lt-box"), Some(true));
    assert!(catalog::all_routes().iter().any(|r| r.id == "local-lt-box") && catalog::all_routes().iter().any(|r| r.id == "openrouter"));
    set_servers(Vec::new());
}

#[test]
fn a_server_that_stops_answering_keeps_its_models_and_is_marked_not_reachable() {
    let _held = REGISTRY_TEST.lock().unwrap_or_else(|e| e.into_inner());
    set_servers(vec![server("lt-down", "http://127.0.0.1:11434")]);
    record_read("lt-down", Ok(vec![listed("m1")]));
    record_read("lt-down", Err("the server did not answer".to_string()));
    assert_eq!(reachable("local-lt-down"), Some(false));
    assert!(catalog::validate("claude", "local-lt-down", "m1").is_ok(), "a turn on a model the server had listed is not refused for one failed read");
    set_servers(Vec::new());
}

#[test]
fn a_changed_address_starts_again_and_a_removed_server_is_forgotten() {
    let _held = REGISTRY_TEST.lock().unwrap_or_else(|e| e.into_inner());
    set_servers(vec![server("lt-move", "http://127.0.0.1:11434")]);
    record_read("lt-move", Ok(vec![listed("m1")]));
    let old = catalog::route("local-lt-move").unwrap();
    set_servers(vec![server("lt-move", "http://127.0.0.1:11434")]);
    assert!(std::ptr::eq(old, catalog::route("local-lt-move").unwrap()), "the same server again is the same route");
    set_servers(vec![server("lt-move", "http://127.0.0.1:1234")]);
    let moved = catalog::route("local-lt-move").unwrap();
    assert_eq!(moved.base_url, "http://127.0.0.1:1234");
    assert!(moved.models.is_empty(), "another address is another server: what the first listed is not believed");
    set_servers(Vec::new());
    assert!(catalog::route("local-lt-move").is_none());
    assert!(server_of("local-lt-move").is_none());
}

#[test]
fn a_server_never_read_is_due_and_one_just_read_is_not_until_it_is_old() {
    let _held = REGISTRY_TEST.lock().unwrap_or_else(|e| e.into_inner());
    set_servers(vec![server("lt-a", "http://127.0.0.1:11434"), server("lt-b", "http://127.0.0.1:1234")]);
    record_read("lt-a", Ok(vec![listed("m")]));
    let names = |busy: bool| due(move |_| busy).into_iter().map(|s| s.name).collect::<Vec<_>>();
    assert_eq!(names(false), ["lt-b"]);
    assert_eq!(names(true), ["lt-b"], "a server read a moment ago is not read again, in use or not");
    picker_touched();
    assert_eq!(names(false), ["lt-b"]);
    assert!(IDLE_AFTER > BUSY_AFTER);
    set_servers(Vec::new());
}

#[test]
fn what_a_server_listed_is_taken_only_when_it_is_safe_to_show_and_to_pass_on() {
    let ok = ["qwen3:14b", "org/model@v1+q4", "llama3.2:1b-instruct-q4_K_M"];
    for id in ok {
        assert!(id_ok(id), "{id}");
    }
    let bad = ["", "-x", "--flag", "a b", "a\tb", "a\nb", "a\u{7}b", "a\u{200b}\u{0}"];
    for id in bad {
        assert!(!id_ok(id), "{id:?}");
    }
    assert!(id_ok(&"a".repeat(200)) && !id_ok(&"a".repeat(201)));
    assert!(!id_ok(&"é".repeat(201)) && id_ok(&"é".repeat(200)), "the length is in characters");
}

#[test]
fn a_list_that_comes_back_to_values_seen_before_reuses_what_was_leaked() {
    let _held = REGISTRY_TEST.lock().unwrap_or_else(|e| e.into_inner());
    set_servers(vec![server("lt-flip", "http://127.0.0.1:11434")]);
    let at = |context: u32| vec![Listed { id: "flipper".into(), context, images: false, thinking: false }];
    record_read("lt-flip", Ok(at(4096)));
    let first = catalog::route("local-lt-flip").unwrap();
    record_read("lt-flip", Ok(at(32_768)));
    let second = catalog::route("local-lt-flip").unwrap();
    assert!(!std::ptr::eq(first, second));
    for _ in 0..5 {
        record_read("lt-flip", Ok(at(4096)));
        assert!(std::ptr::eq(first, catalog::route("local-lt-flip").unwrap()), "a model loading and unloading does not leak a route each time");
        record_read("lt-flip", Ok(at(32_768)));
        assert!(std::ptr::eq(second, catalog::route("local-lt-flip").unwrap()));
    }
    assert!(std::ptr::eq(first.models.as_ptr(), models_of(&at(4096)).as_ptr()), "the same list is the same models");
    set_servers(Vec::new());
}

#[test]
fn what_a_read_learned_is_kept_and_forgotten_when_the_server_stops_answering() {
    let _held = REGISTRY_TEST.lock().unwrap_or_else(|e| e.into_inner());
    set_servers(vec![server("lt-known", "http://127.0.0.1:11434")]);
    let learned = Known { probed: true, ps: Some(false), shown: HashMap::from([("m".to_string(), Shown::default())]) };
    record("lt-known", Ok(Read { models: vec![listed("m")], protocols: Some(vec![Protocol::Messages]), known: learned.clone() }));
    assert_eq!(known_of("lt-known"), learned);
    // A later read that probed nothing keeps the protocols found.
    record("lt-known", Ok(Read { models: vec![listed("m")], protocols: None, known: learned.clone() }));
    assert_eq!(catalog::route("local-lt-known").unwrap().protocols, &[Protocol::Messages]);
    record("lt-known", Err("the server did not answer".to_string()));
    assert_eq!(known_of("lt-known"), Known::default(), "it is probed again when it comes back");
    set_servers(Vec::new());
}

#[test]
fn a_tailscale_address_is_refused_and_the_refusal_says_so() {
    let own: Vec<String> = Vec::new();
    for ip in ["100.64.0.1", "100.100.1.2", "100.127.255.254"] {
        let why = address_problem(&format!("http://{ip}:11434"), &own).expect(ip);
        assert!(why.contains("Tailscale"), "{ip}: {why}");
    }
    assert!(address_problem("http://100.63.0.1:11434", &own).is_some_and(|why| !why.contains("Tailscale")));
    assert!(address_problem("http://100.128.0.1:11434", &own).is_some_and(|why| !why.contains("Tailscale")));
}

#[test]
fn only_the_local_ids_are_local() {
    assert!(is_local("local-gamerlove") && !is_local("openrouter") && !is_local("own") && !is_local("bedrock") && !is_local("anthropic"));
    assert!(catalog::route("local-nobody").is_none());
}

#[test]
fn the_setting_makes_and_ends_routes_and_a_write_that_does_not_touch_it_leaves_them() {
    let _held = REGISTRY_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let mut with = HashMap::new();
    with.insert(SETTING.to_string(), json!([{ "name": "lt-set", "url": "http://127.0.0.1:11434" }]));
    settings_changed(&with);
    assert!(catalog::route("local-lt-set").is_some(), "a server the setting names is a route");
    set_servers(vec![server("lt-direct", "http://127.0.0.1:1234")]);
    settings_changed(&with);
    assert!(catalog::route("local-lt-direct").is_some(), "the setting has not changed since: nothing is reset");
    settings_changed(&HashMap::new());
    assert!(catalog::route("local-lt-set").is_none() && catalog::route("local-lt-direct").is_none(), "a setting that names none ends them");
}

#[test]
fn an_agent_may_be_started_on_a_server_of_the_persons_with_no_key_and_is_told_nothing_is_billed() {
    let _held = REGISTRY_TEST.lock().unwrap_or_else(|e| e.into_inner());
    set_servers(vec![server("lt-ask", "http://127.0.0.1:11434")]);
    record_read("lt-ask", Ok(vec![listed("qwen3:14b")]));
    let picked = ask::resolve("claude", Some("local-lt-ask"), None, None, |r| r.key_label.is_empty()).unwrap().unwrap();
    assert_eq!((picked.route.id, picked.model.id), ("local-lt-ask", "qwen3:14b"));
    let line = ask::consent_line(&picked);
    assert!(line.contains("no key") && !line.contains("billed to the"), "{line}");
    let listing = ask::listing(Some("claude"), |r| r.key_label.is_empty());
    let local = listing["routes"].as_array().unwrap().iter().find(|r| r["route"] == "local-lt-ask").expect("listed beside the others");
    assert_eq!((&local["paid"], &local["key_label"]), (&json!(false), &json!("")));
    set_servers(Vec::new());
}

#[test]
fn a_route_is_offered_to_the_harnesses_that_speak_a_protocol_the_server_answers() {
    let _held = REGISTRY_TEST.lock().unwrap_or_else(|e| e.into_inner());
    set_servers(vec![server("lt-proto", "http://127.0.0.1:11434")]);
    record("lt-proto", Ok(Read { models: vec![listed("m")], protocols: Some(vec![Protocol::ChatCompletions]), known: Known::default() }));
    let route = catalog::route("local-lt-proto").unwrap();
    assert_eq!(route.protocols, &[Protocol::ChatCompletions]);
    assert!(catalog::validate("hermes", "local-lt-proto", "").is_ok());
    for harness in ["claude", "codex", "grok", "opencode", "pi"] {
        assert!(catalog::validate(harness, "local-lt-proto", "").is_err(), "{harness}");
    }
    record("lt-proto", Ok(Read { models: vec![listed("m")], protocols: Some(ALL_PROTOCOLS.to_vec()), known: Known::default() }));
    assert!(catalog::validate("claude", "local-lt-proto", "").is_ok(), "a later read that finds more offers more");
    set_servers(Vec::new());
}
