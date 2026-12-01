// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Zoom: read and set the zoom of the panes in the caller's own tab and of its own window's chrome
//! (docs/specs/SPEC_MUXAPI_ZOOM_2026_11_24.md). srv decides which panes are the caller's and the window applies the
//! change and tells the person; this only carries the call, as the agent its token names.

use super::*;

const ACTIONS: &[&str] = &["get", "set", "reset", "undo", "fit", "check"];

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Zoom" => {
            require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
            let action = arguments.get("action").and_then(Value::as_str).map(str::trim).unwrap_or("");
            if !ACTIONS.contains(&action) {
                anyhow::bail!("Zoom: unknown action {action:?}; use {}", ACTIONS.join(", "));
            }
            let self_id = std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty()).ok_or_else(|| anyhow::anyhow!("AGENTMUX_AGENT_ID is not set"))?;
            let body = body_of(&self_id, arguments)?;
            if let Some(host) = remote_op::host_arg(arguments) {
                return remote(action, body, arguments, cx, &host).await;
            }
            let url = format!("{}/api/v1/ui/zoom/{action}", cx.local_url.trim_end_matches('/'));
            let reply = crate::srv_http::srv_post_json(cx.client, &url, cx.auth_key, &body, &format!("Zoom {action}")).await?;
            Ok(serde_json::to_string_pretty(&reply).unwrap_or_default())
        }
        _ => Err(not_in_family()),
    }
}

/// An action on another machine, as the same agent: `zoom.<action>` over remote ops. That machine decides the window and
/// tab (the one the person is on), so a call other than `get` carries the `window` and `tab` its `get` answered.
async fn remote(action: &str, body: Value, arguments: &Value, cx: &ToolCtx<'_>, host: &str) -> Result<String> {
    let body = remote_body(body, arguments);
    let op = format!("zoom.{action}");
    let reason = arguments.get("reason").and_then(Value::as_str).map(str::trim).filter(|r| !r.is_empty()).map_or_else(|| format!("Zoom {action}"), str::to_string);
    let answer = remote_op::remote_op_call(cx, host, &op, body, &reason).await?;
    if let Some(problem) = remote_op::explain_not_done(host, &op, &answer) {
        anyhow::bail!("{problem}");
    }
    Ok(remote_op::pretty(host, &answer))
}

/// What goes to the other machine: the arguments, with the window and tab of its `get` and without the caller (that
/// machine knows who asks from the key the call is signed with).
fn remote_body(mut body: Value, arguments: &Value) -> Value {
    if let Some(m) = body.as_object_mut() {
        m.remove("agent_id");
        for key in ["window", "tab"] {
            if let Some(v) = arguments.get(key).filter(|v| v.is_string()) {
                m.insert(key.into(), v.clone());
            }
        }
    }
    body
}

/// `value` as a factor: a number (1.0 is 100%), or a string like `"83%"` or `"0.83"`.
fn parse_value(v: &Value) -> Result<f64> {
    let bad = || anyhow::anyhow!("value is a zoom factor from 0.5 to 2.0 (1.0 is 100%), or a percentage like \"83%\"");
    match v {
        Value::Number(n) => n.as_f64().ok_or_else(bad),
        Value::String(s) => {
            let s = s.trim();
            match s.strip_suffix('%') {
                Some(p) => p.trim().parse::<f64>().map(|p| p / 100.0).map_err(|_| bad()),
                None => s.parse::<f64>().map_err(|_| bad()),
            }
        }
        _ => Err(bad()),
    }
}

/// What srv is sent: the caller, and the arguments the actions take. Nothing in it says whose pane is whose.
fn body_of(self_id: &str, arguments: &Value) -> Result<Value> {
    let mut body = json!({ "agent_id": self_id });
    for key in ["scope", "target", "block", "blocks", "token", "chrome", "axis", "apply", "max", "min_text_px"] {
        if let Some(v) = arguments.get(key).filter(|v| !v.is_null()) {
            body[key] = v.clone();
        }
    }
    if let Some(v) = arguments.get("value").filter(|v| !v.is_null()) {
        body["value"] = json!(parse_value(v)?);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_is_in_the_schema() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::ZOOM_TOOL).unwrap();
        let mut listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        let mut want = ACTIONS.to_vec();
        listed.sort();
        want.sort();
        assert_eq!(listed, want);
    }

    #[test]
    fn a_value_is_a_factor_or_a_percentage() {
        assert_eq!(parse_value(&json!(0.83)).unwrap(), 0.83);
        assert_eq!(parse_value(&json!("83%")).unwrap(), 0.83);
        assert_eq!(parse_value(&json!(" 125 % ")).unwrap(), 1.25);
        assert_eq!(parse_value(&json!("0.8")).unwrap(), 0.8);
        assert!(parse_value(&json!("big")).is_err());
        assert!(parse_value(&json!(true)).is_err());
    }

    #[test]
    fn the_caller_is_the_agent_and_only_the_known_arguments_go_to_srv() {
        let args = json!({ "action": "set", "target": "pane", "block": "b1", "value": "80%", "agent_id": "someone-else", "tab": "t9", "extra": 1 });
        let body = body_of("loap", &args).unwrap();
        assert_eq!(body["agent_id"], "loap", "an argument can't name another caller");
        assert_eq!((body["target"].as_str(), body["block"].as_str(), body["value"].as_f64()), (Some("pane"), Some("b1"), Some(0.8)));
        assert!(body.get("extra").is_none() && body.get("action").is_none() && body.get("tab").is_none());
    }

    #[test]
    fn a_call_over_host_carries_the_window_and_tab_but_not_the_caller() {
        let args = json!({ "action": "set", "host": "charlie", "target": "pane", "block": "b1", "value": 0.8, "window": "w1", "tab": "t1" });
        let local = body_of("loap", &args).unwrap();
        assert!(local.get("window").is_none(), "a local call does not carry them");
        let body = remote_body(local, &args);
        assert_eq!(body, json!({ "target": "pane", "block": "b1", "value": 0.8, "window": "w1", "tab": "t1" }));
    }

    #[tokio::test]
    async fn an_unknown_action_is_refused_before_anything_is_sent() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "http://127.0.0.1:1", auth_key: "k", block_id: "b", client: &client, loops: &loops, loop_counter: &counter };
        let e = call("Zoom", &json!({ "action": "delete" }), &cx).await.unwrap_err().to_string();
        assert!(e.starts_with("Zoom: unknown action"), "{e}");
    }
}
