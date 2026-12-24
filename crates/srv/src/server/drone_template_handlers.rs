// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `jobs.templates.make_drone`: a drone made from an approved Drone template
//! (docs/specs/SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11.md, "What is a template?").
//!
//! The template's graph is rendered with the parameters given (the defaults
//! for the rest) and saved as a new drone, so it is an ordinary drone from
//! then on: editable, versioned, and the thing a job's `drone` action runs.
//! The template's trigger and limits come with it, and making it runs nothing.
//! A schedule or event trigger is on when the person makes the drone from its
//! settings form, which says when it runs; it is saved paused when the drone is
//! built to be filled in on the canvas, or by anyone but the person's window.
//! The template must be approved, exactly as a job made from a brief-based
//! template must.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::backend::job_templates::{self as jt, manifest::{JobTemplateKind, JobTemplateManifest}};
use crate::backend::rpc::actor::{actor_of, Actor};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::storage::drone_store::DroneStore;
use crate::drone::types::{DroneDefinition, DroneTrigger, DroneViewport};
use crate::server::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MakeDroneReq {
    /// An approved Drone template.
    pub id: String,
    /// Its version; the installed one when left out.
    #[serde(default)]
    #[ts(optional)]
    pub version: Option<String>,
    #[serde(default)]
    #[ts(type = "Record<string, unknown>")]
    pub params: Map<String, Value>,
    /// The new drone's name; the template's when left out.
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    /// Build the drone although a required text is not given: the field is left empty, to be filled in on the canvas.
    #[serde(default)]
    #[ts(optional)]
    pub fill_on_canvas: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MakeDroneResult {
    pub drone: DroneDefinition,
    /// The template pin a job made from this drone carries.
    pub template_version: String,
    pub template_hash: String,
}

/// The template's "When to run" as the drone's trigger: the settings filled into it, and the template's limits as its
/// policy. By hand is stored only when it carries a limit, as for any drone. `on`: whether a schedule or event trigger is on.
fn template_triggers(manifest: &JobTemplateManifest, params: &Map<String, Value>, on: bool) -> Result<Option<Vec<DroneTrigger>>, String> {
    let mut value = manifest.trigger.clone().unwrap_or_else(|| json!({ "kind": "manual" }));
    jt::graph::render_value(&mut value, params)?;
    if let (Some(trigger), Some(mut policy)) = (value.as_object_mut(), manifest.policy.clone()) {
        // This build can't run `max_turns` yet: left out, as for a job made from a template.
        if let Some(policy) = policy.as_object_mut() {
            policy.remove("max_turns");
        }
        trigger.insert("policy".into(), policy);
    }
    let mut trigger: DroneTrigger = serde_json::from_value(value).map_err(|e| format!("{}: its trigger can't be read: {e}", manifest.id))?;
    let by_hand = trigger.kind == "manual";
    trigger.enabled = by_hand || on;
    Ok((!by_hand || trigger.is_constrained_manual()).then(|| vec![trigger]))
}

/// The drone `req` describes, not yet saved.
pub(crate) fn build(svc: &jt::JobTemplates, req: &MakeDroneReq) -> Result<(DroneDefinition, String, String), String> {
    let id = req.id.trim();
    let version = match req.version.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => v.to_string(),
        None => svc
            .get(id)
            .and_then(|(info, _)| info.manifest.map(|m| m.version))
            .ok_or_else(|| format!("no template {id}"))?,
    };
    let approved = svc.resolve_approved(id, &version)?;
    if approved.manifest.kind != JobTemplateKind::Drone {
        return Err(format!("{id} is not a Drone template"));
    }
    let graph = approved.graph.as_ref().ok_or_else(|| format!("{id} has no graph"))?;
    let given = if req.fill_on_canvas == Some(true) { jt::manifest::blank_required(&approved.manifest, &req.params) } else { req.params.clone() };
    let rendered = jt::graph::render(graph, &approved.manifest, &given)?;
    // Built to be filled in on the canvas: its settings may be empty and nothing has said when it runs, so it is paused.
    let params = jt::manifest::resolve_params(&approved.manifest, &given)?;
    let triggers = template_triggers(&approved.manifest, &params, req.fill_on_canvas != Some(true))?;
    let name = req.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&approved.manifest.name);
    let drone = DroneDefinition {
        id: String::new(),
        name: name.to_string(),
        description: approved.manifest.description.clone(),
        graph: rendered,
        viewport: DroneViewport::default(),
        triggers,
        created_at: 0,
        updated_at: 0,
    };
    Ok((drone, approved.version, approved.hash))
}

/// `wanted` when no drone has that name, else `wanted 2`, `wanted 3` and so on: a drone made from a template without a name of
/// its own takes the template's, and two with one name could not be told apart in a list.
fn free_name(state: &AppState, wanted: &str) -> String {
    let taken: std::collections::HashSet<String> = state.id_store.drone_list().map(|l| l.into_iter().map(|d| d.name).collect()).unwrap_or_default();
    if !taken.contains(wanted) {
        return wanted.to_string();
    }
    (2u32..).map(|n| format!("{wanted} {n}")).find(|c| !taken.contains(c)).unwrap_or_else(|| wanted.to_string())
}

/// `by_person`: the person's own window asked, whose form said when the drone runs.
pub(crate) fn make_drone(state: &AppState, svc: &jt::JobTemplates, req: &MakeDroneReq, by_person: bool) -> Result<MakeDroneResult, String> {
    let (mut drone, template_version, template_hash) = build(svc, req)?;
    if !by_person {
        drone.triggers.iter_mut().flatten().filter(|t| t.kind != "manual").for_each(|t| t.enabled = false);
    }
    if req.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).is_none() {
        drone.name = free_name(state, &drone.name);
    }
    let drone = super::drone_handlers::upsert_drone(state, drone)?;
    tracing::info!(template = %req.id, drone = %drone.id, "drone made from a template");
    Ok(MakeDroneResult { drone, template_version, template_hash })
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed("jobs.templates.make_drone", move |req: MakeDroneReq, ctx| {
        let s = s.clone();
        async move {
            let svc = jt::service().ok_or_else(|| "job templates aren't available on this AgentMux".to_string())?;
            make_drone(&s, svc, &req, matches!(actor_of(&ctx), Actor::Operator | Actor::Person(_)))
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::backend::job_templates::JobTemplates;
    use crate::drone::storage::DroneStore;

    fn service(tmp: &std::path::Path) -> JobTemplates {
        service_with(tmp, json!({ "kind": "manual" }), None)
    }

    /// A template with this trigger and policy.
    fn service_with(tmp: &std::path::Path, trigger: Value, policy: Option<Value>) -> JobTemplates {
        let svc = JobTemplates::new(tmp.join("job-templates"), &tmp.join("data"), &[]);
        let dir = svc.templates_dir.join("acme.report");
        std::fs::create_dir_all(&dir).unwrap();
        let mut manifest = json!({
            "templateVersion": 1, "id": "acme.report", "name": "Report", "version": "1.0.0", "kind": "drone",
            "description": "Tell an agent about a repository.",
            "params": { "type": "object", "properties": {
                "repo": { "type": "string" },
                "owner": { "type": "string", "default": "loap" }
            }, "required": ["repo"] },
            "trigger": trigger
        });
        if let Some(policy) = policy {
            manifest["policy"] = policy;
        }
        let graph = json!({ "nodes": [
            { "id": "tell", "position": { "x": 0, "y": 0 },
              "data": { "kind": "message", "to": "{{param.owner}}", "body": "Look at {{param.repo}}: {{trigger.kind}}" } }
        ], "edges": [] });
        std::fs::write(dir.join("template.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
        std::fs::write(dir.join("graph.json"), serde_json::to_vec(&graph).unwrap()).unwrap();
        svc
    }

    /// `make_drone` as the person's window calls it.
    fn make(state: &AppState, svc: &JobTemplates, req: &MakeDroneReq) -> Result<MakeDroneResult, String> {
        make_drone(state, svc, req, true)
    }

    fn req(params: Value) -> MakeDroneReq {
        MakeDroneReq { id: "acme.report".into(), version: None, params: params.as_object().cloned().unwrap(), name: None, fill_on_canvas: None }
    }

    #[tokio::test]
    async fn an_approved_template_makes_a_drone_with_its_parameters_in_it() {
        let state = crate::server::tests::test_state();
        let tmp = tempfile::tempdir().unwrap();
        let svc = service(tmp.path());
        let r = req(json!({ "repo": "acme/site" }));
        assert!(make(&state, &svc, &r).unwrap_err().contains("isn't approved"), "the operator approves first");
        let hash = svc.get("acme.report").unwrap().0.hash;
        svc.approve("acme.report", &hash, "").unwrap();

        let made = make(&state, &svc, &r).unwrap();
        assert_eq!((made.drone.name.as_str(), made.template_version.as_str(), made.template_hash.as_str()), ("Report", "1.0.0", hash.as_str()));
        let data = &made.drone.graph.nodes[0].data;
        // The parameters are filled in; the drone's own references are left for the run.
        assert_eq!(data["to"], "loap");
        assert_eq!(data["body"], "Look at acme/site: {{trigger.kind}}");
        assert!(state.id_store.drone_get(&made.drone.id).unwrap().is_some(), "it is a saved drone now");
        let other = make(&state, &svc, &MakeDroneReq { name: Some("Mine".into()), ..r.clone() }).unwrap();
        assert_ne!(other.drone.id, made.drone.id, "each use makes its own drone");
        assert_eq!(other.drone.name, "Mine");
    }

    #[tokio::test]
    async fn a_drone_made_without_a_name_takes_the_templates_and_a_number_when_that_is_taken() {
        let state = crate::server::tests::test_state();
        let tmp = tempfile::tempdir().unwrap();
        let svc = service(tmp.path());
        let hash = svc.get("acme.report").unwrap().0.hash;
        svc.approve("acme.report", &hash, "").unwrap();
        let r = req(json!({ "repo": "acme/site" }));
        let names: Vec<String> = (0..3).map(|_| make(&state, &svc, &r).unwrap().drone.name).collect();
        assert_eq!(names, ["Report", "Report 2", "Report 3"]);
        // A name the caller gives is kept as given.
        let named = make(&state, &svc, &MakeDroneReq { name: Some("Report".into()), ..r.clone() }).unwrap();
        assert_eq!(named.drone.name, "Report");
    }

    #[tokio::test]
    async fn a_drone_to_fill_in_on_the_canvas_is_built_with_its_required_texts_empty() {
        let state = crate::server::tests::test_state();
        let tmp = tempfile::tempdir().unwrap();
        let svc = service(tmp.path());
        let hash = svc.get("acme.report").unwrap().0.hash;
        svc.approve("acme.report", &hash, "").unwrap();
        let none = req(json!({}));
        assert!(make(&state, &svc, &none).unwrap_err().contains("required"), "the settings form still needs it");
        let made = make(&state, &svc, &MakeDroneReq { fill_on_canvas: Some(true), ..none.clone() }).unwrap();
        // The text is left empty, where a person fills it in; what has a default keeps it.
        let data = &made.drone.graph.nodes[0].data;
        assert_eq!(data["to"], "loap");
        assert_eq!(data["body"], "Look at : {{trigger.kind}}");
        // A value that is given is still used.
        let given = make(&state, &svc, &MakeDroneReq { fill_on_canvas: Some(true), ..req(json!({ "repo": "acme/site" })) }).unwrap();
        assert_eq!(given.drone.graph.nodes[0].data["body"], "Look at acme/site: {{trigger.kind}}");
    }

    /// The template's trigger and limits come with the drone, its settings filled in. A schedule or event trigger is on only
    /// when the person made the drone from its settings; By hand with no limit is not stored.
    #[tokio::test]
    async fn a_drone_made_from_a_template_has_the_templates_trigger_and_limits() {
        let limits = json!({ "overlap": "skip", "catch_up": "skip", "max_turns": 5, "caps": { "run_usd": 1.0 } });
        let cron = json!({ "kind": "cron", "cron": "0 8 * * 1-5", "tz": "UTC" });
        let watch = json!({ "kind": "event", "source": "file_watch", "filter": { "path": "{{param.repo}}" } });
        let by_hand = json!({ "kind": "manual" });
        // (trigger, limits, built to fill in on the canvas, made by the person's window, the stored kind and whether it is on)
        for (trigger, policy, on_canvas, by_person, stored) in [
            (cron.clone(), Some(limits.clone()), false, true, Some(("cron", true))),
            (watch.clone(), Some(limits.clone()), false, true, Some(("event", true))),
            (cron.clone(), Some(limits.clone()), true, true, Some(("cron", false))),
            (cron.clone(), Some(limits.clone()), false, false, Some(("cron", false))),
            (by_hand.clone(), Some(limits.clone()), true, true, Some(("manual", true))),
            (by_hand.clone(), None, false, true, None),
        ] {
            let state = crate::server::tests::test_state();
            let tmp = tempfile::tempdir().unwrap();
            let svc = service_with(tmp.path(), trigger.clone(), policy);
            let hash = svc.get("acme.report").unwrap().0.hash;
            svc.approve("acme.report", &hash, "").unwrap();

            // A folder watch that is on needs an absolute folder, as this system writes one.
            let folder = tmp.path().join("acme").join("site").to_string_lossy().into_owned();
            let asked = MakeDroneReq { fill_on_canvas: on_canvas.then_some(true), ..req(json!({ "repo": folder })) };
            let made = make_drone(&state, &svc, &asked, by_person).unwrap();
            let Some((kind, enabled)) = stored else {
                assert!(made.drone.triggers().is_empty(), "{trigger}");
                continue;
            };
            assert_eq!(made.drone.triggers().len(), 1, "{trigger}");
            let t = &made.drone.triggers()[0];
            assert_eq!((t.kind.as_str(), t.enabled), (kind, enabled), "{trigger} {on_canvas} {by_person}");
            assert_eq!(t.policy.caps.as_ref().and_then(|c| c.run_usd), Some(1.0), "{trigger}");
            match kind {
                "cron" => assert_eq!(t.cron, "0 8 * * 1-5"),
                "event" => assert_eq!(t.filter["path"], folder.as_str()),
                _ => {}
            }
        }
    }

    #[tokio::test]
    async fn a_watched_folder_that_is_not_absolute_makes_no_drone() {
        let state = crate::server::tests::test_state();
        let tmp = tempfile::tempdir().unwrap();
        let watch = json!({ "kind": "event", "source": "file_watch", "filter": { "path": "{{param.repo}}" } });
        let svc = service_with(tmp.path(), watch, None);
        let hash = svc.get("acme.report").unwrap().0.hash;
        svc.approve("acme.report", &hash, "").unwrap();
        let before = state.id_store.drone_list().unwrap().len();
        let err = make(&state, &svc, &req(json!({ "repo": "acme/site" }))).unwrap_err();
        assert!(err.contains("absolute folder"), "{err}");
        assert_eq!(state.id_store.drone_list().unwrap().len(), before);
    }

    #[tokio::test]
    async fn a_bad_parameter_makes_no_drone() {
        let state = crate::server::tests::test_state();
        let tmp = tempfile::tempdir().unwrap();
        let svc = service(tmp.path());
        let hash = svc.get("acme.report").unwrap().0.hash;
        svc.approve("acme.report", &hash, "").unwrap();
        let before = state.id_store.drone_list().unwrap().len();
        for (params, why) in [
            (json!({}), "required"),
            (json!({ "repo": "x", "colour": "red" }), "takes no parameter"),
            (json!({ "repo": "{{trigger.job.name}}" }), "can't contain"),
        ] {
            let err = make(&state, &svc, &req(params.clone())).unwrap_err();
            assert!(err.contains(why), "{params}: {err}");
        }
        assert_eq!(state.id_store.drone_list().unwrap().len(), before);
    }
}
