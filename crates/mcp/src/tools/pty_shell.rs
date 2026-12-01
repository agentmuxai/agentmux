// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The agent pane's PTY shell (its shell drawer). Not advertised:
//! `Terminal` (terminal.rs) calls these by their old names for `open`,
//! writing, resizing and `close`.

use super::*;

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "PtyShell" => run_pty_shell(arguments, cx).await,
        "PtyShellInput" => run_pty_shell_input(arguments, cx).await,
        "PtyShellResize" => run_pty_shell_resize(arguments, cx).await,
        "PtyShellRead" => run_pty_shell_read(arguments, cx).await,
        "PtyShellStatus" => run_pty_shell_status(arguments, cx).await,
        "PtyShellStop" => run_pty_shell_stop(arguments, cx).await,
        _ => Err(not_in_family()),
    }
}

async fn run_pty_shell(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }
    if block_id.is_empty() {
        anyhow::bail!(
            "neither AGENTMUX_AGENT_BUS_ID nor AGENTMUX_BLOCKID is set \
             — cannot associate the shell with a conversation pane. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let cwd = arguments.get("cwd").and_then(|v| v.as_str()).map(str::to_string);
    let rows = arguments.get("rows").and_then(|v| v.as_u64()).map(|n| n as u16);
    let cols = arguments.get("cols").and_then(|v| v.as_u64()).map(|n| n as u16);

    let connection = arguments.get("connection").and_then(|v| v.as_str()).map(str::to_string);
    let req = PtyShellCreateRequest {
        agent_block_id: block_id.to_string(),
        cwd,
        rows,
        cols,
        connection,
        auth: sign_ui_automation_auth().ok(),
    };
    let result: PtyShellCreateResponse =
        cx.post_as_within("/api/v1/ptyshell/create", &req, "ptyshell/create", crate::srv_http::SHELL_CREATE_TIMEOUT).await?;
    Ok(result.shell_id)
}

async fn run_pty_shell_input(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let shell_id = arguments
        .get("shell_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: shell_id"))?;
    let text = arguments
        .get("text")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: text"))?;

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let body = PtyShellInputRequest {
        shell_id: shell_id.to_string(),
        agent_block_id: block_id.to_string(),
        text: text.to_string(),
    };
    let result: PtyShellInputResponse = cx.post_as("/api/v1/ptyshell/input", &body, "ptyshell/input").await?;
    Ok(if result.written {
        format!("wrote to shell {shell_id}")
    } else {
        format!(
            "shell {shell_id}: write failed — {}",
            result.error.unwrap_or_else(|| "unknown reason".to_string())
        )
    })
}

async fn run_pty_shell_resize(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let shell_id = arguments
        .get("shell_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: shell_id"))?;
    let rows = arguments
        .get("rows")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: rows"))? as u16;
    let cols = arguments
        .get("cols")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: cols"))? as u16;

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let body = PtyShellResizeRequest {
        shell_id: shell_id.to_string(),
        agent_block_id: block_id.to_string(),
        rows,
        cols,
    };
    let result: PtyShellResizeResponse = cx.post_as("/api/v1/ptyshell/resize", &body, "ptyshell/resize").await?;
    Ok(if result.resized {
        format!("resized shell {shell_id} to {rows}x{cols}")
    } else {
        format!(
            "shell {shell_id}: resize failed — {}",
            result.error.unwrap_or_else(|| "unknown reason".to_string())
        )
    })
}

async fn run_pty_shell_read(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let shell_id = arguments
        .get("shell_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: shell_id"))?;
    let tail_lines = arguments.get("tail_lines").and_then(|v| v.as_u64()).map(|n| n as u32);

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let body = PtyShellReadRequest {
        shell_id: shell_id.to_string(),
        agent_block_id: block_id.to_string(),
        tail_lines,
        since: None,
    };
    let result: PtyShellReadResponse = cx.post_as("/api/v1/ptyshell/read", &body, "ptyshell/read").await?;
    let prefix = if result.truncated { "[...output truncated...]\n" } else { "" };
    Ok(format!("{prefix}{}", result.content))
}

async fn run_pty_shell_status(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let shell_id = arguments
        .get("shell_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: shell_id"))?;

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let body = PtyShellStatusRequest {
        shell_id: shell_id.to_string(),
        agent_block_id: block_id.to_string(),
    };
    let result: PtyShellStatusResponse = cx.post_as("/api/v1/ptyshell/status", &body, "ptyshell/status").await?;
    Ok(if result.running {
        format!("shell {shell_id} is running")
    } else {
        let code = result.exit_code.map(|c| c.to_string()).unwrap_or_else(|| "unknown".to_string());
        format!("shell {shell_id} is not running — exit_code: {code}")
    })
}

async fn run_pty_shell_stop(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, .. } = *cx;
    let shell_id = arguments
        .get("shell_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: shell_id"))?;

    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!(
            "AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. \
             Is this agent pane opened via AgentMux?"
        );
    }

    let body = PtyShellStopRequest {
        shell_id: shell_id.to_string(),
        agent_block_id: block_id.to_string(),
    };
    let result: PtyShellStopResponse = cx.post_as("/api/v1/ptyshell/stop", &body, "ptyshell/stop").await?;
    Ok(if result.released {
        format!("released the agent lock on shell {shell_id} (the shell itself keeps running)")
    } else {
        format!("shell {shell_id}: no active agent lock to release (unrecognized id, not yours, or already unlocked)")
    })
}

#[cfg(test)]
mod call_tests;
