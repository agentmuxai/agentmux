// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The ongoing-mode route (§13): status, start for the plan's consented stores, extend, turn off, and the
//! per-store toggle. The watcher itself lives in `move_in_watch`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::backend::base::get_mux_data_dir;
use crate::backend::move_in::ongoing;
use crate::backend::move_in::stores::{self, Home};

use super::move_in_handlers::plan_id_of;
use super::AppState;

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OngoingBody {
    #[serde(default)]
    action: String,
    #[serde(default)]
    plan_id: String,
    #[serde(default)]
    tool: String,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    days: Option<i64>,
}

fn fail(status: StatusCode, why: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": why }))).into_response()
}

/// The per-store toggles the panel draws: the stores this computer has that can be imported, with whether
/// ongoing mode currently watches each.
fn store_toggles(selected: &[String]) -> Vec<Value> {
    let home = Home::current();
    stores::discover(&home)
        .into_iter()
        .filter(|store| store.tool.capability().importable())
        .map(|store| {
            let id = store.tool.id();
            json!({
                "id": id,
                "label": store.tool.label(),
                "found": store.found,
                // Read from the folders the person added, so it has no place of its own to be found in.
                "repoLevel": store.tool.repo_level(),
                "enabled": selected.iter().any(|s| s == id),
            })
        })
        .collect()
}

/// `POST /api/v1/move-in/ongoing`: read or change the ongoing transition watcher.
pub(crate) async fn handle_ongoing(State(state): State<AppState>, Json(body): Json<OngoingBody>) -> Response {
    let data_dir = get_mux_data_dir();
    let action = body.action.trim().to_string();
    let plan_asked = body.plan_id.trim().to_string();
    let tool = body.tool.trim().to_string();
    let enabled = body.enabled;
    let days = body.days;
    let kick_after = matches!(action.as_str(), "start" | "extend" | "toggleStore");
    // Turning it on or off is noted here too, for the other installed versions.
    let shared = state.global_transcript_store.clone().unwrap_or_else(|| state.filestore.clone());
    let result = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let now = agentmux_common::time::now_ms();
        let _state = matches!(action.as_str(), "start" | "extend" | "stop" | "toggleStore").then(ongoing::lock_state);
        match action.as_str() {
            "status" | "" => {}
            "start" => {
                let some_plan = if plan_asked.is_empty() {
                    crate::backend::move_in::plan::last_plan_id(&data_dir).ok_or("there is no dry run to keep importing from")?
                } else {
                    plan_asked.clone()
                };
                let plan_id = plan_id_of(&data_dir, &some_plan)?;
                let inventory = crate::backend::move_in::plan::read(&data_dir, &plan_id).ok_or("the plan could not be read")?;
                let tools = ongoing::tools_for_plan(&inventory);
                ongoing::note_on(&shared)?;
                let started = ongoing::start(&data_dir, &plan_id, now, tools)?;
                let status = ongoing::status_of(&started, now);
                return Ok(json!({ "ok": true, "ongoing": status, "stores": store_toggles(&started.tools) }));
            }
            "extend" => {
                let mut current = ongoing::read(&data_dir)?.ok_or("ongoing mode is not on")?;
                ongoing::extend(&mut current, now, days)?;
                ongoing::note_on(&shared)?;
                ongoing::write(&data_dir, &current)?;
                let status = ongoing::status_of(&current, now);
                return Ok(json!({ "ok": true, "ongoing": status, "stores": store_toggles(&current.tools) }));
            }
            "stop" => {
                let mut current = ongoing::read(&data_dir)?.unwrap_or_else(|| {
                    ongoing::State {
                        version: ongoing::ONGOING_VERSION,
                        enabled: false,
                        plan_id: String::new(),
                        started_ms: 0,
                        expires_ms: 0,
                        tools: Vec::new(),
                        last_check_ms: None,
                        last_success_ms: None,
                        last_imported: 0,
                        last_failed: 0,
                        last_error: None,
                        last_stamp: None,
                    }
                });
                ongoing::stop_polling(&mut current);
                ongoing::note_off(&shared)?;
                ongoing::write(&data_dir, &current)?;
                let status = ongoing::status_of(&current, now);
                return Ok(json!({ "ok": true, "ongoing": status, "stores": store_toggles(&current.tools) }));
            }
            "toggleStore" => {
                let mut current = ongoing::read(&data_dir)?.ok_or("ongoing mode is not on")?;
                let on = enabled.unwrap_or_else(|| !current.tools.iter().any(|t| t == &tool));
                ongoing::set_tool(&mut current, &tool, on)?;
                ongoing::write(&data_dir, &current)?;
                let status = ongoing::status_of(&current, now);
                return Ok(json!({ "ok": true, "ongoing": status, "stores": store_toggles(&current.tools) }));
            }
            other => return Err(format!("unknown action {other:?}; status, start, extend, stop or toggleStore")),
        }
        let current = ongoing::read(&data_dir)?;
        let tools = current.as_ref().map(|s| s.tools.clone()).unwrap_or_default();
        Ok(json!({
            "ok": true,
            "ongoing": current.as_ref().map(|s| ongoing::status_of(s, now)),
            "stores": store_toggles(&tools),
        }))
    })
    .await;
    match result {
        Ok(Ok(value)) => {
            if kick_after {
                super::move_in_watch::kick();
            }
            Json(value).into_response()
        }
        Ok(Err(e)) => fail(StatusCode::BAD_REQUEST, &e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the ongoing mode step failed: {e}")),
    }
}

/// The ongoing status for the status route and the MCP status action.
pub(crate) fn status_json(data_dir: &std::path::Path) -> Value {
    let now = agentmux_common::time::now_ms();
    match ongoing::read(data_dir) {
        Ok(Some(state)) => json!(ongoing::status_of(&state, now)),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_read_from_added_folders_is_marked_so_and_the_others_are_not() {
        let toggles = store_toggles(&["aider".to_string()]);
        assert!(!toggles.is_empty());
        for toggle in &toggles {
            let id = toggle["id"].as_str().unwrap();
            let added = matches!(id, "aider" | "exports");
            assert_eq!(toggle["repoLevel"], added, "{id}");
        }
        let aider = toggles.iter().find(|t| t["id"] == "aider").expect("aider is an importable store");
        assert_eq!(aider["enabled"], true);
    }
}
