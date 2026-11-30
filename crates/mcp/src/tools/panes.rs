// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Panes, tabs and windows: open, name, arrange, focus, close; the agent's own
//! identity and lifecycle. Not advertised: `Pane` (pane_tool.rs), `Stop`
//! (stop_tool.rs) and `Agents` (agents_tool.rs) call these by their old
//! names, and RegisterDevServer passes through Pane unchanged.

use super::*;

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "OpenEditor" | "OpenMedia" => run_open_editor(name, arguments, cx).await,
        "OpenFiles" => run_open_files(arguments, cx).await,
        "OpenLink" => run_open_link(arguments, cx).await,
        "OpenAgent" => run_open_agent(arguments, cx).await,
        "WhoAmI" => run_who_am_i(arguments, cx).await,
        "SetName" => run_set_name(arguments, cx).await,
        "Layout" => run_layout(arguments, cx).await,
        "SetActiveTab" => run_set_active_tab(arguments, cx).await,
        "NewTab" => run_new_tab(arguments, cx).await,
        "FocusWindow" => run_focus_window(arguments, cx).await,
        "ClosePane" => run_close_pane(arguments, cx).await,
        "ResizePane" => run_place_pane("resize", arguments, cx).await,
        "MovePane" => run_place_pane("move", arguments, cx).await,
        "PlacePane" => run_place_pane("place", arguments, cx).await,
        "DockPane" => run_place_pane("dock", arguments, cx).await,
        "FloatPane" => run_place_pane("float", arguments, cx).await,
        "PinPane" => run_place_pane("pin", arguments, cx).await,
        "UnpinPane" => run_place_pane("unpin", arguments, cx).await,
        "QuitSelf" => run_quit_self(arguments, cx).await,
        "RegisterDevServer" => run_register_dev_server(arguments, cx).await,
        _ => Err(not_in_family()),
    }
}

/// OpenMedia is an alias of OpenEditor since the Media pane was folded
/// into the Editor: the same open, with the tab following newer files
/// in the folder. SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.11.
async fn run_open_editor(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    let media = name == "OpenMedia";
    let connection = connection_arg(arguments);
    let (viewer, line, offset, page) = viewer_args(arguments);
    let file = arguments
        .get("file")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: file"))?;

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }
    let split = arguments
        .get("split")
        .and_then(|v| v.as_str())
        .filter(|s| matches!(*s, "right" | "left" | "down" | "up"));

    let url = format!("{}/api/v1/pane/open", local_url.trim_end_matches('/'));
    // Place the editor relative to the calling agent pane when we know
    // its block id (AGENTMUX_BLOCKID); otherwise the sidecar inserts it
    // at the tab root.
    // Only a split the agent asked for is sent: with none, srv opens the pane as a tab of the agent's own pane group.
    let split_direction = split.map(str::to_string);
    let split_reference_block_id = (!block_id.is_empty()).then(|| block_id.to_string());
    let req = PaneOpenRequest {
        view: "editor".to_string(),
        file: Some(file.to_string()),
        focus: Some(true),
        split_direction,
        split_reference_block_id,
        title: arguments.get("title").and_then(|v| v.as_str()).map(str::to_string),
        // `collapse_tree` maps to the editor's `tree_expanded` meta (collapsed == not expanded):
        // true collapses, false opens it expanded, absent leaves it to the Editor (collapsed
        // for a file).
        tree_expanded: arguments.get("collapse_tree").and_then(|v| v.as_bool()).map(|collapse| !collapse),
        floating: arguments.get("floating").and_then(|v| v.as_bool()).filter(|f| *f),
        url: None,
        cwd: None,
        tab_id: None,
        // Reuse an already-open Editor pane in this agent's own tab
        // instead of always spawning a new one — the explicit opt-in
        // only OpenEditor sets (see reuse_editor_pane's doc comment on
        // PaneOpenRequest for why this can't be inferred from
        // split_reference_block_id alone).
        reuse_editor_pane: Some(true),
        target_block_id: arguments.get("target_id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string),
        follow_folder: media.then_some(true),
        viewer,
        line,
        offset,
        page,
        select: None,
        // On an SSH host: srv asks the user to allow it, checking this
        // agent's signed identity (remote terminals spec §8.2).
        auth: if connection.is_some() { Some(sign_ui_automation_auth()?) } else { None },
        connection,
        place: PlaceArgs::of(arguments).map_err(|e| anyhow::anyhow!("INVALID_ARG: {e}"))?,
    };

    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&req)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("pane.open failed: HTTP {status} — {text}");
    }

    let result: PaneOpenResponse = resp
        .json()
        .await
        .map_err(|e| anyhow::anyhow!("response parse failed: {e}"))?;

    let note = format!("{}{}", result.note.as_deref().map(|n| format!(" {n}")).unwrap_or_default(), placed_note(&result));
    Ok(if media {
        format!(
            "Opened {file} in the editor (block {}); OpenMedia is now an alias of OpenEditor.{note}",
            result.block_id
        )
    } else {
        format!("Opened {file} in editor pane (block {}).{note}", result.block_id)
    })
}

/// What a floating open says about where its window went, for the agent: the rect it got, and whether it had
/// to be pulled in; or that the window has not answered yet.
pub(super) fn placed_note(r: &PaneOpenResponse) -> String {
    if let Some(p) = &r.placed {
        let n = |k: &str| p.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let spot = p.get("spot").and_then(Value::as_str).map(|s| format!(", spot {s}")).unwrap_or_default();
        let clamped = if p.get("clamped").and_then(Value::as_bool) == Some(true) {
            " It was pulled into the work area or raised to the minimum size."
        } else {
            ""
        };
        return format!(
            " Floating at x {}, y {}, {} x {} (CSS pixels from the work area's top-left{spot}; display scale {}).{clamped}",
            n("x"),
            n("y"),
            n("width"),
            n("height"),
            n("display_scale")
        );
    }
    if r.queued {
        return " The floating window has not answered yet (it is hidden or starting): it takes its place when it opens.".to_string();
    }
    String::new()
}

/// What a floating `open` says about where its window went (`placed`, or `queued`), from srv's `data`.
pub(super) fn floating_note(data: Option<&Value>) -> String {
    let Some(d) = data else { return String::new() };
    let answered = agentmux_common::api_types::PaneOpenResponse {
        block_id: String::new(),
        placed: d.get("placed").filter(|v| !v.is_null()).cloned(),
        queued: d.get("queued").and_then(Value::as_bool) == Some(true),
        note: None,
    };
    placed_note(&answered)
}

/// The deep link a `Pane` open names: `link` as given, or one written from `view`, `place` (an id, or ids joined by
/// `/`), `params` and `anchor`. srv's parser is the judge of it; this only writes it in its one form.
pub(super) fn link_of(arguments: &Value) -> Result<String> {
    use agentmux_common::deeplinks::{parse::encode_part, REGISTRY};
    if let Some(link) = arguments.get("link").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(link.to_string());
    }
    let view = arguments.get("view").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let Some(view) = view else { anyhow::bail!("Pane open needs link (agentmux://…) or view") };
    let mut link = format!("agentmux://{}", encode_part(view));
    if let Some(place) = arguments.get("place").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
        use agentmux_common::deeplinks::{Kind, Segment};
        // A view whose place is a path takes it whole, as one segment; any other place is ids joined by `/`.
        let by_path = REGISTRY.view(view).is_some_and(|v| {
            v.places.iter().any(|p| matches!(p.segments, [Segment::Var(var)] if var.kind == Kind::Path))
        });
        let segments: Vec<&str> = if by_path { vec![place] } else { place.split('/').collect() };
        for seg in segments {
            link.push('/');
            link.push_str(&encode_part(seg));
        }
    }
    if let Some(params) = arguments.get("params").and_then(|v| v.as_object()).filter(|m| !m.is_empty()) {
        // In the registry's order, which the parser requires (R7); a name it doesn't know goes last and is refused there.
        let order: Vec<&str> = REGISTRY.view(view).map(|v| v.places.iter().flat_map(|p| p.params.iter().map(|x| x.name)).collect()).unwrap_or_default();
        let mut pairs: Vec<(&String, String)> = params
            .iter()
            .map(|(k, v)| (k, v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())))
            .collect();
        pairs.sort_by_key(|(k, _)| order.iter().position(|o| o == k).unwrap_or(usize::MAX));
        let written: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={}", encode_part(v))).collect();
        link.push('?');
        link.push_str(&written.join("&"));
    }
    if let Some(anchor) = arguments.get("anchor").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
        link.push('#');
        link.push_str(&encode_part(anchor));
    }
    Ok(link)
}

/// A place opened by its deep link (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R16): srv's guard
/// decides, the window opens it, and the answer is the outcome (opened, reused, queued or refused, with the reason).
/// srv answers within 13 s (`queued` if the window hasn't finished by then), so the wait is longer than that.
const OPEN_LINK_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

async fn run_open_link(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!("AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. Is this agent pane opened via AgentMux?");
    }
    let link = link_of(arguments)?;
    // `open_in`, because Pane's `target` is rename's (what to rename).
    let target = arguments.get("open_in").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let url = format!("{}/api/v1/pane/open_link", local_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&json!({ "link": link, "target": target }))
        .timeout(OPEN_LINK_WAIT)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
    if !status.is_success() {
        anyhow::bail!("Pane open: HTTP {status} — {}", body.get("error").and_then(|v| v.as_str()).unwrap_or(""));
    }
    Ok(describe_open_outcome(&body))
}

/// The answer an agent reads: what happened, where, and for a refusal why and what would work.
pub(super) fn describe_open_outcome(body: &Value) -> String {
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("");
    let label = s("label");
    let mut out = match s("outcome") {
        "opened" => format!("Opened {label} beside this conversation"),
        "reused" => format!("Showed {label} again, in the pane that already had it"),
        "queued" => format!("Queued {label}: {}", s("reason")),
        "refused" => format!("Not opened: {}", s("reason")),
        other => format!("Pane open: {other}"),
    };
    if !s("block_id").is_empty() {
        out.push_str(&format!(" (block {})", s("block_id")));
    }
    if s("place") == "missing" {
        out.push_str(". The place inside it is gone, so the view opened at its nearest place");
    }
    if !s("remedy").is_empty() {
        out.push_str(&format!(". {}", s("remedy")));
    }
    if !s("link").is_empty() {
        out.push_str(&format!(". Link: {}", s("link")));
    }
    out.push('.');
    out
}

/// A Files pane on a folder, optionally with entries selected.
/// Navigation only (SPEC_FILE_BROWSER_PANE_2026_10_01.md §8.1, §9:
/// agents don't mutate through this pane).
async fn run_open_files(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    let connection = connection_arg(arguments);
    let path = arguments
        .get("path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: path"))?;
    let select: Vec<String> = arguments
        .get("select")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string).collect())
        .unwrap_or_default();

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let split = arguments
        .get("split")
        .and_then(|v| v.as_str())
        .filter(|s| matches!(*s, "right" | "left" | "down" | "up"));

    let url = format!("{}/api/v1/pane/open", local_url.trim_end_matches('/'));
    // Only a split the agent asked for is sent: with none, srv opens the pane as a tab of the agent's own pane group.
    let split_direction = split.map(str::to_string);
    let split_reference_block_id = (!block_id.is_empty()).then(|| block_id.to_string());
    let req = PaneOpenRequest {
        view: "files".to_string(),
        file: Some(path.to_string()),
        focus: Some(true),
        split_direction,
        split_reference_block_id,
        title: arguments.get("title").and_then(|v| v.as_str()).map(str::to_string),
        tree_expanded: None,
        floating: if arguments.get("floating").and_then(|v| v.as_bool()) == Some(true) {
            Some(true)
        } else {
            None
        },
        url: None,
        cwd: None,
        tab_id: None,
        reuse_editor_pane: None, // view != "editor" — irrelevant here
        target_block_id: None,
        follow_folder: None,
        viewer: None,
        line: None,
        offset: None,
        page: None,
        select: if select.is_empty() { None } else { Some(select) },
        // On an SSH host: srv asks the user to allow it, checking this
        // agent's signed identity (remote terminals spec §8.2).
        auth: if connection.is_some() { Some(sign_ui_automation_auth()?) } else { None },
        connection,
        place: PlaceArgs::of(arguments).map_err(|e| anyhow::anyhow!("INVALID_ARG: {e}"))?,
    };

    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&req)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("pane.open failed: HTTP {status} — {text}");
    }

    let result: PaneOpenResponse = resp
        .json()
        .await
        .map_err(|e| anyhow::anyhow!("response parse failed: {e}"))?;

    Ok(format!("Opened {path} in a Files pane (block {}).{}", result.block_id, placed_note(&result)))
}

async fn run_open_agent(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    let agent_id = arguments
        .get("agent_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: agent_id"))?;
    let tab_id = arguments.get("tab_id").and_then(|v| v.as_str()).map(str::to_string);
    let focus = arguments.get("focus").and_then(|v| v.as_bool());

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let url = format!("{}/api/v1/agent/open", local_url.trim_end_matches('/'));
    let body = json!({
        "agent_id": agent_id,
        "tab_id": tab_id,
        "focus": focus,
    });
    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("agent open failed: HTTP {status} — {text}");
    }

    let result: Value = resp
        .json()
        .await
        .map_err(|e| anyhow::anyhow!("response parse failed: {e}"))?;

    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

async fn run_who_am_i(_arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }
    if block_id.is_empty() {
        anyhow::bail!(
            "neither AGENTMUX_AGENT_BUS_ID nor AGENTMUX_BLOCKID is set \
             — cannot resolve this agent's pane. Is this agent pane opened via AgentMux?"
        );
    }

    let url = format!("{}/api/v1/self", local_url.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .query(&[("block_id", block_id)])
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("self lookup failed: HTTP {status} — {text}");
    }

    let result: Value = resp
        .json()
        .await
        .map_err(|e| anyhow::anyhow!("response parse failed: {e}"))?;

    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

async fn run_set_name(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    let target = arguments
        .get("target")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: target"))?;
    let new_name = arguments
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: name"))?;
    let target_id = arguments
        .get("target_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }
    if target == "file" {
        return run_rename_file(arguments, new_name, cx).await;
    }
    // block_id is only needed for own-context resolution; when
    // target_id is explicit we can reach any element without it.
    if target_id.is_none() && block_id.is_empty() {
        anyhow::bail!(
            "neither AGENTMUX_AGENT_BUS_ID nor AGENTMUX_BLOCKID is set \
             — pass target_id to name a specific element, or open this \
             agent in an AgentMux pane to default to your own."
        );
    }

    // window/tab/workspace POST {"name": …} to /…/name; pane POSTs
    // {"title": …} to /pane/title. `label` and `resp_field` are the
    // human-facing echo and the response key used to surface the
    // server-applied value (e.g. a window name clamped to 64 chars).
    let own_block = if block_id.is_empty() { None } else { Some(block_id.to_string()) };
    let (path, label, resp_field, body) = match target {
        "window" => ("window/name", "Window name", "name", serde_json::to_value(WindowNameRequest {
            block_id: own_block,
            name: new_name.to_string(),
            window_id: target_id,
        })?),
        "tab" => ("tab/name", "Tab name", "name", serde_json::to_value(TabNameRequest {
            block_id: own_block,
            tab_id: target_id,
            name: new_name.to_string(),
        })?),
        "workspace" => ("workspace/name", "Workspace name", "name", serde_json::to_value(WorkspaceNameRequest {
            block_id: own_block,
            workspace_id: target_id,
            name: new_name.to_string(),
        })?),
        "pane" => ("pane/title", "Pane title", "title", serde_json::to_value(PaneTitleRequest {
            block_id: target_id.or(own_block),
            title: new_name.to_string(),
        })?),
        other => anyhow::bail!(
            "invalid target '{other}' — expected one of: window, tab, pane, workspace, file"
        ),
    };
    let url = format!("{}/api/v1/{path}", local_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("{label} change failed: HTTP {status} — {text}");
    }
    // Surface the server-applied value (e.g. a window name clamped to 64
    // chars) when the endpoint echoes it back; fall back to the request.
    let applied = resp
        .json::<Value>()
        .await
        .ok()
        .and_then(|v| v.get(resp_field).and_then(|s| s.as_str()).map(str::to_string))
        .unwrap_or_else(|| new_name.to_string());
    Ok(format!("{label} set to \"{applied}\""))
}

/// `rename` with target `file`: srv renames the file or folder in its folder, as the Files pane and
/// an Editor tab do, so every Editor tab open on it follows (a rename in the agent's own shell
/// leaves them on the old path). A refusal is srv's own sentence.
async fn run_rename_file(arguments: &Value, name: &str, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    let path = arguments
        .get("path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: path (the file or folder to rename, absolute)"))?;
    let connection = connection_arg(arguments);
    let req = FileRenameRequest {
        path: path.to_string(),
        name: name.to_string(),
        block_id: if block_id.is_empty() { None } else { Some(block_id.to_string()) },
        // On an SSH host: srv asks the user to allow it, checking this agent's signed identity.
        auth: if connection.is_some() { Some(sign_ui_automation_auth()?) } else { None },
        connection,
    };
    let url = format!("{}/api/v1/file/rename", local_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&req)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let reply: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() {
        match reply.get("error").and_then(|e| e.as_str()) {
            Some(why) => anyhow::bail!("{why}"),
            None => anyhow::bail!("File rename failed: HTTP {status} — {text}"),
        }
    }
    let new_path = reply.get("new_path").and_then(|p| p.as_str()).unwrap_or(name);
    Ok(format!("Renamed {path} to {new_path}. Editor tabs open on it follow."))
}

async fn run_layout(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }
    let query = arguments
        .get("query")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("layout");
    let path = match query {
        "layout" => "layout",
        "windows" => "windows",
        "workspaces" => "workspaces",
        "tabs" => "tabs",
        other => anyhow::bail!(
            "invalid query '{other}' — expected one of: layout, windows, workspaces, tabs"
        ),
    };
    let url = format!("{}/api/v1/{path}", local_url.trim_end_matches('/'));
    let mut reqb = client.get(&url).header(AUTH_KEY_HEADER, auth_key);
    // The "tabs" query scopes to the caller's own workspace when we know it.
    if query == "tabs" && !block_id.is_empty() {
        reqb = reqb.query(&[("block_id", block_id)]);
    }
    let resp = reqb
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("Layout {query} failed: HTTP {status} — {text}");
    }
    let result: Value = resp
        .json()
        .await
        .map_err(|e| anyhow::anyhow!("response parse failed: {e}"))?;
    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

async fn run_set_active_tab(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    let tab_id = arguments
        .get("tab_id")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: tab_id"))?;
    require_agent_env(local_url, auth_key, block_id)?;
    let url = format!("{}/api/v1/tab/activate", local_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&TabActivateRequest { tab_id: tab_id.to_string() })
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("set active tab failed: HTTP {status} — {text}");
    }
    Ok(format!("Switched to tab {tab_id}"))
}

async fn run_new_tab(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let name = arguments.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let url = format!("{}/api/v1/tab/new", local_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&TabNewRequest {
            block_id: Some(block_id.to_string()),
            workspace_id: None,
            name: if name.is_empty() { None } else { Some(name.to_string()) },
        })
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("new tab failed: HTTP {status} — {text}");
    }
    Ok(if name.is_empty() {
        "Opened a new tab".to_string()
    } else {
        format!("Opened new tab \"{name}\"")
    })
}

async fn run_focus_window(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let window_id = arguments.get("window_id").and_then(|v| v.as_str()).unwrap_or("");
    let url = format!("{}/api/v1/window/focus", local_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&WindowFocusRequest {
            block_id: Some(block_id.to_string()),
            window_id: if window_id.is_empty() { None } else { Some(window_id.to_string()) },
        })
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("focus window failed: HTTP {status} — {text}");
    }
    Ok("Focused window".to_string())
}

/// `Pane` resize, move and place: a floating pane this agent opened, set to a size, a place or both. srv checks
/// that it is the agent's own and asks the pane's window, which answers with where it went.
async fn run_place_pane(op: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let named = arguments.get("target_id").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    // pin and unpin act on your own pane when none is named; the others need a floating pane you opened.
    let target_id = match (named, matches!(op, "pin" | "unpin")) {
        (Some(t), _) => t,
        (None, true) if !block_id.is_empty() => block_id,
        _ => anyhow::bail!("Pane {op}: missing required parameter: target_id (a floating pane you opened, from Pane layout)"),
    };
    let place = PlaceArgs::of(arguments).map_err(|e| anyhow::anyhow!("INVALID_ARG: {e}"))?;
    let url = format!("{}/api/v1/pane/place", local_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&PanePlaceRequest {
            op: op.to_string(),
            target_id: target_id.to_string(),
            place,
            split: arguments.get("split").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string),
            // The caller's own pane: `dock` goes into its tab, `float` is shown from its window.
            block_id: Some(block_id.to_string()).filter(|b| !b.is_empty()),
            edge: arguments.get("edge").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string),
            size: arguments.get("size").and_then(|v| v.as_f64()),
        })
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        // srv's own words (the refusal and what would work), not the HTTP envelope.
        let said = serde_json::from_str::<Value>(&text).ok().and_then(|b| b.get("error").and_then(Value::as_str).map(str::to_string));
        anyhow::bail!("Pane {op} failed ({status}): {}", said.unwrap_or(text));
    }
    let body: Value = resp.json().await.map_err(|e| anyhow::anyhow!("response parse failed: {e}"))?;
    if op == "dock" {
        let tab = body.get("tab_id").and_then(Value::as_str).unwrap_or("your tab");
        return Ok(format!("Docked pane {target_id} into tab {tab}; its window closes."));
    }
    if op == "pin" {
        let edge = body.get("edge").and_then(Value::as_str).unwrap_or("left");
        return Ok(format!("Pinned pane {target_id} to the {edge} of the window: it stays on screen in every tab."));
    }
    if op == "unpin" {
        return Ok(format!("Unpinned pane {target_id}: it is a pane of the tab that is showing."));
    }
    let done = match op {
        "resize" => "Resized",
        "move" => "Moved",
        "float" => "Floated",
        _ => "Placed",
    };
    Ok(format!("{done} pane {target_id}.{}", floating_note(Some(&body))))
}

async fn run_close_pane(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let auth = sign_ui_automation_auth()?;
    let target_block_id = arguments.get("block_id").and_then(|v| v.as_str()).map(str::to_string);
    let reason = arguments.get("reason").and_then(|v| v.as_str()).map(str::to_string);
    let url = format!("{}/api/v1/agent/pane/close", local_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&ClosePaneRequest { auth, block_id: target_block_id.clone(), reason })
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("close failed: HTTP {status} — {text}");
    }
    if resp.status().as_u16() == 202 {
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        let request_id = body["request_id"].as_str().unwrap_or_default();
        return match target_block_id.as_deref() {
            // Another pane: its user has 30 s to keep it, 10 s for a browser pane (§6.5). srv runs the window and tells this
            // agent by note if it is kept or the close fails, so the call doesn't wait.
            Some(b) => Ok(close_pane_pending(b, &body, agentmux_common::time::now_ms())),
            // Yourself (§7): as QuitSelf, done once it's proceeding —
            // the quit waits for this very turn to end.
            None => {
                let now = own_outcome(await_shutdown_of(client, local_url, auth_key, request_id, false, Some(block_id)).await, block_id);
                match now["status"].as_str().unwrap_or("") {
                    "" | "pending" => anyhow::bail!("ClosePane: no answer on the pending shutdown {request_id}"),
                    state => quit_self_outcome(state, &now),
                }
            }
        };
    }
    match target_block_id {
        Some(b) => Ok(format!("Closed tab {b:?}")),
        // srv's only 200 for the no-argument form (§7): a quit already
        // scheduled or under way.
        None => quit_self_result(200, &Value::Null),
    }
}

async fn run_quit_self(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let field = |k: &str| {
        arguments
            .get(k)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| anyhow::anyhow!("missing required parameter: {k}"))
    };
    let (reason, user_instruction) = (field("reason")?, field("user_instruction")?);
    let auth = sign_ui_automation_auth()?;
    let url = format!("{}/api/v1/agent/self/quit", local_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&QuitSelfRequest { auth, reason, user_instruction })
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if status.as_u16() != 202 || body["status"] != "pending_user_override" {
        return quit_self_result(status.as_u16(), &body);
    }
    // Not the user's own ask: the user has 15 s to keep this agent
    // (SPEC_AGENT_SELF_QUIT_2026_09_24.md §6.5). Poll for the answer —
    // one long request would outlast the client's timeout.
    let request_id = body["request_id"].as_str().unwrap_or_default();
    // `proceeding` is final for QuitSelf: the shutdown waits for this
    // very turn to end, so waiting on here would hold it up.
    let now = own_outcome(await_shutdown_of(client, local_url, auth_key, request_id, false, Some(block_id)).await, block_id);
    match now["status"].as_str().unwrap_or("") {
        "" | "pending" => anyhow::bail!("QuitSelf: no answer on the pending shutdown {request_id}"),
        state => quit_self_outcome(state, &now),
    }
}

async fn run_register_dev_server(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let auth = sign_ui_automation_auth()?;
    let project = arguments
        .get("project")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: project"))?
        .to_string();
    let port = arguments
        .get("port")
        .and_then(|v| v.as_u64())
        .filter(|p| *p > 0 && *p <= u16::MAX as u64)
        .ok_or_else(|| anyhow::anyhow!("missing or invalid required parameter: port (must be 1-65535)"))?
        as u16;
    let text = |key: &str| arguments.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let (command, dir) = (text("command"), text("dir"));
    let url = format!(
        "{}/api/v1/agent/dev_server/register",
        local_url.trim_end_matches('/')
    );
    let resp = client
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&RegisterDevServerRequest { auth, project: project.clone(), port, command, dir })
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("RegisterDevServer failed: HTTP {status} — {text}");
    }
    let body: RegisterDevServerResponse = resp
        .json()
        .await
        .map_err(|e| anyhow::anyhow!("response parse failed: {e}"))?;
    let starting = if body.starting {
        format!(" The server is still starting, so the URL works once it is listening; its output is in /tmp/amx-dev-{}.log in your container.", project.trim().to_lowercase())
    } else {
        String::new()
    };
    Ok(format!("Registered. Browse to: {}{starting}", body.url))
}


/// The `connection` an Open tool was given: an SSH host or WSL name, trimmed;
/// `None` for absent, empty or "local" (this machine).
/// An editor open's viewer and where in the file to land (a text line, a hex byte offset, a PDF page); srv checks the
/// viewer and ignores a position the viewer has no use for.
fn viewer_args(arguments: &Value) -> (Option<String>, Option<u32>, Option<u64>, Option<u32>) {
    let viewer = arguments.get("viewer").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let small = |key| positive_arg(arguments, key).and_then(|n| u32::try_from(n).ok());
    (viewer, small("line"), arguments.get("offset").and_then(|v| v.as_u64()), small("page"))
}

/// A whole-number argument of 1 or more (a line or a page); anything else counts as absent.
fn positive_arg(arguments: &Value, key: &str) -> Option<u64> {
    arguments.get(key).and_then(|v| v.as_u64()).filter(|n| *n >= 1)
}

fn connection_arg(arguments: &Value) -> Option<String> {
    arguments
        .get("connection")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|c| !c.is_empty() && *c != "local")
        .map(str::to_string)
}

#[cfg(test)]
mod call_tests;

#[cfg(test)]
mod connection_arg_tests {
    use super::*;

    #[test]
    fn only_a_named_connection_is_one() {
        let c = |v: Value| connection_arg(&serde_json::json!({ "connection": v }));
        assert_eq!(c(serde_json::json!(" user@box ")).as_deref(), Some("user@box"));
        assert_eq!(c(serde_json::json!("wsl://Ubuntu")).as_deref(), Some("wsl://Ubuntu"));
        assert_eq!(c(serde_json::json!("local")), None);
        assert_eq!(c(serde_json::json!("")), None);
        assert_eq!(connection_arg(&serde_json::json!({})), None);
    }
}
