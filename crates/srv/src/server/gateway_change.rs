// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A change of the cloud address (`cloud:gateway`) that does not come from the person's window is not made on that
//! word: it is filed as the sensitive operation [`OP`] (the super agent reviews it, the person can veto its
//! countdown) and written when the countdown ends unvetoed.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use super::AppState;
use crate::backend::rpc_types::RpcContext;
use crate::backend::sensitive_requests::Request;
use crate::muxbus::gateway::{Gateway, SETTING_KEY};

/// The sensitive operation of a held change.
pub(crate) const OP: &str = "cloud_gateway_change";

/// What a settings write asks of the cloud address.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    /// Nothing to hold: the address stays as it is, or the person changes it.
    Nothing,
    /// A change to this address, to be reviewed.
    Review(String),
}

/// `value` as the address the banner shows and the file keeps: `production`, `staging` or `https://<host>`. Removing
/// the setting is production.
fn address(value: &Value) -> Result<String, String> {
    let text = match value {
        Value::Null => "",
        Value::String(text) => text.as_str(),
        _ => return Err(format!("INVALID_ARG: {SETTING_KEY} is text")),
    };
    let gateway = Gateway::parse(text).map_err(|why| format!("INVALID_ARG: {why}"))?;
    Ok(match gateway {
        Gateway::Custom(host) => format!("https://{host}"),
        named => named.label(),
    })
}

/// Reads a write. `current` is the setting's text now.
fn asked(ctx: &RpcContext, keys: &Map<String, Value>, current: Option<&str>) -> Result<Asked, String> {
    let Some(value) = keys.get(SETTING_KEY) else { return Ok(Asked::Nothing) };
    if ctx.operator_only("").is_ok() {
        return Ok(Asked::Nothing);
    }
    let wanted = address(value)?;
    // A setting that names no gateway is read as production.
    let now = address(&json!(current.unwrap_or_default())).unwrap_or_else(|_| "production".to_string());
    if wanted == now {
        return Ok(Asked::Nothing);
    }
    if keys.len() > 1 {
        return Err(format!("INVALID_ARG: {SETTING_KEY} is changed on its own: send it without the other settings"));
    }
    Ok(Asked::Review(wanted))
}

/// `Some` with the caller's answer when the write was held or refused here; `None` lets it go on.
pub(crate) async fn hold(state: &AppState, data: &Value, ctx: &RpcContext) -> Option<Result<(), String>> {
    let keys = data.as_object()?;
    let current = state.config_watcher.extra_str(SETTING_KEY);
    match asked(ctx, keys, current.as_deref()) {
        Ok(Asked::Nothing) => None,
        Ok(Asked::Review(wanted)) => Some(Err(file(state, &ctx.agent_id, wanted).await)),
        Err(why) => Some(Err(why)),
    }
}

/// Files the change as `agent`'s request; says what became of it.
async fn file(state: &AppState, agent: &str, wanted: String) -> String {
    let uid = crate::backend::reactive::get_global_handler().get_agent(agent).and_then(|r| r.uid).unwrap_or_default();
    if uid.is_empty() {
        return format!("FORBIDDEN: {SETTING_KEY} is changed by the person, or by an agent's request that can be reviewed: nothing was changed");
    }
    let facts = BTreeMap::from([("gateway".to_string(), wanted)]);
    match super::sensitive_handlers::file_request(state, &uid, agent, OP, &facts, "change the AgentMux Cloud address").await {
        Ok(filed) => format!(
            "PENDING: {SETTING_KEY} is not changed yet. It was filed as the sensitive operation {OP} (request {}): the super agent reviews it and the person can veto its countdown. An [AgentMux] note brings the answer",
            filed["id"].as_str().unwrap_or_default()
        ),
        Err(why) => format!("{why}: {SETTING_KEY} was not changed"),
    }
}

/// The countdown ended unvetoed: writes the address the person was shown, as the agent's change.
pub(crate) async fn run_after_countdown(state: AppState, request: Request) -> Result<(), String> {
    let shown = request.facts.get("gateway").cloned().unwrap_or_default();
    let stored = address(&json!(shown))?;
    if stored != shown {
        return Err(format!("ask again with the address written as {stored}"));
    }
    super::ws_register::write_settings(&state, json!({ SETTING_KEY: stored }), &request.requester_slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent() -> RpcContext {
        RpcContext { agent_id: "korp".into(), ..Default::default() }
    }

    fn write(value: Value) -> Map<String, Value> {
        json!({ SETTING_KEY: value }).as_object().cloned().unwrap()
    }

    #[test]
    fn an_agents_change_of_the_cloud_address_is_reviewed() {
        let asked_for = asked(&agent(), &write(json!("https://Gateway.Example.org/")), None).unwrap();
        assert_eq!(asked_for, Asked::Review("https://gateway.example.org".into()));
        assert_eq!(asked(&agent(), &write(json!("staging")), Some("production")).unwrap(), Asked::Review("staging".into()));
        // Removing the setting goes back to production, which is a change too.
        assert_eq!(asked(&agent(), &write(Value::Null), Some("staging")).unwrap(), Asked::Review("production".into()));
    }

    #[test]
    fn the_persons_window_and_a_write_that_changes_nothing_are_not_held() {
        let person = RpcContext::operator_for_tests();
        assert_eq!(asked(&person, &write(json!("staging")), None).unwrap(), Asked::Nothing);
        assert_eq!(asked(&agent(), &write(json!("production")), None).unwrap(), Asked::Nothing);
        assert_eq!(asked(&agent(), &write(Value::Null), Some("")).unwrap(), Asked::Nothing);
        let other = json!({"term:fontsize": 12});
        assert_eq!(asked(&agent(), other.as_object().unwrap(), Some("staging")).unwrap(), Asked::Nothing);
    }

    #[test]
    fn a_change_sent_with_other_settings_or_that_is_no_address_is_refused() {
        let both = json!({ SETTING_KEY: "staging", "term:fontsize": 12 });
        assert!(asked(&agent(), both.as_object().unwrap(), None).unwrap_err().contains("on its own"));
        assert!(asked(&agent(), &write(json!("http://gateway.example.org")), None).is_err());
        assert!(asked(&agent(), &write(json!(7)), None).is_err());
    }

    #[test]
    fn the_operation_is_one_the_table_knows_and_takes_the_address() {
        let spec = crate::backend::sensitive_ops::spec(OP).unwrap();
        assert!(spec.reviewed);
        assert!(spec.check_facts(&BTreeMap::from([("gateway".to_string(), "staging".to_string())])).is_ok());
    }
}
