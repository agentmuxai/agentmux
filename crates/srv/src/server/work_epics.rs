// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Epics through the `Tasks` tool: `kind: "epic"`, the `epic` field, `get`, `list` and `edit` of `E3`, and the
//! line a claim adds, and the person's moves in the Kanban (docs/specs/SPEC_KANBAN_EPICS_2026_12_31.md).
//! The store says who sees an epic ([`EpicReader`]); who may change one is here.

use axum::http::StatusCode;
use axum::response::Json;
use serde_json::{json, Map, Value};

use agentmux_common::time::now_ms;

use crate::backend::agent_seat::FOREMAN_ROLE;
use crate::backend::reactive::sanitize::sanitize_text;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_epics::{epic_num, epic_ref, Epic, EpicReader, NewEpic};
use crate::backend::storage::work_queue::work_state;
use crate::backend::storage::StoreError;

use super::caller::Caller;
use super::work_queue::EnqueueRequest;
use super::work_tasks::{payload_text, text_too_long};
use super::AppState;

type Reply = (StatusCode, Json<Value>);

/// The history's name and actor kind for the person's own moves.
const OPERATOR: &str = "operator";

/// The asking agent's id and UID, as [`asker`] gives them; none is the person's own side, which sees every epic.
pub(super) type Who = Option<(String, String)>;

/// Who asks, for epics. A token's agent that isn't running (starting, stopping, no pane) is that agent by its UID,
/// never the person.
pub(super) fn asker(state: &AppState, caller: Option<&Caller>) -> Who {
    super::work_tasks::viewer(state, caller).or_else(|| Some((String::new(), caller?.uid()?.to_string())))
}

/// The most held tasks looked through for a follow-up's epic.
const HELD_LIMIT: usize = 500;
/// How many "done when" points an epic has, and how long one is: a task's limits.
const POINTS: usize = 5;
const POINT_CHARS: usize = 200;

fn reader<'a>(state: &AppState, who: &'a Who) -> EpicReader<'a> {
    match who {
        Some((id, uid)) if leads(state, uid) => EpicReader::Leader { id, uid },
        Some((id, uid)) => EpicReader::Agent { id, uid },
        None => EpicReader::Person,
    }
}

fn refuse(status: StatusCode, why: impl Into<String>) -> Reply {
    (status, Json(json!({ "error": why.into() })))
}

/// Also the answer for an epic the asker must not learn of.
fn no_epic(num: i64) -> Reply {
    refuse(StatusCode::NOT_FOUND, format!("no epic {}", epic_ref(num)))
}

fn unread(e: impl std::fmt::Display) -> Reply {
    refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("the epics could not be read: {e}"))
}

/// Foremen and leaders, by the seat on the agent's definition.
fn leads(state: &AppState, uid: &str) -> bool {
    !uid.is_empty() && state.mstore.agent_seat_get(uid).is_some_and(|s| s.role == "leader" || s.role == FOREMAN_ROLE)
}

fn owns(epic: &Epic, (id, uid): (&str, &str)) -> bool {
    (!uid.is_empty() && epic.owner_uid == uid) || (!id.is_empty() && epic.owner.eq_ignore_ascii_case(id))
}

fn sentences(given: Option<&[Value]>) -> Result<Vec<String>, String> {
    let given = given.unwrap_or_default();
    let points: Vec<String> = given.iter().filter_map(|v| v.as_str()).map(|s| sanitize_text(s.trim())).filter(|s| !s.is_empty()).collect();
    if given.iter().any(|v| !v.is_string()) || points.len() > POINTS || points.iter().any(|p| p.chars().count() > POINT_CHARS) {
        return Err(format!("done_when of an epic: at most {POINTS} sentences of at most {POINT_CHARS} characters"));
    }
    Ok(points)
}

/// A name as stored: on one line, because it is added to other agents' `claim` and `get` answers, and no longer
/// than a task's title.
fn one_line(what: &str, text: &str) -> Result<String, String> {
    let text = sanitize_text(text.trim());
    if text.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
        return Err(format!("{what} is one line"));
    }
    match text_too_long(what, &text) {
        Some(why) => Err(why),
        None => Ok(text),
    }
}

fn epic_name(text: &str) -> Result<String, String> {
    let name = one_line("an epic's name", text)?;
    if name.is_empty() {
        return Err("an epic needs a name".into());
    }
    Ok(name)
}

/// An epic to make, its text cleaned and limited as a task's title and payload are.
fn new_epic(name: &str, goal: &str, done_when: Option<&[Value]>, owner: &str, owner_uid: &str) -> Result<NewEpic, String> {
    Ok(NewEpic {
        name: epic_name(name)?,
        goal: payload_text(goal)?,
        done_when: sentences(done_when)?,
        owner: one_line("an epic's owner", owner)?,
        owner_uid: one_line("an epic's owner", owner_uid)?,
    })
}

/// The answer when `enqueue` asks for an epic (`kind: "epic"`) and not for a task.
pub(super) fn filed_as_epic(state: &AppState, req: &EnqueueRequest, caller: Option<&Caller>, remote: bool) -> Option<Reply> {
    if !req.kind.trim().eq_ignore_ascii_case("epic") {
        return None;
    }
    Some(match remote {
        true => refuse(StatusCode::BAD_REQUEST, "an epic is made on this computer only"),
        false => create(state, req, caller),
    })
}

/// `Tasks enqueue` with `kind: "epic"`: the title is its name, the payload its goal, `target_agent` its owner.
fn create(state: &AppState, req: &EnqueueRequest, caller: Option<&Caller>) -> Reply {
    if caller.and_then(Caller::uid).is_some_and(|uid| !leads(state, uid)) {
        return refuse(StatusCode::FORBIDDEN, "only a foreman or a leader makes an epic (the person: New epic in the Kanban)");
    }
    let task_only = req.after.len() + usize::from(req.first.is_some()) + usize::from(req.board.is_some()) + usize::from(req.hold);
    if task_only > 0 || req.epic.is_some() || !req.target_group.is_empty() {
        return refuse(StatusCode::BAD_REQUEST, "an epic has no board, group, after, first, hold or epic of its own");
    }
    let given = req.done_when.as_deref();
    let new = match new_epic(&req.title, &req.payload, given, &req.target_agent, &req.target_agent_uid) {
        Ok(new) => new,
        Err(why) => return refuse(StatusCode::BAD_REQUEST, why),
    };
    let who = asker(state, caller);
    let by = who.map(|(id, _)| id).filter(|id| !id.is_empty()).unwrap_or_else(|| req.created_by.clone());
    let now = now_ms();
    let epic = match state.work_store.work_epic_create(&new, &by, now) {
        Ok(e) => e,
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("the epic was not made: {e}")),
    };
    note(state, epic.num, &by, "agent", "created", &epic.name, now);
    super::work_queue::publish_changed(state);
    let named = epic_ref(epic.num);
    (StatusCode::OK, Json(json!({ "id": named, "ref": named, "epic": named, "name": epic.name })))
}

fn note(state: &AppState, num: i64, actor: &str, actor_kind: &str, kind: &str, body: &str, now: i64) {
    if let Err(e) = state.work_store.work_epic_event(num, actor, actor_kind, kind, body, now) {
        tracing::warn!(epic = num, error = %e, "kanban: an epic's history line was not kept");
    }
}

/// Which epic a filing goes into, decided before the task exists.
pub(super) struct Joins {
    num: Option<i64>,
    /// The epics could not be read, so a follow-up may be missing from its own.
    unread: bool,
}

pub(super) fn wanted(
    state: &AppState,
    asked: Option<&str>,
    caller: Option<&Caller>,
    remote: bool,
    board_id: &str,
) -> Result<Joins, String> {
    let none = Joins { num: None, unread: false };
    let asked = asked.map(str::trim).filter(|a| !a.is_empty());
    if remote {
        return match asked {
            Some(a) if !a.eq_ignore_ascii_case("none") => Err("a task filed from another computer can't join an epic".to_string()),
            _ => Ok(none),
        };
    }
    let who = asker(state, caller);
    let now = now_ms();
    match asked {
        Some(a) if a.eq_ignore_ascii_case("none") => Ok(none),
        Some(a) => {
            let num = epic_num(a).ok_or("epic: an epic's ref like E3, or \"none\"")?;
            let seen = state.work_store.work_epic_for(num, reader(state, &who), now).map_err(|e| format!("the epics could not be read: {e}"))?;
            match seen {
                None => Err(format!("no epic {}", epic_ref(num))),
                Some(s) if s.epic.state != "open" => Err(format!("{} is closed", s.epic_ref)),
                Some(_) => Ok(Joins { num: Some(num), unread: false }),
            }
        }
        None => Ok(follow_up(state, &who, board_id, now)),
    }
}

/// A task filed by an agent goes into the epic of the tasks it holds on that board, when those that are in an epic are
/// all in one.
fn follow_up(state: &AppState, who: &Who, board_id: &str, now: i64) -> Joins {
    let Some((id, uid)) = who else { return Joins { num: None, unread: false } };
    let held = [work_state::CLAIMED, work_state::BLOCKED].into_iter().try_fold(Vec::new(), |mut held, s| {
        for item in state.work_store.work_queue_list(s, HELD_LIMIT)? {
            let mine = if item.claimed_by_uid.is_empty() || uid.is_empty() {
                item.claimed_by.eq_ignore_ascii_case(id)
            } else {
                &item.claimed_by_uid == uid
            };
            if mine {
                held.push(item.id);
            }
        }
        Ok::<_, StoreError>(held)
    });
    match held.and_then(|held| state.work_store.work_epic_for_follow_up(&held, board_id, reader(state, who), now)) {
        Ok(num) => Joins { num, unread: false },
        Err(e) => {
            tracing::warn!(error = %e, "kanban: a follow-up's epic could not be read");
            Joins { num: None, unread: true }
        }
    }
}

impl Joins {
    /// Put the filed tasks in the epic and say so on the answer.
    pub(super) fn put(&self, state: &AppState, ids: &[&str], caller: Option<&Caller>, body: &mut Value) {
        if self.unread {
            body["epic_error"] = json!("the epics could not be read, so this task joined none; set it with edit");
        }
        let Some(num) = self.num else { return };
        let who = asker(state, caller);
        let actor = who.as_ref().map(|(id, _)| id.as_str()).filter(|id| !id.is_empty()).unwrap_or("agentmux");
        let now = now_ms();
        for id in ids {
            if let Err(e) = state.work_store.work_epic_add_task(num, id, now) {
                body["epic_error"] = json!(format!("filed, but not put in {}: {e}", epic_ref(num)));
                return;
            }
            note(state, num, actor, "agent", "task_added", id, now);
        }
        // On a board the filer doesn't see, the epic is no longer theirs to hear of.
        if let Some(first) = ids.first() {
            add_line(state, first, &who, body);
        }
        if let Some(said) = owner_lost(state, num) {
            body["epic_note"] = json!(said);
        }
        super::work_queue::publish_changed(state);
    }
}

/// For whoever put a task in an epic when its owner can't see that task's board: the epic is then gone for them.
fn owner_lost(state: &AppState, num: i64) -> Option<String> {
    let now = now_ms();
    let epic = state.work_store.work_epic_for(num, EpicReader::Person, now).ok()??.epic;
    if epic.owner.is_empty() && epic.owner_uid.is_empty() {
        return None;
    }
    let owner = Some((epic.owner, epic.owner_uid));
    let seen = state.work_store.work_epic_for(num, reader(state, &owner), now).ok()?;
    let named = epic_ref(num);
    seen.is_none().then(|| format!("{named} now has a task on a board its owner can't see, so the owner no longer sees it"))
}

/// `Part of E3: <name>` on a task's `claim` and `get`, for an asker who sees the epic.
pub(super) fn add_line(state: &AppState, work_id: &str, who: &Who, body: &mut Value) {
    match state.work_store.work_epic_line(work_id, reader(state, who), now_ms()) {
        Ok(Some(line)) => body["epic"] = json!(line),
        Ok(None) => {}
        Err(e) => {
            tracing::warn!(error = %e, "kanban: a task's epic could not be read");
            body["epic_error"] = json!("whether this task is in an epic could not be read");
        }
    }
}

/// `Tasks get E3`: the epic and its tasks.
pub(super) fn get(state: &AppState, num: i64, who: &Who) -> Reply {
    let seen = match state.work_store.work_epic_for(num, reader(state, who), now_ms()) {
        Ok(Some(s)) => s,
        Ok(None) => return no_epic(num),
        Err(e) => return unread(e),
    };
    let tasks: Vec<Value> = seen
        .task_ids
        .iter()
        .filter_map(|id| state.work_store.work_queue_get(id).ok().flatten())
        .map(|item| {
            let task_ref = super::work_tasks::ref_of(state, &item.id).map(|(r, _)| r);
            json!({ "ref": task_ref, "title": item.title, "state": item.state })
        })
        .collect();
    let mut v = serde_json::to_value(&seen).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.remove("task_ids");
        o.insert("tasks".into(), json!(tasks));
    }
    (StatusCode::OK, Json(v))
}

/// `Tasks list` with `epic`: `all` lists the epics the asker sees; `E3` is that one.
pub(super) fn list(state: &AppState, asked: &str, who: &Who) -> Reply {
    if let Some(num) = epic_num(asked) {
        return get(state, num, who);
    }
    if !asked.trim().eq_ignore_ascii_case("all") {
        return refuse(StatusCode::BAD_REQUEST, "epic: \"all\", or an epic's ref like E3");
    }
    match state.work_store.work_epics_for(reader(state, who), now_ms()) {
        Ok(epics) => {
            let epics: Vec<Value> = epics
                .iter()
                .map(|s| {
                    json!({ "ref": s.epic_ref, "name": s.epic.name, "owner": s.epic.owner, "state": s.epic.state,
                            "done": s.done, "doing": s.doing, "todo": s.todo })
                })
                .collect();
            (StatusCode::OK, Json(json!({ "epics": epics })))
        }
        Err(e) => unread(e),
    }
}

/// The Epics view's read: every epic, as the person sees them. An unread store is an error, never an empty list.
pub(crate) fn person_list(work: &Store) -> Result<Value, String> {
    let now = now_ms();
    let epics = work
        .work_epics_for(EpicReader::Person, now)
        .map_err(|e| format!("the epics could not be read: {e}"))?;
    Ok(json!({ "epics": epics, "now": now }))
}

/// **New epic** in the Kanban. `owner` is the typed agent's name and UID, both empty for none.
pub(crate) fn person_create(
    state: &AppState,
    name: &str,
    goal: &str,
    done_when: Option<&[Value]>,
    (owner, owner_uid): (String, String),
) -> Result<Value, String> {
    let new = new_epic(name, goal, done_when, &owner, &owner_uid)?;
    let now = now_ms();
    let epic = state.work_store.work_epic_create(&new, OPERATOR, now).map_err(|e| format!("the epic was not made: {e}"))?;
    note(state, epic.num, OPERATOR, OPERATOR, "created", &epic.name, now);
    Ok(json!({ "epic": epic_ref(epic.num) }))
}

/// The person takes one task out of its epic.
pub(crate) fn person_take_out(state: &AppState, task: &str) -> Result<Value, String> {
    let id = super::work_tasks::resolve_id(state, task);
    let unread = |e: StoreError| format!("the epics could not be read: {e}");
    let num = state.work_store.work_epic_of(&id).map_err(unread)?.ok_or("that task is in no epic")?;
    state.work_store.work_epic_remove_task(&id).map_err(|e| format!("the task was not taken out: {e}"))?;
    note(state, num, OPERATOR, OPERATOR, "task_removed", &id, now_ms());
    Ok(json!({ "id": id, "epic": "none" }))
}

/// What `edit` leaves for the usual move: the request without its epic part and what that part answered, or the
/// whole answer.
pub(super) enum Edited {
    Pass(Value, Option<Value>),
    Answer(StatusCode, Value),
}

/// The answer to the rest of an `edit` whose epic part was done: it says so, done or refused.
pub(super) fn after_move(rest: Result<Value, String>, moved: Option<Value>) -> Result<Value, String> {
    let Some(moved) = moved else { return rest };
    match rest {
        Ok(mut v) => {
            if let Some(o) = v.as_object_mut() {
                for key in ["epic", "epic_note"] {
                    if let Some(said) = moved.get(key) {
                        o.insert(key.to_string(), said.clone());
                    }
                }
            }
            Ok(v)
        }
        Err(e) => Err(format!("{e}. The task's epic was changed to {} all the same.", moved["epic"].as_str().unwrap_or("none"))),
    }
}

fn answered((status, Json(body)): Reply) -> Edited {
    Edited::Answer(status, body)
}

/// `Tasks edit` of an epic (`E3`), or of a task's `epic` field.
pub(super) fn edit(state: &AppState, body: Value, who: (&str, &str)) -> Edited {
    if body["action"] != "edit" {
        return Edited::Pass(body, None);
    }
    let id = match &body["id"] {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if let Some(num) = epic_num(&id) {
        return answered(edit_epic(state, num, &body, who));
    }
    let Some(mut fields) = body.as_object().cloned() else { return Edited::Pass(body, None) };
    let Some(epic) = fields.remove("epic") else { return Edited::Pass(body, None) };
    let (status, Json(answer)) = set_epic(state, &id, epic.as_str().unwrap_or_default(), who);
    if status != StatusCode::OK || !changes_more(&fields) {
        return Edited::Answer(status, answer);
    }
    Edited::Pass(Value::Object(fields), Some(answer))
}

fn changes_more(fields: &Map<String, Value>) -> bool {
    fields.iter().any(|(k, v)| !matches!(k.as_str(), "action" | "id" | "agent_id") && !(k == "text" && v == ""))
}

/// What an `edit` of an epic changes, cleaned. A bad field refuses the whole edit.
struct Changes {
    name: Option<String>,
    goal: Option<String>,
    done_when: Option<Vec<String>>,
}

fn changes(body: &Value) -> Result<Changes, String> {
    let taken = ["action", "id", "agent_id", "text", "title", "payload", "done_when"];
    if let Some(key) = body.as_object().and_then(|o| o.keys().find(|k| !taken.contains(&k.as_str()))) {
        return Err(format!("edit of an epic takes title, payload (its goal) and done_when, not {key}"));
    }
    let text = |k: &str| match body.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim()).filter(|s| !s.is_empty())),
        Some(_) => Err(format!("{k} of an epic is text")),
    };
    // Anything but a list would read as "no points" and erase them.
    let done_when = match body.get("done_when") {
        None | Some(Value::Null) => None,
        Some(Value::Array(points)) => Some(sentences(Some(points))?),
        Some(_) => return Err("done_when of an epic is a list of sentences".into()),
    };
    Ok(Changes {
        name: text("title")?.map(epic_name).transpose()?,
        goal: text("payload")?.map(payload_text).transpose()?,
        done_when,
    })
}

fn edit_epic(state: &AppState, num: i64, body: &Value, who: (&str, &str)) -> Reply {
    let now = now_ms();
    let asker = Some((who.0.to_string(), who.1.to_string()));
    let seen = match state.work_store.work_epic_for(num, reader(state, &asker), now) {
        Ok(Some(s)) => s,
        Ok(None) => return no_epic(num),
        Err(e) => return unread(e),
    };
    if !(owns(&seen.epic, who) || leads(state, who.1)) {
        return refuse(StatusCode::FORBIDDEN, "its owner, a foreman, a leader or the person edits an epic");
    }
    let new = match changes(body) {
        Ok(new) => new,
        Err(why) => return refuse(StatusCode::BAD_REQUEST, why),
    };
    if let Err(e) = state.work_store.work_epic_edit(num, new.name.as_deref(), new.goal.as_deref(), new.done_when.as_deref()) {
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("the epic was not changed: {e}"));
    }
    note(state, num, who.0, "agent", "edited", "", now);
    super::work_queue::publish_changed(state);
    (StatusCode::OK, Json(json!({ "id": epic_ref(num), "edited": true })))
}

const MAY_NOT_MOVE: &str = "you may not move this task between epics: its filer, its holder, an epic's owner, a foreman \
     or a leader may";

/// An epic's owner who neither filed nor holds the task: takes one out of an epic of theirs, and adds one that is in
/// no epic, or in another of theirs.
fn may_as_owner(
    state: &AppState,
    asker: &Who,
    who: (&str, &str),
    current: Option<i64>,
    target: Option<i64>,
) -> Result<bool, StoreError> {
    let mine = |num: i64| -> Result<bool, StoreError> {
        let seen = state.work_store.work_epic_for(num, reader(state, asker), now_ms())?;
        Ok(seen.is_some_and(|s| owns(&s.epic, who)))
    };
    let from = match current {
        Some(num) => mine(num)?,
        None => target.is_some(),
    };
    let to = match target {
        Some(num) => mine(num)?,
        None => true,
    };
    Ok(from && to)
}

/// Move a task into an epic, or out of one. Its owner, a foreman or a leader may; any other agent only for a
/// task it filed or holds.
fn set_epic(state: &AppState, task: &str, to: &str, who: (&str, &str)) -> Reply {
    let id = super::work_tasks::resolve_id(state, task);
    let item = match state.work_store.work_queue_get(&id) {
        Ok(Some(item)) => item,
        Ok(None) => return refuse(StatusCode::NOT_FOUND, "no such task"),
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("the task could not be read: {e}")),
    };
    let is_me = |name: &str, uid: &str| (!who.1.is_empty() && uid == who.1) || name.eq_ignore_ascii_case(who.0);
    let asker = Some((who.0.to_string(), who.1.to_string()));
    let visible = state.work_store.work_task_board(&id).map(|b| b.is_some_and(|(board, _)| board.visible_to(who.0, who.1)));
    if !matches!(visible, Ok(true)) {
        return refuse(StatusCode::NOT_FOUND, "no such task");
    }
    let its = is_me(&item.created_by, &item.created_by_uid) || is_me(&item.claimed_by, &item.claimed_by_uid);
    let now = now_ms();
    let target = match to.trim() {
        t if t.eq_ignore_ascii_case("none") => None,
        t => match epic_num(t) {
            Some(num) => Some(num),
            None => return refuse(StatusCode::BAD_REQUEST, "epic: an epic's ref like E3, or \"none\""),
        },
    };
    let current = match state.work_store.work_epic_of(&id) {
        Ok(c) => c,
        Err(e) => return unread(e),
    };
    // One refusal, whatever holds the task: an answer that differed for a task in a hidden epic would tell of it.
    if !(its || leads(state, who.1)) {
        match may_as_owner(state, &asker, who, current, target) {
            Ok(true) => {}
            Ok(false) => return refuse(StatusCode::FORBIDDEN, MAY_NOT_MOVE),
            Err(e) => return unread(e),
        }
    }
    if let Some(num) = target {
        match state.work_store.work_epic_for(num, reader(state, &asker), now) {
            Ok(Some(_)) => {}
            Ok(None) => return no_epic(num),
            Err(e) => return unread(e),
        }
    }
    let done = match target {
        Some(num) => state.work_store.work_epic_add_task(num, &id, now),
        None => state.work_store.work_epic_remove_task(&id).map(|_| ()),
    };
    if let Err(e) = done {
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("the task's epic was not changed: {e}"));
    }
    if current != target {
        if let Some(num) = current {
            note(state, num, who.0, "agent", "task_removed", &id, now);
        }
        if let Some(num) = target {
            note(state, num, who.0, "agent", "task_added", &id, now);
        }
    }
    super::work_queue::publish_changed(state);
    let mut answer = json!({ "id": id, "epic": target.map(epic_ref).unwrap_or_else(|| "none".to_string()) });
    if let Some(said) = target.and_then(|num| owner_lost(state, num)) {
        answer["epic_note"] = json!(said);
    }
    (StatusCode::OK, Json(answer))
}

#[cfg(test)]
#[path = "work_epics_tests.rs"]
mod tests;
