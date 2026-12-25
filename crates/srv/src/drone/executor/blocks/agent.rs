// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent block — one-shot Claude Code spawn driven by an `AgentRef`
//! and a per-call task template.
//!
//! Phase 1.5 PR 2: replaces the original stub
//! (`{ response: "[stub]" }`) with a real invocation of
//! `agents::runner::run_agent`. The runner spawns
//! `claude --print --output-format=stream-json`, drains its stdout
//! through `ClaudeTranslator`, and produces a structured
//! `AgentRunResult` that this function flattens into the
//! snake_case drone-block output shape.
//!
//! Block config (`node.data`):
//!   * `task`         — required. Mustache-style template resolved
//!                      against `scope.outputs + scope.vars` before
//!                      spawning.
//!   * `agent_ref`    — optional. `{ workingDirectory }`: the folder the
//!                      step runs in. The other `AgentRef` keys (identityId,
//!                      memoryId, instanceName) are not used, so a step that
//!                      sets one is refused (`check`).
//!   * `max_turns`    — optional. Hard cap on claude turns.
//!   * `output_schema` — optional. The few short fields the reply must carry
//!                      (agent_output.rs): the reply format is added to the
//!                      prompt, and the reply is checked against it. The
//!                      validated fields are the block's `output`, read as
//!                      `{{<this_block_id>.output.<field>}}`; a reply that does
//!                      not fit fails the block.
//!
//! Output (snake_case to match other drone blocks — see spec
//! §4.5):
//!
//!   ```json
//!   {
//!     "response": "<text>",
//!     "tokens": { "input": .., "output": .., "cache_creation": .., "cache_read": .. },
//!     "cost_usd": 0.001,               // null when the CLI did not say
//!     "status": "done",
//!     "output": { "<field>": .. }   // only with `output_schema`
//!   }
//!   ```
//!
//! Downstream blocks read `{{<this_block_id>.response}}` for the
//! agent's reply and `{{<this_block_id>.cost_usd}}` for accounting.

use serde_json::{json, Value};

use crate::agents::runner::{run_agent, AgentError};
use crate::agents::tool_limit::ToolLimit;
use crate::agents::types::{AgentEvent, AgentRef, AgentRunResult, AgentTask};
use crate::drone::data_flow::ExecutionScope;
use crate::drone::executor::blocks::agent_output::Schema;
use crate::drone::types::FlowNode;

/// What `agent_ref` can name that a step does not use: the run reads the folder alone, so with one of these set it would
/// start a plain Claude that is not what the step names.
const UNUSED: [(&str, &str); 3] = [("instanceName", "an agent"), ("memoryId", "an instruction set"), ("identityId", "an account")];

/// Refuses a step that names one. `schedule::analyze` asks this, so it is refused before anything starts.
pub(crate) fn check(node: &FlowNode) -> Result<(), String> {
    for (key, what) in UNUSED {
        let value = node.data.get("agent_ref").and_then(|r| r.get(key)).and_then(Value::as_str);
        if value.is_some_and(|v| !v.trim().is_empty()) {
            return Err(format!(
                "{}: `agent_ref.{key}` names {what}, and an Agent step does not use it yet: it would run a plain Claude. Clear it to run this drone",
                node.id
            ));
        }
    }
    Ok(())
}

/// The node's `agent_ref`: its identity and memory, or a blank agent when it has none.
fn agent_ref_of(node: &FlowNode) -> Result<AgentRef, String> {
    match node.data.get("agent_ref") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("agent block: invalid agent_ref: {e}")),
        None => {
            // Pre-Phase-1.5 nodes persisted a single `forge_agent_id`
            // string; the runner can't honor it because identity and
            // memory are now separate bundles. Surface the legacy data
            // in the log so the user knows why the agent launches
            // blank (#835).
            if let Some(legacy) = node.data.get("forge_agent_id").and_then(|v| v.as_str()) {
                if !legacy.is_empty() {
                    tracing::warn!(
                        block_id = %node.id,
                        legacy_forge_agent_id = %legacy,
                        "agent block: legacy `forge_agent_id` ignored — re-pick identity/memory after Phase 1.5 PR 3"
                    );
                }
            }
            Ok(AgentRef::default())
        }
    }
}

/// The block's `allow_commands` with each command line's `{{references}}` resolved, as the task is: the line the agent runs
/// is the one that was allowed.
fn resolved_allowance(allow: Option<&Value>, scope: &ExecutionScope) -> Option<Value> {
    Some(match allow? {
        Value::String(s) => Value::String(scope.resolve(s)),
        Value::Array(list) => Value::Array(list.iter().map(|v| v.as_str().map_or_else(|| v.clone(), |s| Value::String(scope.resolve(s)))).collect()),
        other => other.clone(),
    })
}

// A test's run gets the CLI's output from here instead of starting the CLI.
#[cfg(test)]
tokio::task_local! {
    pub(crate) static FAKE_CLI: String;
    /// Errors the stand-in CLI answers with first, each from a try that says no cost.
    pub(crate) static FAKE_ERRORS: std::cell::RefCell<Vec<String>>;
}

/// `run`, to be spawned as a task of its own, with the test's stand-in CLI if this task has one.
pub(crate) fn with_this_cli<F>(run: F) -> impl std::future::Future<Output = F::Output> + Send
where
    F: std::future::Future + Send,
    F::Output: Send,
{
    #[cfg(test)]
    {
        let line = FAKE_CLI.try_with(Clone::clone).ok();
        async move {
            match line {
                Some(line) => FAKE_CLI.scope(line, run).await,
                None => run.await,
            }
        }
    }
    #[cfg(not(test))]
    {
        run
    }
}

/// The CLI's answer to `task`, its events sent on `tx`. The outer error: no CLI ran, so nothing was spent.
async fn ask(
    agent_ref: AgentRef,
    task: AgentTask,
    tx: tokio::sync::mpsc::UnboundedSender<AgentEvent>,
) -> Result<Result<AgentRunResult, String>, String> {
    #[cfg(test)]
    if let Ok(stream) = FAKE_CLI.try_with(Clone::clone) {
        if task.prompt == "never answers" {
            std::future::pending::<()>().await;
        }
        if let Ok(Some(error)) = FAKE_ERRORS.try_with(|errors| errors.borrow_mut().pop()) {
            return Ok(Err(error));
        }
        // A task that ends "(unsaid)" gets an answer that does not say what it cost.
        let stream = if task.prompt.ends_with("(unsaid)") { stream.replace("\"total_cost_usd\"", "\"cost_left_out\"") } else { stream };
        let read = crate::agents::runner::drain_async_reader(tokio::io::BufReader::new(stream.as_bytes()), &tx).await;
        return Ok(read.and_then(|r| match r.error_frame {
            Some(_) => Err("agent block: agent run failed: the CLI reported an error".to_string()),
            None => Ok(r),
        }));
    }
    let handle = run_agent(agent_ref, task, tx).await.map_err(|e| match e {
        AgentError::Spawn(msg) => format!("agent block: spawn failed: {msg}"),
        AgentError::FolderRule(msg) => format!("agent block: {msg}"),
        AgentError::CommitPressure { avail_gb, reserve_gb } => format!(
            "agent block: memory full — {avail_gb:.1} GB commit free, need {reserve_gb:.1} GB; try again when memory frees"
        ),
    })?;
    Ok(match handle.final_result.await {
        Ok(result) => result.map_err(|e| format!("agent block: agent run failed: {e}")),
        Err(e) => Err(format!("agent block: runner cancelled: {e}")),
    })
}

/// Notes an agent run as of unknown cost when it is dropped while the CLI runs: the step's time limit, or a stopped
/// run, kills the CLI before it says what it spent.
struct Unsaid<'a> {
    scope: &'a mut ExecutionScope,
    id: &'a str,
    answered: bool,
}

impl Drop for Unsaid<'_> {
    fn drop(&mut self) {
        if !self.answered {
            self.scope.note_failed_spend(self.id, None);
        }
    }
}

pub async fn run(node: &FlowNode, scope: &mut ExecutionScope) -> Result<Value, String> {
    let task_raw = node
        .data
        .get("task")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "agent block missing `task`".to_string())?;
    let mut prompt = scope.resolve(task_raw);

    // A schema that cannot be used is found before an agent is started, not after its tokens are spent.
    let schema = match node.data.get("output_schema") {
        Some(declared) if !declared.is_null() => {
            Some(Schema::parse(declared).map_err(|e| format!("agent block: {e}"))?)
        }
        _ => None,
    };
    if let Some(schema) = &schema {
        prompt.push_str(&schema.instructions());
    }

    let agent_ref = agent_ref_of(node)?;

    let max_turns = node
        .data
        .get("max_turns")
        .and_then(|v| v.as_u64())
        .map(|n| n as u32);

    let task = AgentTask {
        prompt,
        // The runner doesn't currently use the `context` map (claude
        // takes the prompt on argv); leave it empty. Phase 2 may
        // surface scope vars as a `system` message section.
        context: serde_json::Map::new(),
        max_turns,
        tools: ToolLimit::from_allow_commands(resolved_allowance(node.data.get("allow_commands"), scope).as_ref()),
    };

    // Forward AgentEvents into a local channel and keep only the cost, which a failed run reports nowhere else.
    // Phase 1.5 PR 3 will re-emit them on the `dronerun:<id>`
    // broker so the inspector pane can render the live stream.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let cost = tokio::spawn(async move {
        let mut said = None;
        while let Some(event) = rx.recv().await {
            if let AgentEvent::Cost { cost_usd, .. } = event {
                said = cost_usd;
            }
        }
        said
    });
    let mut unsaid = Unsaid { scope: &mut *scope, id: &node.id, answered: false };
    let answer = ask(agent_ref, task, tx).await;
    unsaid.answered = true;
    drop(unsaid);
    let result = match answer? {
        Ok(result) => result,
        Err(e) => {
            scope.note_failed_spend(&node.id, cost.await.unwrap_or_default());
            return Err(e);
        }
    };

    // The fields the next node branches on. What the agent wrote is not in the error: it is the agent's text.
    let output = match &schema {
        Some(schema) => match schema.extract(&result.response) {
            Ok(fields) => Some(fields),
            Err(e) => {
                // The agent ran: what it cost counts although its reply is refused.
                scope.note_failed_spend(&node.id, result.cost_usd);
                return Err(format!("agent block: the reply did not fit `output_schema`: {e}"));
            }
        },
        None => None,
    };

    Ok(flatten(&result, output))
}

/// The block's output, flattened to snake_case to match other drone block outputs (the AgentRunResult's serde camelCase
/// is for the IPC seam with the frontend, NOT for drone templates — see spec §4.5 NOTE), with the validated `output`
/// fields when the node declared a schema.
fn flatten(result: &AgentRunResult, output: Option<Value>) -> Value {
    let mut out = json!({
        "response": result.response,
        "tokens": {
            "input": result.tokens.input,
            "output": result.tokens.output,
            "cache_creation": result.tokens.cache_creation,
            "cache_read": result.tokens.cache_read,
        },
        "cost_usd": result.cost_usd,
        "status": "done",
    });
    if let Some(output) = output {
        out["output"] = output;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drone::types::NodePosition;

    fn mk_node(data: Value) -> FlowNode {
        FlowNode {
            id: "a1".to_string(),
            position: NodePosition::default(),
            data,
            node_type: None,
        }
    }

    #[test]
    fn an_allowed_command_line_is_the_one_that_will_run() {
        let scope = ExecutionScope { trigger: json!({ "tag": "v1" }), ..ExecutionScope::new() };
        let limit = |v: Value| ToolLimit::from_allow_commands(resolved_allowance(Some(&v), &scope).as_ref());
        let one = |c: &str| ToolLimit::Limited { commands: vec![c.to_string()] };
        assert_eq!(limit(json!(["./release-check {{trigger.tag}}"])), one("./release-check v1"));
        assert_eq!(limit(json!("./release-check {{trigger.tag}}")), one("./release-check v1"));
        assert_eq!(limit(json!(true)), ToolLimit::Unlimited);
        assert_eq!(ToolLimit::from_allow_commands(resolved_allowance(None, &scope).as_ref()), ToolLimit::default());
    }

    #[test]
    fn a_step_that_names_what_it_does_not_use_is_refused_before_anything_starts() {
        use crate::drone::types::DroneGraph;
        for key in ["instanceName", "memoryId", "identityId"] {
            let node = mk_node(json!({ "kind": "agent", "task": "hi", "agent_ref": { (key): "x" } }));
            let graph = DroneGraph { nodes: vec![node], edges: Vec::new() };
            let Err(issues) = crate::drone::executor::schedule::analyze(&graph) else { panic!("{key} was accepted") };
            assert!(issues[0].message.contains(&format!("`agent_ref.{key}`")), "got: {}", issues[0].message);
        }
        let folder_only = mk_node(json!({ "kind": "agent", "task": "hi", "agent_ref": { "instanceName": "", "memoryId": " ", "workingDirectory": "work" } }));
        assert_eq!(check(&folder_only), Ok(()));
    }

    #[tokio::test]
    async fn rejects_missing_task() {
        let node = mk_node(json!({ "kind": "agent" }));
        let mut scope = ExecutionScope::new();
        let err = run(&node, &mut scope).await.expect_err("must error");
        assert!(err.contains("missing `task`"), "got: {err}");
    }

    #[tokio::test]
    async fn rejects_malformed_agent_ref() {
        let node = mk_node(json!({
            "kind": "agent",
            "task": "hi",
            "agent_ref": "not an object"
        }));
        let mut scope = ExecutionScope::new();
        let err = run(&node, &mut scope).await.expect_err("must error");
        assert!(err.contains("invalid agent_ref"), "got: {err}");
    }

    #[tokio::test]
    async fn rejects_an_unusable_output_schema_before_any_agent_starts() {
        let node = mk_node(json!({ "kind": "agent", "task": "hi", "output_schema": { "Bad Name": "string" } }));
        let mut scope = ExecutionScope::new();
        let err = run(&node, &mut scope).await.expect_err("must error");
        assert!(err.starts_with("agent block: field `Bad Name`"), "got: {err}");
    }

    // The spawn-failure → "agent block: spawn failed: ..." mapping is
    // covered by `agents::runner::tests::run_agent_with_bin_surfaces_spawn_failure`,
    // which injects a nonexistent binary path via the internal
    // `run_agent_with_bin` entry point instead of `std::env::set_var`
    // (unsound under concurrent test execution in Rust 1.81+).
    // Reagent P2 on PR #834.

    /// Reproduces the parse-only path of `run()` for a node carrying
    /// legacy `forge_agent_id` (no `agent_ref`). The runner shim isn't
    /// invoked — the assertion is that we accept the node and fall back
    /// to a default `AgentRef`. The deprecation warning fires as a side
    /// effect; we keep this test free of `tracing` plumbing.
    #[test]
    fn legacy_forge_agent_id_falls_back_to_default_ref() {
        let data = json!({
            "kind": "agent",
            "task": "hi",
            "forge_agent_id": "legacy-id-123"
        });
        let agent_ref: AgentRef = match data.get("agent_ref") {
            Some(v) => serde_json::from_value(v.clone()).unwrap(),
            None => AgentRef::default(),
        };
        assert_eq!(agent_ref, AgentRef::default());
        // Confirms the legacy field is still present in node.data — the
        // production path reads it for the warn-log; tests don't.
        assert_eq!(
            data.get("forge_agent_id").and_then(|v| v.as_str()),
            Some("legacy-id-123")
        );
    }
}
