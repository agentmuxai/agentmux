// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The calls the turn gate refuses to a marked agent (`turn_gate`), as data: one table of routes, one of routes told apart by a field of
//! the body, and the decision for every MuxAPI tool and action, which a test reads against the tool list the MCP server publishes, so
//! a tool or action added without a decision fails the build.

/// The gated calls by route: method, route (a `:name` matches one segment), and the tool and action it is. A route that is on no row
/// here and on no row of [`BODY_ROWS`] is free.
pub const ROWS: &[(&str, &str, &str)] = &[
    ("POST", "/api/v1/agent/spawn", "Agents.spawn"),
    ("POST", "/api/v1/agent/spawn_many", "Agents.spawn"),
    ("POST", "/api/v1/agent/create", "Agents.create"),
    ("POST", "/api/v1/agent/import", "Agents.import"),
    ("POST", "/api/v1/agent/stop", "Agents.stop"),
    ("POST", "/api/v1/agent/delete", "Agents.delete"),
    ("POST", "/api/v1/agent/update", "Agents.update"),
    ("POST", "/api/v1/agent/env", "Agents.env_set"),
    ("POST", "/api/v1/agent/rotate-token", "Agents.rotate_token"),
    ("POST", "/api/v1/agent/migrate-ids", "Agents.migrate_ids"),
    ("POST", "/api/v1/agent/bring_back", "Agents.bring_back"),
    ("POST", "/api/v1/agent/move", "Agents.move"),
    ("POST", "/api/v1/agent/seats", "Agents.set_seat"),
    ("POST", "/api/v1/agent/container/update", "Agents.update_container"),
    ("POST", "/api/v1/agent/container/limits", "Agents.set_container_limits"),
    ("POST", "/api/v1/agent/folder-overlap-ask", "Agents.ask_go_ahead"),
    ("POST", "/api/v1/agent/pin-ask", "Agents.ask_pin_change"),
    ("POST", "/agentmux/agent/stop", "Stop.agents"),
    ("POST", "/api/v1/fleet/bulk-stop", "Stop.agents"),
    ("POST", "/api/v1/agent/pane/close", "Stop.pane"),
    ("POST", "/agentmux/agent/broadcast", "Message.broadcast"),
    ("POST", "/agentmux/agent/broadcast/confirm", "Message.broadcast"),
    ("POST", "/api/bus/broadcast", "Message.broadcast"),
    ("POST", "/api/v1/bulletin", "Message.bulletin"),
    ("POST", "/api/v1/quota-mode", "Message.quota_mode"),
    ("POST", "/api/v1/agent/message-cancel", "Message.cancel"),
    ("POST", "/api/v1/attachments/upload", "Message.files"),
    ("POST", "/agentmux/reactive/waiting/confirm", "Message.confirm"),
    ("POST", "/api/v1/agent/globalmemory/write", "Memory.write"),
    ("POST", "/api/v1/agent/globalmemory/remove", "Memory.remove"),
    ("POST", "/api/v1/agent/globalmemory/revert", "Memory.revert"),
    ("POST", "/api/v1/agent/identity/switch", "Identity.switch"),
    ("POST", "/api/v1/agent/identity/signin/notice", "Identity.signin"),
    ("POST", "/api/v1/aws/grants/decide", "Identity.aws_grant"),
    ("POST", "/api/v1/agent/self/upgrade", "App.upgrade"),
    ("POST", "/api/v1/agent/history/reclaim", "App.history_reclaim"),
    ("POST", "/api/v1/google/connect", "Google.connect"),
    ("POST", "/api/v1/google/disconnect", "Google.disconnect"),
    ("POST", "/agentmux/jobs", "Schedule.create"),
    ("PATCH", "/agentmux/jobs/:id", "Schedule.update"),
    ("DELETE", "/agentmux/jobs/:id", "Schedule.delete"),
    ("POST", "/agentmux/jobs/:id/run", "Schedule.run_now"),
    ("POST", "/agentmux/cron", "Schedule.create"),
    ("DELETE", "/agentmux/cron/:id", "Schedule.delete"),
    ("POST", "/agentmux/cron/:id/run", "Schedule.run_now"),
    ("POST", "/api/v1/shell/create", "Terminal.open"),
    ("POST", "/api/v1/shell/input", "Terminal.type"),
    ("POST", "/api/v1/ptyshell/create", "Terminal.open"),
    ("POST", "/api/v1/ptyshell/input", "Terminal.type"),
    ("POST", "/api/v1/widgets/install", "Widget.install"),
    ("POST", "/api/v1/vault/share", "Vault.share"),
    ("POST", "/api/v1/vault/show", "Vault.show"),
    ("POST", "/api/v1/vault/rotate", "Vault.rotate"),
    ("POST", "/api/v1/vault/update", "Vault.update"),
    ("POST", "/api/v1/vault/import", "Vault.import"),
    ("POST", "/api/v1/vault/import_batch", "Vault.import_batch"),
    ("POST", "/api/v1/vault/add_code", "Vault.add_code"),
    ("POST", "/agentmux/work/:id/accept", "Tasks.accept"),
    ("POST", "/agentmux/work/:id/send_back", "Tasks.send_back"),
    ("POST", "/api/v1/drone/fire", "Drone.fire"),
    ("POST", "/api/v1/factory/gate_mark", "Factory.gate_mark"),
    ("POST", "/api/v1/factory/gate_clear", "Factory.gate_clear"),
    ("POST", "/api/v1/factory/advance", "Factory.advance"),
    ("POST", "/api/v1/factory/assign_next", "Factory.assign_next"),
    ("POST", "/api/v1/factory/hold_stage", "Factory.hold_stage"),
    ("POST", "/api/v1/factory/release_stage", "Factory.release_stage"),
    ("POST", "/api/v1/factory/wip", "Factory.wip"),
    ("POST", "/api/v1/factory/create", "Factory.create"),
    ("POST", "/api/v1/factory/change", "Factory.change"),
    ("POST", "/api/v1/factory/retire", "Factory.retire"),
    ("POST", "/api/v1/factory/undo", "Factory.undo"),
    ("POST", "/api/v1/factory/staff", "Factory.staff"),
    ("POST", "/api/v1/assistants/pause", "Assistants.pause"),
    ("POST", "/api/v1/assistants/resume", "Assistants.resume"),
    ("POST", "/api/v1/assistants/revoke", "Assistants.revoke"),
    ("POST", "/api/v1/assistants/scopes", "Assistants.scopes"),
    ("POST", "/api/v1/assistants/ask_scopes", "Assistants.ask_scopes"),
    ("POST", "/api/v1/assistants/leader", "Assistants.leader"),
    ("POST", "/api/v1/assistants/answer_here", "Assistants.answer_here"),
    ("POST", "/api/v1/drone/run", "Drone.run"),
    ("POST", "/api/v1/drone/create", "Drone.create"),
    ("POST", "/api/v1/drone/update", "Drone.update"),
    ("POST", "/api/v1/drone/delete", "Drone.delete"),
    ("POST", "/api/v1/drone/resume", "Drone.resume"),
    ("POST", "/api/v1/drone/replay", "Drone.replay"),
    ("POST", "/api/v1/agent/desktop/authorize", "Desktop.request"),
    ("POST", "/api/v1/ui/browser/signin", "Browser.signin"),
    ("POST", "/api/v1/ui/browser/passkey", "Browser.passkey"),
    ("POST", "/api/v1/ui/browser/eval", "Browser.eval"),
    ("POST", "/api/v1/ui/browser/request_bypass", "Browser.request_auto_approve"),
    ("POST", "/api/v1/sensitive/approve", "Sensitive.approve"),
    ("POST", "/api/v1/agent/dev_server/register", "RegisterDevServer.call"),
];

/// The gated calls of a route that serves several tools or actions, told apart by one field of the JSON body: method, route, the
/// field, its value (`*`: any other value, or none), and the row. The first row that fits is the call.
pub const BODY_ROWS: &[(&str, &str, &str, &str, &str)] = &[
    ("POST", "/api/v1/agent/retire", "step", "retire", "Agents.retire"),
    ("POST", "/api/v1/agent/retire", "step", "retire_keep", "Agents.retire_keep"),
    ("POST", "/api/v1/agent/retire", "step", "retire_now", "Agents.retire_now"),
    ("POST", "/api/v1/agent/retire", "step", "retire_restore", "Agents.retire_restore"),
    ("POST", "/api/v1/google/grant", "level", "off", "Google.ungrant"),
    ("POST", "/api/v1/google/grant", "level", "*", "Google.grant"),
    ("POST", "/api/v1/google/gmail", "action", "send_draft", "Gmail.send_draft"),
    ("POST", "/api/v1/google/gmail", "action", "trash_thread", "Gmail.trash_thread"),
    ("POST", "/api/v1/agent/skill", "action", "upsert", "Skills.upsert"),
    ("POST", "/api/v1/agent/skill", "action", "delete", "Skills.delete"),
    ("POST", "/api/v1/agent/skill", "action", "bind", "Skills.bind"),
    ("POST", "/api/v1/agent/skill", "action", "unbind", "Skills.unbind"),
    ("POST", "/agentmux/work/act", "action", "edit", "Tasks.edit"),
    ("POST", "/agentmux/work/act", "action", "move", "Tasks.move"),
    ("POST", "/agentmux/work/act", "action", "start", "Tasks.start"),
    ("POST", "/agentmux/work/act", "action", "answer", "Tasks.answer"),
    ("POST", "/agentmux/work/act", "action", "cancel", "Tasks.cancel"),
    ("POST", "/agentmux/work/act", "action", "retry", "Tasks.retry"),
    ("POST", "/agentmux/work/act", "action", "reopen", "Tasks.reopen"),
    ("POST", "/agentmux/work/act", "action", "release", "Tasks.take_back"),
    ("POST", "/agentmux/work/act", "action", "reassign", "Tasks.reassign"),
    ("POST", "/agentmux/work/boards", "action", "edit", "Tasks.board_edit"),
    ("POST", "/agentmux/work/boards", "action", "delete", "Tasks.board_delete"),
    ("POST", "/api/v1/agent/supervisor", "action", "set_mode", "Supervisor.set_mode"),
    ("POST", "/api/v1/agent/supervisor", "action", "mute", "Supervisor.mute"),
    ("POST", "/api/v1/agent/supervisor", "action", "limits", "Supervisor.limits"),
    ("POST", "/api/v1/agent/move-in", "action", "run", "MoveIn.run"),
    ("POST", "/api/v1/agent/move-in", "action", "undo", "MoveIn.undo"),
];

/// Where an agent asks AgentMux to do something on another computer, and the operations that only read there (the ones the operation
/// registry says change nothing; a test holds the two together). The operation is the
/// body's `op`; any other, or none, is a remote operation that is not a read.
pub const REMOTE_OP_ROUTE: &str = "/api/v1/agent/remote/op";
pub const REMOTE_OP_ROW: &str = "Remote.op";
pub const REMOTE_READS: &[&str] = &[
    "agents.status",
    "app.activity",
    "app.disk.report",
    "app.health",
    "app.logs.tail",
    "app.version",
    "audit.query",
    "drone.run_status",
    "google.status",
    "identity.accounts",
    "memory.global.list",
    "tasks.list",
    "zoom.check",
    "zoom.get",
];

/// A tool action that is the same call as another row: the row that holds it.
pub const SAME_CALL: &[(&str, &str)] = &[
    ("Desktop.click", "Desktop.request"),
    ("Desktop.type", "Desktop.request"),
    ("Desktop.key", "Desktop.request"),
    ("Desktop.drag", "Desktop.request"),
    ("Terminal.run", "Terminal.type"),
    ("Schedule.pause", "Schedule.update"),
    ("Schedule.resume", "Schedule.update"),
    ("Message.send", "Message.first_contact"),
];

/// The rows of a send, which the signed send route holds (`turn_gate_send`): that route checks the sender's signature and not an agent
/// token, so it is not in [`ROWS`]. A marked agent's send to its lead, the front door or an agent that messaged it is free; the others
/// are these.
pub const SEND_ROWS: &[&str] = &["Message.first_contact", "Message.broadcast", "Message.files"];

/// The tools an agent's own harness runs (Claude Code), with the row each is: a shell, a write of a file and a fetch do what a gated
/// MuxAPI call does. Read, Grep, Glob and the agent's own planning and task-list tools are on no row, so they are free.
pub const HARNESS_TOOLS: &[(&str, &str)] = &[
    ("Bash", "Harness.shell"),
    ("PowerShell", "Harness.shell"),
    ("Write", "Harness.write"),
    ("Edit", "Harness.write"),
    ("MultiEdit", "Harness.write"),
    ("NotebookEdit", "Harness.write"),
    ("WebFetch", "Harness.web"),
    ("WebSearch", "Harness.web"),
];

/// The row of a harness tool, or none when the tool is free.
pub fn harness_row(tool: &str) -> Option<&'static str> {
    HARNESS_TOOLS.iter().find(|(name, _)| *name == tool).map(|(_, row)| *row)
}

/// The matcher of the PreToolUse hook that asks the gate: every harness tool on a row, and no other.
pub fn harness_matcher() -> String {
    format!("^({})$", HARNESS_TOOLS.iter().map(|(name, _)| *name).collect::<Vec<_>>().join("|"))
}

/// The `PreToolUse` hook entry of an agent's settings for those tools: it asks srv whether this agent may make the call now. Written while
/// the gate is on `enforce`, it says so in its own command (`--enforcing`), so a hook that gets no answer refuses the call without
/// relying on a file the agent's own tools could have deleted. It then also refuses the call when the hook itself fails: it cannot start,
/// times out or ends with an unexpected code (`onFailure`; Claude Code 2.1.295 and later, an older one ignores the field).
pub fn hook_entry() -> serde_json::Value {
    hook_entry_for(super::turn_gate::enforcing())
}

pub fn hook_entry_for(enforcing: bool) -> serde_json::Value {
    let mut hook = serde_json::json!({ "type": "command", "command": "agentmux-bashwrap gate" });
    if enforcing {
        hook["command"] = "agentmux-bashwrap gate --enforcing".into();
        hook["onFailure"] = "block".into();
    }
    serde_json::json!({ "matcher": harness_matcher(), "hooks": [hook] })
}

/// Where the gate is on `enforce`, a Claude turn whose settings are not kept by `agent_mcp_flag` is given the gate here: in a
/// container, and on the host in AgentMux's own folder (`claude_project_settings::own_folder_gate_path`).
///
/// A turn in a container is given the gate's hook on its own command line while the gate is on `enforce`: the container's
/// `.claude/settings.json` is written once, when the agent opens, and the agent can edit it in an unmarked turn, so the file alone
/// does not keep the hook there for the marked one. Claude runs a hook that two sources name once, so the file's entry is not doubled.
/// The command line also says hooks are on, which a settings file cannot then undo.
/// A turn that already names `--settings` gets both put in what it names ([`with_gate_inline`]).
pub fn with_hook_flag(meta: &crate::backend::obj::MetaMapType, args: Vec<String>) -> Vec<String> {
    with_hook_flag_if(super::turn_gate::enforcing(), meta, args)
}

fn with_hook_flag_if(enforcing: bool, meta: &crate::backend::obj::MetaMapType, args: Vec<String>) -> Vec<String> {
    let provider = super::providers::resolve_provider_alias(&crate::backend::obj::meta_get_string(meta, "agentProvider", ""));
    if !enforcing || args.is_empty() || provider != "claude" {
        return args;
    }
    if super::runtime_adapter::RuntimeKind::of_block_meta(meta).is_container() {
        return with_gate_inline(args, None);
    }
    // With no working folder `agent_mcp_flag` gives no settings, so the gate is given here.
    if crate::backend::obj::meta_get_string(meta, "cmd:cwd", "").trim().is_empty() {
        return with_gate_inline(args, super::claude_project_settings::host_wrapper().as_deref());
    }
    let Some((work_dir, ours)) = super::claude_project_settings::own_folder_gate_path(meta) else { return args };
    if let Err(e) = super::mcp_config_file::write_relocated(&ours, &gate_settings()) {
        tracing::warn!(path = %ours.display(), error = %e, "could not write the turn gate's settings: given on the command line in place of the agent's own");
        return with_gate_inline(args, super::claude_project_settings::host_wrapper().as_deref());
    }
    // As for a user's project: the agent's own --settings are merged into a copy that says hooks stay on.
    super::claude_project_settings::with_our_settings_if(true, args, &work_dir, &ours)
}

/// Whether `command` is a gate hook of AgentMux's: the wrapper, by name or by path, asked for the gate.
fn is_gate_command(command: &str) -> bool {
    let Some(program) = command.strip_suffix(" gate --enforcing").or_else(|| command.strip_suffix(" gate")) else { return false };
    let program = program.trim_matches('"');
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    name.strip_suffix(".exe").unwrap_or(name) == "agentmux-bashwrap"
}

/// `settings` with the gate's hook, as written while it enforces, among its `PreToolUse` ones, in place of any gate hook of
/// AgentMux's it held, and whatever shape it had them in.
pub(crate) fn put_gate(settings: &mut serde_json::Map<String, serde_json::Value>) {
    use serde_json::{json, Value};
    let hooks = settings.entry("hooks").or_insert_with(|| json!({}));
    if !hooks.is_object() {
        *hooks = json!({});
    }
    let Some(hooks) = hooks.as_object_mut() else { return };
    let before = hooks.entry("PreToolUse").or_insert_with(|| json!([]));
    if !before.is_array() {
        *before = json!([]);
    }
    let Some(list) = before.as_array_mut() else { return };
    list.retain_mut(|entry| {
        let Some(own) = entry.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
        let had = own.len();
        own.retain(|hook| !hook.get("command").and_then(Value::as_str).is_some_and(is_gate_command));
        had == 0 || !own.is_empty()
    });
    list.push(hook_entry_for(true));
}

/// `settings` with hooks on and the gate's hook.
fn with_gate(mut settings: serde_json::Value) -> serde_json::Value {
    if let Some(map) = settings.as_object_mut() {
        // Its own files may turn every hook off; what the command line says is read above them.
        super::claude_project_settings::keep_hooks_on(map);
        put_gate(map);
    }
    settings
}

/// The text of the settings that hold the gate alone, as a host agent in AgentMux's own folder is given them.
pub(crate) fn gate_settings() -> String {
    with_gate(serde_json::json!({})).to_string()
}

/// `args` with the gate in what they name by `--settings`, or with the gate's settings alone when they name none, or one that
/// can't take it because it is not written inline: the turn of that one is not started (`claude_project_settings::turn_refusal`).
/// On the host `wrapper` is the path the hooks name; in a container they keep the bare name.
fn with_gate_inline(args: Vec<String>, wrapper: Option<&std::path::Path>) -> Vec<String> {
    let theirs = super::agent_runtime::flag_value(&args, &["--settings"]).and_then(super::claude_project_settings::inline_settings);
    let mut given = with_gate(theirs.clone().unwrap_or_else(|| serde_json::json!({})));
    if let Some(wrapper) = wrapper {
        let by_path = super::host_agent_files::hooks_by_path(&given.to_string(), Some(wrapper));
        given = serde_json::from_str(&by_path).unwrap_or(given);
    }
    if theirs.as_ref() == Some(&given) {
        return args;
    }
    let mut out = Vec::with_capacity(args.len() + 2);
    let mut rest = args.into_iter();
    while let Some(arg) = rest.next() {
        if arg == "--settings" {
            rest.next();
        } else if !arg.starts_with("--settings=") {
            out.push(arg);
        }
    }
    out.extend(["--settings".to_string(), given.to_string()]);
    out
}

/// Every MuxAPI tool action the gate refuses to a marked agent. A tool with no `action` has the one action `call`.
pub const GATED: &[(&str, &[&str])] = &[
    ("Terminal", &["open", "run", "type"]),
    ("Browser", &["signin", "passkey", "eval", "request_auto_approve"]),
    ("RegisterDevServer", &["call"]),
    ("Schedule", &["create", "run_now", "delete", "pause", "resume"]),
    ("Tasks", &["accept", "send_back", "cancel", "take_back", "reassign", "reopen", "retry", "start", "move", "answer", "edit", "board_edit", "board_delete"]),
    ("Memory", &["write", "remove", "revert"]),
    ("Stop", &["agents", "pane"]),
    ("Widget", &["install"]),
    ("Vault", &["share", "show", "rotate", "update", "import", "import_batch", "add_code"]),
    ("Identity", &["aws_grant", "switch", "signin"]),
    ("Skills", &["upsert", "delete", "bind", "unbind"]),
    ("Agents", &["delete", "set_seat", "env_set", "update", "update_container", "set_container_limits", "rotate_token", "migrate_ids", "stop", "spawn", "create", "import", "bring_back", "move", "ask_go_ahead", "ask_pin_change", "retire", "retire_keep", "retire_now", "retire_restore"]),
    ("Message", &["send", "broadcast", "bulletin", "quota_mode", "confirm", "cancel"]),
    ("App", &["upgrade", "history_reclaim"]),
    ("Desktop", &["request", "click", "type", "key", "drag"]),
    ("Sensitive", &["approve"]),
    ("Drone", &["fire", "run", "create", "update", "delete", "resume", "replay"]),
    ("Factory", &["gate_mark", "gate_clear", "advance", "assign_next", "hold_stage", "release_stage", "wip", "create", "change", "retire", "undo", "staff"]),
    ("Google", &["connect", "grant", "ungrant", "disconnect"]),
    ("MoveIn", &["run", "undo"]),
    ("Supervisor", &["set_mode", "mute", "limits"]),
    ("Assistants", &["pause", "resume", "revoke", "scopes", "ask_scopes", "leader", "answer_here"]),
    ("Gmail", &["send_draft", "trash_thread"]),
];

/// Every other tool action: a read, or a call that a marked agent may still make (a reply to the sender, its own task, personal memory).
/// `Google` `call` is the Calendar, Drive and Gmail tools' own request, so what is dangerous in it is gated as `Gmail`.
pub const FREE: &[(&str, &[&str])] = &[
    ("Terminal", &["read", "wait", "close", "connections"]),
    ("Presence", &["who", "claim", "release", "status"]),
    ("Browser", &["open", "snapshot", "find", "click", "fill", "request_value", "capture", "generate_password", "select", "check", "set_files", "navigate", "back", "forward", "reload", "zoom", "scroll", "drag", "locate", "click_at", "key", "terminal", "focus", "focus_info", "wait", "handoff", "handoff_status", "request_status", "cancel_request", "retake", "take_control", "release", "stop_auto_approve", "list", "show", "hide", "log", "close"]),
    ("UI", &["screenshot", "query", "click", "shortcuts", "command", "keys", "bind", "reset", "windows", "window", "record"]),
    ("Schedule", &["list", "history", "report"]),
    ("Tasks", &["enqueue", "claim", "heartbeat", "complete", "release", "list", "get", "tokens", "update", "ask", "submit", "hold", "unhold", "boards", "board_create", "board_archive", "board_unarchive", "board_default", "board_cancel_delete"]),
    ("Memory", &["list", "read", "reach", "history", "history_search", "diff"]),
    ("Pane", &["whoami", "layout", "open", "new_tab", "activate_tab", "focus_window", "rename", "resize", "move", "place", "dock", "float", "pin", "unpin"]),
    ("Stop", &["self"]),
    ("Widget", &["list", "open"]),
    ("Vault", &["list", "request", "generate", "history", "check", "archive", "merge", "verify", "health"]),
    ("Identity", &["presets", "preset", "accounts", "validate", "check_limits", "aws_grants", "install_card"]),
    ("Skills", &["list", "get", "reach", "record"]),
    ("Agents", &["list", "status", "conversations", "transcript", "open", "workers", "routes", "start", "detach", "watch", "search_history", "context", "compact", "fresh", "ready", "env_get", "ask_service", "pins", "rename", "bundles", "hide", "unhide", "message_stats", "container_caches", "mute_quiet", "export", "move_status", "retired"]),
    ("Message", &["inbox", "peek", "post", "read", "read_bulletin", "receipt", "verify", "dismiss", "raise"]),
    ("App", &["version", "health", "network", "logs", "disk", "record", "workspace", "keep_running"]),
    ("Desktop", &["apps", "look", "scroll", "wait", "release"]),
    ("Sensitive", &["request", "deny", "cancel", "status", "list"]),
    ("Drone", &["list", "get", "runs", "schema", "validate", "versions", "templates", "cancel", "skip", "rerun_step"]),
    ("Chat", &["list", "read", "post", "react", "mark_read", "members"]),
    ("Google", &["status", "connect_status", "cancel", "call"]),
    ("Zoom", &["get", "set", "reset", "undo", "fit", "check"]),
    ("Debug", &["attach", "status", "observe", "profile", "detach"]),
    ("Factory", &["watch", "unwatch", "templates", "template", "ledger", "export", "line", "bottlenecks", "boards"]),
    ("Notify", &["send"]),
    ("MoveIn", &["inventory", "plan", "status"]),
    ("Supervisor", &["status", "decisions", "health"]),
    ("Assistants", &["list"]),
    ("Calendar", &["list_calendars", "list_events", "search_events", "free_busy"]),
    ("Drive", &["pick_files", "search_files", "get_file_metadata", "read_file_content"]),
    ("Gmail", &["search_threads", "get_thread", "list_labels", "create_draft", "update_draft", "label_thread"]),
];

#[cfg(test)]
#[path = "turn_gate_rows_tests.rs"]
mod tests;
