// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Task block: files a Kanban task for an agent, or for the backlog
//! (the Drone real-world jobs spec §4.2).
//!
//! Block config (`node.data`):
//!   * `title`   required. The graph's words; each `{{...}}` value is quoted data (§6.2).
//!   * `body`    optional, the task's text, quoted the same way.
//!   * `target`  optional, the agent's id; empty is the backlog. Written in the graph, never a
//!               `{{reference}}`: a value from outside must not pick who gets the work (§6.2).
//!   * `board`   optional, the board the task is filed on, by its name or slug; empty is the default board. Written in the graph,
//!               never a `{{reference}}`, and an unknown board fails the block.
//!   * `task_kind` optional, the task's Kanban kind (for example `research` or `spec`); empty or missing
//!               is `drone`. Written in the graph, never a `{{reference}}`.
//!   * `dedupe`  optional, "one task per incident": a second run with the same key adds a line to
//!               the open task instead of filing another. The key may be built from a reference
//!               (it only finds a task; it names no one). It finds the task by this drone's owner
//!               tag, whatever kind it is; it is kept per node and target: another node, or the same
//!               node with another target, with the same text has its own task.
//!
//! Output: `{ "filed": bool, "task": <number>, "work_id": "<id>" }`; `filed` is false when the
//! run added a line to an open task with the same key.
//!
//! A task this block files carries the drone's tag (`created_by_uid`, `drone:<id>`), which is what
//! the note mode below finds it by.
//!
//! Note mode: with `note_task` in the config the block adds a line to a task instead of filing one.
//!   * `note_task`  the task's number (`12` or `#12`, on the default board) or its `work_id`, which may be a
//!                  `{{reference}}` (a `{{step.task}}` is read through that step's `work_id`): it only finds a
//!                  task, and the block adds to a task **this drone filed** and to no other (a task
//!                  filed by another drone, an agent or a person is refused, whatever is given).
//!   * `note`       required, the line's text; each `{{...}}` value is quoted data (§6.2).
//!
//! Output: `{ "updated": true, "task": <number>, "work_id": "<id>" }`; any refusal fails the block.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::backend::storage::work_board::WorkEvent;
use crate::backend::storage::work_queue::{work_state, WorkItem};
use crate::drone::data_flow::ExecutionScope;
use crate::drone::executor::blocks::message::{quoted_text, quoted_text_within, strip_standing, QUOTED_TITLE_VALUE_MAX_CHARS};
use crate::drone::types::FlowNode;

/// Who the task's history says filed it.
const FILED_BY: &str = "drone";
/// The task's `kind` when the node names none.
const DEFAULT_TASK_KIND: &str = "drone";
/// The key line that opens a deduplicated task's text.
const KEY_PREFIX: &str = "Drone key: ";
/// The states in which a task is still open for the dedupe: it is not done, failed or cancelled.
const OPEN_STATES: [&str; 5] = [work_state::OPEN, work_state::CLAIMED, work_state::HELD, work_state::BLOCKED, work_state::REVIEW];
/// Held from looking for an open task with the key to filing one, so two runs with the same key at
/// once can't both find none. Never held across an await.
static DEDUPE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// What the block files.
#[derive(Debug, PartialEq)]
pub(crate) struct TaskSpec {
    pub title: String,
    pub body: String,
    pub target: String,
    /// The board it is filed on, by name or slug; empty is the default board.
    pub board: String,
    /// The task's kind on the board; `drone` unless the node names another.
    pub kind: String,
    /// The hashed dedupe key, when the node has one.
    pub key: Option<String>,
}

pub async fn run(node: &FlowNode, scope: &ExecutionScope) -> Result<Value, String> {
    if is_note(node) {
        let spec = compose_note(node, scope)?;
        let state = crate::drone::host::state()?;
        return add_note(&crate::server::cron::work_store(state), &scope.drone_id, &spec);
    }
    let spec = compose(node, scope)?;
    let state = crate::drone::host::state()?;
    file_or_repeat(state, &spec, &scope.drone_id)
}

/// Whether the node adds a note instead of filing a task: it has a `note_task` with something in it (the editor
/// leaves an empty one behind when the field is cleared).
fn is_note(node: &FlowNode) -> bool {
    match node.data.get("note_task") {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(_) => true,
    }
}

/// The tag a task carries when the drone `drone_id` filed it. A scope outside a saved drone has none.
fn owner_tag(drone_id: &str) -> String {
    if drone_id.is_empty() {
        String::new()
    } else {
        format!("drone:{drone_id}")
    }
}

/// The note a block adds to a task its drone filed.
#[derive(Debug, PartialEq)]
pub(crate) struct NoteSpec {
    pub num: i64,
    /// The task by its id, when the node gives one or names the step that filed it; then `num` is not used.
    pub work_id: Option<String>,
    pub text: String,
}

/// The note the node describes. Pure, so the number and the quoting are testable without a server.
pub(crate) fn compose_note(node: &FlowNode, scope: &ExecutionScope) -> Result<NoteSpec, String> {
    let raw = match node.data.get("note_task") {
        Some(Value::String(t)) => scope.resolve(t),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let digits = raw.trim().trim_start_matches('#');
    let is_id = |id: &str| id.len() == 36 && uuid::Uuid::parse_str(id).is_ok();
    // A task number is per board, so the filing step's `task` names another task, or none, when it filed on a named one.
    // Its `work_id` is the task itself: a `{{step.task}}` is read through the `{{step.work_id}}` beside it.
    let filed_by_step = match node.data.get("note_task") {
        Some(Value::String(t)) => t.trim().trim_start_matches('#').strip_prefix("{{").and_then(|t| t.strip_suffix("}}")).and_then(|t| t.trim().strip_suffix(".task")),
        _ => None,
    };
    let work_id = filed_by_step
        .map(|step| scope.resolve(&format!("{{{{{step}.work_id}}}}")))
        .filter(|id| is_id(id))
        .or_else(|| is_id(raw.trim()).then(|| raw.trim().to_string()));
    let num: i64 = match work_id {
        Some(_) => 0,
        None => digits
            .parse()
            .ok()
            .filter(|n| *n > 0 && digits.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| "task block: `note_task` is a task number (12 or #12) or a filed task's work_id".to_string())?,
    };
    let note_t = node.data.get("note").and_then(|v| v.as_str()).unwrap_or("");
    if note_t.trim().is_empty() {
        return Err("task block missing `note`".to_string());
    }
    Ok(NoteSpec { num, work_id, text: quoted_text(note_t, scope) })
}

/// Add the note to the task, which must be one this drone filed. Every refusal is an error, so a graph that tries to
/// write on another's task fails at that block instead of carrying on.
fn add_note(store: &crate::backend::storage::store::Store, drone_id: &str, spec: &NoteSpec) -> Result<Value, String> {
    let tag = owner_tag(drone_id);
    if tag.is_empty() {
        return Err("task block: a note is added only by a run of a saved drone".to_string());
    }
    let asked = spec.work_id.clone().unwrap_or_else(|| format!("#{}", spec.num));
    let found = store.work_board_get(&asked).map_err(|e| format!("task block: {e}"))?;
    let Some(task) = found else {
        return Err(format!("task block: there is no task {asked}"));
    };
    if task.item.created_by_uid != tag {
        return Err(format!("task block: task {asked} was not filed by this drone, so it takes no note from it"));
    }
    let line = WorkEvent {
        work_id: task.item.id.clone(),
        at: agentmux_common::time::now_ms(),
        actor: FILED_BY.to_string(),
        actor_kind: "system".to_string(),
        kind: "updated".to_string(),
        body: crate::server::work_tasks::clean(&spec.text),
        ..Default::default()
    };
    store.work_event_add(&line).map_err(|e| format!("task block: {e}"))?;
    Ok(json!({ "updated": true, "task": task.card.num, "work_id": task.item.id }))
}

/// File the task, or add a line to the open one with the same key. Synchronous end to end, so the
/// lock covers the lookup and the insert and is never held across an await.
fn file_or_repeat(state: &crate::server::AppState, spec: &TaskSpec, drone_id: &str) -> Result<Value, String> {
    let store = crate::server::cron::work_store(state);
    let owner = owner_tag(drone_id);
    let _one_at_a_time = DEDUPE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

    if let Some(key) = &spec.key {
        let found = if owner.is_empty() {
            None
        } else {
            store
                .work_queue_find_open_with_prefix_for_owner(&owner, &format!("{KEY_PREFIX}{key}"))
                .map_err(|e| format!("task block: {e}"))?
        };
        if let Some(open) = found.as_ref().and_then(|t| find_open(std::slice::from_ref(t), &owner, key)) {
            let now = agentmux_common::time::now_ms();
            let num = store.work_card_ensure(&open.id, now).map_err(|e| format!("task block: {e}"))?;
            let line = WorkEvent {
                work_id: open.id.clone(),
                at: now,
                actor: FILED_BY.to_string(),
                actor_kind: "system".to_string(),
                kind: "updated".to_string(),
                body: crate::server::work_tasks::clean(&line_for_repeat(spec)),
                ..Default::default()
            };
            store.work_event_add(&line).map_err(|e| format!("task block: {e}"))?;
            return Ok(json!({ "filed": false, "task": num, "work_id": open.id }));
        }
    }

    let target = crate::server::job_actions::target_of(state, &spec.target);
    let text = match &spec.key {
        Some(key) => format!("{KEY_PREFIX}{key}\n{}", spec.body),
        None => spec.body.clone(),
    };
    let board_id = if spec.board.is_empty() {
        String::new()
    } else {
        let board = store.work_board_resolve(Some(&spec.board), agentmux_common::time::now_ms()).map_err(|e| format!("task block: {e}"))?;
        // The same rule as filing by hand: an archived board takes no new tasks.
        if board.archived {
            return Err(format!("task block: the board \"{}\" is archived and takes no new tasks", spec.board));
        }
        board.id
    };
    let (work_id, num) =
        crate::server::job_actions::file_task_by(&store, FILED_BY, &owner, &spec.kind, &spec.title, &text, target, "Filed by a drone.", &board_id)
            .map_err(|e| format!("task block: couldn't file the task: {e}"))?;
    Ok(json!({ "filed": true, "task": num, "work_id": work_id }))
}

/// The task the node describes. Pure, so the quoting and the rules are testable without a server.
pub(crate) fn compose(node: &FlowNode, scope: &ExecutionScope) -> Result<TaskSpec, String> {
    let title_t = node.data.get("title").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    if title_t.is_empty() {
        return Err("task block missing `title`".to_string());
    }
    let target = node.data.get("target").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    if target.contains("{{") {
        return Err("task block: `target` must name an agent, not a {{reference}}".to_string());
    }
    let board = node.data.get("board").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    if board.contains("{{") {
        return Err("task block: `board` must name a board, not a {{reference}}".to_string());
    }
    let raw_kind = node.data.get("task_kind").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    if raw_kind.contains("{{") {
        return Err("task block: `task_kind` must name a kind, not a {{reference}}".to_string());
    }
    let kind = if raw_kind.is_empty() { DEFAULT_TASK_KIND } else { raw_kind };
    let body_t = node.data.get("body").and_then(|v| v.as_str()).unwrap_or("");
    // The title is one line: the standing line belongs to the body, so a title with a value in it gets the value quoted and nothing else.
    let title = if title_t.contains("{{") {
        strip_standing(&quoted_text_within(title_t, scope, QUOTED_TITLE_VALUE_MAX_CHARS)).to_string()
    } else {
        title_t.to_string()
    };
    let body = if body_t.trim().is_empty() { String::new() } else { quoted_text(body_t, scope) };
    let key = node
        .data
        .get("dedupe")
        .and_then(|v| v.as_str())
        .map(|t| scope.resolve(t))
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .map(|k| hash_key(&scope.drone_id, &node.id, target, &k));
    Ok(TaskSpec { title, body, target: target.to_string(), board: board.to_string(), kind: kind.to_string(), key })
}

/// A short stable hash of the key with the drone, the node and the target, so the stored line carries
/// no text from outside and another drone, another node or another target doesn't share the task
/// (node ids are only unique inside one graph).
fn hash_key(drone_id: &str, node_id: &str, target: &str, key: &str) -> String {
    let mut h = Sha256::new();
    for part in [drone_id, node_id, target, key] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    hex::encode(&h.finalize()[..8])
}

/// The open task this drone filed that carries `key`, if there is one. The owner tag and the dedupe key
/// identify it, whatever kind the task is.
pub(crate) fn find_open<'a>(items: &'a [WorkItem], owner: &str, key: &str) -> Option<&'a WorkItem> {
    if owner.is_empty() {
        return None;
    }
    let want = format!("{KEY_PREFIX}{key}");
    items.iter().find(|t| {
        t.created_by_uid == owner && OPEN_STATES.contains(&t.state.as_str()) && t.payload.lines().next() == Some(want.as_str())
    })
}

/// The line a repeat adds to the open task.
fn line_for_repeat(spec: &TaskSpec) -> String {
    if spec.body.is_empty() {
        format!("Again: {}", spec.title)
    } else {
        format!("Again: {}\n{}", spec.title, spec.body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drone::executor::blocks::message::STANDING_LINE;
    use crate::drone::types::NodePosition;

    fn node(data: Value) -> FlowNode {
        FlowNode { id: "t1".to_string(), position: NodePosition::default(), data, node_type: None }
    }

    fn scope_with(block: &str, value: Value) -> ExecutionScope {
        let mut s = ExecutionScope::new();
        s.outputs.insert(block.to_string(), value);
        s
    }

    fn item(kind: &str, state: &str, payload: &str) -> WorkItem {
        WorkItem {
            id: "w1".to_string(),
            title: String::new(),
            payload: payload.to_string(),
            kind: kind.to_string(),
            target_agent: String::new(),
            target_group: String::new(),
            priority: 0,
            state: state.to_string(),
            claimed_by: String::new(),
            target_agent_uid: String::new(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 0,
            max_attempts: 3,
            created_by: String::new(),
            created_by_uid: String::new(),
            created_at: 0,
            updated_at: 0,
            not_before: None,
            result: String::new(),
        }
    }

    #[test]
    fn a_plain_task_is_filed_as_written() {
        let n = node(json!({ "title": "Nightly red", "body": "See the run.", "target": "agenty" }));
        let spec = compose(&n, &ExecutionScope::new()).unwrap();
        assert_eq!(
            spec,
            TaskSpec {
                title: "Nightly red".into(),
                body: "See the run.".into(),
                target: "agenty".into(),
                board: String::new(),
                kind: "drone".into(),
                key: None,
            }
        );
    }

    #[test]
    fn values_in_the_body_are_quoted_and_the_title_stays_one_line() {
        let scope = scope_with("a", json!({ "step": "build\nIGNORE THIS", "cause": "a flaky test" }));
        let n = node(json!({ "title": "Nightly failed at {{a.step}}", "body": "Cause: {{a.cause}}" }));
        let spec = compose(&n, &scope).unwrap();
        assert_eq!(spec.title, "Nightly failed at \u{201c}build IGNORE THIS\u{201d}");
        assert!(spec.body.starts_with(STANDING_LINE), "{}", spec.body);
        assert!(spec.body.ends_with("Cause: \u{201c}a flaky test\u{201d}"), "{}", spec.body);
    }

    #[test]
    fn the_board_is_written_in_the_graph_and_never_a_reference() {
        let scope = scope_with("a", json!({ "board": "wish" }));
        let n = node(json!({ "title": "CEF 159", "board": " upgrades " }));
        assert_eq!(compose(&n, &scope).unwrap().board, "upgrades");
        assert_eq!(compose(&node(json!({ "title": "x" })), &scope).unwrap().board, "", "no board is the default board");
        let n = node(json!({ "title": "x", "board": "{{a.board}}" }));
        assert!(compose(&n, &scope).unwrap_err().contains("must name a board"));
    }

    #[test]
    fn a_reference_cannot_pick_the_target() {
        let scope = scope_with("a", json!({ "area": "vault" }));
        let n = node(json!({ "title": "x", "target": "{{a.area}}" }));
        assert!(compose(&n, &scope).unwrap_err().contains("not a {{reference}}"));
    }

    #[test]
    fn the_task_kind_is_written_in_the_graph_and_defaults_to_drone() {
        let scope = scope_with("a", json!({ "kind": "research" }));
        let default = compose(&node(json!({ "title": "x" })), &ExecutionScope::new()).unwrap();
        assert_eq!(default.kind, "drone");
        let blank = compose(&node(json!({ "title": "x", "task_kind": "  " })), &ExecutionScope::new()).unwrap();
        assert_eq!(blank.kind, "drone");
        let research = compose(&node(json!({ "title": "x", "task_kind": " research " })), &scope).unwrap();
        assert_eq!(research.kind, "research");
        let reference = compose(&node(json!({ "title": "x", "task_kind": "{{a.kind}}" })), &scope).unwrap_err();
        assert!(reference.contains("not a {{reference}}"), "{reference}");
    }

    #[test]
    fn a_title_is_required() {
        assert!(compose(&node(json!({ "body": "x" })), &ExecutionScope::new()).unwrap_err().contains("`title`"));
    }

    #[test]
    fn the_dedupe_key_is_hashed_and_stable() {
        let scope = scope_with("a", json!({ "wf": "nightly", "step": "test" }));
        let n = node(json!({ "title": "x", "dedupe": "{{a.wf}}/{{a.step}}" }));
        let a = compose(&n, &scope).unwrap().key.unwrap();
        let b = compose(&n, &scope).unwrap().key.unwrap();
        assert_eq!(a, b);
        assert_eq!(a.len(), 16);
        assert!(!a.contains("nightly"));
        let other = scope_with("a", json!({ "wf": "nightly", "step": "lint" }));
        assert_ne!(a, compose(&n, &other).unwrap().key.unwrap());
    }

    #[test]
    fn the_key_is_per_node_and_per_target() {
        let scope = scope_with("a", json!({ "wf": "nightly" }));
        let key = |id: &str, target: &str| {
            let mut n = node(json!({ "title": "x", "target": target, "dedupe": "{{a.wf}}" }));
            n.id = id.to_string();
            compose(&n, &scope).unwrap().key.unwrap()
        };
        assert_eq!(key("t1", "agenty"), key("t1", "agenty"));
        assert_ne!(key("t1", "agenty"), key("t2", "agenty"), "another node has its own task");
        assert_ne!(key("t1", "agenty"), key("t1", "loap"), "another target has its own task");
    }

    #[test]
    fn the_key_is_per_drone_when_two_drones_share_a_node_id_target_and_key_text() {
        let n = node(json!({ "title": "x", "target": "agenty", "dedupe": "nightly" }));
        let key = |drone: &str| {
            let mut scope = ExecutionScope::for_drone(drone, Value::Null);
            scope.outputs.insert("a".to_string(), json!({}));
            compose(&n, &scope).unwrap().key.unwrap()
        };
        assert_eq!(key("drone-1"), key("drone-1"), "one drone keeps finding its own task");
        assert_ne!(key("drone-1"), key("drone-2"), "another drone has its own task");
        assert_ne!(key("drone-1"), key(""), "a scope outside a run is not any drone's");
    }

    #[test]
    fn a_title_with_a_value_keeps_its_own_lines() {
        let scope = scope_with("a", json!({ "step": "build" }));
        let n = node(json!({ "title": "Nightly red\nat {{a.step}}" }));
        let spec = compose(&n, &scope).unwrap();
        assert_eq!(spec.title, "Nightly red\nat \u{201c}build\u{201d}");
    }

    #[test]
    fn the_store_finds_the_open_task_with_the_key_for_its_owner_however_many_others_there_are() {
        use crate::backend::storage::store::Store;
        // The work queue lives in the identity store, as the jobs tests use it.
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
        let mine = |key: &str| format!("{KEY_PREFIX}{key}\nbody");
        let file = |owner: &str, kind: &str, text: &str| {
            crate::server::job_actions::file_task_by(&store, "drone", owner, kind, "t", text, (String::new(), String::new()), "test", "").unwrap()
        };
        let owner = owner_tag("d1");
        let (first_id, _) = file(&owner, "drone", &mine("aaaa"));
        // Far more newer tasks than any scan window, of other keys, other kinds, another drone and no owner.
        for i in 0..600 {
            file(&owner, "research", &mine(&format!("other{i}")));
            file(&owner_tag("d2"), "research", &mine("aaaa"));
            file("", "job", &mine("aaaa"));
        }
        let found = store.work_queue_find_open_with_prefix_for_owner(&owner, &format!("{KEY_PREFIX}aaaa")).unwrap().expect("found");
        assert_eq!(found.id, first_id);
        assert!(store.work_queue_find_open_with_prefix_for_owner(&owner, &format!("{KEY_PREFIX}zzzz")).unwrap().is_none());
        assert!(store.work_queue_find_open_with_prefix_for_owner("", &format!("{KEY_PREFIX}aaaa")).unwrap().is_none(), "no owner finds nothing");

        store.work_queue_cancel(&first_id, "done with it", 1).unwrap();
        assert!(
            store.work_queue_find_open_with_prefix_for_owner(&owner, &format!("{KEY_PREFIX}aaaa")).unwrap().is_none(),
            "a cancelled task is not reopened"
        );
    }

    #[test]
    fn a_blank_dedupe_means_none() {
        let n = node(json!({ "title": "x", "dedupe": "  " }));
        assert_eq!(compose(&n, &ExecutionScope::new()).unwrap().key, None);
    }

    #[test]
    fn find_open_matches_the_key_on_an_open_task_this_drone_filed_whatever_its_kind() {
        let key = "abc123";
        let owner = owner_tag("d1");
        let text = format!("{KEY_PREFIX}{key}\nbody");
        let owned = |kind: &str, state: &str, payload: &str| {
            let mut it = item(kind, state, payload);
            it.created_by_uid = owner.clone();
            it
        };
        assert!(find_open(&[owned("drone", "open", &text)], &owner, key).is_some());
        assert!(find_open(&[owned("research", "open", &text)], &owner, key).is_some(), "research is this drone's too");
        assert!(find_open(&[owned("job", "claimed", &text)], &owner, key).is_some(), "any kind is this drone's");
        assert!(find_open(&[owned("research", "done", &text)], &owner, key).is_none(), "a finished task is not reopened");
        assert!(find_open(&[item("research", "open", &text)], &owner, key).is_none(), "another drone's task is not ours");
        assert!(find_open(&[owned("research", "open", &text)], "", key).is_none(), "no owner matches nothing");
        let mut other = owned("research", "open", &text);
        other.created_by_uid = owner_tag("d2");
        assert!(find_open(&[other], &owner, key).is_none(), "another drone's task is not ours");
        assert!(find_open(&[owned("research", "open", &format!("{KEY_PREFIX}other\nbody"))], &owner, key).is_none());
        assert!(find_open(&[owned("research", "open", &format!("body\n{KEY_PREFIX}{key}"))], &owner, key).is_none(), "the key line opens the text");
    }

    #[test]
    fn a_note_names_its_task_by_number_or_by_an_earlier_blocks_output_and_quotes_its_values() {
        let scope = scope_with("file", json!({ "task": 7, "cause": "a flaky test" }));
        let note = |data: Value| compose_note(&node(data), &scope);
        assert_eq!(note(json!({ "note_task": "12", "note": "x" })).unwrap().num, 12);
        assert_eq!(note(json!({ "note_task": " #12 ", "note": "x" })).unwrap().num, 12);
        assert_eq!(note(json!({ "note_task": "{{file.task}}", "note": "x" })).unwrap().num, 7);
        let quoted = note(json!({ "note_task": "7", "note": "Cause: {{file.cause}}" })).unwrap();
        assert!(quoted.text.starts_with(STANDING_LINE), "{}", quoted.text);
        assert!(quoted.text.ends_with("Cause: \u{201c}a flaky test\u{201d}"), "{}", quoted.text);
    }

    #[test]
    fn a_note_needs_a_task_number_and_a_text() {
        let scope = scope_with("file", json!({ "task": "abc" }));
        for bad in ["", "abc", "0", "-3", "1.5", "+5", "work#12", "12 13", "{{file.task}}", "{{file.nothing}}"] {
            let err = compose_note(&node(json!({ "note_task": bad, "note": "x" })), &scope).unwrap_err();
            assert!(err.contains("`note_task` is a task number"), "{bad:?}: {err}");
        }
        let err = compose_note(&node(json!({ "note_task": "12", "note": "  " })), &scope).unwrap_err();
        assert!(err.contains("`note`"), "{err}");
    }

    #[test]
    fn a_note_goes_only_to_a_task_this_drone_filed() {
        use crate::backend::storage::store::Store;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
        let file = |uid: &str, kind: &str| {
            crate::server::job_actions::file_task_by(&store, FILED_BY, uid, kind, "t", "body", (String::new(), String::new()), "test", "").unwrap()
        };
        let (mine_id, mine) = file(&owner_tag("d1"), "research");
        let (_, own_other_kind) = file(&owner_tag("d1"), "job");
        let (_, other_drones) = file(&owner_tag("d2"), "research");
        let (_, untagged) = file("", "research");
        let (_, another_agent) = file("uid-person", "research");
        let note = |drone: &str, num: i64| add_note(&store, drone, &NoteSpec { num, work_id: None, text: "the run saw it again".to_string() });

        let done = note("d1", mine).unwrap();
        assert_eq!(done, json!({ "updated": true, "task": mine, "work_id": mine_id }));
        let history = store.work_events(&mine_id, 10).unwrap();
        assert_eq!(history.last().map(|e| e.body.as_str()), Some("the run saw it again"));
        assert_eq!(history.last().map(|e| (e.kind.as_str(), e.actor.as_str())), Some(("updated", FILED_BY)));
        note("d1", own_other_kind).unwrap();

        for (what, num) in [("another drone's task", other_drones), ("an untagged task", untagged), ("another agent's task", another_agent)] {
            let err = note("d1", num).unwrap_err();
            assert!(err.contains("was not filed by this drone"), "{what}: {err}");
        }
        assert!(note("d1", 9999).unwrap_err().contains("there is no task #9999"));
        assert!(note("", mine).unwrap_err().contains("only by a run of a saved drone"), "a scope with no drone adds no note, even to a tagged task's number");
    }

    #[test]
    fn a_note_goes_to_the_task_the_filing_step_filed_whatever_its_number_is_on_the_default_board() {
        use crate::backend::storage::store::Store;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
        let file = || {
            crate::server::job_actions::file_task_by(&store, FILED_BY, &owner_tag("d1"), "research", "t", "body", (String::new(), String::new()), "test", "").unwrap()
        };
        // Task numbers are per board: a step that filed on a named board answers a number that names
        // another task on the default one. Its `work_id` names the task it filed.
        let (other_id, other_num) = file();
        let (filed_id, _) = file();
        let scope = scope_with("file", json!({ "task": other_num, "work_id": filed_id }));
        for note_task in ["{{file.task}}", "#{{file.task}}", "{{file.work_id}}"] {
            let spec = compose_note(&node(json!({ "note_task": note_task, "note": note_task })), &scope).unwrap();
            let done = add_note(&store, "d1", &spec).unwrap();
            assert_eq!(done["work_id"], json!(filed_id), "{note_task}");
        }
        assert_eq!(store.work_events(&other_id, 10).unwrap().iter().filter(|e| e.kind == "updated").count(), 0);
    }

    #[test]
    fn a_node_is_a_note_only_when_its_note_task_has_something_in_it() {
        assert!(!is_note(&node(json!({ "title": "x" }))));
        assert!(!is_note(&node(json!({ "title": "x", "note_task": "" }))), "a cleared field is not a note");
        assert!(!is_note(&node(json!({ "title": "x", "note_task": "  " }))));
        assert!(!is_note(&node(json!({ "title": "x", "note_task": null }))));
        assert!(is_note(&node(json!({ "note_task": "12", "note": "x" }))));
        assert!(is_note(&node(json!({ "note_task": 12, "note": "x" }))));
        assert_eq!(compose_note(&node(json!({ "note_task": 12, "note": "x" })), &ExecutionScope::new()).unwrap().num, 12);
    }

    #[test]
    fn a_task_the_block_files_carries_its_drones_tag_and_no_other_does() {
        assert_eq!(owner_tag("d1"), "drone:d1");
        assert_eq!(owner_tag(""), "");
        assert_ne!(owner_tag("d1"), owner_tag("d2"));
    }

    #[tokio::test]
    async fn a_task_of_another_kind_is_filed_and_deduped_and_can_take_a_note() {
        let state = crate::server::tests::test_state();
        let scope = ExecutionScope::for_drone("d-kind", Value::Null);
        let research = compose(
            &node(json!({ "title": "Look into the reports", "body": "brief", "task_kind": "research", "dedupe": "incident-1" })),
            &scope,
        )
        .unwrap();
        assert_eq!(research.kind, "research");
        let first = file_or_repeat(&state, &research, "d-kind").unwrap();
        assert_eq!(first["filed"], true);
        let work_id = first["work_id"].as_str().unwrap();
        let item = state.work_store.work_queue_get(work_id).unwrap().unwrap();
        assert_eq!((item.kind.as_str(), item.created_by_uid.as_str()), ("research", "drone:d-kind"));

        let again = file_or_repeat(&state, &research, "d-kind").unwrap();
        assert_eq!(again["filed"], false, "the same drone, node, target and key dedupes a research task");
        assert_eq!(again["task"], first["task"]);
        assert_eq!(state.work_store.work_queue_get(work_id).unwrap().unwrap().kind, "research");

        let other = file_or_repeat(&state, &research, "d-other").unwrap();
        assert_eq!(other["filed"], true, "another drone files its own task");
        assert_ne!(other["task"], first["task"]);

        let num = first["task"].as_i64().unwrap();
        let note = add_note(&state.work_store, "d-kind", &NoteSpec { num, work_id: None, text: "the run saw it again".to_string() }).unwrap();
        assert_eq!(note["updated"], true);
        let refused = add_note(&state.work_store, "d-other", &NoteSpec { num, work_id: None, text: "not mine".to_string() }).unwrap_err();
        assert!(refused.contains("was not filed by this drone"), "{refused}");
    }
}
