// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` actions `list` and `show`: the browser panes an agent holds, and turning a background session into a
//! pane the person sees (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §6).

use agentmux_common::browser_control_types::{UiBrowserHideRequest, UiBrowserListRequest, UiBrowserShowRequest};
use agentmux_common::shown_url::shown_url;

use super::*;

/// A pane's line in `list`.
fn line(p: &Value) -> String {
    let get = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("");
    let kind = match (p.get("background").and_then(Value::as_bool), p.get("floating").and_then(Value::as_bool)) {
        (Some(true), _) => "background session",
        (_, Some(true)) => "floating pane",
        _ => "pane in a tab",
    };
    let title = if get("title").is_empty() { String::new() } else { format!(" {:?}", get("title")) };
    format!("- {:?}: {kind}, at {:?}{title}; {}", get("pane"), shown_url(get("url")), auto_approve_text(p.get("auto_approve")))
}

/// What `list` says of the auto-approve the caller holds on a pane: on for which sites and for how long, or off.
fn auto_approve_text(grant: Option<&Value>) -> String {
    let Some(g) = grant.filter(|g| g.is_object()) else { return "auto-approve off".to_string() };
    let sites = g.get("sites").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let how_long = if g.get("always").and_then(Value::as_bool) == Some(true) {
        "until the user revokes it".to_string()
    } else {
        format!("{} min left", g.get("minutes_left").and_then(Value::as_u64).unwrap_or(0))
    };
    format!("auto-approve on for {sites}, {how_long}")
}

/// The answer to `list`: every browser pane the caller opened, and how many background sessions it holds of its most.
fn list_text(data: &Value) -> String {
    let panes = data.get("panes").and_then(Value::as_array).cloned().unwrap_or_default();
    if panes.is_empty() {
        return "You have no browser panes open.".to_string();
    }
    let (held, most) = (data.get("background").and_then(Value::as_u64).unwrap_or(0), data.get("background_limit").and_then(Value::as_u64).unwrap_or(0));
    let lines = panes.iter().map(line).collect::<Vec<_>>().join("\n");
    format!("Your browser panes ({held} of your {most} background sessions in use):\n{lines}")
}

pub(super) async fn run_list(_arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let auth = sign_ui_automation_auth()?;
    let url = format!("{}/api/v1/ui/browser/list", local_url.trim_end_matches('/'));
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&UiBrowserListRequest { auth }).send().await.map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("Browser list failed: HTTP {status} — {text}");
    }
    let body: Value = resp.json().await.map_err(|e| anyhow::anyhow!("Browser list: bad response: {e}"))?;
    Ok(list_text(body.get("data").unwrap_or(&Value::Null)))
}

pub(super) async fn run_show(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let auth = sign_ui_automation_auth()?;
    let pane = pane_arg(arguments).ok_or_else(|| anyhow::anyhow!("Browser show needs pane: the id of a background session (Browser list names them)"))?;
    cx.post("/api/v1/ui/browser/show", &UiBrowserShowRequest { auth, pane: pane.clone() }, "Browser show").await?;
    Ok(format!(
        "{pane:?} is a floating pane the person sees now, on the right of their screen. It counts as one of your floating panes: \
         Pane move, resize, place and dock work on it."
    ))
}

pub(super) async fn run_hide(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let auth = sign_ui_automation_auth()?;
    let pane = pane_arg(arguments).ok_or_else(|| anyhow::anyhow!("Browser hide needs pane: the id of a floating browser pane you opened (Browser list names them)"))?;
    cx.post("/api/v1/ui/browser/hide", &UiBrowserHideRequest { auth, pane: pane.clone() }, "Browser hide").await?;
    Ok(format!("{pane:?} is a background session again: no screen shows it, and it counts against your two (and the machine's six). Browser show brings it back."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_list_names_each_pane_and_how_many_sessions_are_in_use() {
        let data = json!({
            "panes": [
                { "pane": "b1", "url": "https://example.com/a", "title": "A", "floating": false, "background": false },
                { "pane": "b2", "url": "https://example.com/b", "title": "", "floating": true, "background": true },
            ],
            "background": 1,
            "background_limit": 2,
        });
        let text = list_text(&data);
        assert!(text.contains("1 of your 2 background sessions"), "{text}");
        assert!(text.contains("\"b1\": pane in a tab") && text.contains("\"b2\": background session"), "{text}");
        assert!(text.contains("\"A\""), "{text}");
        assert!(text.contains("auto-approve off"), "{text}");
        let on = json!({ "panes": [{ "pane": "b3", "url": "https://example.com/", "auto_approve": { "sites": ["https://example.com"], "minutes_left": 12, "always": false } }] });
        assert!(list_text(&on).contains("auto-approve on for https://example.com, 12 min left"), "{}", list_text(&on));
        let standing = json!({ "panes": [{ "pane": "b4", "url": "https://example.com/", "auto_approve": { "sites": ["https://example.com"], "minutes_left": 5256000, "always": true } }] });
        let said = list_text(&standing);
        assert!(said.contains("until the user revokes it") && !said.contains("5256000"), "{said}");
        assert_eq!(list_text(&json!({ "panes": [] })), "You have no browser panes open.");
    }
}
