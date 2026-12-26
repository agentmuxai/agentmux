// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::*;

fn levels(pairs: &[(&str, &str)]) -> HashMap<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
}

fn pane(provider: &str, extra: Value) -> Block {
    let mut meta = MetaMapType::new();
    meta.insert("agentProvider".into(), json!(provider));
    if let Value::Object(map) = extra {
        meta.extend(map);
    }
    Block { oid: "p1".to_string(), meta, ..Default::default() }
}

fn judged(block: &Block) -> Judged {
    judged_of(&Store::open_in_memory().unwrap(), block, &HashMap::new())
}

#[test]
fn an_own_server_is_seen_however_it_is_set() {
    for (provider, meta) in [
        ("claude", json!({ "cmd:env": { "ANTHROPIC_BASE_URL": "http://192.0.2.68:11434" } })),
        ("codex", json!({ "cmd:env": { "openai_base_url": "http://localhost:1234/v1" } })),
        ("opencode", json!({ "cmd:env": { "OLLAMA_HOST": "192.0.2.68" } })),
        ("codex", json!({ "cmd:args": ["--oss"] })),
        ("opencode", json!({ "cmd:args": ["acp", "--model", "ollama/qwen3:4b"] })),
        ("pi", json!({ "agent:model": "lmstudio/llama" })),
        ("pi", json!({ "agent:route_model": { "route": "own" } })),
    ] {
        assert!(judged(&pane(provider, meta.clone())).own_server, "{provider} {meta}");
    }
    for (provider, meta) in [
        ("claude", json!({})),
        ("claude", json!({ "cmd:env": { "ANTHROPIC_BASE_URL": "https://api.anthropic.com" } })),
        ("codex", json!({ "cmd:env": { "OPENAI_BASE_URL": "https://api.openai.com/v1", "HTTPS_PROXY": "http://proxy:3128", "DATABASE_URL": "postgres://db" } })),
        ("claude", json!({ "cmd:args": ["--model", "claude-haiku-5-5"] })),
    ] {
        assert!(!judged(&pane(provider, meta.clone())).own_server, "{provider} {meta}");
    }
}

#[test]
fn only_anthropic_is_anthropic() {
    assert!(judged(&pane("claude", json!({}))).anthropic);
    assert!(judged(&pane("pi", json!({ "agent:route_model": { "route": "anthropic" } }))).anthropic);
    for (provider, meta) in [
        ("codex", json!({})),
        ("dsh", json!({})),
        ("claude", json!({ "agent:route_model": { "route": "openrouter" } })),
        ("claude", json!({ "agent:route_model": { "route": "bedrock" } })),
        ("claude", json!({ "cmd:env": { "CLAUDE_CODE_USE_VERTEX": "1" } })),
    ] {
        assert!(!judged(&pane(provider, meta.clone())).anthropic, "{provider} {meta}");
    }
}

#[test]
fn an_agent_on_a_server_of_its_own_is_not_on_anthropic() {
    let served = judged(&pane("claude", json!({ "cmd:env": { "ANTHROPIC_BASE_URL": "http://192.0.2.68:11434" } })));
    assert!(!served.anthropic, "whatever harness it runs");
    let none = HashMap::new();
    assert_eq!(check(&served, Judge::Claude, JudgeChoice::Claude, false, &none), Err(Barred::NotAllowedYet));
    assert_eq!(check(&served, Judge::Claude, JudgeChoice::Claude, true, &none), Ok(()), "the person's choice, with the switch on");
}

#[test]
fn a_store_that_cannot_be_read_is_taken_for_a_server_of_its_own() {
    let store = Store::open_in_memory().unwrap();
    let mut block = pane("claude", json!({ "agentId": "kimo" }));
    store.insert(&mut block).unwrap();
    assert!(!judged_of(&store, &block, &HashMap::new()).own_server, "an agent it does not know has none");
    store.conn().lock().unwrap().execute_batch("ALTER TABLE db_agents RENAME TO db_agents_gone").unwrap();
    assert!(judged_of(&store, &block, &HashMap::new()).own_server);
}

#[test]
fn an_agent_on_its_own_server_is_read_locally_unless_the_person_chose_the_judge() {
    let agent = Judged { own_server: true, anthropic: false, level: Privacy::Trusted };
    let none = HashMap::new();
    assert_eq!(check(&agent, Judge::Claude, JudgeChoice::Auto, true, &none), Err(Barred::OwnServer));
    assert_eq!(check(&agent, Judge::Route("anthropic"), JudgeChoice::Auto, true, &none), Err(Barred::OwnServer));
    assert_eq!(check(&agent, Judge::Local, JudgeChoice::Auto, false, &none), Ok(()));
    assert_eq!(check(&agent, Judge::Claude, JudgeChoice::Claude, false, &none), Err(Barred::NotAllowedYet));
    assert_eq!(check(&agent, Judge::Claude, JudgeChoice::Claude, true, &none), Ok(()));
}

#[test]
fn claude_reads_an_agent_of_another_vendor_only_once_allowed() {
    let agent = Judged { own_server: false, anthropic: false, level: Privacy::Limited };
    let none = HashMap::new();
    for chosen in [JudgeChoice::Auto, JudgeChoice::Claude] {
        assert_eq!(check(&agent, Judge::Claude, chosen, false, &none), Err(Barred::NotAllowedYet));
        assert_eq!(check(&agent, Judge::Claude, chosen, true, &none), Ok(()));
    }
    // The route and the local model the person named are not Claude.
    assert_eq!(check(&agent, Judge::Route("openrouter"), JudgeChoice::Auto, false, &none), Ok(()));
    assert_eq!(check(&agent, Judge::Local, JudgeChoice::Auto, false, &none), Ok(()));
}

#[test]
fn the_judge_is_never_trusted_less_than_the_agent() {
    let trusted = Judged { own_server: false, anthropic: true, level: Privacy::Trusted };
    let none = HashMap::new();
    assert_eq!(check(&trusted, Judge::Route("openrouter"), JudgeChoice::Auto, true, &none), Err(Barred::LessTrusted));
    assert_eq!(check(&trusted, Judge::Route("openrouter"), JudgeChoice::Route, true, &none), Err(Barred::LessTrusted));
    assert_eq!(check(&trusted, Judge::Route("openrouter"), JudgeChoice::Auto, true, &levels(&[("model:privacy:openrouter", "trusted")])), Ok(()));
    let private = Judged { level: Privacy::Private, ..trusted };
    assert_eq!(check(&private, Judge::Claude, JudgeChoice::Auto, true, &none), Err(Barred::LessTrusted));
    assert_eq!(check(&private, Judge::Local, JudgeChoice::Auto, true, &none), Ok(()));
}
