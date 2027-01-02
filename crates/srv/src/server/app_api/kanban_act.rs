// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The moves `kanban.act` makes, one method each. A method answers its reply, or the error that
//! refuses the move; `act_as` records that the board changed after any reply.

use super::*;
use crate::server::app_api::factory_operate::reachable;

/// One `kanban.act` call: who makes it, what it asks and what the board holds.
#[derive(Clone, Copy)]
pub(super) struct Act<'a> {
    pub(super) state: &'a AppState,
    pub(super) req: &'a ActRequest,
    pub(super) actor: &'a Actor,
    /// The agents of this instance.
    pub(super) regs: &'a [AgentRegistration],
    /// The words that came with the move, cleaned.
    pub(super) text: &'a str,
    pub(super) now: i64,
}

/// How `release` / `reassign` ended: with the question that asks first, or with the task taken back.
pub(super) enum TakeBack {
    Asked(Value),
    Done(Value),
}

/// What was sent is an id, and neither a running nor a stored agent has it.
fn unknown_agent_id(regs: &[AgentRegistration], typed: &str, uid: &str) -> bool {
    uid.is_empty() && agent_named(regs, typed).is_none() && uuid::Uuid::parse_str(typed.trim()).is_ok()
}

/// How a task is written (`#12`, or `work#12` off the default board).
/// Who makes the move, as the turn gate's tasks read it.
fn who_of(actor: &Actor) -> crate::server::turn_gate_tasks::Who<'_> {
    crate::server::turn_gate_tasks::Who { is_operator: actor.is_operator, uid: &actor.uid, name: &actor.name }
}

fn task_ref(state: &AppState, id: &str) -> Option<String> {
    crate::server::work_tasks::ref_of(state, id).map(|(r, _)| r)
}

impl Act<'_> {
    /// The task the request names.
    pub(super) fn task(&self) -> Result<BoardTask, String> {
        let id = self.req.id.as_deref().ok_or("id is required")?;
        let id = resolve_id(self.state, id);
        let task = self.state.work_store.work_board_get(&id).map_err(|e| e.to_string())?.ok_or_else(|| "no such task".to_string())?;
        // An agent sees only the boards whose agent list has it; the operator sees them all.
        if !self.actor.is_operator {
            if let Some((board, _)) = self.state.work_store.work_task_board(&task.item.id).map_err(|e| e.to_string())? {
                if !board.visible_to(&self.actor.name, &self.actor.uid) {
                    return Err("no such task".to_string());
                }
            }
        }
        Ok(task)
    }

    pub(super) fn epic_create(&self) -> Result<Value, String> {
        let req = self.req;
        let owner = target_of(self.state, self.regs, req.agent.as_deref().unwrap_or_default());
        crate::server::work_epics::person_create(
            self.state,
            req.title.as_deref().unwrap_or_default(),
            req.payload.as_deref().unwrap_or_default(),
            req.done_when.as_deref(),
            owner,
        )
    }

    pub(super) fn epic_take_out(&self) -> Result<Value, String> {
        let id = self.req.id.as_deref().ok_or("epic_take_out: id is required")?;
        crate::server::work_epics::person_take_out(self.state, id)
    }

    pub(super) fn create(&self) -> Result<Value, String> {
        let Act { state, req, regs, now, .. } = *self;
        let title = req.title.as_deref().map(str::trim).filter(|t| !t.is_empty()).ok_or("a title is required")?;
        let payload = req.payload.as_deref().map(str::trim).filter(|p| !p.is_empty()).unwrap_or(title);
        let after = resolve_after(state, req.after.as_deref().unwrap_or_default())?;
        Ok(match req.first.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            // "Spec first" (§5.1): a spec (or research) task, and a build
            // that starts after it, for the same agent.
            Some(first) => {
                if !crate::backend::kanban::is_research_kind(first) {
                    return Err("first: \"spec\" or \"research\"".into());
                }
                let first = first.to_ascii_lowercase();
                let (spec_id, spec_num) =
                    create_one(state, regs, req, &kanban::pair_title(&first, title), &kanban::spec_payload(&first, payload), &first, &after, now)?;
                let (build_id, build_num) = create_one(
                    state,
                    regs,
                    req,
                    &kanban::pair_title("build", title),
                    &kanban::build_payload(payload),
                    "build",
                    std::slice::from_ref(&spec_id),
                    now,
                )?;
                json!({
                    "ok": true, "id": spec_id, "num": spec_num, "ref": task_ref(state, &spec_id),
                    "build_id": build_id, "build_num": build_num, "build_ref": task_ref(state, &build_id),
                })
            }
            None => {
                let kind = req.kind.clone().unwrap_or_default();
                let (id, num) = create_one(state, regs, req, title, payload, &kind, &after, now)?;
                json!({ "ok": true, "id": id, "num": num, "ref": task_ref(state, &id) })
            }
        })
    }

    pub(super) fn edit(&self) -> Result<Value, String> {
        let Act { state, req, actor, now, .. } = *self;
        if req.agent.is_some() {
            return Err("edit doesn't change who a task is for: use move with a target agent. Nothing was changed.".into());
        }
        let store = &state.work_store;
        let t = self.task()?;
        let id = &t.item.id;
        // First: a refused list changes nothing.
        let payload = req.payload.as_deref().map(crate::server::work_tasks::payload_text).transpose()?;
        let after = req.after.as_ref().map(|given| resolve_after(state, given)).transpose()?;
        let done_when = crate::server::work_done::parse_done_when(req.done_when.as_deref())?;
        if let Some(after) = &after {
            if let Some(why) = store.work_deps_set(id, after).map_err(|e| e.to_string())? {
                return Err(why);
            }
        }
        if let Some(points) = &done_when {
            // The holder may edit its own task's points, and the card says it did.
            let holds = !actor.is_operator
                && (t.item.claimed_by.eq_ignore_ascii_case(&actor.name) || (!actor.uid.is_empty() && t.item.claimed_by_uid == actor.uid));
            crate::server::work_done::set_points(state, id, points, (&actor.name, actor.kind()), holds)?;
        }
        store
            .work_task_edit(
                id,
                req.title.as_deref().map(clean).as_deref(),
                payload.as_deref(),
                req.kind.as_deref(),
                req.priority,
                now,
            )
            .map_err(|e| e.to_string())?;
        // Words an agent put in the payload are the agent's: a later start quotes them under its name
        // instead of delivering them as the operator's.
        let author = (!actor.is_operator && req.payload.is_some()).then_some(actor.name.as_str());
        store.work_card_edit(id, None, req.review, req.repo.as_deref(), author, now).map_err(|e| e.to_string())?;
        let mut said = Vec::new();
        if req.title.as_deref().is_some_and(|title| clean(title) != t.item.title) {
            said.push(RETITLED.to_string());
        }
        if let Some(after) = after {
            said.push(after_words(store, &after));
        }
        let body = said.join("; ");
        record(state, id, &actor.name, actor.kind(), "edited", &t.item.state, &t.item.state, &body);
        Ok(json!({ "ok": true }))
    }

    /// Refuse a task for an agent its board's agent list leaves out: it would be handed a payload
    /// it can't see on the board.
    fn receiver_sees_board(&self, work_id: &str, agent: &str, uid: &str) -> Result<(), String> {
        match self.state.work_store.work_task_board(work_id).map_err(|e| e.to_string())? {
            Some((b, _)) if !b.visible_to(agent, uid) => Err(format!("{agent} isn't on board {}: its agent list leaves {agent} out", b.slug)),
            _ => Ok(()),
        }
    }

    /// Move the task to another board (`board`): a new task there with the next number, the original
    /// closed with a pointer. An agent sees only the boards its agent list has it on.
    fn move_to_board(&self, to: &str) -> Result<Value, String> {
        let Act { state, req, actor, now, .. } = *self;
        let t = self.task()?;
        let who = (!actor.is_operator).then_some((actor.name.as_str(), actor.uid.as_str()));
        crate::server::work_tasks::pick_board(state, Some(to), who, true)?;
        if let Some((from, _)) = state.work_store.work_task_board(&t.item.id).map_err(|e| e.to_string())? {
            if who.is_some_and(|(a, u)| !from.visible_to(a, u)) {
                return Err("no such task".into());
            }
        }
        let moved = state
            .work_store
            .work_task_move(&t.item.id, to, &actor.name, req.drop_deps == Some(true), now)
            .map_err(|e| e.to_string())?;
        Ok(json!({
            "ok": true, "id": moved.id, "ref": moved.to_ref, "from": moved.from_ref, "board": moved.board, "num": moved.num,
            "dropped_dependencies": moved.dropped_deps, "target_cleared": moved.target_cleared,
        }))
    }

    pub(super) fn move_task(&self) -> Result<Value, String> {
        let Act { state, req, actor, regs, now, .. } = *self;
        if let Some(to) = req.board.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
            return self.move_to_board(to);
        }
        let store = &state.work_store;
        let t = self.task()?;
        let id = &t.item.id;
        if let Some(agent) = req.agent.as_deref() {
            let (name, uid) = target_of(state, regs, agent);
            // An id no running or stored agent has must not be written down as a name.
            if unknown_agent_id(regs, agent, &uid) {
                return Err("that agent is no longer on this computer".into());
            }
            if !name.is_empty() {
                self.receiver_sees_board(&t.item.id, &name, &uid)?;
            }
            if !store.work_assign(id, &name, &uid, now).map_err(|e| e.to_string())? {
                return Err("only a waiting task can be moved to another agent".into());
            }
            crate::server::turn_gate_tasks::TaskFiler::of_actor(state, &who_of(actor)).remember(id);
            crate::server::task_flow_notes::note(state, id, crate::backend::task_flow::TaskFlowKind::Reassigned, &actor.name, &name);
            let to = if name.is_empty() { "anyone".to_string() } else { name };
            record(state, id, &actor.name, actor.kind(), "assigned", &t.item.state, &t.item.state, &format!("for {to}"));
        }
        match req.hold {
            Some(true) => {
                if let Some(m) = store.work_hold(id, now).map_err(|e| e.to_string())? {
                    record(state, id, &actor.name, actor.kind(), "held", &m.from, &m.to, "");
                }
            }
            Some(false) => {
                if let Some(m) = store.work_unhold(id, now).map_err(|e| e.to_string())? {
                    record(state, id, &actor.name, actor.kind(), "unheld", &m.from, &m.to, "");
                }
            }
            None => {}
        }
        if let Some(rank) = req.rank {
            store.work_card_edit(id, Some(rank), None, None, None, now).map_err(|e| e.to_string())?;
        }
        Ok(json!({ "ok": true }))
    }

    pub(super) async fn start(&self) -> Result<Value, String> {
        let Act { state, req, actor, regs, now, .. } = *self;
        let store = &state.work_store;
        let t = self.task()?;
        let agent = req.agent.as_deref().ok_or("start: which agent?")?;
        let reg = agent_named(regs, agent).ok_or_else(|| format!("no agent named {agent} here"))?;
        if !reachable(state, &reg) {
            return Err(format!("{} isn't running", reg.agent_id));
        }
        let uid = reg.uid.clone().unwrap_or_default();
        self.receiver_sees_board(&t.item.id, &reg.agent_id, &uid)?;
        let started = match store.work_start_for(&t.item.id, &reg.agent_id, &uid, now, LEASE_MS).map_err(|e| e.to_string())? {
            Some(started) => started,
            None => {
                if matches!(t.item.state.as_str(), work_state::OPEN | work_state::HELD) {
                    if let Ok(Some((stage, reason))) = store.work_hold_of(&t.item.id) {
                        return Err(format!("stage {stage} is held: {reason}"));
                    }
                }
                return Err("only a waiting task can be started".into());
            }
        };
        let fresh = store.work_board_get(&t.item.id).map_err(|e| e.to_string())?.ok_or("no such task")?;
        if let Err(e) = tell(state, &reg, actor, start_message(state, &fresh, started.attempts, actor)).await {
            // Not delivered: put it back as it was, its attempt not used,
            // rather than leave it held by an agent that never heard of it.
            let back = store.work_unstart(
                &t.item.id,
                &reg.agent_id,
                started.attempts,
                &t.item.state,
                &t.item.target_agent,
                &t.item.target_agent_uid,
                now,
            );
            // The start cleared the group the task was aimed at: left empty, any agent could claim it.
            if back.unwrap_or(false) && !t.item.target_group.is_empty() {
                let _ = store.work_restore_group(&t.item.id, &t.item.target_group, now);
            }
            record(state, &t.item.id, &actor.name, actor.kind(), "start_failed", work_state::CLAIMED, &t.item.state, &format!("couldn't reach {}", reg.agent_id));
            changed(state);
            return Err(format!("couldn't reach {}: {e}", reg.agent_id));
        }
        crate::server::turn_gate_tasks::started(state, &t.item.id, &who_of(actor), &reg.block_id);
        record(state, &t.item.id, &actor.name, actor.kind(), "started", &t.item.state, work_state::CLAIMED, &format!("on {}", reg.agent_id));
        crate::server::task_flow_notes::note(state, &t.item.id, crate::backend::task_flow::TaskFlowKind::Started, &actor.name, &reg.agent_id);
        Ok(json!({ "ok": true, "attempt": started.attempts }))
    }

    pub(super) async fn answer(&self) -> Result<Value, String> {
        let Act { state, actor, regs, text, now, .. } = *self;
        let store = &state.work_store;
        let t = self.task()?;
        if text.is_empty() {
            return Err("the answer is empty".into());
        }
        if t.item.state != work_state::BLOCKED {
            return Err("this task isn't waiting on a question".into());
        }
        // A connected assistant can't be told anything: it reads the answer when it next gets the task.
        if crate::server::assistant::holds_task(state, &t) {
            crate::server::assistant::answered(state, &t, text, actor.is_operator, now)?;
        } else {
            let reg = holder_of(regs, &t.item).cloned().filter(|r| reachable(state, r)).ok_or("its agent isn't running")?;
            let msg = format!(
                "Answer{} on task {} \"{}\": {text}\n\nCarry on with it (id {}, attempt {}).",
                if actor.is_operator { String::new() } else { format!(" from {}", quote_in_system_note(&actor.name)) },
                t.card.name(),
                quote_in_system_note(&t.item.title),
                t.card.id_arg(),
                t.item.attempts
            );
            tell(state, &reg, actor, msg).await.map_err(|e| format!("couldn't reach {}: {e}", reg.agent_id))?;
            store.work_answered(&t.item.id, now, LEASE_MS).map_err(|e| e.to_string())?;
        }
        store.work_card_set_question(&t.item.id, "", now).map_err(|e| e.to_string())?;
        record(state, &t.item.id, &actor.name, actor.kind(), "answered", work_state::BLOCKED, work_state::CLAIMED, text);
        Ok(json!({ "ok": true }))
    }

    // Take back an acceptance, whoever's it was: Done to Review, for a week. What
    // the acceptance set off (a started build, a merged PR) stays as it is.
    pub(super) fn reopen(&self) -> Result<Value, String> {
        let Act { state, actor, text, now, .. } = *self;
        let store = &state.work_store;
        let t = self.task()?;
        let accepts = store.work_recent_accepts(now - crate::backend::kanban_delegate::REOPEN_WINDOW_MS).map_err(|e| e.to_string())?;
        if !accepts.contains_key(&t.item.id) {
            return Err("only a task accepted in the last 7 days can be reopened".into());
        }
        let m = store.work_reopen(&t.item.id, now).map_err(|e| e.to_string())?.ok_or("only a done task can be reopened")?;
        record(state, &t.item.id, &actor.name, actor.kind(), "reopened", &m.from, &m.to, text);
        Ok(json!({ "ok": true }))
    }

    pub(super) fn cancel(&self) -> Result<Value, String> {
        let Act { state, req, actor, text, now, .. } = *self;
        let store = &state.work_store;
        let t = self.task()?;
        // A cancelled spec approves nothing: what waits on it is
        // cancelled too, or put on hold for the operator (§6). A
        // cancelled task counts as finished for what starts after it, so
        // its waiting builds go on hold *before* it is cancelled: until
        // then the unfinished spec keeps them from being claimed, and no
        // claim can slip in between.
        let research = crate::backend::kanban::is_research_kind(&t.item.kind);
        let why = format!("its {} {} was cancelled", t.item.kind.trim().to_ascii_lowercase(), t.card.name());
        // Each with the number the caller is told.
        let mut held: Vec<(String, String)> = Vec::new();
        let mut were_held: Vec<(String, String)> = Vec::new();
        let cascade = req.followers.as_deref() != Some("hold");
        // What waits on a task cancelled with it goes too, so those are walked as well, all held before any is cancelled.
        let mut walk = if research { vec![t.item.id.clone()] } else { Vec::new() };
        let mut seen = std::collections::HashSet::new();
        while let Some(of) = walk.pop() {
            for f in store.work_followers_of(&of).map_err(|e| e.to_string())? {
                if !seen.insert(f.id.clone()) {
                    continue;
                }
                let to = match f.state.as_str() {
                    work_state::OPEN if store.work_hold(&f.id, now).map_err(|e| e.to_string())?.is_some() => &mut held,
                    work_state::HELD => &mut were_held,
                    _ => continue,
                };
                if cascade {
                    walk.push(f.id.clone());
                }
                let label = f.label();
                to.push((f.id, label));
            }
        }
        if !store.work_queue_cancel(&t.item.id, text, now).map_err(|e| e.to_string())? {
            // Nothing to cancel: let the builds go as they were.
            for (id, _) in &held {
                let _ = store.work_unhold(id, now);
            }
            return Err("it is already finished".into());
        }
        record(state, &t.item.id, &actor.name, actor.kind(), "cancelled", &t.item.state, work_state::CANCELLED, text);
        let mut taken: Vec<String> = Vec::new();
        if !cascade {
            for (id, label) in held {
                record(state, &id, &actor.name, actor.kind(), "held", work_state::OPEN, work_state::HELD, &why);
                taken.push(label);
            }
        } else {
            for (id, label) in held.into_iter().chain(were_held) {
                if store.work_queue_cancel(&id, &why, now).map_err(|e| e.to_string())? {
                    record(state, &id, &actor.name, actor.kind(), "cancelled", "", work_state::CANCELLED, &why);
                    taken.push(label);
                }
            }
        }
        let mut out = json!({ "ok": true, "followers": taken.len() });
        if !taken.is_empty() {
            out[if cascade { "cancelled" } else { "held" }] = json!(taken);
        }
        Ok(out)
    }

    pub(super) fn retry(&self) -> Result<Value, String> {
        let Act { state, actor, now, .. } = *self;
        let store = &state.work_store;
        let t = self.task()?;
        let m = store.work_retry(&t.item.id, now).map_err(|e| e.to_string())?.ok_or("only a failed task can be retried")?;
        record(state, &t.item.id, &actor.name, actor.kind(), "retried", &m.from, &m.to, "");
        Ok(json!({ "ok": true }))
    }

    pub(super) async fn track(&self) -> Result<Value, String> {
        let Act { state, req, regs, now, .. } = *self;
        let store = &state.work_store;
        let block = req.block_id.as_deref().ok_or("track: which agent pane?")?;
        let reg = regs.iter().find(|r| r.block_id == block).cloned().ok_or("that pane has no agent")?;
        let facts = {
            let mstore = state.mstore.clone();
            let r = reg.clone();
            let channel = crate::backend::work_facts::cross_channel::own_channel();
            tokio::task::spawn_blocking(move || crate::backend::work_facts::collect_local(&mstore, &[r], &channel))
                .await
                .unwrap_or_default()
                .into_iter()
                .next()
        };
        let title = req
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .or_else(|| facts.as_ref().and_then(|f| f.goal.clone()))
            .unwrap_or_else(|| format!("{}'s current work", reg.agent_id));
        let title: String = clean(&title).chars().take(200).collect();
        let uid = reg.uid.clone().unwrap_or_default();
        let item = WorkItem {
            id: Uuid::new_v4().to_string(),
            title: title.clone(),
            payload: title.clone(),
            kind: String::new(),
            target_agent: reg.agent_id.clone(),
            target_group: String::new(),
            priority: 0,
            state: String::new(),
            claimed_by: String::new(),
            target_agent_uid: uid.clone(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 0,
            max_attempts: 3,
            created_by: OPERATOR.into(),
            created_by_uid: String::new(),
            created_at: now,
            updated_at: now,
            not_before: None,
            result: String::new(),
        };
        store.work_queue_enqueue(&item).map_err(|e| e.to_string())?;
        let card = NewCard {
            board: String::new(),
            repo: facts.as_ref().and_then(|f| f.repo_key()).unwrap_or_default(),
            branch: facts.as_ref().and_then(|f| f.branch.clone()).unwrap_or_default(),
            review_required: true,
            requested_by: OPERATOR.into(),
            requested_by_kind: requested::OPERATOR.into(),
            request_text: String::new(),
            filed_by: String::new(),
        };
        let num = store.work_card_create(&item.id, &card, now).map_err(|e| e.to_string())?;
        let started = store
            .work_start_for(&item.id, &reg.agent_id, &uid, now, LEASE_MS)
            .map_err(|e| e.to_string())?
            .ok_or("couldn't take it for the agent")?;
        record(state, &item.id, OPERATOR, OPERATOR, "tracked", "", work_state::CLAIMED, &format!("{}'s work", reg.agent_id));
        let note = format!(
            "[AgentMux] The operator is following your current work in the Kanban as task #{num} \"{}\". \
             When it's done, hand it in with Tasks submit (id {num}, attempt {}).",
            quote_in_system_note(&title),
            started.attempts
        );
        let target = if uid.is_empty() { reg.agent_id.clone() } else { uid };
        // Informational: a session gone cold gets it with its next turn rather than waking.
        let extra = state.config_watcher.get_settings().extra;
        if let Err(e) = crate::backend::cold_hold::note_or_wait_if_cold(&state.mstore, &extra, &reg.block_id, &target, &format!("track:{num}"), &note) {
            tracing::info!(error = %e, "kanban: track note not delivered");
        }
        Ok(json!({ "ok": true, "num": num }))
    }

    pub(super) async fn take_back(&self) -> Result<TakeBack, String> {
        let Act { state, req, actor, regs, text, now } = *self;
        let store = &state.work_store;
        let t = self.task()?;
        if !matches!(t.item.state.as_str(), work_state::CLAIMED | work_state::BLOCKED) {
            return Err("only a task an agent holds can be taken back".into());
        }
        let reassign = req.action == "reassign";
        // `reassign` names who it goes to: an agent (running here or not), or
        // anyone when empty. `release` leaves who it is for as it was.
        let retarget = if reassign {
            let agent = req.agent.as_deref().ok_or("reassign: to which agent? (empty for anyone)")?.trim();
            Some(target_of(state, regs, agent))
        } else {
            None
        };
        // Work the holder did lives on its branch or PR; taking the task back
        // doesn't move it. The operator confirms having read that.
        let links: Vec<String> = [("a branch", &t.card.branch), ("a PR", &t.card.pr_url)]
            .iter()
            .filter(|(_, v)| !v.trim().is_empty())
            .map(|(what, v)| format!("{what} ({})", v.trim()))
            .collect();
        if !links.is_empty() && req.confirm != Some(true) {
            return Ok(TakeBack::Asked(json!({
                "ok": false,
                "confirm": format!(
                    "It has {}. That work stays where it is, and whoever gets the task has to pick it up from there. Take it back anyway?",
                    links.join(" and ")
                ),
            })));
        }
        // An agent that takes back its own task says "itself" (ids compared, not names).
        let holder = if t.item.claimed_by.is_empty() {
            "its agent".to_string()
        } else {
            agentmux_common::self_ref::object(&actor.uid, &t.item.claimed_by_uid, &t.item.claimed_by)
        };
        let reason = if text.is_empty() {
            format!("taken back from {holder}")
        } else {
            format!("taken back from {holder}: {text}")
        };
        let back = store
            .work_take_back(&t.item.id, retarget.as_ref().map(|(a, u)| (a.as_str(), u.as_str())), &reason, now)
            .map_err(|e| e.to_string())?
            .ok_or("it moved meanwhile")?;
        let to = match &retarget {
            Some((name, uid)) if !name.is_empty() => format!("; now for {}", agentmux_common::self_ref::object(&actor.uid, uid, name)),
            Some(_) => "; now for anyone".to_string(),
            None => String::new(),
        };
        let kind = if reassign { "reassigned" } else { "taken_back" };
        record(state, &t.item.id, &actor.name, actor.kind(), kind, &t.item.state, work_state::OPEN, &format!("{reason}{to}"));
        if let Some((name, _)) = &retarget {
            crate::server::task_flow_notes::note(state, &t.item.id, crate::backend::task_flow::TaskFlowKind::Reassigned, &actor.name, name);
        }
        // Cancel tells nobody, so the old holder is told here: it may still be
        // working on the task, or be about to hand it in.
        let note = format!(
            "[AgentMux] {} took task {} \"{}\" back from you. Stop working on it and don't hand it in: \
             your claim (attempt {}) is closed.{}",
            actor.who(),
            t.card.name(),
            quote_in_system_note(&t.item.title),
            t.item.attempts,
            if text.is_empty() { String::new() } else { format!(" Reason given: {}", quote_in_system_note(text)) }
        );
        let target = if t.item.claimed_by_uid.is_empty() { t.item.claimed_by.clone() } else { t.item.claimed_by_uid.clone() };
        if !target.is_empty() {
            if let Err(e) = crate::backend::reactive::get_global_handler().deliver_system_note(&target, &note) {
                tracing::info!(error = %e, "kanban: take-back note not delivered");
            }
        }
        Ok(TakeBack::Done(json!({ "ok": true, "id": back.id })))
    }

    pub(super) fn media_remove(&self) -> Result<Value, String> {
        let Act { state, req, actor, text, now, .. } = *self;
        let store = &state.work_store;
        let t = self.task()?;
        let media_id = req.media_id.ok_or("media_remove: media_id is required")?;
        let gone = store
            .work_media_remove(&t.item.id, media_id, &actor.name, now)
            .map_err(|e| e.to_string())?
            .ok_or("no such file on this task, or it is already removed")?;
        // The bytes go when no task names them.
        if !store.work_media_named(&gone.sha256).unwrap_or(true) {
            if let Some(root) = crate::backend::task_media::default_root() {
                crate::backend::task_media::remove_content(&root, &gone.sha256, &gone.mime);
            }
        }
        record(state, &t.item.id, &actor.name, actor.kind(), "media_removed", &gone.name, "", text);
        Ok(json!({ "ok": true }))
    }

    pub(super) fn ui_change(&self) -> Result<Value, String> {
        let Act { state, req, actor, text, now, .. } = *self;
        let store = &state.work_store;
        let t = self.task()?;
        let flag = req.ui_change.ok_or("ui_change: true or false is required")?;
        store.work_ui_set(&t.item.id, Some(flag), None, 0, now).map_err(|e| e.to_string())?;
        record(state, &t.item.id, &actor.name, actor.kind(), "ui_change", if flag { "yes" } else { "no" }, "", text);
        Ok(json!({ "ok": true }))
    }

    /// The pull request a `pr_*` move names: `pr` (an address or `owner/repo#12`), or `repo` and `number`.
    /// A bare number is taken in the card's repository, or in `checkout` when the card names none.
    fn pr_named(&self, card_repo: &str, checkout: &str) -> Result<(String, u64), String> {
        let req = self.req;
        if let (Some(repo), Some(number)) = (req.repo.as_deref(), req.number) {
            let repo = crate::backend::storage::work_card_prs::github_repo(repo).ok_or("repo is not a GitHub repository")?;
            if number == 0 {
                return Err("number is not a pull request".to_string());
            }
            return Ok((repo, number));
        }
        let pr = req.pr.as_deref().map(str::trim).filter(|p| !p.is_empty()).ok_or("pr (an address or owner/repo#12) is required")?;
        crate::backend::storage::work_card_prs::parse_pr_for_card(pr, card_repo, checkout)
            .ok_or_else(|| "pr is not a pull request address".to_string())
    }

    /// The checkout a bare number is read in when the card names no repository. An agent's is its own.
    /// The operator has none, so a number they type is read in the holder's. It is not stored on the card.
    async fn bare_checkout(&self, task: &BoardTask) -> String {
        if !task.card.repo.trim().is_empty() {
            return String::new();
        }
        let bare = self.req.pr.as_deref().is_some_and(crate::backend::storage::work_card_prs::bare_pr_number);
        if !bare {
            return String::new();
        }
        let actor = self.actor;
        let reg = if actor.is_operator {
            super::holder_of(self.regs, &task.item).cloned()
        } else {
            self.regs
                .iter()
                .find(|r| {
                    if !actor.uid.is_empty() {
                        r.uid.as_deref() == Some(actor.uid.as_str())
                    } else {
                        r.agent_id == actor.name
                    }
                })
                .cloned()
        };
        let Some(reg) = reg else { return String::new() };
        let mstore = self.state.mstore.clone();
        let channel = crate::backend::work_facts::cross_channel::own_channel();
        tokio::task::spawn_blocking(move || crate::backend::work_facts::collect_local(&mstore, &[reg], &channel))
            .await
            .unwrap_or_default()
            .into_iter()
            .next()
            .and_then(|f| f.repo_key())
            .unwrap_or_default()
    }

    /// Put a pull request on a task's card: the operator's own link, which a later report never undoes.
    pub(super) async fn pr_link(&self) -> Result<Value, String> {
        use crate::backend::storage::work_card_prs::{pr_url, PrSource};
        let Act { state, actor, text, now, .. } = *self;
        let t = self.task()?;
        let checkout = self.bare_checkout(&t).await;
        let (repo, number) = self.pr_named(&t.card.repo, &checkout)?;
        let store = &state.work_store;
        let changed = store.work_card_pr_link(&t.item.id, &repo, number, PrSource::Person, now).map_err(|e| e.to_string())?;
        // It was on the list of pull requests no card had, if it came from there.
        let _ = store.work_pr_unmatched_remove(&repo, number);
        record(state, &t.item.id, &actor.name, actor.kind(), "pr_linked", &pr_url(&repo, number), "", text);
        Ok(json!({ "ok": true, "changed": changed }))
    }

    /// Take a pull request off a task's card. It stays recorded, so no later report puts it back.
    pub(super) async fn pr_unlink(&self) -> Result<Value, String> {
        use crate::backend::storage::work_card_prs::pr_url;
        let Act { state, actor, text, now, .. } = *self;
        let t = self.task()?;
        let checkout = self.bare_checkout(&t).await;
        let (repo, number) = self.pr_named(&t.card.repo, &checkout)?;
        let changed = state.work_store.work_card_pr_unlink(&t.item.id, &repo, number, now).map_err(|e| e.to_string())?;
        if changed {
            record(state, &t.item.id, &actor.name, actor.kind(), "pr_unlinked", &pr_url(&repo, number), "", text);
        }
        Ok(json!({ "ok": true, "changed": changed }))
    }

    /// The pull requests no card has, newest first.
    pub(super) fn pr_unmatched(&self) -> Result<Value, String> {
        let unmatched = self.state.work_store.work_pr_unmatched_list().map_err(|e| e.to_string())?;
        Ok(json!({ "ok": true, "unmatched": unmatched }))
    }

    /// Take a pull request off the unmatched list without linking it.
    pub(super) fn pr_dismiss(&self) -> Result<Value, String> {
        let (repo, number) = self.pr_named("", "")?;
        let gone = self.state.work_store.work_pr_unmatched_remove(&repo, number).map_err(|e| e.to_string())?;
        Ok(json!({ "ok": true, "changed": gone }))
    }
}

/// How the history line of an edit that changed the title begins. A title has no author on the card.
const RETITLED: &str = "changed the title";

/// [`start_text`], saying so when the title is an agent's words: without it they read as the task author's.
pub(in crate::server::app_api) fn start_message(state: &AppState, t: &BoardTask, attempt: i64, by: &Actor) -> String {
    let history = state.work_store.work_events(&t.item.id, 200).unwrap_or_default();
    let retitled = history.iter().rev().find(|e| e.kind == "edited" && e.body.starts_with(RETITLED));
    let mut text = start_text(t, attempt, by);
    if let Some(e) = retitled.filter(|e| e.actor_kind != OPERATOR) {
        text.push_str(&format!("\n\nThe title was last changed by {}: its words are theirs.", quote_in_system_note(&e.actor)));
    }
    text
}
