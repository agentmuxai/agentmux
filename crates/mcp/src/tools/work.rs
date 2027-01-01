// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The shared work queue (Work*).

use super::*;

pub(super) async fn call(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    // A bare number with a board named is that board's: `work#12`.
    let scoped_args;
    let arguments = match scoped(name, arguments)? {
        Some(a) => {
            scoped_args = a;
            &scoped_args
        }
        None => arguments,
    };
    match name {
        "WorkBoards" | "WorkBoardCreate" | "WorkBoardEdit" | "WorkBoardArchive" | "WorkBoardUnarchive" | "WorkBoardDefault"
        | "WorkBoardDelete" | "WorkBoardCancelDelete" => run_work_boards(name, arguments, cx).await,
        "WorkEnqueue" => run_work_enqueue(arguments, cx).await,
        "WorkClaim" => run_work_claim(arguments, cx).await,
        "WorkUpdate" | "WorkAsk" | "WorkSubmit" => run_work_update(name, arguments, cx).await,
        "WorkHeartbeat" | "WorkComplete" | "WorkRelease" => run_work_heartbeat(name, arguments, cx).await,
        "WorkHold" | "WorkUnhold" => run_work_hold(name, arguments, cx).await,
        "WorkAccept" | "WorkSendBack" => run_work_accept(name, arguments, cx).await,
        "WorkEdit" | "WorkMove" | "WorkStart" | "WorkAnswer" | "WorkCancel" | "WorkReopen" | "WorkRetry" | "WorkTakeBack" | "WorkReassign" => run_work_edit(name, arguments, cx).await,
        "WorkList" => run_work_list(arguments, cx).await,
        "WorkGet" => run_work_get(arguments, cx).await,
        "WorkTokens" => run_work_tokens(arguments, cx).await,
        _ => Err(not_in_family()),
    }
}

/// Enqueue a task. Every Work tool posts or gets /agentmux/work* on the local srv, with the same auth
/// header as the cron tools.
async fn run_work_enqueue(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let title = arguments.get("title").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: title"))?;
    let payload = arguments.get("payload").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: payload"))?;
    let self_id = std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty()).unwrap_or_default();
    // Kanban §6.5: `for: "me"` files it in the caller's own backlog,
    // to take after its current work.
    let for_me = arguments.get("for").and_then(|v| v.as_str()).map(str::trim) == Some("me");
    if for_me && self_id.is_empty() {
        anyhow::bail!("for \"me\" needs AGENTMUX_AGENT_ID, which is not set");
    }
    let target_agent = if for_me {
        self_id.as_str()
    } else {
        arguments.get("target_agent").and_then(|v| v.as_str()).unwrap_or("")
    };
    // Identity M3: resolve the typed target NOW, at the boundary, and
    // carry its uid; an ambiguous name is handed back with candidates.
    // The caller itself is its own UID.
    let target_agent_uid = if target_agent.is_empty() {
        None
    } else if for_me {
        std::env::var("AGENTMUX_AGENT_UID").ok().filter(|s| !s.is_empty())
    } else {
        match resolve_agent_target_at_boundary(&client, local_url, auth_key, target_agent).await? {
            // A name nobody answers to would file a task no agent can
            // claim (#1257): say so instead.
            crate::identity::BoundaryResolution::NoSuchAgent(close) => anyhow::bail!(
                "{}",
                no_such_target(target_agent, &close)
            ),
            r => r.uid(),
        }
    };

    work_epics::check_points(arguments)?;
    let url = format!("{}/agentmux/work", local_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "title": title,
        "payload": payload,
        "kind": arguments.get("kind").and_then(|v| v.as_str()).unwrap_or(""),
        "target_agent": target_agent,
        "target_agent_uid": target_agent_uid.unwrap_or_default(),
        "target_group": arguments.get("target_group").and_then(|v| v.as_str()).unwrap_or(""),
        "priority": arguments.get("priority").and_then(|v| v.as_i64()).unwrap_or(0),
        "not_before": arguments.get("not_before").and_then(|v| v.as_i64()),
        "max_attempts": arguments.get("max_attempts").and_then(|v| v.as_i64()).filter(|&n| n > 0),
        "created_by": self_id,
        "repo": arguments.get("repo").and_then(|v| v.as_str()),
        "hold": arguments.get("hold").and_then(|v| v.as_bool()).unwrap_or(false),
        "review": arguments.get("review").and_then(|v| v.as_bool()),
        "after": arguments.get("after").filter(|a| a.is_array()).cloned().unwrap_or(Value::Array(vec![])),
        "first": arguments.get("first").and_then(|v| v.as_str()),
        "ui_change": arguments.get("ui_change").and_then(|v| v.as_bool()),
        "board": arguments.get("board").and_then(|v| v.as_str()),
        "done_when": arguments.get("done_when").filter(|a| a.is_array()),
        "epic": arguments.get("epic").and_then(|v| v.as_str()),
    });
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
        .map_err(|e| anyhow::anyhow!("work enqueue request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Tasks enqueue failed: HTTP {status} — {text}");
    }
    let v = serde_json::from_str::<Value>(&text).unwrap_or(serde_json::json!({}));
    if let Some(made) = work_epics::made(&v) {
        return Ok(made);
    }
    let id = v.get("id").and_then(|x| x.as_str()).unwrap_or_default().to_string();
    let name = task_name(&v, &id);
    // srv adds a note when the target can't work now (limited or signed out): the task still waits.
    let wait = v.get("note").and_then(|n| n.as_str()).map(|n| format!(" Note: {n}")).unwrap_or_default();
    let wait = format!(
        "{wait}{}{}{}",
        work_epics::line(&v),
        points_not_taken(arguments, &v),
        crate::tool_helpers::reminder_line(&v)
    );
    if let Some(build) = v.get("build_num").and_then(|n| n.as_i64()) {
        let whose = if for_me { "your backlog" } else { "the queue" };
        let build = v.get("build_ref").and_then(|r| r.as_str()).map(str::to_string).unwrap_or_else(|| format!("#{build}"));
        return Ok(format!(
            "Filed {name} (the spec) and {build} (the build, which starts after it) in {whose}: {title}. \
             Tell the operator both numbers. Hand the spec's path in with Tasks update (links.doc); \
             complete the spec when it is approved, and the build's agent is told it can start.{wait}"
        ));
    }
    Ok(if for_me {
        format!(
            "Filed {name} in your backlog: {title}. Tell the operator its number. It waits for you: \
             finish what you are doing, then take it with Tasks claim.{wait}"
        )
    } else {
        format!("Enqueued {name}: {title}{wait}")
    })
}

async fn run_work_claim(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let self_id = std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("AGENTMUX_AGENT_ID is not set — cannot claim work without an agent identity"))?;

    // Identity M1b/M3: carry this agent's UID (AGENTMUX_AGENT_UID, set
    // by srv at spawn since M1a). It is the only way into a
    // UID-addressed item. Empty when absent (pre-M1a spawn,
    // continuation resume, quick-launch pane) — srv then takes the
    // UID from this block's row, and counts the fallback.
    let self_uid = std::env::var("AGENTMUX_AGENT_UID").ok().filter(|s| !s.is_empty()).unwrap_or_default();

    // `id`: this task and no other (SPEC_KANBAN_AGENTS_HOLD_AND_UNHOLD_2026_10_22.md §3.3).
    let named = if arguments.get("id").is_some() { Some(task_id(arguments)?) } else { None };
    let url = format!("{}/agentmux/work/claim", local_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "id": named,
        "agent_id": self_id,
        "agent_uid": self_uid,
        // Identity M3: when no UID is carried, srv takes it from the
        // row on this block rather than deriving one from the name.
        "block_id": block_id,
        "kind": arguments.get("kind").and_then(|v| v.as_str()),
        "board": arguments.get("board").and_then(|v| v.as_str()),
        "lease_ms": arguments.get("lease_ms").and_then(|v| v.as_i64()).filter(|&n| n > 0),
        // Group membership is resolved by srv from this agent's registered block, never sent by the caller.
    });
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
        .map_err(|e| anyhow::anyhow!("work claim request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Tasks claim failed: HTTP {status} — {text}");
    }
    let v: Value = serde_json::from_str(&text).unwrap_or(serde_json::json!({}));
    // srv has marked these bulletins seen: this answer is the only one that shows them, whatever the claim came to.
    let bulletins = claim_bulletins(&v);
    match claim_answer(&v, named, &self_id, cx).await {
        Ok(answer) => Ok(format!("{answer}{bulletins}")),
        Err(e) => Err(anyhow::anyhow!("{e}{bulletins}")),
    }
}

/// The bulletins srv added to a claim's answer, with its note on how to read them; empty when there are none.
fn claim_bulletins(v: &Value) -> String {
    let texts: Vec<&str> = v
        .get("bulletins")
        .and_then(|b| b.as_array())
        .map(|list| list.iter().filter_map(|b| b.get("text").and_then(|t| t.as_str())).collect())
        .unwrap_or_default();
    if texts.is_empty() {
        return String::new();
    }
    let note = v.get("bulletins_note").and_then(|n| n.as_str()).unwrap_or("");
    format!("\n\nBulletins you had not seen, apart from any task above. {note}\n\n{}", texts.join("\n\n"))
}

/// What srv's answer to a claim tells the agent: the task, or why there is none.
async fn claim_answer(v: &Value, named: Option<&str>, self_id: &str, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    if !v.get("claimed").and_then(|x| x.as_bool()).unwrap_or(false) {
        return Ok(match (named, v.get("why").and_then(|w| w.as_str())) {
            (Some(_), Some(why)) => format!("Not claimed: {why}."),
            (Some(n), None) => format!("Not claimed: task {n} isn't waiting for you."),
            (None, _) => match v.get("reason").and_then(|r| r.as_str()) {
                Some(reason) => format!("Not claimed: {reason}."),
                None => "No work available on the queue right now.".to_string(),
            },
        });
    }
    let attempt = v.get("attempt").and_then(|x| x.as_i64()).unwrap_or(0);
    let item = v.get("item").cloned().unwrap_or(serde_json::json!({}));
    let id = item.get("id").and_then(|x| x.as_str()).unwrap_or("");
    // An older srv ignores `id` and hands out the next task: give that
    // one straight back rather than start on work nobody asked for.
    if let Some(n) = named {
        let num = v.get("num").and_then(|x| x.as_i64()).map(|x| x.to_string());
        let task_ref = v.get("ref").and_then(|x| x.as_str());
        // A srv that knows boards answers with the task's canonical `ref`, which may be spelled
        // differently from the request (`main#1` for `#1`, a renamed board's old slug): it
        // honoured the id. Only an older srv, which sends no ref, can hand out another task.
        if task_ref.is_none() && id != n && num.as_deref() != Some(n) {
            let release = format!("{}/agentmux/work/{}/release", local_url.trim_end_matches('/'), path_seg(id));
            let _ = client
                .post(&release)
                .header(AUTH_KEY_HEADER, auth_key)
                .json(&serde_json::json!({
                    "agent_id": self_id,
                    "attempt": attempt,
                    "result": "Claimed by mistake: this AgentMux can't claim a task by id yet. Back to the queue untouched.",
                }))
                .send()
                .await;
            anyhow::bail!(
                "This AgentMux can't claim a task by id yet: it handed out {} instead, which was released again. Claim without id, or ask the operator to start task {n} on you.",
                task_name(v, id)
            );
        }
    }
    // Whether the agent's own clone of the task's repository is behind GitHub: one line, never a failure.
    let clone = match v.get("repo").and_then(|r| r.as_str()).filter(|r| !r.is_empty()) {
        Some(repo) => clone_behind::clone_line(repo, claim_workdir()).await,
        None => String::new(),
    };
    Ok(claimed_text(v, &item, id, attempt, &clone) + &work_epics::line(v) + &crate::tool_helpers::reminder_line(v))
}

/// Where the agent's clones are looked for: its workspace (`AGENTMUX_AGENT_WORKDIR`), else this process's directory.
fn claim_workdir() -> std::path::PathBuf {
    std::env::var("AGENTMUX_AGENT_WORKDIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

/// What a successful claim tells the agent: the task, its attempt number, and how to use them.
fn claimed_text(v: &Value, item: &Value, id: &str, attempt: i64, clone: &str) -> String {
    let name = task_name(v, id);
    let title = item.get("title").and_then(|x| x.as_str()).unwrap_or("");
    let payload = item.get("payload").and_then(|x| x.as_str()).unwrap_or("");
    // Carry forward why a PREVIOUS holder handed this back (Codex P2 on
    // PR #2902). WorkRelease's description promises the next claimant
    // sees the reason; dropping it here broke that promise and let
    // agents re-hit a known blocker with no warning. A hand-back gives the
    // attempt back, so the next claim can be attempt 1 again: any non-empty
    // result is the previous holder's reason.
    let prior = item.get("result").and_then(|x| x.as_str()).unwrap_or("");
    let handback = if !prior.is_empty() {
        let which = if attempt > 1 { format!(" (attempt {} of this item)", attempt - 1) } else { String::new() };
        format!(
            "\n\nNOTE — a previous agent held this and handed it back{which}. \
             Their reason: {prior}\n\
             Read that before repeating their approach."
        )
    } else {
        String::new()
    };
    let short = match v.get("ref").and_then(|r| r.as_str()) {
        Some(r) => r.trim_start_matches('#').to_string(),
        None => v.get("num").and_then(|n| n.as_i64()).map(|n| n.to_string()).unwrap_or_else(|| id.to_string()),
    };
    let after = starts_after_text(v.get("after"));
    let points = done_when_text(v);
    let clone = if clone.is_empty() { String::new() } else { format!("{clone}\n\n") };
    format!(
        "Claimed {name} (attempt {attempt}): pass id={short} and attempt={attempt} to \
         Tasks update, ask, submit, complete and release for this task.\n\n\
         {clone}Title: {title}\n\n{payload}{points}{after}{handback}"
    )
}

async fn run_work_update(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let self_id = std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("AGENTMUX_AGENT_ID is not set"))?;
    let id = task_id(arguments)?;
    let Some(attempt) = arguments.get("attempt").and_then(|v| v.as_i64()) else {
        // A note or links on a task nobody holds need no claim. A task this agent holds still asks for its
        // attempt: it is how srv rejects a stale holder, so it is never left out for the holder.
        if name == "WorkUpdate" && is_only_a_note(arguments) && !holds_it(arguments, &self_id, cx).await {
            return note_on_unheld(id, arguments, &self_id, cx).await;
        }
        return Err(missing_attempt(arguments, &self_id, cx).await);
    };
    let str_arg = |k: &str| arguments.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let (segment, text) = match name {
        "WorkAsk" => ("ask", str_arg("question").ok_or_else(|| anyhow::anyhow!("Tasks ask needs a question"))?),
        "WorkSubmit" => (
            "submit",
            str_arg("result").ok_or_else(|| anyhow::anyhow!("Tasks submit needs a result: what was done, with links"))?,
        ),
        _ => ("update", ""),
    };
    let links = arguments.get("links").cloned().unwrap_or(Value::Null);
    // Screenshots and recordings (SPEC_KANBAN_TASK_MEDIA_2026_10_25.md §3): checked, then uploaded,
    // before the task changes, so a bad file fails the whole call.
    let media = match (segment, send_files::files_arg(arguments)?) {
        ("ask", Some(_)) => anyhow::bail!("Tasks ask takes no files: attach them with update or submit"),
        (_, Some(paths)) => send_files::upload_task_media(&paths, arguments.get("captions"), cx).await?,
        (_, None) => Vec::new(),
    };
    let url = format!("{}/agentmux/work/{}/{}", local_url.trim_end_matches('/'), path_seg(id), segment);
    let body = serde_json::json!({
        "agent_id": self_id,
        "attempt": attempt,
        "note": str_arg("note"),
        "checklist": arguments.get("checklist").filter(|c| c.is_array()),
        "pr_url": links.get("pr").and_then(|v| v.as_str()),
        "unpr": links.get("unpr").and_then(|v| v.as_str()),
        "branch": links.get("branch").and_then(|v| v.as_str()),
        "doc": links.get("doc").and_then(|v| v.as_str()),
        "text": text,
        "media": media,
        "ui_change": arguments.get("ui_change").and_then(|v| v.as_bool()),
        "no_media_reason": str_arg("no_media_reason"),
        "done": (segment == "submit").then(|| done_answers(arguments)),
    });
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
        .map_err(|e| anyhow::anyhow!("work {segment} request failed: {e}"))?;
    let status = resp.status();
    let reply = resp.text().await.unwrap_or_default();
    if status == reqwest::StatusCode::CONFLICT {
        anyhow::bail!(
            "This task is no longer yours, or that attempt number is old. Check it with \
             Tasks list; claim again if you still want work."
        );
    }
    if !status.is_success() {
        anyhow::bail!("Tasks {segment} failed: HTTP {status} — {}", refusal_words(&reply));
    }
    let v: Value = serde_json::from_str(&reply).unwrap_or(serde_json::json!({}));
    let attached = attached_text(&v);
    Ok(match segment {
        "ask" => format!(
            "Asked: task {id} now waits for the operator, and stays yours. \
             Their answer comes to you as a message."
        ),
        "submit" => format!("{}{attached}", finished_text(id, &v)),
        _ => {
            let reminder = v.get("reminder").and_then(Value::as_str).map(|r| format!(" {r}")).unwrap_or_default();
            format!("Updated task {id}.{attached}{reminder}")
        }
    })
}

async fn run_work_heartbeat(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let self_id = std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("AGENTMUX_AGENT_ID is not set"))?;
    let id = task_id(arguments)?;
    let Some(attempt) = arguments.get("attempt").and_then(|v| v.as_i64()) else {
        return Err(missing_attempt(arguments, &self_id, cx).await);
    };

    let (segment, result_text) = match name {
        "WorkHeartbeat" => ("heartbeat", String::new()),
        "WorkComplete" if send_files::files_arg(arguments)?.is_some() => {
            anyhow::bail!("Tasks complete takes no files: a task with media is handed in with submit")
        }
        "WorkComplete" => (
            "complete",
            // Enforced at runtime as well as in the schema (Codex P2 on
            // PR #2902): completing with no result marks the item done
            // forever while destroying the only record that the work
            // happened. Better to reject the call than to accept a
            // silent hole in the audit trail.
            arguments
                .get("result")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "Tasks complete requires a non-empty 'result' — it is the only \
                         record of what this item accomplished once it is marked done"
                    )
                })?
                .to_string(),
        ),
        _ => (
            "release",
            arguments.get("reason").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ),
    };

    let url = format!("{}/agentmux/work/{}/{}", local_url.trim_end_matches('/'), path_seg(id), segment);
    let body = serde_json::json!({
        "agent_id": self_id,
        "attempt": attempt,
        "result": result_text,
        "lease_ms": arguments.get("lease_ms").and_then(|v| v.as_i64()).filter(|&n| n > 0),
        "handback": segment == "release" && arguments.get("handback").and_then(|v| v.as_bool()).unwrap_or(false),
        "done": (segment == "complete").then(|| done_answers(arguments)),
    });
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
        .map_err(|e| anyhow::anyhow!("work {segment} request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if status == reqwest::StatusCode::CONFLICT {
        // The fence rejected this call. Say so in the terms the agent
        // can act on, rather than surfacing a raw 409 — the recovery is
        // always the same: claim again.
        anyhow::bail!(
            "This claim is no longer yours — the lease expired and the item was \
             reclaimed, or another agent holds it now. Claim again with Tasks if you \
             still want work; do NOT retry with the old attempt number."
        );
    }
    if !status.is_success() {
        anyhow::bail!("{name} failed: HTTP {status} — {}", refusal_words(&text));
    }
    Ok(match segment {
        "heartbeat" => format!("Lease extended on {id}."),
        "complete" => finished_text(id, &serde_json::from_str::<Value>(&text).unwrap_or(serde_json::json!({}))),
        _ => {
            // A release on the FINAL allowed attempt parks the item as
            // `failed` rather than reopening it, so reporting "back to
            // the queue" unconditionally would tell the caller another
            // agent can pick it up when nobody ever will (Codex P2 on
            // PR #2902). The server reports the resulting state; trust
            // it rather than re-deriving the attempts rule here.
            if segment == "release" && arguments.get("handback").and_then(|v| v.as_bool()).unwrap_or(false) {
                return Ok(format!(
                    "Handed {id} back to the pool: no attempt used, and an unnamed claim won't offer it to you again."
                ));
            }
            let resulting = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v.get("state").and_then(|s| s.as_str()).map(str::to_string))
                .unwrap_or_default();
            if resulting == "failed" {
                format!(
                    "Released {id}, and it has now used its final attempt — the item is \
                     parked as FAILED and will not be offered to any agent again. If it \
                     still needs doing, Tasks retry reopens it (or enqueue a fresh item, ideally \
                     with what you learned about why it kept failing). A task that is simply \
                     outside your area is handed back with handback: true, which never parks it."
                )
            } else {
                format!("Released {id} back to the queue for another agent.")
            }
        }
    })
}

async fn run_work_hold(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let self_id = std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("AGENTMUX_AGENT_ID is not set"))?;
    let id = task_id(arguments)?;
    let segment = if name == "WorkHold" { "hold" } else { "unhold" };
    let url = format!("{}/agentmux/work/{}/{}", local_url.trim_end_matches('/'), path_seg(id), segment);
    let body = serde_json::json!({
        "agent_id": self_id,
        "attempt": arguments.get("attempt").and_then(|v| v.as_i64()),
        "reason": arguments.get("reason").and_then(|v| v.as_str()).unwrap_or(""),
    });
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
        .map_err(|e| anyhow::anyhow!("work {segment} request failed: {e}"))?;
    let status = resp.status();
    let reply = resp.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&reply).unwrap_or(serde_json::json!({}));
    if status == reqwest::StatusCode::NOT_FOUND && v.get("error").is_none() {
        anyhow::bail!("This AgentMux can't {segment} tasks yet; ask the operator to do it in the Kanban.");
    }
    if !status.is_success() {
        let why = v.get("error").and_then(|e| e.as_str()).map(str::to_string).unwrap_or(reply);
        anyhow::bail!("Tasks {segment}: {why}");
    }
    Ok(hold_text(id, segment, &v))
}

/// Any agent accepts or sends back a task in Review; srv records the agent that did it.
async fn run_work_accept(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let id = task_id(arguments)?;
    let accept = name == "WorkAccept";
    let segment = if accept { "accept" } else { "send_back" };
    let url = format!("{}/agentmux/work/{}/{}", local_url.trim_end_matches('/'), path_seg(id), segment);
    let key = if accept { "note" } else { "reason" };
    let text = arguments.get(key).and_then(|v| v.as_str()).unwrap_or("");
    if !accept && text.trim().is_empty() {
        anyhow::bail!("Tasks send_back: reason is required: it goes to the task's holder.");
    }
    let auth = crate::identity::sign_ui_automation_auth()?;
    let body = serde_json::json!({
        "agent_id": auth.agent_id,
        "ts_secs": auth.ts_secs,
        "sig": auth.sig,
        "text": text,
    });
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
        .map_err(|e| anyhow::anyhow!("work {segment} request failed: {e}"))?;
    let status = resp.status();
    let reply = resp.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&reply).unwrap_or(serde_json::json!({}));
    if status == reqwest::StatusCode::NOT_FOUND && v.get("error").is_none() {
        anyhow::bail!("This AgentMux can't {segment} tasks for agents yet; ask the operator to do it in the Kanban.");
    }
    if !status.is_success() {
        // srv's own words say what to do instead; they are the answer.
        let why = v.get("error").and_then(|e| e.as_str()).map(str::to_string).unwrap_or(reply);
        anyhow::bail!("Tasks {segment}: {why}");
    }
    Ok(decision_text(id, accept, &v))
}

/// The fields each of the Kanban's moves takes, as the tool's description lists them (not `board`: with a
/// bare `id` it says which board the id is on, for every move). A field that only
/// other moves take is refused by name: answered "done", it would be dropped and the task left as it was.
const MOVE_FIELDS: &[(&str, &[&str])] = &[
    ("title", &["edit"]),
    ("payload", &["edit"]),
    ("kind", &["edit"]),
    ("priority", &["edit"]),
    ("repo", &["edit"]),
    ("review", &["edit"]),
    ("after", &["edit"]),
    ("done_when", &["edit"]),
    ("epic", &["edit"]),
    ("target_agent", &["move", "start", "reassign"]),
    ("hold", &["move"]),
    ("rank", &["move"]),
    ("drop_deps", &["move"]),
    ("confirm", &["take_back", "reassign"]),
    ("followers", &["cancel"]),
];

/// The tool-facing name of a move: what the agent passes as `action`.
fn move_action_name(tool: &str) -> &'static str {
    match tool {
        "WorkEdit" => "edit",
        "WorkMove" => "move",
        "WorkStart" => "start",
        "WorkAnswer" => "answer",
        "WorkCancel" => "cancel",
        "WorkReopen" => "reopen",
        "WorkRetry" => "retry",
        "WorkTakeBack" => "take_back",
        _ => "reassign",
    }
}

/// Refuse a field this move doesn't take, naming the moves that do.
fn refuse_unused_fields(tool: &str, arguments: &Value) -> Result<()> {
    let action = move_action_name(tool);
    for (field, takers) in MOVE_FIELDS {
        if takers.contains(&action) || arguments.get(*field).map_or(true, Value::is_null) {
            continue;
        }
        let hint = if *field == "target_agent" { "to change who a task is for, use move with target_agent".to_string() } else { format!("{field} belongs to {}", takers.join(", ")) };
        anyhow::bail!("Tasks {action} doesn't take {field}: {hint}. Nothing was changed.");
    }
    Ok(())
}

/// What a cancel took with the task, each by its number: what waited on a cancelled spec, and what waited on those.
fn taken_with(v: &Value) -> String {
    [("cancelled", " Cancelled with it: "), ("held", " Put on hold: ")]
        .iter()
        .filter_map(|(key, said)| {
            let tasks: Vec<&str> = v.get(*key)?.as_array()?.iter().filter_map(Value::as_str).collect();
            (!tasks.is_empty()).then(|| format!("{said}{}.", tasks.join(", ")))
        })
        .collect()
}

/// The Kanban's other moves, made by this agent (`POST /agentmux/work/act`).
async fn run_work_edit(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let self_id = std::env::var("AGENTMUX_AGENT_ID").ok().filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("AGENTMUX_AGENT_ID is not set"))?;
    let id = task_id(arguments)?;
    refuse_unused_fields(name, arguments)?;
    let action = match name {
        "WorkEdit" => "edit",
        "WorkMove" => "move",
        "WorkStart" => "start",
        "WorkAnswer" => "answer",
        "WorkCancel" => "cancel",
        "WorkReopen" => "reopen",
        "WorkRetry" => "retry",
        "WorkTakeBack" => "release",
        _ => "reassign",
    };
    let text = arguments.get("text").or_else(|| arguments.get("reason")).and_then(|v| v.as_str()).unwrap_or("");
    let mut body = serde_json::json!({ "agent_id": self_id, "action": action, "id": id, "text": text });
    for key in ["title", "payload", "kind", "priority", "repo", "review", "after", "hold", "rank", "confirm", "followers", "board", "drop_deps", "done_when", "epic"] {
        if let Some(v) = arguments.get(key).filter(|v| !v.is_null()) {
            body[key] = v.clone();
        }
    }
    if let Some(target) = arguments.get("target_agent").and_then(|v| v.as_str()) {
        // Empty means anyone. A typed name is resolved now, as `enqueue` does, so a stable id
        // still finds the agent after a rename.
        body["target"] = if target.is_empty() {
            serde_json::json!("")
        } else {
            match resolve_agent_target_at_boundary(&client, local_url, auth_key, target).await? {
                crate::identity::BoundaryResolution::NoSuchAgent(close) => anyhow::bail!("{}", no_such_target(target, &close)),
                r => serde_json::json!(r.uid().unwrap_or_else(|| target.to_string())),
            }
        };
    }
    let url = format!("{}/agentmux/work/act", local_url.trim_end_matches('/'));
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
        .map_err(|e| anyhow::anyhow!("work {action} request failed: {e}"))?;
    let status = resp.status();
    let reply = resp.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&reply).unwrap_or(serde_json::json!({}));
    if status == reqwest::StatusCode::NOT_FOUND && v.get("error").is_none() {
        anyhow::bail!("This AgentMux can't {action} tasks for agents yet; ask the operator to do it in the Kanban.");
    }
    if !status.is_success() {
        let why = v.get("error").and_then(|e| e.as_str()).map(str::to_string).unwrap_or(reply);
        anyhow::bail!("Tasks {action}: {why}");
    }
    // A take back or reassign of a task with a branch or PR asks first: say what it asked.
    if let Some(ask) = v.get("confirm").and_then(|c| c.as_str()) {
        return Ok(format!("Task {} not changed. {ask} Call again with confirm: true to go ahead.", shown_id(id)));
    }
    if action == "move" && v.get("ref").is_some() {
        let to = v.get("ref").and_then(|r| r.as_str()).unwrap_or("");
        let from = v.get("from").and_then(|r| r.as_str()).unwrap_or("");
        let dropped = v.get("dropped_dependencies").and_then(|d| d.as_array()).filter(|d| !d.is_empty());
        let dropped = dropped.map(|d| format!(" Its dependencies on {} were removed.", d.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "))).unwrap_or_default();
        let cleared = if v.get("target_cleared").and_then(|c| c.as_bool()) == Some(true) { " Its target agent is not on that board's agent list, so it is for anyone now." } else { "" };
        return Ok(format!("Task {from} moved to {to} (the original is closed pointing to it).{dropped}{cleared}"));
    }
    if let Some(done) = work_epics::edited(&v) {
        return Ok(done);
    }
    Ok(format!("Task {}: {action} done.{}{}", shown_id(id), taken_with(&v), work_epics::note(&v)))
}

async fn run_work_list(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let url = format!("{}/agentmux/work", local_url.trim_end_matches('/'));
    let state = arguments.get("state").and_then(|v| v.as_str()).unwrap_or("");
    let limit = arguments.get("limit").and_then(|v| v.as_i64()).unwrap_or(50);
    let board = arguments.get("board").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    // Built via reqwest's own query serializer, NOT string
    // concatenation (reagent P2 on PR #2902): `state` is a free-form
    // string in this tool's schema, not a validated enum, so a value
    // containing `&`, `#`, or `%` would otherwise corrupt the query
    // rather than being sent as the literal the caller intended.
    let mut query = vec![("state", state.to_string()), ("limit", limit.to_string())];
    if !board.is_empty() {
        query.push(("board", board.to_string()));
    }
    if let Some(epic) = arguments.get("epic").and_then(|v| v.as_str()) {
        query.push(("epic", epic.to_string()));
    }
    let resp = client
        .get(&url)
        .query(&query)
        .header(AUTH_KEY_HEADER, auth_key)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("work list request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Tasks list failed: HTTP {status} — {text}");
    }
    let v: Value = serde_json::from_str(&text).unwrap_or(serde_json::json!({}));
    if let Some(epics) = v.get("epics").and_then(Value::as_array) {
        return Ok(work_epics::list_text(epics));
    }
    if v.get("epic_ref").is_some() {
        return Ok(work_epics::text(&v));
    }
    let items = v.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let note = v.get("note").and_then(|n| n.as_str()).map(|n| format!("\n{n}")).unwrap_or_default();
    if items.is_empty() {
        let on = v.get("board").and_then(|b| b.as_str()).filter(|b| *b != "all").map(|b| format!(" on board {b}")).unwrap_or_default();
        return Ok(format!("Queue is empty{on}.{note}"));
    }
    let mut out = format!("{} work item(s){}:\n", items.len(), v.get("board").and_then(|b| b.as_str()).map(|b| format!(" on {b}")).unwrap_or_default());
    for it in &items {
        let id = it.get("ref").and_then(|x| x.as_str()).map(str::to_string)
            .or_else(|| it.get("num").and_then(|x| x.as_i64()).map(|n| format!("#{n}")))
            .unwrap_or_else(|| it.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string());
        let st = it.get("state").and_then(|x| x.as_str()).unwrap_or("");
        let title = it.get("title").and_then(|x| x.as_str()).unwrap_or("");
        let holder = it.get("claimed_by").and_then(|x| x.as_str()).unwrap_or("");
        let target = it.get("target_agent").and_then(|x| x.as_str()).unwrap_or("");
        let group = it.get("target_group").and_then(|x| x.as_str()).unwrap_or("");
        // Who it is for (a started task is for its holder: said once), and who holds it.
        let for_who = if !target.is_empty() && target != holder {
            format!(", for {target}")
        } else if target.is_empty() && !group.is_empty() {
            format!(", for group {group}")
        } else {
            String::new()
        };
        let held = if holder.is_empty() { String::new() } else { format!(", held by {holder}") };
        out.push_str(&format!("  {id}  {st}{for_who}{held}  {title}\n"));
        // `result` is the completion trace for a done item, and the
        // reason for a failed/released one — the very thing
        // WorkComplete calls "the only record". Omitting it here left
        // that record unreachable through the only agent-facing read
        // tool (Codex P2 on PR #2902).
        let result = it.get("result").and_then(|x| x.as_str()).unwrap_or("");
        if !result.is_empty() {
            // A task with a holder (claimed, or blocked on a question) is not finished: what it carries
            // is why a PREVIOUS holder handed it back ("agent stopped", "agent quit"), which its current
            // holder was told when it claimed. Printed as a verdict, it reads as if this holder stopped.
            if matches!(st, "claimed" | "blocked") {
                out.push_str(&format!("      (handed back earlier: {result})\n"));
            } else {
                out.push_str(&format!("      -> {result}\n"));
            }
        }
    }
    out.push_str(note.trim_start_matches('\n'));
    Ok(out)
}

/// One task whole (`GET /agentmux/work/:id`): the instruction it was filed with and everything the board holds about it.
async fn run_work_get(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let id = task_id(arguments)?;
    let url = format!("{}/agentmux/work/{}", local_url.trim_end_matches('/'), path_seg(id));
    let resp = client
        .get(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("work get request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if status == reqwest::StatusCode::NOT_FOUND {
        if let Some(why) = work_epics::missing(&text) {
            anyhow::bail!("Tasks get: {why} that you can see. Tasks list with epic: \"all\" shows yours.");
        }
        anyhow::bail!("Tasks get: no task {} that you can see. Tasks list shows the ones on your boards.", shown_id(id));
    }
    if !status.is_success() {
        anyhow::bail!("Tasks get failed: HTTP {status} — {}", refusal_words(&text));
    }
    let v: Value = serde_json::from_str(&text).unwrap_or(serde_json::json!({}));
    if v.get("epic_ref").is_some() {
        return Ok(work_epics::text(&v));
    }
    Ok(task_text(&v, id, agentmux_common::time::now_ms()) + &work_epics::line(&v))
}

/// A task's tokens (`GET /agentmux/work/:id/tokens`): where its tally went, as srv words it. Counts only, and only when asked.
async fn run_work_tokens(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let id = task_id(arguments)?;
    let url = format!("{}/agentmux/work/{}/tokens", local_url.trim_end_matches('/'), path_seg(id));
    let resp = client
        .get(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("work tokens request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if status == reqwest::StatusCode::NOT_FOUND {
        anyhow::bail!("Tasks tokens: no task {} that you can see. Tasks list shows the ones on your boards.", shown_id(id));
    }
    if !status.is_success() {
        anyhow::bail!("Tasks tokens failed: HTTP {status} — {}", refusal_words(&text));
    }
    let v: Value = serde_json::from_str(&text).unwrap_or(serde_json::json!({}));
    Ok(v.get("text").and_then(|t| t.as_str()).unwrap_or("No tokens counted.").to_string())
}

/// How long ago, in the words a history line uses.
fn ago_words(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    match s {
        0..=89 => format!("{s} s ago"),
        90..=5_399 => format!("{} min ago", (s + 30) / 60),
        5_400..=129_599 => format!("{} h ago", (s + 1_800) / 3_600),
        _ => format!("{} d ago", (s + 43_200) / 86_400),
    }
}

/// A task as `get` shows it: who it is for and who holds it, its links, the instruction it was filed with,
/// then the holder's note, question and checklist, what it starts after, and its last history lines.
fn task_text(v: &Value, id: &str, now_ms: i64) -> String {
    let s = |o: &Value, k: &str| o.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let card = v.get("card").cloned().unwrap_or(serde_json::json!({}));
    let name = match (s(&card, "task_ref"), card.get("num").and_then(|n| n.as_i64())) {
        (r, _) if !r.is_empty() => format!("task {r}"),
        (_, Some(n)) => format!("task #{n}"),
        _ => format!("work item {id}"),
    };
    let (target, holder) = (s(v, "target_agent"), s(v, "claimed_by"));
    let mut head = format!("{name} ({}", s(v, "state"));
    if !target.is_empty() && target != holder {
        head.push_str(&format!(", for {target}"));
    }
    if !holder.is_empty() {
        head.push_str(&format!(", held by {holder}"));
    }
    head.push(')');
    let mut out = format!("{head}\nTitle: {}\n", s(v, "title"));
    let mut links = Vec::new();
    for (key, label) in [("repo", "repo"), ("branch", "branch"), ("pr_url", "PR"), ("doc", "document")] {
        let val = s(&card, key);
        if !val.is_empty() {
            let note = if key == "doc" { doc_note(&val) } else { "" };
            links.push(format!("{label}: {val}{note}"));
        }
    }
    if !links.is_empty() {
        out.push_str(&format!("Links: {}\n", links.join("; ")));
    }
    let kind = s(v, "kind");
    if !kind.is_empty() {
        out.push_str(&format!("Kind: {kind}\n"));
    }
    let tokens = s(v, "token_line");
    if !tokens.is_empty() {
        out.push_str(&format!("{tokens}\n"));
    }
    for (key, label) in [("question", "Open question"), ("note", "Holder's last note")] {
        let val = s(&card, key);
        if !val.is_empty() {
            out.push_str(&format!("{label}: {val}\n"));
        }
    }
    if let Some(items) = card.get("checklist").and_then(|c| c.as_array()).filter(|c| !c.is_empty()) {
        out.push_str("Checklist:\n");
        for it in items {
            let mark = match s(it, "status").as_str() {
                "completed" => "x",
                "in_progress" => "~",
                _ => " ",
            };
            out.push_str(&format!("  [{mark}] {}\n", s(it, "text")));
        }
    }
    out.push_str(&format!("\nThe task as it was filed (its payload):\n{}\n", s(v, "payload")));
    let result = s(v, "result");
    if !result.is_empty() {
        out.push_str(&format!("\nResult recorded on it: {result}\n"));
    }
    out.push_str(&points_text(card.get("done")));
    out.push_str(&starts_after_text(card.get("after")));
    if let Some(events) = v.get("history").and_then(|h| h.as_array()).filter(|h| !h.is_empty()) {
        out.push_str(&format!("\n\nHistory (last {}):\n", events.len()));
        for ev in events {
            let at = ev.get("at").and_then(|a| a.as_i64()).unwrap_or(0);
            let (from, to) = (s(ev, "from_state"), s(ev, "to_state"));
            let moved = match (from.as_str(), to.as_str()) {
                (f, t) if f == t => String::new(),
                ("", t) => format!(" {t}"),
                (f, t) => format!(" {f} -> {t}"),
            };
            let body = s(ev, "body");
            let body = if body.is_empty() { String::new() } else { format!(": {body}") };
            out.push_str(&format!("  {} {} {}{moved}{body}\n", ago_words(now_ms - at), s(ev, "actor"), s(ev, "kind")));
        }
    }
    out.trim_end().to_string()
}

/// The boards, and managing them (`GET` and `POST /agentmux/work/boards`).
async fn run_work_boards(name: &str, arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, block_id, client, .. } = *cx;
    require_agent_env(local_url, auth_key, block_id)?;
    let url = format!("{}/agentmux/work/boards", local_url.trim_end_matches('/'));
    let action = match name {
        "WorkBoardCreate" => "create",
        "WorkBoardEdit" => "edit",
        "WorkBoardArchive" => "archive",
        "WorkBoardUnarchive" => "unarchive",
        "WorkBoardDefault" => "default",
        "WorkBoardDelete" => "delete",
        "WorkBoardCancelDelete" => "cancel_delete",
        _ => "",
    };
    let resp = if action.is_empty() {
        let archived = arguments.get("archived").and_then(|v| v.as_bool()).unwrap_or(false);
        client.get(&url).query(&[("archived", archived.to_string())]).header(AUTH_KEY_HEADER, auth_key).send().await
    } else {
        let mut body = serde_json::json!({ "action": action });
        for key in ["board", "name", "slug", "readable", "agents", "stages", "stages_reset", "stages_rev"] {
            if let Some(v) = arguments.get(key).filter(|v| !v.is_null()) {
                body[key] = v.clone();
            }
        }
        client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
    }
    .map_err(|e| anyhow::anyhow!("boards request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or(serde_json::json!({}));
    if !status.is_success() {
        let why = v.get("error").and_then(|e| e.as_str()).map(str::to_string).unwrap_or(text);
        anyhow::bail!("Tasks {}: {why}", if action.is_empty() { "boards".to_string() } else { format!("board_{action}") });
    }
    Ok(boards_text(action, &v))
}

/// ", stages (rev 2): Needs you [amber: needs] | Done [green: merged+released]" for a board with its own
/// stage set; nothing for the default eight (so the list stays short). An agent reads this to know
/// what to send back with `stages` and `stages_rev`.
fn stages_text(b: &Value) -> String {
    if b.get("stages_default").and_then(Value::as_bool).unwrap_or(true) {
        return String::new();
    }
    let Some(list) = b.get("stages").and_then(|s| s.get("stages")).and_then(Value::as_array) else { return String::new() };
    let one = |st: &Value| {
        let s = |k: &str| st.get(k).and_then(Value::as_str).unwrap_or("");
        let takes: Vec<&str> = st.get("takes").and_then(Value::as_array).map(|t| t.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        format!("{} [{}: {}]", s("name"), s("colour"), takes.join("+"))
    };
    let rev = b.get("stages_rev").and_then(Value::as_i64).unwrap_or(0);
    format!(", stages (rev {rev}): {}", list.iter().map(one).collect::<Vec<_>>().join(" | "))
}

/// What the boards answers say: the list, or the board a change left.
fn boards_text(action: &str, v: &Value) -> String {
    let line = |b: &Value| {
        let s = |k: &str| b.get(k).and_then(|x| x.as_str()).unwrap_or("");
        let n = |k: &str| b.get(k).and_then(|x| x.as_i64()).unwrap_or(0);
        let flag = |k: &str| b.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
        let agents = b.get("agents").and_then(|a| a.as_array()).filter(|a| !a.is_empty()).map(|a| {
            format!(", agents: {}", a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "))
        });
        format!(
            "{} ({}){}{}{}: {} open of {} task(s){}{}",
            s("slug"),
            s("name"),
            if flag("default") { " [default]" } else { "" },
            if flag("archived") { " [archived]" } else { "" },
            if b.get("pending_delete_at").is_some_and(|p| !p.is_null()) { " [being deleted]" } else { "" },
            n("open"),
            n("total"),
            agents.unwrap_or_default(),
            stages_text(b),
        )
    };
    match action {
        "" => {
            let boards = v.get("boards").and_then(|b| b.as_array()).cloned().unwrap_or_default();
            let mut out = format!("{} board(s) you see:\n", boards.len());
            for b in &boards {
                out.push_str(&format!("  {}\n", line(b)));
            }
            out
        }
        "delete" if v.get("deleted").and_then(|d| d.as_bool()) == Some(true) => "Board deleted.".to_string(),
        "delete" => v.get("note").and_then(|n| n.as_str()).unwrap_or("The board will be deleted shortly.").to_string(),
        _ => match v.get("board") {
            Some(b) => format!("Done. {}", line(b)),
            None => "Done.".to_string(),
        },
    }
}

/// The task an action names, as it goes in a URL path: its id, or its number
/// with or without the `#` the answers print (a raw `#` would start the URL's
/// fragment). Anything else that isn't an id character is refused.
/// What srv refused with, in words: its `error` when the answer is JSON that has one, else the answer as it came
/// (a UI task handed in without media is told what to attach, or to say why it can't).
fn refusal_words(reply: &str) -> String {
    serde_json::from_str::<Value>(reply)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| reply.to_string())
}

/// " Attached: a.png (image), b.webm (recording)." for the files an update or submit carried, else "".
fn attached_text(v: &Value) -> String {
    let Some(list) = v.get("attached").and_then(Value::as_array).filter(|l| !l.is_empty()) else { return String::new() };
    let names: Vec<String> = list
        .iter()
        .map(|m| {
            let name = m.get("name").and_then(Value::as_str).unwrap_or("file");
            let kind = m.get("kind").and_then(Value::as_str).unwrap_or("file");
            format!("{name} ({kind})")
        })
        .collect();
    format!(" Attached: {}.", names.join(", "))
}

/// The tasks `self_id` holds in `state` on any board, each with its attempt.
async fn held_in(state: &str, self_id: &str, cx: &ToolCtx<'_>) -> Vec<(String, i64)> {
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    let url = format!("{}/agentmux/work", local_url.trim_end_matches('/'));
    match client.get(&url).query(&[("state", state), ("limit", "200"), ("board", "all")]).header(AUTH_KEY_HEADER, auth_key).send().await {
        Ok(resp) => resp.json::<Value>().await.ok(),
        Err(_) => None,
    }
    .and_then(|v| v.get("items").and_then(Value::as_array).cloned())
    .unwrap_or_default()
    .iter()
    .filter(|it| it.get("claimed_by").and_then(Value::as_str) == Some(self_id) && it.get("state").and_then(Value::as_str).is_none_or(|s| s == state))
    .filter_map(|it| {
        let task = it.get("ref").and_then(Value::as_str).map(|r| r.trim_start_matches('#').to_string())
            .or_else(|| it.get("num").and_then(Value::as_i64).map(|n| n.to_string()))?;
        Some((task, it.get("attempts").and_then(Value::as_i64)?))
    })
    .collect()
}

/// The refusal for a call without `attempt`: the tasks this agent holds, each with the attempt to pass. A
/// weak model repeats a bare refusal; this one says what to send. It never fills the attempt in: the
/// argument is how srv rejects a stale holder, and a default would defeat it.
async fn missing_attempt(arguments: &Value, self_id: &str, cx: &ToolCtx<'_>) -> anyhow::Error {
    let asked = arguments.get("id").and_then(|v| v.as_str()).map(|s| s.trim().trim_start_matches('#')).unwrap_or("");
    // A task asked about with `Tasks ask` is `blocked` and still held: update and submit still take it.
    let mut held = held_in("claimed", self_id, cx).await;
    held.extend(held_in("blocked", self_id, cx).await);
    let mine = held.iter().find(|(task, _)| !asked.is_empty() && task == asked);
    anyhow::anyhow!(match (mine, held.as_slice()) {
        (Some((task, n)), _) => format!("missing required parameter: attempt. You hold #{task} as attempt {n}: pass id={task} attempt={n}."),
        (None, []) => "missing required parameter: attempt (from the Tasks claim answer). You hold no claimed task: claim one first, and pass the attempt it answers.".to_string(),
        (None, held) => format!(
            "missing required parameter: attempt (from the Tasks claim answer). You hold: {}. Pass the id and attempt of the one you mean.",
            held.iter().map(|(task, n)| format!("#{task} (attempt {n})")).collect::<Vec<_>>().join(", ")
        ),
    })
}

/// An `update` that only leaves a note and/or links: the part of `update` that needs no claim. A checklist,
/// files, or the UI flags are the holder's, and still ask for the attempt.
fn is_only_a_note(arguments: &Value) -> bool {
    let text = |v: Option<&Value>| v.and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty());
    let links = arguments.get("links");
    let has_text = text(arguments.get("note")) || ["pr", "branch", "doc"].iter().any(|k| text(links.and_then(|l| l.get(*k))));
    let holder_only = ["checklist", "files", "captions", "ui_change", "no_media_reason"].iter().any(|k| arguments.get(*k).is_some_and(|v| !v.is_null()));
    has_text && !holder_only
}

/// Whether this agent holds the task the call names (claimed, or blocked on a question it asked).
async fn holds_it(arguments: &Value, self_id: &str, cx: &ToolCtx<'_>) -> bool {
    let asked = arguments.get("id").and_then(|v| v.as_str()).map(|s| s.trim().trim_start_matches('#')).unwrap_or("");
    let mut held = held_in("claimed", self_id, cx).await;
    held.extend(held_in("blocked", self_id, cx).await);
    held.iter().any(|(task, _)| task == asked)
}

/// `Tasks update` with a note or links and no attempt, on a task nobody holds: srv writes it on the card as
/// this agent's, with no claim and no attempt used. srv refuses it, saying what to do instead, if someone holds it.
async fn note_on_unheld(id: &str, arguments: &Value, self_id: &str, cx: &ToolCtx<'_>) -> Result<String> {
    let ToolCtx { local_url, auth_key, client, .. } = *cx;
    let str_arg = |k: &str| arguments.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
    let links = arguments.get("links").cloned().unwrap_or(Value::Null);
    let url = format!("{}/agentmux/work/{}/update", local_url.trim_end_matches('/'), path_seg(id));
    let body = serde_json::json!({
        "agent_id": self_id,
        "note": str_arg("note"),
        "pr_url": links.get("pr").and_then(|v| v.as_str()),
        "unpr": links.get("unpr").and_then(|v| v.as_str()),
        "branch": links.get("branch").and_then(|v| v.as_str()),
        "doc": links.get("doc").and_then(|v| v.as_str()),
    });
    let resp = client.post(&url).header(AUTH_KEY_HEADER, auth_key).json(&body).send().await
        .map_err(|e| anyhow::anyhow!("work update request failed: {e}"))?;
    let status = resp.status();
    let reply = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        // A 409 here is srv's own words (the task is held by someone), not "your claim is old".
        anyhow::bail!("Tasks update failed: HTTP {status} — {}", refusal_words(&reply));
    }
    Ok(format!(
        "Noted on task {id}: nobody holds it, so no claim or attempt was needed. The card shows the note as written by {self_id}."
    ))
}

fn task_id(arguments: &Value) -> Result<&str> {
    let id = arguments
        .get("id")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().trim_start_matches('#'))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required parameter: id"))?;
    // `work#12`: a task number on a board; the slug is letters, digits and hyphens.
    let plain = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let ok = match id.split_once('#') {
        Some((slug, num)) => !slug.is_empty() && plain(slug) && !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()),
        None => plain(id),
    };
    if !ok {
        anyhow::bail!("id {id:?} is neither a task number (12 or work#12) nor a task id");
    }
    Ok(id)
}

/// A task ref as one URL path segment (a raw `#` would start the URL's fragment).
fn path_seg(id: &str) -> String {
    id.replace('#', "%23")
}

/// How an answer writes the id it was given: `#12`, or `work#12` as it is.
fn shown_id(id: &str) -> String {
    if id.contains('#') { id.to_string() } else { format!("#{id}") }
}

/// The arguments with a bare task number made a ref on the board they name (`board: "work"`, `id: "12"` is
/// `work#12`), when the board is given as a slug. Not for `move` (its board is where the task goes), nor
/// where the board is not about the id.
///
/// A board that is not a slug (a display name) cannot make the ref, and the number must not fall back to
/// the default board's task of that number: that is an error, naming the way to say it.
fn scoped(name: &str, arguments: &Value) -> Result<Option<Value>> {
    if matches!(name, "WorkMove" | "WorkEnqueue" | "WorkList") || name.starts_with("WorkBoard") {
        return Ok(None);
    }
    let Some(board) = arguments.get("board").and_then(|b| b.as_str()).map(str::trim).filter(|b| !b.is_empty()) else {
        return Ok(None);
    };
    let Some(id) = arguments.get("id").and_then(|i| i.as_str()).map(|i| i.trim().trim_start_matches('#')) else {
        return Ok(None);
    };
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return Ok(None);
    }
    let slug = board.len() <= 24 && !board.starts_with('-') && board.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !slug {
        anyhow::bail!(
            "Task {id} on board \"{board}\": give the board by its slug (Tasks boards lists them), or the id as slug#{id}. \
             A bare number alone would mean the default board's task."
        );
    }
    let mut a = arguments.clone();
    a["id"] = Value::String(format!("{board}#{id}"));
    Ok(Some(a))
}

/// A task as an answer names it: `#12` when srv gave it a number, else its id.
fn task_name(v: &Value, id: &str) -> String {
    if let Some(r) = v.get("ref").and_then(|r| r.as_str()) {
        return format!("task {r}");
    }
    match v.get("num").and_then(|n| n.as_i64()) {
        Some(n) => format!("task #{n}"),
        None => format!("work item {id}"),
    }
}

/// What follows a document's path in a task's text for an agent that can't open that path. A task's document is a
/// path on the host, written by the agent that made it; an agent in a container sees only its own mounts, so the
/// path often leads nowhere there. It is told so, and who can send the file, instead of finding out by failing to read.
const UNREADABLE_DOC: &str = " (a path on the host that this container can't open: ask whoever gave you the task, or \
     its leader, to send the file to you with Message files)";

/// [`UNREADABLE_DOC`] when `in_container` and `readable` says the path can't be opened here, else nothing.
fn unreadable_note(doc: &str, in_container: bool, readable: impl Fn(&str) -> bool) -> &'static str {
    if in_container && !readable(doc) {
        UNREADABLE_DOC
    } else {
        ""
    }
}

/// [`unreadable_note`] for this process. Not in this crate's own tests: other tests set `AGENTMUX_IN_CONTAINER` in
/// the one process they all share, so reading it here would make a text test depend on which test ran beside it; the rule is
/// tested on `unreadable_note` itself.
fn doc_note(doc: &str) -> &'static str {
    let in_container = !cfg!(test) && crate::self_keys::in_container();
    unreadable_note(doc, in_container, |p| std::path::Path::new(p).is_file())
}

/// What a claimed task starts after, with each one's document: a build's agent
/// reads its spec there, however the build reached it. Empty when it starts
/// after nothing.
fn starts_after_text(after: Option<&Value>) -> String {
    let lines: Vec<String> = after
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .map(|t| {
                    let s = |k: &str| t.get(k).and_then(|x| x.as_str()).unwrap_or("");
                    let num = t.get("num").and_then(|n| n.as_i64()).map(|n| format!("#{n} ")).unwrap_or_default();
                    let doc = Some(s("doc")).filter(|d| !d.is_empty()).map(|d| format!(", document: {d}{}", doc_note(d))).unwrap_or_default();
                    format!("- {num}\"{}\" ({}{doc})", s("title"), s("state"))
                })
                .collect()
        })
        .unwrap_or_default();
    if lines.is_empty() {
        return String::new();
    }
    format!("\n\nThis task starts after:\n{}\nThe document is what to build; read it first.", lines.join("\n"))
}

/// The answer to `accept` or `send_back`: what was done, and what it set off.
fn decision_text(id: &str, accept: bool, v: &Value) -> String {
    let id = shown_id(id);
    if !accept {
        return format!("Task {id} was sent back. Its holder has the reason.");
    }
    match v.get("unlocked").and_then(|n| n.as_u64()).unwrap_or(0) {
        0 => format!("Task {id} is accepted."),
        n => format!("Task {id} is accepted. {n} waiting build{} told it can start.", if n == 1 { " was" } else { "s were" }),
    }
}

/// The answer to `hold` or `unhold`: where the task is now.
fn hold_text(id: &str, segment: &str, v: &Value) -> String {
    let name = v.get("name").and_then(|n| n.as_str()).filter(|n| !n.is_empty()).unwrap_or(id);
    let changed = v.get("changed").and_then(|c| c.as_bool()).unwrap_or(true);
    let who = v.get("for").and_then(|f| f.as_str()).filter(|f| !f.is_empty()).unwrap_or("anyone");
    match (segment, changed) {
        ("hold", true) => format!("Task {name} is on hold: no one takes it until it is taken off hold (Tasks unhold)."),
        ("hold", false) => format!("Task {name} was already on hold."),
        (_, true) => format!("Task {name} is off hold and waiting for {who}. To take it now: Tasks claim with id {name}."),
        _ => format!("Task {name} wasn't on hold; it is waiting for {who}."),
    }
}

/// The answer to finishing a task (`complete`, `submit`): where it went, and
/// the next task waiting for the caller, which it takes now (Kanban §6.5: an
/// agent goes on through its backlog).
fn finished_text(id: &str, v: &Value) -> String {
    let state = v.get("state").and_then(|s| s.as_str()).unwrap_or("done");
    let mut out = if v.get("waiting_for_check").and_then(Value::as_bool) == Some(true) {
        format!("Handed in task {id}: it waits in Review for its check to turn true. Nothing for you or the operator to do.")
    } else if state == "review" {
        format!("Handed in task {id}: it waits for the operator's review in the Kanban.")
    } else {
        format!("Completed task {id}.")
    };
    match v.get("next").filter(|n| !n.is_null()) {
        Some(next) => {
            let num = next.get("num").and_then(|n| n.as_i64()).map(|n| format!("#{n}")).unwrap_or_default();
            let title = next.get("title").and_then(|t| t.as_str()).unwrap_or("");
            let who = match next.get("requested_by_kind").and_then(|k| k.as_str()) {
                Some("operator") => " (requested by the operator)".to_string(),
                Some("agent") => next
                    .get("requested_by")
                    .and_then(|r| r.as_str())
                    .filter(|r| !r.is_empty())
                    .map(|r| format!(" (requested by {r})"))
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let more = v.get("waiting").and_then(|w| w.as_i64()).unwrap_or(1) - 1;
            let after = if more > 0 { format!(" {more} more after it.") } else { String::new() };
            out.push_str(&format!(
                "\n\nNext in your backlog: {num} \"{title}\"{who}. Claim it with Tasks claim and start.{after}"
            ));
        }
        None => out.push_str(" Your backlog is empty."),
    }
    out
}

/// What a hand-in says about the "done means" points: always sent, empty when there is nothing, so srv can tell this tool
/// from one that knows nothing of points.
fn done_answers(arguments: &Value) -> Value {
    arguments.get("done").filter(|d| d.is_array()).cloned().unwrap_or_else(|| Value::Array(Vec::new()))
}

/// An AgentMux that doesn't know "done means" takes the task and drops the points: say so.
fn points_not_taken(arguments: &Value, reply: &Value) -> &'static str {
    let asked = arguments.get("done_when").and_then(Value::as_array).is_some_and(|p| !p.is_empty());
    if asked && reply.get("done_when").is_none() {
        " The \"done means\" points were NOT taken (that AgentMux doesn't know them): put them in the payload."
    } else {
        ""
    }
}

/// The numbered points of a claimed task, with how to hand them in.
fn done_when_text(v: &Value) -> String {
    let lines: Vec<&str> = v.get("done_when").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if lines.is_empty() {
        return String::new();
    }
    format!("\n\nDone means (hand it in with done: [{{point, evidence}}], by number):\n  {}", lines.join("\n  "))
}

/// A card's points and where they stand, for `get`.
fn points_text(done: Option<&Value>) -> String {
    let Some(points) = done.and_then(|d| d.get("points")).and_then(Value::as_array).filter(|p| !p.is_empty()) else { return String::new() };
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut out = "\n\nDone means:".to_string();
    for (i, p) in points.iter().enumerate() {
        let standing = s(p, "standing");
        let mark = if standing == "met" { "x" } else { " " };
        out.push_str(&format!("\n  [{mark}] {}. {}", i + 1, s(p, "text")));
        if standing == "failed" || standing == "waiting" {
            out.push_str(&format!(" ({standing})"));
        }
        let evidence = s(p, "evidence");
        if !evidence.is_empty() {
            out.push_str(&format!(" - {} says: {evidence}", s(p, "by")));
        }
    }
    let sent_back = done.map(|d| s(d, "sent_back")).unwrap_or_default();
    if !sent_back.is_empty() {
        out.push_str(&format!("\n  Sent back: {sent_back}"));
    }
    out
}

/// Why `Tasks enqueue` refuses a target no agent answers to (#1257), and which ids it may have meant.
fn no_such_target(name: &str, did_you_mean: &[String]) -> String {
    let meant = match did_you_mean {
        [] => String::new(),
        [one] => format!(" Did you mean \"{one}\"?"),
        many => format!(" Did you mean one of: {}?", many.iter().map(|i| format!("\"{i}\"")).collect::<Vec<_>>().join(", ")),
    };
    format!(
        "No agent on this computer is called \"{name}\", so nobody could take this task.{meant} \
         Name it by its AGENTMUX_AGENT_ID (Agents list shows each one), its display name, the \
         display name's route form (\"Loap-3\" for \"Loap #3\"), or its uid; or leave \
         target_agent out to file it for anyone."
    )
}

#[cfg(test)]
mod call_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_number_works_with_or_without_its_hash() {
        assert_eq!(task_id(&serde_json::json!({"id": "#12"})).unwrap(), "12");
        assert_eq!(task_id(&serde_json::json!({"id": " 12 "})).unwrap(), "12");
        assert_eq!(task_id(&serde_json::json!({"id": "7f3a-b2"})).unwrap(), "7f3a-b2");
        assert!(task_id(&serde_json::json!({"id": "12/../x"})).is_err());
        assert!(task_id(&serde_json::json!({"id": "#"})).is_err());
    }

    #[test]
    fn a_task_ref_names_a_task_on_a_board() {
        assert_eq!(task_id(&serde_json::json!({"id": "work#12"})).unwrap(), "work#12");
        assert_eq!(task_id(&serde_json::json!({"id": "client-x#3"})).unwrap(), "client-x#3");
        assert!(task_id(&serde_json::json!({"id": "work#"})).is_err());
        assert!(task_id(&serde_json::json!({"id": "work#1#2"})).is_err());
        assert!(task_id(&serde_json::json!({"id": "#work#1"})).is_ok(), "a leading # is the hash of a number, then a ref");
        assert_eq!(path_seg("work#12"), "work%2312");
        assert_eq!(shown_id("12"), "#12");
        assert_eq!(shown_id("work#12"), "work#12");
    }

    #[test]
    fn a_bare_number_with_a_board_slug_becomes_that_boards_ref() {
        let a = serde_json::json!({ "id": "12", "board": "work", "reason": "r" });
        assert_eq!(scoped("WorkHold", &a).unwrap().unwrap()["id"], "work#12");
        assert_eq!(scoped("WorkHold", &serde_json::json!({ "id": "#12", "board": "work" })).unwrap().unwrap()["id"], "work#12");
        // Not where the board is a destination, not for a ref or an id.
        assert!(scoped("WorkMove", &a).unwrap().is_none());
        assert!(scoped("WorkHold", &serde_json::json!({ "id": "work#12", "board": "work" })).unwrap().is_none());
        assert!(scoped("WorkHold", &serde_json::json!({ "id": "12" })).unwrap().is_none());
        assert!(scoped("WorkBoardEdit", &serde_json::json!({ "board": "work", "id": "12" })).unwrap().is_none());
        // A display name with a bare number is refused, never read as the default board's task.
        let e = scoped("WorkCancel", &serde_json::json!({ "id": "1", "board": "Client X" })).unwrap_err().to_string();
        assert!(e.contains("slug") && e.contains("Client X"), "{e}");
    }

    #[test]
    fn a_decision_is_worded_with_what_it_unlocked() {
        let done = serde_json::json!({ "ok": true, "unlocked": 0 });
        assert_eq!(decision_text("12", true, &done), "Task #12 is accepted.");
        let unlocked = serde_json::json!({ "ok": true, "unlocked": 2 });
        assert!(decision_text("12", true, &unlocked).ends_with("2 waiting builds were told it can start."));
        let one = serde_json::json!({ "unlocked": 1 });
        assert!(decision_text("12", true, &one).ends_with("1 waiting build was told it can start."));
        assert!(decision_text("12", false, &done).contains("was sent back"));
    }

    #[test]
    fn a_claimed_build_is_shown_its_specs_document() {
        let after = serde_json::json!([{ "id": "w1", "num": 12, "title": "Spec: Kanban", "state": "done", "kind": "spec", "doc": "C:/work/SPEC_KANBAN.md" }]);
        let text = starts_after_text(Some(&after));
        assert!(text.contains("- #12 \"Spec: Kanban\" (done, document: C:/work/SPEC_KANBAN.md)"), "{text}");
        let no_doc = serde_json::json!([{ "num": 3, "title": "Fix first", "state": "done" }]);
        assert!(starts_after_text(Some(&no_doc)).contains("- #3 \"Fix first\" (done)"));
        assert_eq!(starts_after_text(Some(&serde_json::json!([]))), "");
        assert_eq!(starts_after_text(None), "", "an older srv sends none");
    }

    #[test]
    fn a_claim_shows_the_clone_line_before_the_title_and_nothing_when_there_is_none() {
        let item = serde_json::json!({ "title": "TT", "payload": "PP" });
        let v = serde_json::json!({ "num": 12 });
        let with = claimed_text(&v, &item, "i1", 1, "Your clone of a/b is up to date with GitHub's main (origin/main matches).");
        let (head, rest) = with.split_once("Title: TT").expect("title");
        assert!(head.contains("up to date") && head.ends_with("\n\n"), "{with}");
        assert!(rest.contains("PP"));
        let without = claimed_text(&v, &item, "i1", 1, "");
        assert!(without.contains("release for this task.\n\nTitle: TT"), "{without}");
    }

    #[test]
    fn a_claim_shows_a_hand_back_reason_even_when_the_next_claim_is_attempt_one() {
        let v = serde_json::json!({ "num": 12 });
        let item = serde_json::json!({ "title": "TT", "payload": "PP", "result": "needs the web repo" });
        let text = claimed_text(&v, &item, "i1", 1, "");
        assert!(text.contains("needs the web repo"), "{text}");
        assert!(text.contains("previous agent held this and handed it back"), "{text}");
        assert!(!text.contains("attempt 0"), "{text}");
    }

    #[test]
    fn an_agent_in_a_container_is_told_when_a_tasks_document_is_a_host_path_it_cannot_open() {
        let host_path = "C:/Users/me/.agentmux/agents/other/SPEC_X.md";
        // In a container, with a path that does not open there: told, and told what to do.
        let note = unreadable_note(host_path, true, |_| false);
        assert!(note.contains("can't open") && note.contains("Message files"), "{note}");
        // A path that does open there (a mount), or an agent on the host: nothing added.
        assert_eq!(unreadable_note(host_path, true, |_| true), "");
        assert_eq!(unreadable_note(host_path, false, |_| false), "");
    }

    #[test]
    fn hold_and_unhold_say_where_the_task_is_now() {
        let v = serde_json::json!({"name": "#12", "changed": true, "for": "Loap-3"});
        assert!(hold_text("12", "hold", &v).starts_with("Task #12 is on hold"));
        let off = hold_text("12", "unhold", &v);
        assert!(off.contains("waiting for Loap-3") && off.contains("claim with id #12"), "{off}");
        let same = serde_json::json!({"name": "#12", "changed": false, "for": ""});
        assert_eq!(hold_text("12", "hold", &same), "Task #12 was already on hold.");
        assert!(hold_text("12", "unhold", &same).ends_with("waiting for anyone."));
    }

    #[test]
    fn a_refusal_is_worded_not_shown_as_json() {
        assert_eq!(refusal_words(r#"{"ok":false,"error":"attach a screenshot, or say why"}"#), "attach a screenshot, or say why");
        assert_eq!(refusal_words("plain text"), "plain text");
        assert_eq!(refusal_words(r#"{"ok":false}"#), r#"{"ok":false}"#);
    }

    #[test]
    fn a_target_nobody_answers_to_is_refused_with_how_to_name_one() {
        let msg = no_such_target("Naki-9", &[]);
        assert!(msg.contains("\"Naki-9\"") && msg.contains("AGENTMUX_AGENT_ID") && msg.contains("for anyone"), "{msg}");
        assert!(!msg.contains("  "), "no source indentation in the text: {msg}");
        assert!(!msg.contains("Did you mean"), "nothing close, nothing offered: {msg}");
    }

    #[test]
    fn a_refusal_for_a_target_names_the_id_it_most_likely_meant() {
        let one = no_such_target("agent2-0630f", &["agent2".to_string()]);
        assert!(one.contains("Did you mean \"agent2\"?"), "{one}");
        let two = no_such_target("agent", &["agent2".to_string(), "agenty".to_string()]);
        assert!(two.contains("Did you mean one of: \"agent2\", \"agenty\"?"), "{two}");
        assert!(!one.contains("  "), "no source indentation in the text: {one}");
    }
}
