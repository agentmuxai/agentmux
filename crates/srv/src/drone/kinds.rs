// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The node kinds of a drone, as data: the one place that says what each kind is, what it takes and what it does
//! (docs/specs/SPEC_DRONE_AGENT_FIRST_2026_12_05.md §0 and D1).
//!
//! Before this, a node's parameters lived in the frontend's block registry (defaults only) and in each executor's
//! reading of its own `data`. This registry is written from those executors and is read by the `Drone` tool's `schema`
//! action and by the check (`drone::check`). It runs nothing and changes no executor: a test per kind keeps it honest
//! (every kind of `BlockKind` has an entry, each example passes the check, each default is one the schema accepts).

use serde_json::{json, Map, Value};

use crate::drone::types::BlockKind;

/// The JSON type a parameter holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Text,
    /// A number that may have a fraction.
    Number,
    /// A whole number.
    Int,
    Object,
    List,
    /// Anything (a `{{reference}}` may stand in for any type).
    Any,
}

impl Ty {
    fn json_type(self) -> Option<&'static str> {
        match self {
            Ty::Text => Some("string"),
            Ty::Number => Some("number"),
            Ty::Int => Some("integer"),
            Ty::Object => Some("object"),
            Ty::List => Some("array"),
            Ty::Any => None,
        }
    }
}

/// One parameter of a kind: a field of the node's `data`.
#[derive(Debug, Clone, Copy)]
pub struct Param {
    pub name: &'static str,
    pub ty: Ty,
    pub required: bool,
    /// The short heading (a form's ghost text).
    pub title: &'static str,
    /// The explanation (a form's hover).
    pub description: &'static str,
    /// The value the node ships with, as JSON text; none for a field with no default.
    pub default: Option<&'static str>,
    /// The only values allowed, when the field is a choice.
    pub choices: &'static [&'static str],
    /// How the executor reads a choice, so the check accepts exactly the spellings that run.
    pub spelling: Spelling,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Written in the graph: a `{{reference}}` here is refused, because a value from outside must not choose it.
    pub fixed: bool,
    /// The executor fills `{{references}}` in here when it runs: a text, or a field that takes any type and reads a template.
    /// A number, an object, a list or a choice is read as written, so a reference there is not a value, it is a setting lost
    /// at run time (a turn limit that is `{{var.turns}}` is no limit).
    pub resolves: bool,
}

/// What a choice field's executor does to the text before it compares it with the choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spelling {
    /// Nothing: only the choice, spelled as listed.
    Exact,
    /// It trims the text, then compares exactly.
    Trimmed,
    /// It upper-cases the text (untrimmed): any letter case of a choice.
    AnyCase,
}

const fn p(name: &'static str, ty: Ty, title: &'static str, description: &'static str) -> Param {
    Param { name, ty, required: false, title, description, default: None, choices: &[], spelling: Spelling::Exact, min: None, max: None, fixed: false, resolves: matches!(ty, Ty::Text | Ty::Any) }
}

impl Param {
    const fn req(mut self) -> Self {
        self.required = true;
        self
    }
    const fn fixed(mut self) -> Self {
        self.fixed = true;
        self
    }
    const fn default(mut self, json: &'static str) -> Self {
        self.default = Some(json);
        self
    }
    const fn choices(mut self, choices: &'static [&'static str]) -> Self {
        self.choices = choices;
        self.resolves = false;
        self
    }
    /// A field that takes any type, but whose executor reads it as written.
    const fn as_written(mut self) -> Self {
        self.resolves = false;
        self
    }
    /// The executor trims the value and then matches a choice exactly.
    const fn trimmed(mut self) -> Self {
        self.spelling = Spelling::Trimmed;
        self
    }
    /// The executor changes the value's letter case before it matches (and does not trim it).
    const fn any_case(mut self) -> Self {
        self.spelling = Spelling::AnyCase;
        self
    }
    const fn range(mut self, min: f64, max: f64) -> Self {
        self.min = Some(min);
        self.max = Some(max);
        self
    }
}

/// What a node can do to the world. An API call is `reads_outside` for a read and `writes_outside` for any other method
/// (the check says which, per node).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Changes nothing outside the drone's own run.
    Inside,
    /// Asks AgentMux for something (a Message, a Task, a Notify, a Spawn): inside AgentMux, but it reaches an agent or the person.
    InsideAgentMux,
    /// Makes an HTTP request: a read, or a write when its method says so.
    Http,
    /// Starts an agent, which spends money and may act.
    StartsAgent,
    /// Runs a command.
    RunsCommand,
    /// Calls another drone, whose steps are not in this graph.
    CallsDrone,
    /// Stops the run until a time, an event or a person.
    Waits,
}

impl Effect {
    pub fn as_str(self) -> &'static str {
        match self {
            Effect::Inside => "inside",
            Effect::InsideAgentMux => "inside_agentmux",
            Effect::Http => "http",
            Effect::StartsAgent => "starts_agent",
            Effect::RunsCommand => "runs_command",
            Effect::CallsDrone => "calls_drone",
            Effect::Waits => "waits",
        }
    }
}

/// One node kind.
#[derive(Debug, Clone, Copy)]
pub struct Kind {
    pub kind: BlockKind,
    /// The name a node's `data.kind` carries.
    pub name: &'static str,
    pub summary: &'static str,
    pub effect: Effect,
    /// The handles an edge may leave from (`sourceHandle`); one entry named `out` means the node has one output.
    pub outputs: &'static [&'static str],
    /// What a container agent may not do with this kind, when it is anything.
    pub container_note: Option<&'static str>,
    pub params: &'static [Param],
    /// A node of this kind that passes the check, as JSON text.
    pub example: &'static str,
}

const OUT: &[&str] = &["out"];
const TIMEOUT: Param = p("timeout_seconds", Ty::Int, "Timeout", "Seconds this node may take, 1 to 86400. Left out, the engine's own limit for the kind applies.").range(1.0, 86_400.0);
const RETRY: Param = p("retry", Ty::Object, "Retry", "{ \"max\": 1 to 3, \"backoff_seconds\": 1 to 300 }: run again after a failed request, a 429 or a 5xx answer, the wait doubling each time. A call that changes things (POST, PUT, PATCH, DELETE) is run again only after a 429 or when it could not connect.");

const VARIABLES: &[Param] = &[
    p("entries", Ty::List, "Entries", "A list of { name, value, reducer? }. Read later as {{var.name}}. A value may use {{references}} and filters ({{a.log | tail:20 | lower}}). reducer says how a name set again in a loop combines with its old value: replace (the default), append, merge or add.")
        .default(r#"[{"name":"example","value":"hello"}]"#),
];
const AGENT: &[Param] = &[
    p("task", Ty::Text, "Task", "The prompt the agent gets. {{references}} are filled in; text from outside is put in as quoted data.").req().default(r#""""#),
    p("agent_ref", Ty::Object, "Folder", "{ workingDirectory }: the folder the step runs in. The step runs a plain Claude CLI, not a chosen agent: identityId, memoryId and instanceName are not used, and a drone that sets one is refused.")
        .default(r#"{"workingDirectory":""}"#),
    p("output_schema", Ty::Object, "Answer shape", "A schema the agent's answer must fit (types string, number, boolean, enum, max); the answer is read as {{this.output}} and its fields."),
    p("max_turns", Ty::Int, "Turn limit", "At most this many turns.").range(1.0, 1000.0),
    p("allow_commands", Ty::Any, "Allowed commands", "true, or a list of command lines the agent may run. Any value here makes the node write outside AgentMux for the Rule of Two.").as_written(),
    TIMEOUT,
];
const MESSAGE: &[Param] = &[
    p("to", Ty::Text, "To", "The agent's id. It is fixed in the graph: text from outside may not choose it.").req().fixed().default(r#""""#),
    p("body", Ty::Text, "Message", "What to say. Every {{reference}} is put in as quoted data.").req().default(r#""""#),
    p("reply", Ty::Text, "Reply", "ok lets the agent answer; none (the default) does not: a drone's message is a status, and an answer would start a turn for nothing.").choices(&["none", "ok"]),
];
const TASK: &[Param] = &[
    p("title", Ty::Text, "Title", "The task's title. Needed to file a task; not used when `note_task` is set.").default(r#""""#),
    p("body", Ty::Text, "Body", "The task's brief. Every {{reference}} is put in as quoted data.").default(r#""""#),
    p("target", Ty::Text, "For", "The agent it is for; empty means anyone. Fixed in the graph.").fixed().default(r#""""#),
    p("board", Ty::Text, "Board", "The board the task is filed on, by name or slug; empty means the default board. Fixed in the graph.").fixed().default(r#""""#),
    p("task_kind", Ty::Text, "Task kind", "The task's kind on the board, for example `research` or `spec`; `drone` filed it as a drone task. Fixed in the graph.").fixed().default(r#""drone""#),
    p("dedupe", Ty::Text, "Dedupe key", "A key: a task with the same key that is still open is not filed again.").default(r#""""#),
    p("note_task", Ty::Any, "Note on task", "A task number (12 or #12) this drone filed: the node then adds `note` to that task instead of filing a new one. A task another drone or person filed is refused."),
    p("note", Ty::Text, "Note", "With `note_task`: the text added to the task. Every {{reference}} is put in as quoted data."),
];
const NOTIFY: &[Param] = &[
    p("title", Ty::Text, "Title", "The notification's title. Fixed text.").req().default(r#""""#),
    p("body", Ty::Text, "Text", "The notification's text. Every {{reference}} is put in as quoted data.").default(r#""""#),
];
const APP_QUERY: &[Param] = &[
    p("query", Ty::Text, "Query", "What to read of AgentMux's own state.")
        .req()
        .default(r#""muxbus""#)
        .choices(&["muxbus", "agents", "agents_selected", "agent", "tasks", "lan_peers", "runs", "memory", "presence"])
        .trimmed(),
    p("agent", Ty::Text, "Agent", "For query agent: the agent's id. Fixed in the graph.").default(r#""""#).fixed(),
    p("selector", Ty::Object, "Selector", "For query agents_selected: { include: [clause], exclude: [clause] }. A clause holds all of: all, ids, provider, model (a leading ! excludes), seat, runtime (native or container), host, privacy, state (running or stopped). Include clauses are united, exclude clauses subtracted. Fixed in the graph.").fixed(),
    p("entry", Ty::Text, "Memory entry", "For query memory: the Global Memory entry. Fixed in the graph.").fixed(),
    p("repo", Ty::Text, "Repository", "For query presence: owner/repo to look at."),
    p("path", Ty::Text, "Path", "For query presence: a file or folder."),
    p("branch", Ty::Text, "Branch", "For query presence: a branch."),
    p("holder", Ty::Text, "Held by", "For query tasks: only the tasks this agent holds.").default(r#""""#),
    p("state", Ty::Text, "State", "For query tasks or runs: only this state.").default(r#""""#),
    p("pr", Ty::Text, "Pull request", "For query tasks: only the task with this pull request.").default(r#""""#),
    p("idle_days", Ty::Any, "Idle days", "For query tasks: only tasks nobody has updated for this many days (a number, or text such as {{param.days}}). Each task in the answer says its board, target_agent (who it is for), holder, branch, pr, pr_merged_at and pr_released_in (what srv knows of the PR), note (the head of the holder's last note, 300 characters), updated_at and idle_days."),
    p("trigger", Ty::Text, "Trigger", "For query runs: only this drone's or trigger's runs (a name or id). Fixed in the graph.").default(r#""""#).fixed(),
    p("job", Ty::Text, "Trigger (legacy alias)", "Legacy alias of trigger, kept for existing graphs.").default(r#""""#).fixed(),
    p("limit", Ty::Int, "Limit", "For query tasks or runs: how many to return.").range(1.0, 500.0),
    p("max_chars", Ty::Int, "Longest answer", "For query memory: the most characters returned.").range(1.0, 100_000.0),
];
const SPAWN: &[Param] = &[
    p("leader", Ty::Text, "Leader", "The agent that leads the worker. Fixed in the graph.").req().fixed().default(r#""""#),
    p("brief", Ty::Text, "Brief", "What the worker is asked to do. Every {{reference}} is put in as quoted data.").req().default(r#""""#),
    p("model", Ty::Text, "Model", "The model to use; the leader's own when empty. Fixed in the graph.").default(r#""""#).fixed(),
    p("account", Ty::Text, "Account", "The account to run under; the leader's own when empty. Fixed in the graph.").default(r#""""#).fixed(),
    p("keep_worker", Ty::Any, "Keep worker", "Keep the worker running after the run ends (an old spawn job's keep_worker).").default("false"),
];
const API: &[Param] = &[
    p("url", Ty::Text, "URL", "The address, https. {{references}} are filled in. Text from outside may not choose the scheme or host of a call that carries a credential or changes something.").req().default(r#""""#),
    p("method", Ty::Text, "Method", "GET and HEAD read; any other method writes outside AgentMux.").default(r#""GET""#).choices(&["GET", "HEAD", "OPTIONS", "POST", "PUT", "PATCH", "DELETE"]).any_case(),
    p("headers", Ty::Object, "Headers", "Header names and values (text). Names are fixed; values may use {{references}}. Authorization comes from `auth`, never from here.").default("{}"),
    p("body", Ty::Text, "Body", "The request body as text; {{references}} are filled in.").default(r#""""#),
    p("auth", Ty::Object, "Credential", "{ \"vault\": \"<entry id>\", \"as\": \"bearer\" or \"header:<Name>\" }. A reference to a Vault entry; the value is added when the call is sent and is never in the graph."),
    p("timeout_ms", Ty::Int, "Timeout (ms)", "How long to wait for the answer, in milliseconds.").range(1.0, 600_000.0),
    TIMEOUT,
    RETRY,
];
const CONDITION: &[Param] = &[
    p("expr", Ty::Text, "Expression", "A boolean: a == b, combined with && || ! ( ) and contains, matches, in_set, exists. The answer leaves by the `true` or `false` handle.")
        .req()
        .default(r#""""#),
    p("max_iterations", Ty::Int, "Loop limit", "When the Condition guards a loop: the most times the loop goes round (25 when left out).").range(1.0, 1000.0),
    p("on_cap", Ty::Text, "At the limit", "end_run (the default) fails the run; exit_loop leaves the loop by the guard's other edge with {{<id>.capped}} set.").choices(&["end_run", "exit_loop"]),
    p("max_cost_usd", Ty::Number, "Cost limit", "When it guards a loop: the most the loop may spend, in dollars.").range(0.0, 1.0e9),
    p("max_minutes", Ty::Number, "Time limit", "When it guards a loop: the most minutes the loop may take.").range(0.0, 1.0e7),
];
const ONCE: &[Param] = &[p("key", Ty::Text, "Key", "The first run to reach this with a key goes out of `true`; a later run with the same key goes out of `false`. Kept per drone on this computer.").req().default(r#""""#)];
const APPROVAL: &[Param] = &[
    p("title", Ty::Text, "Title", "What is proposed, in the graph's own words (it may not read text from outside).").req().default(r#""""#),
    p("show", Ty::List, "Show", "A list of { label, value } the card shows; values may use {{references}} and are marked when they come from outside text.").default("[]"),
];
const TRANSFORM: &[Param] = &[
    p("input", Ty::Text, "Input", "A {{reference}} to the list or object to shape.").req().default(r#""""#),
    p("ops", Ty::List, "Operations", "A chain of operations (map, filter, pick, sort, group, count, sum, ...). No code runs.").default("[]"),
];
const WAIT: &[Param] = &[
    p("for", Ty::Any, "For", "A length of time up to 30 days: 500ms, 45s, 30m, 2h, 1d, or a number of seconds. Exactly one of for, until, on.").default(r#""30m""#),
    p("until", Ty::Text, "Until", "A time, RFC 3339, such as 2026-12-01T09:00:00Z. Not more than 30 days away."),
    p("on", Ty::Text, "On", "An event's name. The run's Waiting event gives the key that ends it (the Drone tool's `resume` action takes it)."),
];
const JOIN: &[Param] = &[
    p("mode", Ty::Text, "Mode", "all waits for every branch, any for the first, n_of_m for `n` of them.").default(r#""all""#).choices(&["all", "any", "n_of_m"]).trimmed(),
    p("n", Ty::Int, "n", "For mode n_of_m: how many branches must finish.").range(1.0, 1000.0),
    p("on_branch_error", Ty::Text, "A failed branch", "fail (the default) fails the Join; skip leaves the failed branch out.").choices(&["fail", "skip"]).trimmed(),
];
const RUN: &[Param] = &[
    p("command", Ty::List, "Command", "The program, then its arguments, as a list of text. No shell. A {{reference}} may not read text from outside.").req().default("[]"),
    p("where", Ty::Text, "Where", "container (the default). host needs a named allowance this build does not give yet.").choices(&["container", "host"]).trimmed(),
    p("env", Ty::Object, "Environment", "Environment variables: names and text."),
    p("secrets", Ty::Object, "Secrets", "Environment variables filled from the Vault: { \"NAME\": \"<entry id>\" }. The person is asked the first time. Only ever in the environment, never in the command; the output has the value taken out, which hides an accidental print and no more."),
    p("mounts", Ty::List, "Mounted folders", "Up to 4 host folders: [{ \"path\": \"/srv/repo\", \"to\": \"/work\", \"write\": false }]. The folder is at `to` in the container, read-only unless write is true. Written in the graph, not a {{reference}}. Never the home folder, AgentMux's own data, a system folder or a credential folder. A folder that is written is listed with the drone's writes outside AgentMux."),
    p("pin", Ty::List, "Pinned files", "Up to 8 files inside the mounts that must be exactly what the step was written against: [{ \"path\": \"/work/build.sh\", \"sha256\": \"<64 lowercase hex>\" }]. The file is read once and hashed; the container is given a read-only copy of those same bytes in its place, so a changed file stops the step before it starts. A program in the image is pinned by naming the image by digest (name@sha256:...)."),
    p("cwd", Ty::Text, "Folder", "A directory inside the container."),
    p("image", Ty::Text, "Image", "The container image; this AgentMux's base image when left out. Written in the graph, not a {{reference}}.").fixed(),
    p("ok_exit_codes", Ty::List, "Good exit codes", "The exit codes that are not a failure ([0] when left out)."),
    p("timeout_seconds", Ty::Int, "Timeout", "How long it may run: 300 when left out, at most 3600.").default("300").range(1.0, 3600.0),
];
const DRONE: &[Param] = &[
    p("drone", Ty::Text, "Drone", "The id of the drone to call. Fixed in the graph. A drone cannot call itself; calls nest at most 4 deep.").req().fixed().default(r#""""#),
    p("inputs", Ty::Object, "Inputs", "Names and values the callee reads as {{trigger.name}}.").default("{}"),
    p("version", Ty::Int, "Version", "A saved version of the callee to pin; the newest when left out.").range(1.0, 1.0e9),
    TIMEOUT,
];
const FOREACH: &[Param] = &[
    p("items", Ty::Text, "Items", "A {{reference}} to the list, such as {{api.body.items}}.").req().default(r#""""#),
    p("body", Ty::Text, "Body", "The id of the one node that runs once per item. It has no edges of its own and is not a For each, Wait or Approval.").req().default(r#""""#),
    p("max_items", Ty::Int, "Most items", "At most this many items (100 when left out).").default("100").range(1.0, 1000.0),
    p("on_item_error", Ty::Text, "A failed item", "stop (the default) fails the run; continue records it and goes on.").default(r#""stop""#).choices(&["stop", "continue"]),
    p("on_cap", Ty::Text, "At the limit", "end_run (the default) or exit_loop.").choices(&["end_run", "exit_loop"]),
    p("max_cost_usd", Ty::Number, "Cost limit", "The most the loop may spend, in dollars.").range(0.0, 1.0e9),
    p("max_minutes", Ty::Number, "Time limit", "The most minutes the loop may take.").range(0.0, 1.0e7),
];
const MARK_GATE: &[Param] = &[
    p("task", Ty::Text, "Task", "The task's number (12, #12 or work#12); may be a {{reference}}.").req().default(r#""""#),
    p("gate", Ty::Text, "Gate", "The gate's id on that task's factory. Written in the graph.").req().fixed().default(r#""""#),
    p("state", Ty::Text, "Verdict", "passed or failed. Written in the graph: branch with a Condition to reach one or the other.").req().fixed().default(r#""failed""#).choices(&["passed", "failed"]),
    p("hash", Ty::Text, "Evidence hash", "The sha256:... this drone checked. A gate that resets on new_evidence refuses a mark without it.").default(r#""""#),
    p("note", Ty::Text, "Note", "A short line shown beside the mark.").default(r#""""#),
];
const RESPONSE: &[Param] = &[p("template", Ty::Text, "Result", "The run's result, with {{references}} filled in. Exactly one Response per drone.").req().default(r#""""#)];

const fn kind(
    kind: BlockKind,
    name: &'static str,
    summary: &'static str,
    effect: Effect,
    outputs: &'static [&'static str],
    params: &'static [Param],
    example: &'static str,
) -> Kind {
    Kind { kind, name, summary, effect, outputs, container_note: None, params, example }
}

/// Every kind, in the order the canvas lists them.
pub static KINDS: &[Kind] = &[
    kind(BlockKind::Variables, "variables", "Declare drone-scope variables, read as {{var.name}}.", Effect::Inside, OUT, VARIABLES, r#"{"kind":"variables","entries":[{"name":"repo","value":"agentmuxai/agentmux"}]}"#),
    kind(BlockKind::Agent, "agent", "Run an agent with a task prompt and take its answer.", Effect::StartsAgent, OUT, AGENT, r#"{"kind":"agent","task":"Summarise {{var.repo}}'s open pull requests in five lines.","max_turns":10}"#),
    kind(BlockKind::Message, "message", "Send an agent a note.", Effect::InsideAgentMux, OUT, MESSAGE, r#"{"kind":"message","to":"agenty","body":"Report: {{agent.output}}"}"#),
    kind(BlockKind::Task, "task", "File a Kanban task, or add a note to a task this drone filed (note_task and note).", Effect::InsideAgentMux, OUT, TASK, r#"{"kind":"task","title":"Look at the failing build","body":"{{trigger.kind}}","target":"fenn","dedupe":"build-red"}"#),
    kind(BlockKind::Notify, "notify", "Tell the person, as a notification.", Effect::InsideAgentMux, OUT, NOTIFY, r#"{"kind":"notify","title":"Nightly report ready","body":"{{agent.output}}"}"#),
    kind(BlockKind::AppQuery, "app_query", "Read AgentMux's own state. Read only.", Effect::Inside, OUT, APP_QUERY, r#"{"kind":"app_query","query":"tasks","state":"blocked","limit":20}"#),
    kind(BlockKind::Spawn, "spawn", "Start a worker of an agent with a brief.", Effect::StartsAgent, OUT, SPAWN, r#"{"kind":"spawn","leader":"agenty","brief":"Check the release notes for {{var.repo}}."}"#),
    kind(BlockKind::Api, "api", "Make an HTTP request; a Vault entry may supply the credential.", Effect::Http, OUT, API, r#"{"kind":"api","method":"GET","url":"https://api.github.com/repos/agentmuxai/agentmux/pulls","auth":{"vault":"github-token","as":"bearer"}}"#),
    kind(BlockKind::Condition, "condition", "Branch on a boolean; on a cycle it is the loop's guard.", Effect::Inside, &["true", "false"], CONDITION, r#"{"kind":"condition","expr":"{{api.status}} == 200","max_iterations":5}"#),
    kind(BlockKind::Once, "once", "Do this once for a key; later runs with the same key take `false`.", Effect::Inside, &["true", "false"], ONCE, r#"{"kind":"once","key":"daily-{{trigger.fired_at_ms}}"}"#),
    kind(BlockKind::Approval, "approval", "Stop the run and ask the person to say yes or no.", Effect::Waits, &["out", "error"], APPROVAL, r#"{"kind":"approval","title":"Post the summary","show":[{"label":"Summary","value":"{{agent.output}}"}]}"#),
    kind(BlockKind::Transform, "transform", "Shape a list or object with a chain of operations. No code runs.", Effect::Inside, OUT, TRANSFORM, r#"{"kind":"transform","input":"{{api.body}}","ops":[{"op":"count"}]}"#),
    kind(BlockKind::Wait, "wait", "Stop the run for a time or for an event.", Effect::Waits, OUT, WAIT, r#"{"kind":"wait","for":"30m"}"#),
    kind(BlockKind::Join, "join", "Bring branches that split back together.", Effect::Inside, OUT, JOIN, r#"{"kind":"join","mode":"all","on_branch_error":"skip"}"#),
    Kind {
        container_note: Some("where: host is not for a container agent: use where: container, or ask a native agent or the person"),
        ..kind(BlockKind::Run, "run", "Run a fixed command line in a container with no network and only the folders it is given.", Effect::RunsCommand, OUT, RUN, r#"{"kind":"run","command":["echo","hello"],"timeout_seconds":60}"#)
    },
    kind(BlockKind::Drone, "drone", "Call another drone as a step.", Effect::CallsDrone, OUT, DRONE, r#"{"kind":"drone","drone":"<a drone's id>","inputs":{"repo":"{{var.repo}}"}}"#),
    kind(BlockKind::ForEach, "foreach", "Run one node once per item of a list.", Effect::Inside, OUT, FOREACH, r#"{"kind":"foreach","items":"{{api.body.items}}","body":"per_item","max_items":50}"#),
    kind(BlockKind::MarkGate, "mark_gate", "Mark a factory gate as this run. It counts only in a run Factory check started for that card, and only if the gate's `by` names drone:<id>@<graph hash> (Drone get: gate_name). That hash covers this drone's graph, not a drone, script or agent it calls: a script a step runs by path can change without the hash changing.", Effect::InsideAgentMux, OUT, MARK_GATE, r#"{"kind":"mark_gate","task":"{{trigger.task}}","gate":"parity","state":"passed","hash":"{{trigger.hash}}"}"#),
    kind(BlockKind::Response, "response", "The run's result. Exactly one per drone.", Effect::Inside, &[], RESPONSE, r#"{"kind":"response","template":"{{agent.output}}"}"#),
];

/// The entry for `BlockKind`.
pub fn of(kind: BlockKind) -> &'static Kind {
    KINDS.iter().find(|k| k.kind == kind).expect("every BlockKind has an entry in KINDS (a test keeps it so)")
}

/// The entry named `name`, as a node's `data.kind` spells it.
pub fn named(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.name == name)
}

/// The kind nearest to a misspelled `name`, for the fix that says "did you mean".
pub fn nearest(name: &str, candidates: impl IntoIterator<Item = &'static str>) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    candidates.into_iter().map(|c| (edit_distance(&name, &c.to_ascii_lowercase()), c)).filter(|(d, c)| *d <= 2.max(c.len() / 3)).min_by_key(|(d, _)| *d).map(|(_, c)| c)
}

/// Levenshtein distance, for short names.
fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            let next = (row[j + 1] + 1).min(row[j] + 1).min(prev + cost);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

impl Kind {
    fn default_json(param: &Param) -> Option<Value> {
        param.default.and_then(|d| serde_json::from_str(d).ok())
    }

    /// The node's `data` as a new node of this kind ships: `kind` and every default.
    pub fn defaults(&self) -> Value {
        let mut data = Map::new();
        data.insert("kind".to_string(), json!(self.name));
        for param in self.params {
            if let Some(v) = Self::default_json(param) {
                data.insert(param.name.to_string(), v);
            }
        }
        Value::Object(data)
    }

    /// A line for the list of kinds.
    pub fn line(&self) -> Value {
        json!({ "kind": self.name, "summary": self.summary, "effect": self.effect.as_str() })
    }

    /// The kind's parameters as a JSON Schema, with its handles, effect and example (`schema` with a `kind`).
    pub fn schema(&self) -> Value {
        let mut props = Map::new();
        props.insert("kind".to_string(), json!({ "const": self.name }));
        for param in self.params {
            let mut s = Map::new();
            if let Some(t) = param.ty.json_type() {
                s.insert("type".to_string(), json!(t));
            }
            s.insert("title".to_string(), json!(param.title));
            s.insert("description".to_string(), json!(param.description));
            if let Some(d) = Self::default_json(param) {
                s.insert("default".to_string(), d);
            }
            if !param.choices.is_empty() {
                s.insert("enum".to_string(), json!(param.choices));
            }
            if let Some(min) = param.min {
                s.insert("minimum".to_string(), json!(min));
            }
            if let Some(max) = param.max {
                s.insert("maximum".to_string(), json!(max));
            }
            props.insert(param.name.to_string(), Value::Object(s));
        }
        let required: Vec<&str> = std::iter::once("kind").chain(self.params.iter().filter(|p| p.required).map(|p| p.name)).collect();
        let mut out = json!({
            "kind": self.name,
            "summary": self.summary,
            "effect": self.effect.as_str(),
            "handles": { "in": if self.kind == BlockKind::Variables { json!([]) } else { json!(["in"]) }, "out": self.outputs },
            "container": self.container_note.unwrap_or("yes"),
            "data": { "type": "object", "properties": props, "required": required },
            "example": serde_json::from_str::<Value>(self.example).unwrap_or(Value::Null),
        });
        if self.kind == BlockKind::Api {
            out["note"] = json!("A credential is a Vault reference in `auth`; a literal secret in any field is refused (credential_literal).");
        }
        out
    }
}

/// The envelope every graph has, for `schema` with no kind: how a graph is written, and the loop rule.
pub fn envelope() -> Value {
    json!({
        "graph": {
            "nodes": "[{ id, data: { kind, label?, ...that kind's fields }, position?: {x, y} }]: an id is unique and not empty. A node with no position is laid out for you. `label` is a short name for the step, shown on the canvas in place of the kind's name: give every step one that says what it does.",
            "edges": "[{ id, source, target, sourceHandle?, targetHandle? }]: source and target are node ids. A Condition or Once leaves by sourceHandle `true` or `false`; an Approval's no or silence leaves by `error`.",
        },
        "references": "A field may hold {{node_id.field}} (what a node returned), {{var.name}}, {{trigger.name}} (what started the run: outside text unless its field is typed), {{this.*}}, {{item}} and {{index}} (inside a For each). A filter follows a pipe: {{a.log | tail:20 | lower}} (tail, head, json:path, lower, trunc, default, jsonstr).",
        "loops": "A graph may hold a cycle only if every cycle passes through a Condition, the loop's guard. Its max_iterations (25 when left out, at most 1000), on_cap, max_cost_usd and max_minutes stop the loop.",
        "credentials": "Only as a Vault reference (an API node's `auth`). A secret written into any field is refused.",
        "exactly_one": "A drone has exactly one Response node.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_block_kinds() -> Vec<BlockKind> {
        use BlockKind::*;
        vec![Agent, Condition, Api, Response, Variables, Message, Task, Notify, AppQuery, Transform, ForEach, Spawn, Wait, Drone, Join, Run, Once, Approval, MarkGate]
    }

    #[test]
    fn every_block_kind_has_one_entry_and_the_names_agree_with_the_engine() {
        for k in all_block_kinds() {
            let entry = of(k);
            assert_eq!(BlockKind::parse(entry.name), Some(k), "{} parses back to its own kind", entry.name);
        }
        assert_eq!(KINDS.len(), all_block_kinds().len(), "no kind is listed twice or missing");
    }

    #[test]
    fn every_default_and_example_is_valid_json_and_inside_its_own_limits() {
        for k in KINDS {
            let example: Value = serde_json::from_str(k.example).unwrap_or_else(|e| panic!("{} example: {e}", k.name));
            assert_eq!(example["kind"], k.name);
            for param in k.params {
                if let Some(d) = param.default {
                    let v: Value = serde_json::from_str(d).unwrap_or_else(|e| panic!("{}.{} default: {e}", k.name, param.name));
                    assert!(param.choices.is_empty() || v.as_str().is_some_and(|s| param.choices.contains(&s)), "{}.{} default is a choice", k.name, param.name);
                }
                assert!(!param.title.is_empty() && !param.description.is_empty(), "{}.{} has a title and a description", k.name, param.name);
            }
        }
    }

    /// What the canvas needs of the registry, as a file the frontend reads: each kind's defaults and its fields' headings and notes.
    /// A test there checks the block registry's own defaults against it, so the two cannot drift apart unseen.
    fn frontend_view() -> Value {
        let kinds: Vec<Value> = KINDS
            .iter()
            .map(|k| {
                let params: Vec<Value> = k
                    .params
                    .iter()
                    .map(|p| {
                        json!({ "name": p.name, "title": p.title, "description": p.description, "required": p.required, "fixed": p.fixed, "choices": p.choices })
                    })
                    .collect();
                json!({ "kind": k.name, "defaults": k.defaults(), "params": params })
            })
            .collect();
        json!({ "kinds": kinds })
    }

    #[test]
    fn the_file_the_canvas_reads_is_what_the_registry_says() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../frontend/app/view/drone/drone-kinds.generated.json");
        let want = serde_json::to_string_pretty(&frontend_view()).unwrap() + "
";
        if std::env::var("UPDATE_DRONE_KINDS").is_ok() {
            std::fs::write(path, &want).unwrap();
        }
        let have = std::fs::read_to_string(path).unwrap_or_default().replace("
", "
");
        assert_eq!(have, want, "regenerate it: UPDATE_DRONE_KINDS=1 cargo test -p agentmux-srv the_file_the_canvas_reads");
    }

    #[test]
    fn a_misspelled_kind_is_met_with_the_nearest_one() {
        assert_eq!(nearest("agnet", KINDS.iter().map(|k| k.name)), Some("agent"));
        assert_eq!(nearest("conditon", KINDS.iter().map(|k| k.name)), Some("condition"));
        assert_eq!(nearest("zzzzzz", KINDS.iter().map(|k| k.name)), None);
    }

    #[test]
    fn the_schema_says_what_a_node_needs() {
        let s = of(BlockKind::Api).schema();
        assert_eq!(s["data"]["properties"]["method"]["enum"][0], "GET");
        assert!(s["data"]["required"].as_array().unwrap().contains(&json!("url")));
        assert_eq!(of(BlockKind::Response).schema()["handles"]["out"], json!([]));
    }
}
