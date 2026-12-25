// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The settings that waive or widen what a person has agreed to: whether agents may start agents, which programs may
//! run, who may be reached, and what is shared with other devices. An agent may change any other setting, recorded
//! as that agent; these it never changes, because a change would be counted as the person's own choice. Only the
//! AgentMux window, proven through its host, passes (`RpcContext::operator_only`).

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::claudeai_connectors::{enabled as connectors_on, SETTING_CLAUDEAI_CONNECTORS};
use super::rpc_types::RpcContext;
use super::supervisor::settings::KEYS as SUPERVISOR_KEYS;
use super::wconfig::current_setting_name;

/// Every setting that is the person's alone to change, besides the Supervisor's own keys.
pub const PERSON_ONLY: &[&str] = &[
    "agent:maystartagents",
    "desktop:enabled",
    "desktop:allowlist",
    "desktop:blocklist",
    "desktop:grantminutes",
    "debug:attach:blocked",
    "network:lan_discovery",
    "network:remote_ops",
    "network:vault_sync",
    "jekt:tokenless_sends",
    "jekt:require_sealed",
    "turn_gate",
    "term:localshellpath",
    "term:localshellopts",
    "cmd:env",
    "conn:helper",
    "audit:sharewithpaired",
    "tower:sharewithpaired",
    "viewer:shareterminals",
    "viewer:allowcomputers",
    "away:allow",
    "swarm:sharesummaries",
    "messaging:telegram:allowed_chats",
    "messaging:discord:token",
    "messaging:telegram:token",
    "messaging:slack:bot_token",
    "messaging:slack:app_token",
    "messaging:whatsapp:access_token",
    "messaging:whatsapp:webhook_verify_token",
    "agy:vertex:monthly_cap_usd",
    "agy:vertex:owner_confirmed",
    "agy:vertex:confirmed_project",
];

/// Is `key` one only the person changes.
pub fn is_person_only(key: &str) -> bool {
    let key = current_setting_name(key);
    PERSON_ONLY.contains(&key) || SUPERVISOR_KEYS.contains(&key)
}

/// The keys of a settings write that only the person changes, in the order given.
pub fn person_only_keys(keys: &Map<String, Value>) -> Vec<&str> {
    keys.keys().map(String::as_str).filter(|k| is_person_only(k)).collect()
}

/// `Err` unless the connection is the person's window when the write sets a key only the person changes.
pub fn refuse_unless_person(ctx: &RpcContext, keys: &Map<String, Value>) -> Result<(), String> {
    let held = person_only_keys(keys);
    if held.is_empty() {
        return Ok(());
    }
    let mut why = format!("only the person changes {}: ask the person to change it in the AgentMux window", held.join(", "));
    if held.contains(&ENV_KEY) {
        why.push_str(". An agent sets its own environment variables with Agents env_set");
    }
    ctx.operator_only(&why)
}

/// Debug attach's main switch: anyone turns it off; once it is off, only the person turns it on again.
const ATTACH_SWITCH: &str = "debug:attach:enabled";

/// `Err` unless the connection is the person's window when the write turns Debug attach on again. `now` is the
/// settings as they are: only a real `false` is off, so any other value written, a removal included, turns it on.
pub fn refuse_turning_attach_on(ctx: &RpcContext, keys: &Map<String, Value>, now: &HashMap<String, Value>) -> Result<(), String> {
    let off = |v: &Value| v.as_bool() == Some(false);
    let is_off = now.get(ATTACH_SWITCH).is_some_and(off);
    let turns_on = keys.get(ATTACH_SWITCH).is_some_and(|v| !off(v));
    if !(is_off && turns_on) {
        return Ok(());
    }
    ctx.operator_only(&format!("Debug attach is switched off ({ATTACH_SWITCH}): only the person switches it on again, in the AgentMux window"))
}

/// The claude.ai connectors switch: anyone turns it off; only the person turns it on. `now` is the settings as they
/// are: only a real `true` is on, so any other value written, a removal included, turns it off.
pub fn refuse_turning_connectors_on(ctx: &RpcContext, keys: &Map<String, Value>, now: &HashMap<String, Value>) -> Result<(), String> {
    let turns_on = keys.get(SETTING_CLAUDEAI_CONNECTORS).and_then(Value::as_bool) == Some(true);
    if connectors_on(now) || !turns_on {
        return Ok(());
    }
    ctx.operator_only(&format!("only the person turns Claude.ai connectors on ({SETTING_CLAUDEAI_CONNECTORS}): ask the person to turn them on in the AgentMux window"))
}

/// The setting for the environment every command starts with; an agent's own variables go through `Agents env_set`.
const ENV_KEY: &str = "cmd:env";

/// The names of the keys a settings write sets (never their values), for the record of who changed what.
pub fn key_names(keys: &Map<String, Value>) -> String {
    keys.keys().map(String::as_str).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_listed_key_is_a_setting_the_schema_knows() {
        let schema: Value = serde_json::from_str(include_str!("../../../../schema/settings.json")).unwrap();
        let known = |key: &str| schema.to_string().contains(&format!("\"{key}\""));
        for key in PERSON_ONLY.iter().chain(SUPERVISOR_KEYS.iter()) {
            assert!(known(key), "{key} is not in schema/settings.json: a renamed setting would drop out of the list unnoticed");
        }
    }

    #[test]
    fn the_person_only_keys_of_a_write_are_picked_out_and_the_rest_are_left() {
        let write = json!({"term:fontsize": 12, "agent:maystartagents": true, "supervisor:enabled": true, "app:startatlogin": false});
        let write = write.as_object().unwrap();
        let mut found = person_only_keys(write);
        found.sort_unstable();
        assert_eq!(found, vec!["agent:maystartagents", "supervisor:enabled"]);
        assert!(person_only_keys(json!({"term:fontsize": 12}).as_object().unwrap()).is_empty());
    }

    #[test]
    fn only_the_window_passes_a_write_that_sets_a_key_only_the_person_changes() {
        let write = json!({"term:fontsize": 12, "agent:maystartagents": true});
        let write = write.as_object().unwrap();
        let agent = RpcContext { agent_id: "korp".into(), operator_proven: true, ..Default::default() };
        let error = refuse_unless_person(&agent, write).unwrap_err();
        assert!(error.starts_with("FORBIDDEN: only the person changes agent:maystartagents"), "{error}");
        assert!(error.contains("ask the person to change it in the AgentMux window"), "{error}");
        assert!(!error.contains("term:fontsize") && !error.contains("env_set"), "{error}");
        assert!(refuse_unless_person(&RpcContext::default(), write).unwrap_err().contains("isn't the AgentMux window"));
        assert!(refuse_unless_person(&RpcContext::operator_for_tests(), write).is_ok());
    }

    #[test]
    fn a_person_only_setting_stays_theirs_under_its_fleet_name() {
        assert!(is_person_only("fleet:sharesummaries"));
        assert!(!is_person_only("fleet:retiredrows"));
    }

    #[test]
    fn the_tokenless_send_setting_is_the_persons_to_change() {
        // A person who turned unproven sends off must not have an agent turn them back on: the endpoint would then
        // accept what the person refused, and the write would be recorded as the agent's, not theirs (task #49382).
        let agent = RpcContext { agent_id: "korp".into(), operator_proven: true, ..Default::default() };
        let write = json!({"jekt:tokenless_sends": true});
        let error = refuse_unless_person(&agent, write.as_object().unwrap()).unwrap_err();
        assert!(error.contains("jekt:tokenless_sends"), "{error}");
        assert!(refuse_unless_person(&RpcContext::operator_for_tests(), write.as_object().unwrap()).is_ok());
    }

    #[test]
    fn the_turn_gate_setting_is_the_persons_to_change() {
        // An agent that a message needing the person marked must not turn the gate off, or down to counting only.
        let agent = RpcContext { agent_id: "korp".into(), operator_proven: true, ..Default::default() };
        let write = json!({"turn_gate": "off"});
        let error = refuse_unless_person(&agent, write.as_object().unwrap()).unwrap_err();
        assert!(error.contains("turn_gate"), "{error}");
        assert!(refuse_unless_person(&RpcContext::operator_for_tests(), write.as_object().unwrap()).is_ok());
    }

    #[test]
    fn an_agent_still_changes_any_other_setting_including_how_fast_agents_start() {
        let agent = RpcContext { agent_id: "korp".into(), ..Default::default() };
        let write = json!({"term:fontsize": 12, "app:startatlogin": false, "agents:start_per_minute": 30});
        assert!(refuse_unless_person(&agent, write.as_object().unwrap()).is_ok());
    }

    #[test]
    fn a_refused_environment_write_names_the_route_an_agent_has_for_its_own() {
        let agent = RpcContext { agent_id: "korp".into(), ..Default::default() };
        let error = refuse_unless_person(&agent, json!({"cmd:env": {"A": "b"}}).as_object().unwrap()).unwrap_err();
        assert!(error.contains("Agents env_set"), "{error}");
    }

    #[test]
    fn who_may_not_attach_is_the_persons_to_change() {
        let agent = RpcContext { agent_id: "korp".into(), operator_proven: true, ..Default::default() };
        for value in [json!([]), json!(["other"]), Value::Null] {
            let write = json!({ "debug:attach:blocked": value });
            let error = refuse_unless_person(&agent, write.as_object().unwrap()).unwrap_err();
            assert!(error.contains("debug:attach:blocked"), "{error}");
        }
    }

    #[test]
    fn an_agent_turns_attach_off_but_not_on_again() {
        let agent = RpcContext { agent_id: "korp".into(), operator_proven: true, ..Default::default() };
        let off: HashMap<String, Value> = [(ATTACH_SWITCH.to_string(), json!(false))].into();
        let on = HashMap::new();
        let write = |value: Value| json!({ ATTACH_SWITCH: value }).as_object().cloned().unwrap();
        for value in [json!(true), Value::Null, json!("no")] {
            let error = refuse_turning_attach_on(&agent, &write(value.clone()), &off).unwrap_err();
            assert!(error.contains("only the person switches it on again"), "{error}");
            assert!(refuse_turning_attach_on(&agent, &write(value.clone()), &on).is_ok(), "it is on already: {value}");
            assert!(refuse_turning_attach_on(&RpcContext::operator_for_tests(), &write(value), &off).is_ok());
        }
        assert!(refuse_turning_attach_on(&agent, &write(json!(false)), &on).is_ok());
        assert!(refuse_turning_attach_on(&agent, json!({"term:fontsize": 12}).as_object().unwrap(), &off).is_ok());
    }

    #[test]
    fn an_agent_turns_connectors_off_but_not_on() {
        let agent = RpcContext { agent_id: "korp".into(), operator_proven: true, ..Default::default() };
        let write = |value: Value| json!({ SETTING_CLAUDEAI_CONNECTORS: value }).as_object().cloned().unwrap();
        let settings = |value: Value| HashMap::from([(SETTING_CLAUDEAI_CONNECTORS.to_string(), value)]);
        // Off by default, and off when set to anything but `true`.
        for off in [HashMap::new(), settings(json!(false))] {
            let error = refuse_turning_connectors_on(&agent, &write(json!(true)), &off).unwrap_err();
            assert!(error.starts_with("FORBIDDEN: only the person turns Claude.ai connectors on"), "{error}");
            assert!(refuse_turning_connectors_on(&RpcContext::default(), &write(json!(true)), &off).is_err());
            assert!(refuse_turning_connectors_on(&RpcContext::operator_for_tests(), &write(json!(true)), &off).is_ok());
            // A removal leaves the default, which is off.
            assert!(refuse_turning_connectors_on(&agent, &write(Value::Null), &off).is_ok());
            assert!(refuse_turning_connectors_on(&agent, &write(json!(false)), &off).is_ok());
            assert!(refuse_turning_connectors_on(&agent, json!({"term:fontsize": 12}).as_object().unwrap(), &off).is_ok());
        }
        // On already: turning them off is anyone's, and writing `true` again changes nothing.
        let on = settings(json!(true));
        for value in [json!(false), Value::Null, json!(true)] {
            assert!(refuse_turning_connectors_on(&agent, &write(value.clone()), &on).is_ok(), "{value}");
        }
    }

    #[test]
    fn the_record_names_keys_and_never_values() {
        let write = json!({"messaging:telegram:token": "s3cret-value", "term:fontsize": 12});
        let names = key_names(write.as_object().unwrap());
        assert!(names.contains("messaging:telegram:token") && names.contains("term:fontsize"));
        assert!(!names.contains("s3cret-value") && !names.contains("12"));
    }
}
