// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `getdronepayloadschema`: what a drone can read of what starts it, for the canvas
//! (Drone real-world jobs spec §3.6; SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md §3.1.1). One answer per trigger of the
//! drone (saved with it), and what a hand run has. The legacy `jobs` key is kept for one release for an older frontend.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::backend::storage::drone_store::DroneStore;
use crate::backend::storage::drone_types::DroneTrigger;
use crate::drone::payload_schema::{by_hand_fields, fields_of, PayloadField};
use crate::server::AppState;

/// What `getdronepayloadschema` is asked.
#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PayloadSchemaReq {
    pub drone_id: String,
}

/// One trigger saved with the drone, and the fields it gives a run.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct TriggerPayload {
    pub trigger_id: String,
    pub trigger_name: String,
    /// `cron`, `every`, `once`, `manual` or `event`.
    pub kind: String,
    /// `timer`, or the event source: `app_event`, `file_watch`, `webhook_local`, `poll`, `expect`.
    pub trigger: String,
    pub fields: Vec<PayloadField>,
}

/// The legacy shape of [`TriggerPayload`], kept for an older canvas until the When-to-run editor ships.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct JobPayload {
    pub job_id: String,
    pub job_name: String,
    /// `timer`, or the event source: `app_event`, `file_watch`, `webhook_local`, `poll`, `expect`.
    pub trigger: String,
    pub fields: Vec<PayloadField>,
}

/// The answer: one entry per trigger, the legacy `jobs` alias, and what a run started by hand (or by an agent) has.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PayloadSchemaResp {
    pub triggers: Vec<TriggerPayload>,
    pub jobs: Vec<JobPayload>,
    pub by_hand: Vec<PayloadField>,
}

pub(crate) fn fields_from_triggers(triggers: &[DroneTrigger]) -> Vec<PayloadField> {
    triggers.iter().flat_map(|t| trigger_payload(t).fields).collect()
}

pub(crate) fn trigger_payload(trigger: &DroneTrigger) -> TriggerPayload {
    let source = trigger.event_source().map(str::to_string);
    let filter: Map<String, Value> = trigger.filter.clone();
    TriggerPayload {
        trigger_id: trigger.id.clone(),
        trigger_name: trigger.name.clone(),
        kind: trigger.kind.clone(),
        trigger: source.clone().unwrap_or_else(|| "timer".to_string()),
        fields: fields_of(source.as_deref(), &filter),
    }
}

/// `getdronepayloadschema`. The triggers are the drone's own, read from the shared store (id_store).
pub(crate) fn get_payload_schema(state: &AppState, cmd: PayloadSchemaReq) -> Result<PayloadSchemaResp, String> {
    let drone = state.id_store.drone_get(&cmd.drone_id).map_err(|e| format!("getdronepayloadschema: {e}"))?;
    let triggers: Vec<TriggerPayload> = drone.as_ref().map(|d| d.triggers().iter().map(trigger_payload).collect()).unwrap_or_default();
    let jobs = triggers
        .iter()
        .map(|t| JobPayload {
            job_id: t.trigger_id.clone(),
            job_name: t.trigger_name.clone(),
            trigger: t.trigger.clone(),
            fields: t.fields.clone(),
        })
        .collect();
    Ok(PayloadSchemaResp { triggers, jobs, by_hand: by_hand_fields() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::drone_types::{DroneDefinition, DroneTrigger};
    use serde_json::json;

    fn trigger(kind: &str, source: &str, filter: Value) -> DroneTrigger {
        DroneTrigger {
            id: "t1".into(),
            name: "watch".into(),
            kind: kind.into(),
            source: source.into(),
            filter: filter.as_object().cloned().unwrap_or_default(),
            ..Default::default()
        }
    }

    /// The triggers are read from the drone's own definition (id_store), and the legacy jobs alias mirrors them.
    #[tokio::test]
    async fn the_triggers_of_a_drone_are_read_from_its_definition() {
        let state = crate::server::tests::test_state();
        let drone = DroneDefinition {
            id: "d-1".into(),
            name: "nightly".into(),
            triggers: Some(vec![DroneTrigger { id: "jp-1".into(), name: "nightly".into(), ..Default::default() }]),
            ..Default::default()
        };
        state.id_store.drone_upsert(&drone).unwrap();
        let answer = get_payload_schema(&state, PayloadSchemaReq { drone_id: "d-1".into() }).unwrap();
        assert_eq!(answer.triggers.len(), 1);
        assert_eq!(answer.triggers[0].trigger_id, "jp-1");
        assert_eq!(answer.triggers[0].trigger, "timer");
        assert_eq!(answer.jobs.len(), 1);
        assert_eq!(answer.jobs[0].job_id, "jp-1");
        assert!(!answer.by_hand.is_empty());
        let none = get_payload_schema(&state, PayloadSchemaReq { drone_id: "missing".into() }).unwrap();
        assert!(none.triggers.is_empty());
    }

    #[test]
    fn a_timer_trigger_has_the_framing_and_what_the_sender_gave() {
        let p = trigger_payload(&trigger("cron", "", json!({})));
        assert_eq!(p.trigger, "timer");
        assert!(p.fields.iter().any(|f| f.path == "run_id" && f.clean));
    }

    #[test]
    fn an_event_trigger_has_its_sources_fields() {
        let p = trigger_payload(&trigger("event", "poll", json!({ "query": "tasks" })));
        assert_eq!(p.trigger, "poll");
        assert!(p.fields.iter().any(|f| f.path == "item.title" && !f.clean));
        assert!(p.fields.iter().any(|f| f.path == "item.num" && f.clean));
    }
}
