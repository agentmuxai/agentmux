// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agents: one tool for the other agents (who is reachable, what they are
//! doing, opening them) and the caller's own history, with an `action`
//! (docs/specs/SPEC_MUXAPI_TOOL_CONSOLIDATION_2026_10_15.md §4.2, slice S4).
//! It replaces DiscoverAgents, FleetList (the same call), ListConversations,
//! GetAgentTranscript, OpenAgent and SearchHistory; their handlers
//! (fleet.rs, history.rs, panes.rs) run each action unchanged.
//! `spawn` (the agent-initiated action that makes a worker, not the CLI's
//! process start) is its own (SPEC_AGENT_WORKERS_2026_10_15.md §3.1): srv
//! launches the worker, then this process sends it the brief, signed as the
//! caller.

use agentmux_common::api_types::{ContainerAsk, CreateAgentRequest, ImportAgentRequest, RouteAsk, SpawnAgentRequest, SpawnManyRequest, SpawnWorkerSpec};

use super::family::{pick, public_params, relabeled, Act};
use super::*;

pub(super) const ACTS: &[Act] = &[
    Act { action: "list", tool: "DiscoverAgents", rename: &[] },
    Act { action: "status", tool: "AgentStatus", rename: &[] },
    Act { action: "conversations", tool: "ListConversations", rename: &[] },
    Act { action: "transcript", tool: "GetAgentTranscript", rename: &[] },
    Act { action: "open", tool: "OpenAgent", rename: &[("agent", "agent_id")] },
    Act { action: "spawn", tool: "SpawnAgent", rename: &[] },
    Act { action: "create", tool: "AgentCreate", rename: &[] },
    Act { action: "workers", tool: "AgentWorkers", rename: &[] },
    Act { action: "routes", tool: "AgentRoutes", rename: &[] },
    Act { action: "start", tool: "AgentStart", rename: &[] },
    Act { action: "stop", tool: "AgentStop", rename: &[] },
    Act { action: "detach", tool: "AgentDetach", rename: &[] },
    Act { action: "delete", tool: "AgentDelete", rename: &[] },
    Act { action: "watch", tool: "AgentWatch", rename: &[] },
    Act { action: "search_history", tool: "SearchHistory", rename: &[] },
    Act { action: "context", tool: "AgentContext", rename: &[] },
    Act { action: "compact", tool: "AgentCompact", rename: &[] },
    Act { action: "fresh", tool: "AgentFresh", rename: &[] },
    Act { action: "ready", tool: "AgentReady", rename: &[] },
    Act { action: "env_get", tool: "AgentEnvGet", rename: &[] },
    Act { action: "env_set", tool: "AgentEnvSet", rename: &[] },
    Act { action: "set_seat", tool: "AgentSetSeat", rename: &[] },
    Act { action: "ask_go_ahead", tool: "AgentAskGoAhead", rename: &[] },
    Act { action: "ask_pin_change", tool: "AgentAskPinChange", rename: &[] },
    Act { action: "ask_service", tool: "AgentAskService", rename: &[] },
    Act { action: "pins", tool: "AgentPins", rename: &[] },
    Act { action: "rename", tool: "AgentRename", rename: &[] },
    Act { action: "update", tool: "AgentUpdate", rename: &[] },
    Act { action: "bundles", tool: "AgentBundles", rename: &[] },
    Act { action: "hide", tool: "AgentHide", rename: &[] },
    Act { action: "unhide", tool: "AgentUnhide", rename: &[] },
    Act { action: "update_container", tool: "AgentUpdateContainer", rename: &[] },
    Act { action: "message_stats", tool: "AgentMessageStats", rename: &[] },
    Act { action: "set_container_limits", tool: "AgentSetContainerLimits", rename: &[] },
    Act { action: "container_caches", tool: "AgentContainerCaches", rename: &[] },
    Act { action: "migrate_ids", tool: "AgentMigrateIds", rename: &[] },
    Act { action: "rotate_token", tool: "AgentRotateToken", rename: &[] },
    Act { action: "mute_quiet", tool: "AgentMuteQuiet", rename: &[] },
    Act { action: "export", tool: "AgentExport", rename: &[] },
    Act { action: "import", tool: "AgentImport", rename: &[] },
    Act { action: "bring_back", tool: "AgentBringBack", rename: &[] },
    Act { action: "move_status", tool: "AgentMoveStatus", rename: &[] },
    Act { action: "move", tool: "AgentMove", rename: &[] },
    Act { action: "retire", tool: "AgentRetire", rename: &[] },
    Act { action: "retire_keep", tool: "AgentRetireKeep", rename: &[] },
    Act { action: "retire_now", tool: "AgentRetireNow", rename: &[] },
    Act { action: "retire_restore", tool: "AgentRetireRestore", rename: &[] },
    Act { action: "retired", tool: "AgentRetired", rename: &[] },
];

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Agents" => {
            let (act, args) = pick("Agents", ACTS, arguments)?;
            // Your own history only (see AGENTS_TOOL): another agent's goes
            // through the transcript_request rules, never through a search.
            if act.action == "search_history" && args.get("agent").is_some() {
                anyhow::bail!(
                    "Agents search_history searches only your own history and takes no agent; \
                     another agent's conversation is shared through its own visibility setting"
                );
            }
            // For `move` the host is where the agent goes, not where the action runs: it is srv's to ask that computer.
            if act.action == "open" && wants_view(&args) && remote_op::host_arg(&args).is_none() {
                anyhow::bail!("Agents open: view shows another computer's agent, so it needs host (the computer's name as Agents list shows it)");
            }
            if let Some(host) = remote_op::host_arg(&args).filter(|_| act.action != "move") {
                let result = match act.action {
                    "list" | "status" => agents_hosts::across(cx, &args, act.action == "status", &host).await,
                    "open" if wants_view(&args) => open_view(cx, &args, &host).await,
                    _ => remote_agents(cx, act.action, &args, &host).await,
                };
                let result = result.map_err(|e| anyhow::anyhow!(public_params(&format!("{e:#}"), act.rename)));
                return relabeled("Agents", ACTS, result);
            }
            let result = match act.tool {
                "DiscoverAgents" => fleet::call(act.tool, &args, cx).await,
                "AgentStatus" => fleet::run_discover_agents(&args, true, cx).await,
                "OpenAgent" if args.get("agents").is_some_and(|a| !a.is_null()) => open_many(&args, cx).await,
                "OpenAgent" => panes::call(act.tool, &args, cx).await,
                "SpawnAgent" if args.get("workers").is_some_and(|w| !w.is_null()) => spawn_many(&args, cx).await,
                "SpawnAgent" => spawn(&args, cx).await,
                "AgentCreate" => create_agent(&args, cx).await,
                "AgentWorkers" => workers(cx).await,
                "AgentRoutes" => routes(cx, &args).await,
                "AgentStart" => lifecycle(cx, "start", &args).await,
                "AgentStop" => lifecycle(cx, "stop", &args).await,
                "AgentDetach" => lifecycle(cx, "detach", &args).await,
                "AgentDelete" => lifecycle(cx, "delete", &args).await,
                "AgentRotateToken" => lifecycle(cx, "rotate-token", &args).await,
                "AgentWatch" => watch(cx, &args).await,
                "AgentContext" => own_context(cx, "context", None).await,
                "AgentCompact" => own_context(cx, "compact", str_arg(&args, "keep")).await,
                "AgentFresh" => match str_arg(&args, "handoff") {
                    Some(handoff) => own_context(cx, "fresh", Some(handoff)).await,
                    None => Err(anyhow::anyhow!("Agents fresh needs a handoff: what your next session must know")),
                },
                "AgentReady" => ready(cx, &args).await,
                "AgentEnvGet" => env(cx, "get", &args).await,
                "AgentEnvSet" => env(cx, "set", &args).await,
                "AgentSetSeat" => set_seats(cx, &args).await,
                "AgentAskGoAhead" => ask_go_ahead(cx, &args).await,
                "AgentAskPinChange" => ask_pin_change(cx, &args).await,
                "AgentAskService" => ask_service(cx, &args).await,
                "AgentPins" => pins(cx).await,
                "AgentRename" => rename_agent(cx, &args).await,
                "AgentUpdate" => definition_action(cx, "update", &args).await,
                "AgentBundles" => definition_action(cx, "bundles", &args).await,
                "AgentHide" => definition_action(cx, "hide", &args).await,
                "AgentUnhide" => definition_action(cx, "unhide", &args).await,
                "AgentUpdateContainer" => update_container(cx, &args).await,
                "AgentMessageStats" => message_stats(cx, &args).await,
                "AgentSetContainerLimits" => set_container_limits(cx, &args).await,
                "AgentContainerCaches" => container_caches(cx, &args).await,
                "AgentMigrateIds" => migrate_ids(cx, &args).await,
                "AgentMuteQuiet" => mute_quiet(cx, &args).await,
                "AgentExport" => export_agent(cx, &args).await,
                "AgentImport" => import_agent(&args, cx).await,
                "AgentBringBack" => handover_action(cx, "bring_back", &args).await,
                "AgentRetire" => retire_action(cx, "retire", &args).await,
                "AgentRetireKeep" => retire_action(cx, "retire_keep", &args).await,
                "AgentRetireNow" => retire_action(cx, "retire_now", &args).await,
                "AgentRetireRestore" => retire_action(cx, "retire_restore", &args).await,
                "AgentRetired" => retire_action(cx, "retired", &args).await,
                "AgentMoveStatus" => handover_action(cx, "move_status", &args).await,
                "AgentMove" => move_action(cx, &args).await,
                _ => history::call(act.tool, &args, cx).await,
            };
            let result = result.map_err(|e| anyhow::anyhow!(public_params(&format!("{e:#}"), act.rename)));
            relabeled("Agents", ACTS, result)
        }
        _ => Err(not_in_family()),
    }
}

/// `open` with `view: true`: show another computer's agent in a pane on this window, watching only.
fn wants_view(args: &Value) -> bool {
    args.get("view").and_then(Value::as_bool) == Some(true)
}

/// `Agents open` with `host` and `view: true`: srv puts a watching pane over `agent` of the paired computer `host` on
/// this agent's own window (`/api/v1/agent/open_view`). Nothing runs on the other computer as a result, and the pane can't be
/// made to drive: only its person's click in the pane does that.
async fn open_view(cx: &ToolCtx<'_>, args: &Value, host: &str) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    // The public `agent` is `agent_id` by now (`ACTS` renames it for `OpenAgent`).
    let agent = str_arg(args, "agent_id").ok_or_else(|| anyhow::anyhow!("missing required parameter: agent"))?;
    let mut result = cx.post_json("/api/v1/agent/open_view", &json!({ "host": host, "agent": agent, "block_id": cx.block_id }), "agent open view").await?;
    if let Some(body) = result.as_object_mut() {
        body.insert("note".into(), json!("a watching view of the other computer's agent; only its person can turn on driving"));
    }
    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

/// `start`, `open`, `stop`, `set_seat`, `rename`, `env_get` or `env_set` on another machine (`host`): srv signs the request
/// as this agent and the other machine's srv carries it out (`agents.<action>`, spec §4.3). Any other
/// action refuses a `host`, so a call never quietly runs here when it was meant for there.
async fn remote_agents(cx: &ToolCtx<'_>, action: &str, args: &Value, host: &str) -> Result<String> {
    // Over host `update` takes only what the pane's picker sets (srv refuses the rest by name).
    if action == "update" {
        refuse_operator_fields(args)?;
    }
    let params = if action == "update" { definition_params(args) } else { match action {
        "start" | "stop" | "env_get" => json!({ "agent": str_arg(args, "agent") }),
        // The public `agent` is `agent_id` by now (`ACTS` renames it for `OpenAgent`).
        "open" => json!({ "agent": str_arg(args, "agent_id") }),
        "env_set" => json!({
            "agent": str_arg(args, "agent"),
            "lines": args.get("lines"),
            "set": args.get("set"),
            "unset": args.get("unset"),
        }),
        "set_seat" => json!({ "seats": args.get("seats") }),
        "rename" => json!({ "agent": str_arg(args, "agent"), "name": str_arg(args, "name") }),
        other => anyhow::bail!("Agents {other}: host applies to start, open, stop, set_seat, rename, update (model and effort), env_get and env_set; the other actions run on this machine"),
    } };
    let op = format!("agents.{action}");
    let reason = str_arg(args, "reason").unwrap_or_else(|| format!("Agents {action}"));
    let answer = remote_op::remote_op_call(cx, host, &op, params, &reason).await?;
    match remote_op::explain_not_done(host, &op, &answer) {
        Some(problem) => anyhow::bail!("{problem}"),
        None => Ok(remote_op::pretty(host, &answer)),
    }
}

/// How long `spawn` waits for srv: the person's 30 s countdown in the
/// pane (srv's `agent_notice`), then an `agent.open` that may
/// install the worker's CLI (150 s), with room to spare. A wait that ran out
/// while srv carried on would launch a worker that never gets its brief.
const SPAWN_WAIT: std::time::Duration = std::time::Duration::from_secs(360);

/// `spawn`: srv builds a worker from this agent's definition and opens it next to it
/// (`/api/v1/agent/spawn`), then the brief goes to the worker as this
/// agent's own message, signed with its key, so it arrives host-verified
/// and the worker can answer with Message send.
async fn spawn(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let brief = str_arg(arguments, "brief").ok_or_else(|| anyhow::anyhow!("missing required parameter: brief"))?;
    let request = SpawnAgentRequest {
        auth: sign_ui_automation_auth()?,
        name: str_arg(arguments, "name"),
        model: str_arg(arguments, "model"),
        effort: str_arg(arguments, "effort"),
        brief: brief.clone(),
        account: str_arg(arguments, "account"),
        container: container_ask(arguments),
        route: route_ask(arguments),
        pane: arguments.get("pane").and_then(Value::as_bool).unwrap_or(false),
        user_instruction: str_arg(arguments, "user_instruction").unwrap_or_default(),
    };
    let url = format!("{}/api/v1/agent/spawn", cx.local_url.trim_end_matches('/'));
    // Past the shared client's 10 s: srv may wait on the user's answer and
    // then on the worker's CLI install (SPAWN_WAIT).
    let resp = cx
        .client
        .post(&url)
        .timeout(SPAWN_WAIT)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&request)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let mut body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("SpawnAgent: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    let to = body["message_to"].as_str().unwrap_or_default().to_string();
    let leader = std::env::var("AGENTMUX_AGENT_ID").unwrap_or_default();
    let worker = body["name"].as_str().unwrap_or_default();
    let sent = super::fleet::call("SendMessage", &json!({ "to": to, "message": brief_message(&leader, worker, &to, &brief) }), cx).await;
    body["brief"] = json!(match sent {
        Ok(outcome) => outcome,
        Err(e) => format!("NOT SENT: {e:#}. The worker is open but has no task: send it the brief with Message send"),
    });
    Ok(serde_json::to_string_pretty(&body)?)
}

/// The harness and model route the new agent runs on, as `spawn`, a worker of `workers` and `create` ask for them.
fn route_ask(args: &Value) -> RouteAsk {
    RouteAsk { harness: str_arg(args, "harness"), route: str_arg(args, "route") }
}

/// Where the new agent runs, as `spawn`, a worker of `workers` and `create` ask for it.
fn container_ask(args: &Value) -> ContainerAsk {
    ContainerAsk {
        runtime: str_arg(args, "runtime"),
        container_image: str_arg(args, "container_image"),
        memory_mb: args.get("memory_mb").filter(|v| !v.is_null()).cloned(),
        cpus: args.get("cpus").filter(|v| !v.is_null()).cloned(),
    }
}

/// `create`: a named agent from a seeded template (`/api/v1/agent/create`), not started. srv may wait on the user's
/// answer, so it has the same wait as `spawn`.
async fn create_agent(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let name = str_arg(arguments, "name").ok_or_else(|| anyhow::anyhow!("Agents create needs name: the new agent's name"))?;
    let template = str_arg(arguments, "template").ok_or_else(|| anyhow::anyhow!("Agents create needs template: a template's id, slug or name"))?;
    let request = CreateAgentRequest {
        auth: sign_ui_automation_auth()?,
        name,
        template,
        account: str_arg(arguments, "account"),
        container: container_ask(arguments),
        model: str_arg(arguments, "model"),
        route: route_ask(arguments),
        user_instruction: str_arg(arguments, "user_instruction").unwrap_or_default(),
    };
    let url = format!("{}/api/v1/agent/create", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .timeout(SPAWN_WAIT)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&request)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents create: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `spawn` with `workers`: srv checks them all, tells the user once, and launches all or none
/// (`/api/v1/agent/spawn_many`); only then does each brief go to its worker, so a refused or failed
/// batch has sent nothing.
async fn spawn_many(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let Some(asked) = arguments.get("workers").and_then(Value::as_array) else {
        anyhow::bail!("Agents spawn: workers must be a list of {{brief, name?, model?, effort?, account?}}");
    };
    if ["brief", "name", "model", "effort", "account", "runtime", "container_image", "harness", "route"].iter().any(|k| str_arg(arguments, k).is_some())
        || ["memory_mb", "cpus"].iter().any(|k| arguments.get(k).is_some_and(|v| !v.is_null()))
    {
        anyhow::bail!("Agents spawn: give either workers or brief (with name, model, effort, account, runtime, container_image, harness, route, memory_mb, cpus), not both");
    }
    let mut specs = Vec::with_capacity(asked.len());
    for (i, w) in asked.iter().enumerate() {
        let brief = str_arg(w, "brief").ok_or_else(|| anyhow::anyhow!("Agents spawn: workers[{i}] needs a brief"))?;
        specs.push(SpawnWorkerSpec { name: str_arg(w, "name"), model: str_arg(w, "model"), effort: str_arg(w, "effort"), account: str_arg(w, "account"), brief, container: container_ask(w), route: route_ask(w), pane: w.get("pane").and_then(Value::as_bool).unwrap_or(false) });
    }
    let briefs: Vec<String> = specs.iter().map(|s| s.brief.clone()).collect();
    let request = SpawnManyRequest { auth: sign_ui_automation_auth()?, workers: specs, user_instruction: str_arg(arguments, "user_instruction").unwrap_or_default() };
    let url = format!("{}/api/v1/agent/spawn_many", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .timeout(SPAWN_WAIT * 2)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&request)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let mut body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("SpawnAgent: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    let leader = std::env::var("AGENTMUX_AGENT_ID").unwrap_or_default();
    let mut workers = body["workers"].as_array().cloned().unwrap_or_default();
    for (worker, brief) in workers.iter_mut().zip(&briefs) {
        let to = worker["message_to"].as_str().unwrap_or_default().to_string();
        let name = worker["name"].as_str().unwrap_or_default().to_string();
        let sent = super::fleet::call("SendMessage", &json!({ "to": to, "message": brief_message(&leader, &name, &to, brief) }), cx).await;
        worker["brief"] = json!(match sent {
            Ok(outcome) => outcome,
            Err(e) => format!("NOT SENT: {e:#}. The worker is open but has no task: send it the brief with Message send"),
        });
    }
    body["workers"] = json!(workers);
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `open` with `agents`: srv opens them all or none (`/api/v1/agent/open_many`).
async fn open_many(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let Some(asked) = arguments.get("agents").and_then(Value::as_array) else {
        anyhow::bail!("Agents open: agents must be a list of {{agent, tab_id?, focus?}}");
    };
    if str_arg(arguments, "agent_id").is_some() {
        anyhow::bail!("Agents open: give either agents or agent, not both");
    }
    let (tab_id, focus) = (str_arg(arguments, "tab_id"), arguments.get("focus").and_then(Value::as_bool));
    let mut items = Vec::with_capacity(asked.len());
    for (i, a) in asked.iter().enumerate() {
        let agent = str_arg(a, "agent").or_else(|| str_arg(a, "agent_id")).ok_or_else(|| anyhow::anyhow!("Agents open: agents[{i}] needs an agent"))?;
        items.push(json!({ "agent_id": agent, "tab_id": str_arg(a, "tab_id").or_else(|| tab_id.clone()), "focus": a.get("focus").and_then(Value::as_bool).or(focus) }));
    }
    let url = format!("{}/api/v1/agent/open_many", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .timeout(SPAWN_WAIT)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({ "agents": items }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents open: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// The worker's first message: who it is, who it reports to, then the leader's
/// brief. It names the tool exactly: a worker that went looking for
/// "SendMessage" found Claude Code's own cross-session tool, whose message
/// reaches the leader unverified and isn't counted as a report.
///
/// It also says whose name goes on what the worker publishes. A worker's own
/// name is in its environment, but the only name in the text it is handed is
/// its leader's, and a file it reads may show another agent's name as an
/// example (agentmux#5209: a worker started under another agent's workspace
/// titled its PR with that agent's name, and the review notices went there).
/// `gh-agent` rewrites a wrong signature at the PR; this keeps the worker from
/// writing it, in commits and comments too. `worker` is the worker's name as
/// srv made it; `slug` is its address, its `AGENTMUX_AGENT_ID`.
fn brief_message(leader: &str, worker: &str, slug: &str, brief: &str) -> String {
    let me = agentmux_common::slug::agent_route_name(worker);
    format!(
        "You are {worker} (AGENTMUX_AGENT_ID {slug}), a worker of {leader}, started to do the task below. Report to \
         {leader} with the agentmux MCP server's Message tool (mcp__agentmux__Message in Claude Code; action \
         \"send\", to \"{leader}\"), never a built-in SendMessage, when you finish, get stuck, or need a decision.\n\n\
         Sign what you publish as yourself, {me}, never as {leader}: a PR title starts \"{me}@<host>: \", its \
         \"Agent:\" line reads \"Agent: {me}@<host>\", and the agent_id tag in its body is {slug}. Where a file you \
         read shows another agent's name as an example, use yours.\n\n{brief}"
    )
}

/// `workers`: this agent's own workers, from srv (`/api/v1/agent/workers`).
async fn workers(cx: &ToolCtx<'_>) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let request = agentmux_common::api_types::AgentWorkersRequest { auth: sign_ui_automation_auth()? };
    let url = format!("{}/api/v1/agent/workers", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&request)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("AgentWorkers: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `routes`: the model routes a spawn or create may name (`/api/v1/agent/routes`), read-only.
async fn routes(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let url = format!("{}/api/v1/agent/routes", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({ "harness": str_arg(args, "harness") }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents routes: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `context` and `compact`: the caller's own pane only, which srv resolves
/// from this process's agent token (`X-Agent-Token`, sent on every request),
/// never from a name (SPEC_AGENT_SELF_COMPACTION_2026_10_23.md §3.3).
async fn own_context(cx: &ToolCtx<'_>, route: &str, focus: Option<String>) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let url = format!("{}/api/v1/agent/self/{route}", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({ "agent": crate::identity::agent_slug()?, "focus": focus }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents {route}: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `ready`: the caller answers the note that asked it to prepare for a change, as its own pane, which srv
/// resolves from this process's agent token like `context` and `compact` (`/api/v1/agent/self/ready`).
async fn ready(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let (handoff, more_time) = (str_arg(args, "handoff"), args.get("more_time").and_then(Value::as_bool).unwrap_or(false));
    if handoff.is_none() && !more_time {
        anyhow::bail!("Agents ready needs handoff (what is in flight, what you wait on, the next step), or more_time true with why");
    }
    let url = format!("{}/api/v1/agent/self/ready", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({ "agent": crate::identity::agent_slug()?, "handoff": handoff, "more_time": more_time, "why": str_arg(args, "why") }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents ready: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// What `env_get` and `env_set` send srv (`/api/v1/agent/env`): the definition
/// (the caller's own when none is named) and, for a set, the whole text or the
/// variables to set and unset. `lines` goes as written, not trimmed. A number
/// or a boolean given as a value is sent as its text.
fn env_request(action: &str, args: &Value) -> Result<Value> {
    let mut set = None;
    if let Some(given) = args.get("set").filter(|v| !v.is_null()) {
        let Some(object) = given.as_object() else {
            anyhow::bail!("Agents env_set: set is an object of NAME: value");
        };
        let mut texts = serde_json::Map::new();
        for (name, value) in object {
            let text = match value {
                Value::String(t) => t.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => anyhow::bail!("Agents env_set: the value of {name} must be text"),
            };
            texts.insert(name.clone(), Value::String(text));
        }
        set = Some(Value::Object(texts));
    }
    Ok(json!({
        "action": action,
        "agent": str_arg(args, "agent"),
        "lines": args.get("lines").and_then(Value::as_str),
        "set": set,
        "unset": args.get("unset").filter(|v| !v.is_null()),
    }))
}

/// `update_container`: srv removes the named container agent's container, so its next message
/// starts it from the current agent image. With `container_image` it first changes which of the two shipped
/// images the agent runs. While that agent has a turn running the container is removed when the turn ends (the answer says `queued`).
async fn update_container(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let Some(agent) = str_arg(args, "agent") else {
        anyhow::bail!("Agents update_container needs agent: the container agent's id or slug");
    };
    let url = format!("{}/api/v1/agent/container/update", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&match str_arg(args, "container_image") {
            Some(image) => json!({ "agent": agent, "container_image": image }),
            None => json!({ "agent": agent }),
        })
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents update_container: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `set_container_limits`: a container agent's CPU and memory limits, read or changed by srv as the agent this
/// process's token names (`/api/v1/agent/container/limits`). Neither `memory_mb` nor `cpus` reads them.
async fn set_container_limits(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let Some(agent) = str_arg(args, "agent") else {
        anyhow::bail!("Agents set_container_limits needs agent: the container agent's id or slug");
    };
    let url = format!("{}/api/v1/agent/container/limits", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({
            "agent": agent,
            "memory_mb": args.get("memory_mb").filter(|v| !v.is_null()),
            "cpus": args.get("cpus").filter(|v| !v.is_null()),
        }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents set_container_limits: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `container_caches`: a container agent's cache volumes, read (their sizes) or, with `clear`, removed, by srv as the
/// agent this process's token names (`/api/v1/agent/container/caches`).
async fn container_caches(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let Some(agent) = str_arg(args, "agent") else {
        anyhow::bail!("Agents container_caches needs agent: the container agent's id or slug");
    };
    let url = format!("{}/api/v1/agent/container/caches", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({ "agent": agent, "clear": args.get("clear").and_then(Value::as_bool).unwrap_or(false) }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents container_caches: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `set_seat`: seats set or cleared by srv as the agent this process's token
/// names, which records each change under that agent (`/api/v1/agent/seats`).
/// `seats` goes as given; srv checks the shape and every seat.
async fn set_seats(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let seats = args.get("seats").filter(|v| v.is_array()).ok_or_else(|| {
        anyhow::anyhow!("Agents set_seat needs seats: [{{agent, seat}}], seat null to clear an agent's seat")
    })?;
    let url = format!("{}/api/v1/agent/seats", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({ "seats": seats }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents set_seat: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `ask_go_ahead`: asks the person to go ahead with a host agent that shares a folder with a container agent
/// (`/api/v1/agent/folder-overlap-ask`); srv shows them the ask in this agent's pane and answers where it stands.
async fn ask_go_ahead(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let (Some(host), Some(container)) = (str_arg(args, "host_agent"), str_arg(args, "container_agent")) else {
        anyhow::bail!("Agents ask_go_ahead needs host_agent (the host agent) and container_agent (the container agent), each an id or slug");
    };
    let url = format!("{}/api/v1/agent/folder-overlap-ask", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({ "host": host, "container": container }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents ask_go_ahead: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `ask_pin_change`: asks the person to move or forget one pin (`/api/v1/agent/pin-ask`); srv builds the card from its own record of
/// the pin, shows it in this agent's pane, and answers where the ask stands.
async fn ask_pin_change(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let (Some(change), Some(kind), Some(agent_id)) = (str_arg(args, "pin_change"), str_arg(args, "pin_kind"), str_arg(args, "pin_agent")) else {
        anyhow::bail!("Agents ask_pin_change needs pin_change (move or forget), pin_kind (lan or wan) and pin_agent (the name the pin is for), and a reason");
    };
    let url = format!("{}/api/v1/agent/pin-ask", cx.local_url.trim_end_matches('/'));
    let body = json!({
        "change": change,
        "kind": kind,
        "agent_id": agent_id,
        "channel": str_arg(args, "pin_channel"),
        "expect": str_arg(args, "pin_expect"),
        "reason": str_arg(args, "reason").unwrap_or_default(),
    });
    let resp = cx.client.post(&url).header(AUTH_KEY_HEADER, cx.auth_key).json(&body).send().await.map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents ask_pin_change: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `ask_service`: proposes a service for this install's Jekt registry (`/api/v1/agent/service-ask`); srv checks every part, shows the
/// person a card in this agent's pane, and answers where the proposal stands. Nothing is added until the person allows it.
async fn ask_service(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let list = |name: &str| args.get(name).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>());
    let (Some(name), Some(key), Some(kinds), Some(max_tier), Some(to)) = (str_arg(args, "service_name"), str_arg(args, "service_key"), list("service_kinds"), str_arg(args, "service_max_tier"), list("service_to")) else {
        anyhow::bail!("Agents ask_service needs service_name, service_key, service_kinds, service_max_tier and service_to, and a reason");
    };
    let url = format!("{}/api/v1/agent/service-ask", cx.local_url.trim_end_matches('/'));
    let body = json!({ "name": name, "key": key, "kinds": kinds, "max_tier": max_tier, "to": to, "reason": str_arg(args, "reason").unwrap_or_default() });
    let resp = cx.client.post(&url).header(AUTH_KEY_HEADER, cx.auth_key).json(&body).send().await.map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents ask_service: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `pins`: this machine's pins, read-only (`/api/v1/agent/pins`): the LAN keys and the WAN installs pinned to agent
/// names, with the key or install last refused for each (fingerprints and install labels only, never a key). It is the
/// list the person's pins screen draws, so an agent can read what `ask_pin_change` must be asked with: `pin_expect` is
/// the refused key's fingerprint or install for `move`, and the pinned `key_fp` or `instance` for `forget`.
async fn pins(cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!("AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. Is this agent pane opened via AgentMux?");
    }
    let result = cx.get_json("/api/v1/agent/pins", &[], "pins").await?;
    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

/// `migrate_ids`: the agent id update, one step at a time (`/api/v1/agent/migrate-ids`). `step` is `plan`
/// (the default; changes nothing), `stop`, `apply` or `rollback` (the latest finished run); srv acts as the agent this process's token
/// names and records every step but `plan` under it.
async fn migrate_ids(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let step = str_arg(args, "step").unwrap_or_else(|| "plan".to_string());
    let mut body = json!({ "step": step });
    if let Some(choices) = args.get("choices").filter(|v| v.is_array()) {
        body["choices"] = choices.clone();
    }
    let url = format!("{}/api/v1/agent/migrate-ids", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let answer: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents migrate_ids: {}", answer["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {answer}")));
    }
    Ok(serde_json::to_string_pretty(&answer)?)
}

/// `rename`: the agent in `agent` gets the displayed name in `name`, by srv as the agent this process's token
/// names, which records it under that agent (`/api/v1/agent/rename`).
async fn rename_agent(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let agent = str_arg(args, "agent").ok_or_else(|| anyhow::anyhow!("missing required parameter: agent"))?;
    let name = str_arg(args, "name").ok_or_else(|| anyhow::anyhow!("missing required parameter: name (the agent's new name)"))?;
    let url = format!("{}/api/v1/agent/rename", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({ "agent": agent, "name": name }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("{}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("Agents rename: srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `export`: one agent saved as a portable archive file under the caller's own working folder
/// (`POST /api/v1/agent/export`). srv writes the file; nothing of it passes through here.
async fn export_agent(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let mut body = serde_json::Map::new();
    for key in ["agent", "include", "scrub", "to", "hand_over"] {
        if let Some(v) = args.get(key).filter(|v| !v.is_null()) {
            body.insert(key.to_string(), v.clone());
        }
    }
    let url = format!("{}/api/v1/agent/export", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .timeout(SPAWN_WAIT)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&Value::Object(body))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("{}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("Agents export: srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `move`: one agent moved to another computer on the LAN (`POST /api/v1/agent/move`). srv does the whole move; the answer
/// says where it ended, and a move that stopped says how to continue it.
async fn move_action(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let Some(host) = args.get("host").and_then(Value::as_str).map(str::trim).filter(|h| !h.is_empty()) else {
        anyhow::bail!("Agents move needs host: the computer to move the agent to, by the name Agents list shows");
    };
    let mut body = serde_json::Map::new();
    body.insert("host".to_string(), json!(host));
    for key in ["agent", "dry_run", "resume", "runtime"] {
        if let Some(v) = args.get(key).filter(|v| !v.is_null()) {
            body.insert(key.to_string(), v.clone());
        }
    }
    let url = format!("{}/api/v1/agent/move", cx.local_url.trim_end_matches('/'));
    // The destination's person decides while this waits: longer than a short request.
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .timeout(std::time::Duration::from_secs(60 * 30))
        .json(&Value::Object(body))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("{}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("Agents move: srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `bring_back` and `move_status`: the hand-over state of an agent saved to move (`POST /api/v1/agent/<action>`).
async fn handover_action(cx: &ToolCtx<'_>, action: &str, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let mut body = serde_json::Map::new();
    for key in ["agent", "force"] {
        if let Some(v) = args.get(key).filter(|v| !v.is_null()) {
            body.insert(key.to_string(), v.clone());
        }
    }
    let url = format!("{}/api/v1/agent/{action}", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&Value::Object(body))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("{}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("Agents {action}: srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `retire`, `retire_keep`, `retire_now`, `retire_restore` and `retired`: retiring a lost agent (`POST /api/v1/agent/retire`). srv does it all.
async fn retire_action(cx: &ToolCtx<'_>, step: &str, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let mut body = serde_json::Map::new();
    body.insert("step".to_string(), json!(step));
    for key in ["agent", "reason"] {
        if let Some(v) = args.get(key).filter(|v| !v.is_null()) {
            body.insert(key.to_string(), v.clone());
        }
    }
    let url = format!("{}/api/v1/agent/retire", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&Value::Object(body))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("{}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("Agents {step}: srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `import`: an agent archive put in My Agents (`POST /api/v1/agent/import`). srv reads the file; it asks the user as
/// `create` does unless this is a `dry_run`.
async fn import_agent(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let file = str_arg(arguments, "file").ok_or_else(|| anyhow::anyhow!("Agents import needs file: the archive, a name or path ending .abf under your working folder"))?;
    let request = ImportAgentRequest {
        auth: sign_ui_automation_auth()?,
        file,
        mode: str_arg(arguments, "mode"),
        name: str_arg(arguments, "name"),
        runtime: str_arg(arguments, "runtime"),
        dry_run: arguments.get("dry_run").and_then(Value::as_bool).unwrap_or(false),
        user_instruction: str_arg(arguments, "user_instruction").unwrap_or_default(),
    };
    let url = format!("{}/api/v1/agent/import", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .timeout(SPAWN_WAIT)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&request)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents import: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// The fields `update` may change (`/api/v1/agent/update`); the name, provider, environment, accounts and
/// seat have their own actions.
const DEFINITION_FIELDS: &[&str] = &["description", "icon", "auto_start", "restart_on_crash", "idle_timeout_minutes", "route", "model", "effort", "spend_cap_usd", "reset_spend_today", "fresh", "handoff"];
/// What decides what an agent runs, where its traffic goes or which project files it reads: the operator's to set in
/// My Agents, as `env_set` refuses the same.
const OPERATOR_FIELDS: &[&str] = &["shell", "provider_flags", "working_directory", "model_vendor_base_url"];

/// Refuses what decides what an agent runs, where its traffic goes or which project files it reads: before a local
/// request is made, and before a remote one is sent (over `host` it would otherwise be dropped without notice).
fn refuse_operator_fields(args: &Value) -> Result<()> {
    if let Some(field) = OPERATOR_FIELDS.iter().find(|f| args.get(**f).is_some_and(|v| !v.is_null())) {
        anyhow::bail!("Agents update does not take {field}: shell, provider_flags, working_directory and model_vendor_base_url decide what an agent runs, where its traffic goes and which project files it reads, so the operator sets them in My Agents");
    }
    Ok(())
}

/// The body of an `update` request: the agent and each `update` field given.
fn definition_params(args: &Value) -> Value {
    let mut params = json!({ "agent": str_arg(args, "agent") });
    for field in DEFINITION_FIELDS {
        if let Some(v) = args.get(*field).filter(|v| !v.is_null()) {
            params[*field] = v.clone();
        }
    }
    params
}

/// `update`, `bundles`, `hide` and `unhide`: srv acts on the definition of the agent in `agent` (a picker
/// template in `template` for hide and unhide) as the agent this process's token names, and records it under
/// that agent (`/api/v1/agent/{update,bundles,hide,unhide}`).
async fn definition_action(cx: &ToolCtx<'_>, action: &str, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let need = |key: &str| str_arg(args, key).ok_or_else(|| anyhow::anyhow!("missing required parameter: {key}"));
    let body = match action {
        "update" => {
            refuse_operator_fields(args)?;
            need("agent")?;
            definition_params(args)
        }
        "bundles" => json!({ "agent": need("agent")?, "bundle_ids": args.get("bundle_ids").filter(|v| !v.is_null()) }),
        _ => json!({ "template": need("template")? }),
    };
    let url = format!("{}/api/v1/agent/{action}", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let answer: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("{}", answer["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("Agents {action}: srv answered {status}: {answer}")));
    }
    Ok(serde_json::to_string_pretty(&answer)?)
}

/// `start`, `stop`, `detach`, `delete` and `rotate_token`: srv acts on the agent in `agent` as the agent this process's token
/// names, and records it under that agent (`/api/v1/agent/{start,stop,detach,delete,rotate-token}`).
async fn lifecycle(cx: &ToolCtx<'_>, action: &str, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let agent = str_arg(args, "agent").ok_or_else(|| anyhow::anyhow!("missing required parameter: agent"))?;
    let url = format!("{}/api/v1/agent/{action}", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({ "agent": agent }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let tool = if action == "rotate-token" { "AgentRotateToken".to_string() } else { format!("Agent{}", capitalised(action)) };
        anyhow::bail!("{tool}: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `mute_quiet`: a leader tells the quiet watch that one of its agents will be quiet for `minutes` (`/api/v1/agent/mute-quiet`).
async fn mute_quiet(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let agent = str_arg(args, "agent").ok_or_else(|| anyhow::anyhow!("missing required parameter: agent"))?;
    let minutes = args.get("minutes").and_then(Value::as_u64).ok_or_else(|| anyhow::anyhow!("missing required parameter: minutes (1 to 240; 0 lifts a mute)"))?;
    let url = format!("{}/api/v1/agent/mute-quiet", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({ "agent": agent, "minutes": minutes, "reason": str_arg(args, "reason").unwrap_or_default() }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("AgentMuteQuiet: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `watch`: the recent transcript of an agent, then what it wrote since `after` (`/api/v1/agent/watch`).
/// With `wait_seconds` srv holds the call until a line arrives, so the client waits a little longer.
async fn watch(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let agent = str_arg(args, "agent").ok_or_else(|| anyhow::anyhow!("missing required parameter: agent"))?;
    let wait = args.get("wait_seconds").and_then(Value::as_u64).unwrap_or(0).min(25);
    let url = format!("{}/api/v1/agent/watch", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .timeout(std::time::Duration::from_secs(wait + 15))
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&json!({
            "agent": agent,
            "max_lines": args.get("max_lines").and_then(Value::as_u64),
            "after": args.get("after").and_then(Value::as_u64),
            "gen": str_arg(args, "gen"),
            "wait_seconds": wait,
        }))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("AgentWatch: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}

/// `env_get` and `env_set`: a definition's extra environment variables, read or
/// changed by srv as the agent this process's token names, which records the
/// change under that agent (`/api/v1/agent/env`).
async fn env(cx: &ToolCtx<'_>, action: &str, args: &Value) -> Result<String> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let request = env_request(action, args)?;
    let url = format!("{}/api/v1/agent/env", cx.local_url.trim_end_matches('/'));
    let resp = cx
        .client
        .post(&url)
        .header(AUTH_KEY_HEADER, cx.auth_key)
        .json(&request)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("request failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("Agents env_{action}: {}", body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("srv answered {status}: {body}")));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// `Agents message_stats`: what messages cost per agent per day, from srv's audit file (read-only).
async fn message_stats(cx: &ToolCtx<'_>, args: &Value) -> Result<String> {
    let ToolCtx { local_url, auth_key, .. } = *cx;
    if local_url.is_empty() || auth_key.is_empty() {
        anyhow::bail!("AGENTMUX_LOCAL_URL and AGENTMUX_AUTH_KEY must be set. Is this agent pane opened via AgentMux?");
    }
    let days = args.get("days").and_then(|d| d.as_u64()).map(|d| d.to_string());
    let query: Vec<(&str, &str)> = days.as_deref().map(|d| ("days", d)).into_iter().collect();
    let result = cx.get_json("/api/v1/message-stats", &query, Named::with_hyphen("message stats")).await?;
    Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_is_in_the_schema() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::AGENTS_TOOL).unwrap();
        let mut listed: Vec<&str> = schema["inputSchema"]["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        let mut want = super::super::family::action_names(ACTS);
        listed.sort();
        want.sort();
        assert_eq!(listed, want);
    }

    #[test]
    fn the_schema_offers_workers_for_spawn_and_agents_for_open() {
        let schema: Value = serde_json::from_str(crate::tool_schemas::AGENTS_TOOL).unwrap();
        let props = &schema["inputSchema"]["properties"];
        assert_eq!(props["workers"]["items"]["required"], json!(["brief"]));
        assert_eq!(props["agents"]["items"]["required"], json!(["agent"]));
        let d = schema["description"].as_str().unwrap();
        assert!(d.contains("To start several workers") && d.contains("To open several at once"), "the description names the batch forms");
    }

    /// A batch with a bad shape is refused before anything is sent to srv.
    #[tokio::test]
    async fn a_bad_batch_is_refused_before_srv_is_asked() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "http://127.0.0.1:1", auth_key: "k", block_id: "b", client: &client, loops: &loops, loop_counter: &counter };
        let e = spawn_many(&json!({ "workers": [{ "name": "a" }] }), &cx).await.unwrap_err().to_string();
        assert!(e.contains("workers[0] needs a brief"), "{e}");
        let e = spawn_many(&json!({ "workers": [{ "brief": "x" }], "brief": "y" }), &cx).await.unwrap_err().to_string();
        assert!(e.contains("either workers or brief"), "{e}");
        let e = open_many(&json!({ "agents": [{ "tab_id": "t" }] }), &cx).await.unwrap_err().to_string();
        assert!(e.contains("agents[0] needs an agent"), "{e}");
        let e = open_many(&json!({ "agents": [{ "agent": "a" }], "agent_id": "b" }), &cx).await.unwrap_err().to_string();
        assert!(e.contains("either agents or agent"), "{e}");
    }

    #[test]
    fn start_stop_and_detach_name_the_agent_and_run_their_own_handlers() {
        for (action, tool) in [("start", "AgentStart"), ("stop", "AgentStop"), ("detach", "AgentDetach"), ("delete", "AgentDelete"), ("rotate_token", "AgentRotateToken")] {
            let (act, args) = pick("Agents", ACTS, &json!({ "action": action, "agent": "korp" })).unwrap();
            assert_eq!((act.tool, args), (tool, json!({ "agent": "korp" })));
        }
        assert_eq!(capitalised("start"), "Start");
    }

    #[test]
    fn the_definition_actions_are_picked_with_their_arguments() {
        for (action, tool) in [("update", "AgentUpdate"), ("bundles", "AgentBundles"), ("hide", "AgentHide"), ("unhide", "AgentUnhide")] {
            let (act, _) = pick("Agents", ACTS, &json!({ "action": action, "agent": "pulse", "template": "t" })).unwrap();
            assert_eq!(act.tool, tool, "{action}");
        }
    }

    #[tokio::test]
    async fn update_refuses_what_decides_what_runs_before_anything_is_sent() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "http://127.0.0.1:1", auth_key: "k", block_id: "b", client: &client, loops: &loops, loop_counter: &counter };
        for field in ["shell", "provider_flags", "working_directory", "model_vendor_base_url"] {
            let e = call("Agents", &json!({ "action": "update", "agent": "pulse", field: "x" }), &cx).await.unwrap_err().to_string();
            assert!(e.contains(&format!("does not take {field}")), "{field}: {e}");
            // Over host too: it is refused here, not dropped on its way to the other machine.
            let e = call("Agents", &json!({ "action": "update", "agent": "pulse", "host": "narko", "model": "sonnet", field: "x" }), &cx).await.unwrap_err().to_string();
            assert!(e.contains(&format!("does not take {field}")), "host {field}: {e}");
        }
    }

    #[tokio::test]
    async fn the_definition_actions_need_their_target_before_anything_is_sent() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "http://127.0.0.1:1", auth_key: "k", block_id: "b", client: &client, loops: &loops, loop_counter: &counter };
        for (action, missing) in [("update", "agent"), ("bundles", "agent"), ("hide", "template"), ("unhide", "template")] {
            let e = call("Agents", &json!({ "action": action }), &cx).await.unwrap_err().to_string();
            assert!(e.contains(&format!("missing required parameter: {missing}")), "{action}: {e}");
        }
    }

    #[test]
    fn rename_names_the_agent_and_the_new_name_and_has_a_remote_form() {
        let (act, args) = pick("Agents", ACTS, &json!({ "action": "rename", "agent": "pulse", "name": "Pulp" })).unwrap();
        assert_eq!((act.tool, args), ("AgentRename", json!({ "agent": "pulse", "name": "Pulp" })));
    }

    #[tokio::test]
    async fn a_rename_needs_an_agent_and_a_name() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "http://127.0.0.1:1", auth_key: "k", block_id: "b", client: &client, loops: &loops, loop_counter: &counter };
        let e = call("Agents", &json!({ "action": "rename", "name": "Pulp" }), &cx).await.unwrap_err().to_string();
        assert!(e.contains("missing required parameter: agent"), "{e}");
        let e = call("Agents", &json!({ "action": "rename", "agent": "pulse" }), &cx).await.unwrap_err().to_string();
        assert!(e.contains("missing required parameter: name"), "{e}");
    }

    #[test]
    fn watch_passes_its_cursor_and_wait_to_its_handler() {
        let (act, args) = pick("Agents", ACTS, &json!({ "action": "watch", "agent": "korp", "after": 42, "wait_seconds": 10 })).unwrap();
        assert_eq!((act.tool, args), ("AgentWatch", json!({ "agent": "korp", "after": 42, "wait_seconds": 10 })));
    }

    #[tokio::test]
    async fn a_lifecycle_action_needs_an_agent_to_act_on() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "http://127.0.0.1:1", auth_key: "k", block_id: "b", client: &client, loops: &loops, loop_counter: &counter };
        let e = call("Agents", &json!({ "action": "stop" }), &cx).await.unwrap_err().to_string();
        assert!(e.contains("missing required parameter: agent"), "{e}");
    }

    #[tokio::test]
    async fn ready_needs_a_handoff_or_more_time_before_anything_is_sent() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "http://127.0.0.1:1", auth_key: "k", block_id: "b", client: &client, loops: &loops, loop_counter: &counter };
        let e = ready(&cx, &json!({ "why": "x" })).await.unwrap_err().to_string();
        assert!(e.contains("needs handoff"), "{e}");
        let (act, args) = pick("Agents", ACTS, &json!({ "action": "ready", "handoff": "In flight: PR 7", "more_time": false })).unwrap();
        assert_eq!((act.tool, str_arg(&args, "handoff").as_deref()), ("AgentReady", Some("In flight: PR 7")));
    }

    /// A `host` makes the call remote, so an action that has no remote form refuses it instead of
    /// quietly running here.
    #[tokio::test]
    async fn a_host_on_an_action_without_a_remote_form_is_refused_before_anything_is_sent() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "", auth_key: "", block_id: "", client: &client, loops: &loops, loop_counter: &counter };
        for action in ["spawn", "detach", "watch", "rotate_token"] {
            let e = call("Agents", &json!({ "action": action, "host": "narko" }), &cx).await.unwrap_err().to_string();
            assert!(e.contains("host applies to start, open, stop, set_seat, rename, update (model and effort), env_get and env_set"), "{action}: {e}");
        }
    }

    #[test]
    fn update_container_names_the_agent_and_needs_one() {
        let (act, args) = pick("Agents", ACTS, &json!({ "action": "update_container", "agent": "Korp" })).unwrap();
        assert_eq!(act.tool, "AgentUpdateContainer");
        assert_eq!(str_arg(&args, "agent").as_deref(), Some("Korp"));
        assert_eq!(str_arg(&json!({}), "agent"), None);
    }

    #[test]
    fn update_container_carries_a_container_image_when_one_is_given() {
        let (_, args) = pick("Agents", ACTS, &json!({ "action": "update_container", "agent": "Korp", "container_image": "ghcr.io/agentmuxai/agent-base:developer" })).unwrap();
        assert_eq!(str_arg(&args, "container_image").as_deref(), Some("ghcr.io/agentmuxai/agent-base:developer"));
        let (_, plain) = pick("Agents", ACTS, &json!({ "action": "update_container", "agent": "Korp" })).unwrap();
        assert_eq!(str_arg(&plain, "container_image"), None);
    }

    #[test]
    fn set_container_limits_names_the_agent_and_carries_the_limits_as_given() {
        let (act, args) = pick("Agents", ACTS, &json!({ "action": "set_container_limits", "agent": "Korp", "memory_mb": 8192, "cpus": "auto" })).unwrap();
        assert_eq!(act.tool, "AgentSetContainerLimits");
        assert_eq!(str_arg(&args, "agent").as_deref(), Some("Korp"));
        assert_eq!((args["memory_mb"].as_u64(), args["cpus"].as_str()), (Some(8192), Some("auto")));
    }

    #[test]
    fn open_takes_the_agent_as_its_handler_names_it() {
        let (act, args) = pick("Agents", ACTS, &json!({ "action": "open", "agent": "Korp", "focus": false })).unwrap();
        assert_eq!(act.tool, "OpenAgent");
        assert_eq!(args, json!({ "agent_id": "Korp", "focus": false }));
        let (_, args) = pick("Agents", ACTS, &json!({ "action": "transcript", "agent": "Korp" })).unwrap();
        assert_eq!(args, json!({ "agent": "Korp" }));
    }

    #[test]
    fn the_brief_tells_the_worker_who_it_reports_to() {
        let m = brief_message("loap-3", "Loap-4", "loap-4", "Implement SPEC_X.");
        assert!(
            m.starts_with(
                "You are Loap-4 (AGENTMUX_AGENT_ID loap-4), a worker of loap-3, started to do the task below. Report to \
                 loap-3 with the agentmux MCP server's Message tool (mcp__agentmux__Message in Claude Code; action \"send\", \
                 to \"loap-3\"), never a built-in SendMessage, when you finish, get stuck, or need a decision."
            ),
            "{m}"
        );
        assert!(m.ends_with("\n\nImplement SPEC_X."), "{m}");
        assert!(!m.contains("  "), "{m}");
    }

    /// agentmux#5209: a worker signed its PR as its leader.
    #[test]
    fn the_brief_names_the_workers_own_signature_and_forbids_its_leaders() {
        let m = brief_message("camper", "QTimer", "qtimer", "Add the side buttons.");
        assert!(m.contains("Sign what you publish as yourself, QTimer, never as camper"), "{m}");
        assert!(m.contains("a PR title starts \"QTimer@<host>: \""), "{m}");
        assert!(m.contains("\"Agent: QTimer@<host>\""), "{m}");
        assert!(m.contains("the agent_id tag in its body is qtimer"), "{m}");
        // The leader is named as who to report to and who not to sign as, never as the worker's name.
        assert!(!m.contains("camper@"), "{m}");
        assert!(m.contains("Where a file you read shows another agent's name as an example, use yours."), "{m}");
    }

    /// A name that is not a valid id is signed in route form, as a title carries it.
    #[test]
    fn the_brief_signs_a_workers_name_in_route_form() {
        let m = brief_message("loap", "Loap #4", "loap-4", "b");
        assert!(m.contains("a PR title starts \"Loap-4@<host>: \""), "{m}");
        assert!(m.contains("You are Loap #4 (AGENTMUX_AGENT_ID loap-4)"), "{m}");
    }

    #[test]
    fn container_caches_names_the_agent_and_clears_only_when_asked() {
        let (act, args) = pick("Agents", ACTS, &json!({ "action": "container_caches", "agent": "Korp", "clear": true })).unwrap();
        assert_eq!(act.tool, "AgentContainerCaches");
        assert_eq!(args, json!({ "agent": "Korp", "clear": true }));
    }

    #[test]
    fn routes_has_its_handler_and_spawn_create_and_workers_carry_the_harness_and_route() {
        let (act, _) = pick("Agents", ACTS, &json!({ "action": "routes" })).unwrap();
        assert_eq!(act.tool, "AgentRoutes");
        let ask = route_ask(&json!({ "harness": "claude", "route": "openrouter", "model": "m" }));
        assert_eq!((ask.harness.as_deref(), ask.route.as_deref()), (Some("claude"), Some("openrouter")));
        let none = route_ask(&json!({}));
        assert!(none.harness.is_none() && none.route.is_none());
        let wire = serde_json::to_value(&ask).unwrap();
        assert_eq!(wire, json!({ "harness": "claude", "route": "openrouter" }), "flattened into the request as two fields");
    }

    #[test]
    fn spawn_runs_its_own_handler_with_its_arguments() {
        let (act, args) = pick("Agents", ACTS, &json!({ "action": "spawn", "name": "Loap-4", "model": "sonnet", "brief": "b" })).unwrap();
        assert_eq!(act.tool, "SpawnAgent");
        assert_eq!(args, json!({ "name": "Loap-4", "model": "sonnet", "brief": "b" }));
    }

    /// The search reaches only the caller's own history: an agent is refused
    /// before anything is sent.
    #[tokio::test]
    async fn search_history_takes_no_agent() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "", auth_key: "", block_id: "", client: &client, loops: &loops, loop_counter: &counter };
        let e = call("Agents", &json!({ "action": "search_history", "query": "x", "agent": "Korp" }), &cx)
            .await
            .unwrap_err()
            .to_string();
        assert!(e.starts_with("Agents search_history searches only your own history"), "{e}");
    }

    #[test]
    fn env_actions_run_their_handlers() {
        for (action, tool) in [("env_get", "AgentEnvGet"), ("env_set", "AgentEnvSet")] {
            let (act, args) = pick("Agents", ACTS, &json!({ "action": action, "agent": "korp" })).unwrap();
            assert_eq!((act.tool, args), (tool, json!({ "agent": "korp" })));
        }
    }

    #[test]
    fn an_env_get_names_the_agent_or_leaves_it_to_srv() {
        assert_eq!(
            env_request("get", &json!({ "agent": " korp " })).unwrap(),
            json!({ "action": "get", "agent": "korp", "lines": null, "set": null, "unset": null })
        );
        assert_eq!(env_request("get", &json!({})).unwrap()["agent"], Value::Null);
    }

    #[test]
    fn an_env_set_sends_the_text_as_written_or_the_edits() {
        let text = "# note

EDITOR=vim  
";
        let sent = env_request("set", &json!({ "lines": text })).unwrap();
        assert_eq!(sent["lines"], text);
        assert_eq!((sent["set"].clone(), sent["unset"].clone()), (Value::Null, Value::Null));
        let sent = env_request("set", &json!({ "agent": "korp", "set": { "A": "1", "B": 2, "C": true }, "unset": ["D"] })).unwrap();
        assert_eq!(sent["set"], json!({ "A": "1", "B": "2", "C": "true" }));
        assert_eq!((sent["unset"].clone(), sent["lines"].clone(), sent["agent"].clone()), (json!(["D"]), Value::Null, json!("korp")));
        // Clearing the environment is an empty text, not a missing one.
        assert_eq!(env_request("set", &json!({ "lines": "" })).unwrap()["lines"], "");
    }

    #[test]
    fn an_env_set_value_that_is_not_text_is_refused_before_anything_is_sent() {
        let e = env_request("set", &json!({ "set": { "A": ["x"] } })).unwrap_err().to_string();
        assert_eq!(e, "Agents env_set: the value of A must be text");
        let e = env_request("set", &json!({ "set": "A=1" })).unwrap_err().to_string();
        assert_eq!(e, "Agents env_set: set is an object of NAME: value");
    }

    /// Without an agent's own environment nothing is sent: the change would have no one to be attributed to.
    #[tokio::test]
    async fn env_set_needs_an_agent_pane() {
        let client = reqwest::Client::new();
        let loops = LoopRegistry::default();
        let counter = std::sync::atomic::AtomicU64::new(0);
        let cx = ToolCtx { local_url: "", auth_key: "", block_id: "", client: &client, loops: &loops, loop_counter: &counter };
        assert!(call("Agents", &json!({ "action": "env_set", "set": { "A": "1" } }), &cx).await.is_err());
    }
}
