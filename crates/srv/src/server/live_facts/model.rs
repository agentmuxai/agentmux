// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which model an agent runs on, and where that answer came from (spec §3 and §7). Pure: the caller reads
//! the runtime state and hands it in, so every order of preference is a test.
//!
//! In order: the model the agent's route sends to; the model its last reply came from (`observed`: the API's
//! own `model` field, so what really answered); what the CLI itself reported using (`effective`: its settings,
//! which a container's turns can run past); what its process was started with, then what its pane remembers
//! asking for (`requested`, not while a switch waits: the pane then names the next process's model); and
//! otherwise `unknown`, with why.

use serde::Serialize;

use crate::backend::agent_runtime::{is_claude_model, AgentRuntimeEvent, OwnServer};
use crate::backend::model_label::{label_of, same_model};

/// Where a model answer came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum ModelSource {
    /// The CLI reported it (`get_settings`, read after every turn).
    Effective,
    /// The model the agent's last reply came from.
    Observed,
    /// The agent's model route: the gateway sends its requests to this model.
    Route,
    /// What the process was started with or the pane remembers asking for: not yet confirmed by the CLI.
    Requested,
    /// Nothing says.
    Unknown,
}

/// The model route an agent is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RouteFacts {
    pub id: String,
    pub label: String,
}

/// The model and effort an agent runs on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ModelFacts {
    /// The model id, as its harness names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub id: Option<String>,
    /// A short name for it ("Sonnet 5.5"); the id itself when there is no shorter name.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
    pub source: ModelSource,
    /// Why there is no model, when `source` is `unknown`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub why: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    /// A model or effort change is waiting for the end of the turn, so the model shown is not yet the new one.
    pub pending_switch: bool,
    /// The short name of the model the waiting change will run, when the change is to another model (not to another effort).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pending_label: Option<String>,
    /// The short name of the model its definition asks for, when that is not the one it runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub definition_label: Option<String>,
    /// The route the agent is on, when it is on one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub route: Option<RouteFacts>,
    /// The model it runs (the one its last reply came from) is not the one it was asked to run: its definition's
    /// `--model`, else the one its pane picker asks for (a switch from the menu, a route, a resume).
    pub differs_from_definition: bool,
}

/// What the caller knows about one agent.
#[derive(Default)]
pub struct Inputs<'a> {
    /// The latest `agentruntime` event of its pane.
    pub event: Option<&'a AgentRuntimeEvent>,
    /// The model of the last call its pane made (`context_reading`).
    pub observed: Option<&'a str>,
    /// The route it is on: the route's id and label, the model's id and label.
    pub route: Option<(&'a str, &'a str, &'a str, &'a str)>,
    /// What the pane's `agent:runtime` or `agent:model` meta says it asked for.
    pub meta_model: Option<&'a str>,
    pub meta_effort: Option<&'a str>,
    /// The `--model` of its definition's flags.
    pub definition_model: Option<&'a str>,
    /// A process is alive in it.
    pub running: bool,
}

/// For an agent on a server of its own: what was asked for, from the pane's `meta_model`, with the process's `event` put
/// right to match.
///
/// Where the environment names a model, a launch passes it, whatever the pane picked, so that is what the pane asks for.
/// The `event`'s model is what the running process was started with, which a later change of the environment does not
/// alter: only a tier alias is read through, to the model that tier's variable names.
///
/// Where the environment names none, the CLI fills in a Claude model of its own, which says nothing about what the server
/// runs: that name is dropped, unless the definition's `--model` (`pinned`) or a pick in the Runtime menu (`picked`, as
/// srv remembers it) chose it. A model chosen only when the agent was made is not remembered as a pick, so it is dropped
/// like the default. The model a reply came from is the server's own word and is not looked at here.
pub(super) fn asked_of_own_server(
    server: &OwnServer,
    pinned: Option<&str>,
    picked: Option<&str>,
    meta_model: Option<&str>,
    event: Option<&mut AgentRuntimeEvent>,
) -> Option<String> {
    if let Some(named) = &server.model {
        if let Some(e) = event {
            if let Some(read) = e.model.as_deref().and_then(|m| server.tier_model(m)) {
                e.model = Some(read.to_string());
            }
        }
        return Some(named.clone());
    }
    let chosen = |m: &str| !is_claude_model(m) || [pinned, picked].into_iter().flatten().any(|c| same_model(m, c));
    if let Some(e) = event {
        e.model = e.model.take().filter(|m| chosen(m));
        e.effective_model = e.effective_model.take().filter(|m| chosen(m));
    }
    meta_model.filter(|m| chosen(m)).map(str::to_string)
}

/// The model and effort of an agent, and where they came from.
pub fn resolve(i: &Inputs) -> ModelFacts {
    let live = i.event.filter(|e| e.running);
    let switching = live.is_some_and(|e| e.restart_pending);
    let (id, source) = if let Some((_, _, model, _)) = i.route {
        (Some(model.to_string()), ModelSource::Route)
    } else if let Some(m) = i.observed {
        (Some(m.to_string()), ModelSource::Observed)
    } else if let Some(m) = live.and_then(|e| e.effective_model.clone()) {
        (Some(m), ModelSource::Effective)
    } else if let Some(m) = live.and_then(|e| e.model.clone()).or_else(|| i.meta_model.filter(|_| !switching).map(str::to_string)) {
        (Some(m), ModelSource::Requested)
    } else {
        (None, ModelSource::Unknown)
    };
    let label = match (i.route, &id) {
        (Some((_, _, _, model_label)), _) => Some(model_label.to_string()),
        (None, Some(m)) => Some(label_of(m)),
        _ => None,
    };
    let why = (source == ModelSource::Unknown).then(|| {
        let why = match (switching, i.running) {
            (true, _) => "what it runs now is not known, and a switch waits for the end of the turn",
            (false, true) => "its harness reports no model and none was asked for",
            (false, false) => "no process is running and no model is on record",
        };
        why.to_string()
    });
    let effort = live
        .and_then(|e| e.effective_effort.clone().or_else(|| e.effort.clone()))
        .or_else(|| i.meta_effort.map(str::to_string));
    // What it was asked to run: its definition's `--model`, else the picker's choice (not while a switch to it waits
    // for the end of the turn: the reply that stands is then the previous model's, and `pending_label` says so).
    let waiting = i.event.is_some_and(|e| e.restart_pending);
    let asked = i.definition_model.or(i.meta_model.filter(|_| !waiting)).filter(|m| !m.trim().is_empty());
    let differs = source != ModelSource::Route && matches!((&id, asked), (Some(now), Some(asked)) if !same_model(now, asked));
    // The model the change will run is what the pane now asks for (its meta); the event's `model` is what the
    // running process was started with, which is the one being replaced.
    let pending_label = i
        .event
        .filter(|e| e.restart_pending && source != ModelSource::Route)
        .and(i.meta_model)
        .filter(|asked| id.as_deref().is_none_or(|now| !same_model(now, asked)))
        .map(label_of);
    let definition_label = asked.filter(|_| differs).map(label_of);
    ModelFacts {
        id,
        label,
        source,
        why,
        effort,
        pending_label,
        definition_label,
        pending_switch: i.event.is_some_and(|e| e.restart_pending),
        route: i.route.map(|(id, label, _, _)| RouteFacts { id: id.to_string(), label: label.to_string() }),
        differs_from_definition: differs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::agent_runtime::agent_runtime_event;

    fn event(running: bool, model: Option<&str>, effective: Option<&str>, restart: bool) -> AgentRuntimeEvent {
        let mut e = agent_runtime_event("b1", None, restart, None);
        e.running = running;
        e.model = model.map(str::to_string);
        e.effective_model = effective.map(str::to_string);
        e
    }

    #[test]
    fn an_agent_on_its_own_server_is_asked_for_the_model_its_environment_names() {
        let server = OwnServer { model: Some("m:20b".to_string()), tiers: vec![("sonnet", "m:20b".to_string())] };
        let stopped = asked_of_own_server(&server, None, None, Some("sonnet"), None);
        let m = resolve(&Inputs { meta_model: stopped.as_deref(), ..Default::default() });
        assert_eq!((m.id.as_deref(), m.source), (Some("m:20b"), ModelSource::Requested));
        let mut e = event(true, Some("sonnet"), None, false);
        let meta = asked_of_own_server(&server, None, None, Some("sonnet"), Some(&mut e));
        let m = resolve(&Inputs { event: Some(&e), meta_model: meta.as_deref(), running: true, ..Default::default() });
        assert_eq!((m.id.as_deref(), m.source), (Some("m:20b"), ModelSource::Requested));
    }

    #[test]
    fn a_running_process_keeps_the_model_it_was_started_with_after_the_environment_changes() {
        // The pane's environment now names another model, which the next launch will pass.
        let server = OwnServer { model: Some("new:40b".to_string()), ..Default::default() };
        let mut e = event(true, Some("old:20b"), None, false);
        let meta = asked_of_own_server(&server, None, None, Some("sonnet"), Some(&mut e));
        assert_eq!(meta.as_deref(), Some("new:40b"));
        let m = resolve(&Inputs { event: Some(&e), meta_model: meta.as_deref(), running: true, ..Default::default() });
        assert_eq!((m.id.as_deref(), m.source), (Some("old:20b"), ModelSource::Requested));
    }

    #[test]
    fn a_claude_name_nobody_chose_is_no_model_of_a_custom_server() {
        let server = OwnServer::default();
        let mut e = event(true, Some("sonnet"), Some("claude-sonnet-5-6"), false);
        let meta = asked_of_own_server(&server, None, None, Some("sonnet"), Some(&mut e));
        let m = resolve(&Inputs { event: Some(&e), meta_model: meta.as_deref(), running: true, ..Default::default() });
        assert_eq!((m.id, m.label, m.source), (None, None, ModelSource::Unknown));
        // What the server answers with is what runs.
        let m = resolve(&Inputs { event: Some(&e), observed: Some("m:20b"), running: true, ..Default::default() });
        assert_eq!((m.id.as_deref(), m.source), (Some("m:20b"), ModelSource::Observed));
        // The definition's own choice is asked of the server, so it stands.
        let mut pinned = event(true, Some("opus"), Some("claude-opus-5-6"), false);
        asked_of_own_server(&server, Some("opus"), None, None, Some(&mut pinned));
        let m = resolve(&Inputs { event: Some(&pinned), running: true, ..Default::default() });
        assert_eq!((m.id.as_deref(), m.source), (Some("claude-opus-5-6"), ModelSource::Effective));
    }

    #[test]
    fn a_claude_model_picked_in_the_runtime_menu_stands_on_a_custom_server() {
        let server = OwnServer::default();
        let mut e = event(true, Some("opus"), Some("claude-opus-5-6"), false);
        let meta = asked_of_own_server(&server, None, Some("opus"), Some("opus"), Some(&mut e));
        assert_eq!(meta.as_deref(), Some("opus"));
        let m = resolve(&Inputs { event: Some(&e), meta_model: meta.as_deref(), running: true, ..Default::default() });
        assert_eq!((m.id.as_deref(), m.source), (Some("claude-opus-5-6"), ModelSource::Effective));
        // A switch to it waiting for the end of the turn names it.
        let mut waiting = event(true, Some("sonnet"), None, true);
        let meta = asked_of_own_server(&server, None, Some("opus"), Some("opus"), Some(&mut waiting));
        let m = resolve(&Inputs { event: Some(&waiting), meta_model: meta.as_deref(), running: true, ..Default::default() });
        assert_eq!(m.pending_label.as_deref(), Some("Opus"));
        // What still runs is the launch's default, so the pick is not shown as running yet.
        assert_eq!((m.id, m.source), (None, ModelSource::Unknown));
        assert!(m.why.unwrap().contains("switch waits"));
    }

    #[test]
    fn what_the_cli_reported_beats_what_was_asked_for_and_says_so() {
        let e = event(true, Some("sonnet"), Some("claude-opus-5-5"), false);
        let m = resolve(&Inputs { event: Some(&e), running: true, ..Default::default() });
        assert_eq!((m.id.as_deref(), m.label.as_deref(), m.source), (Some("claude-opus-5-5"), Some("Opus 5.5"), ModelSource::Effective));
    }

    #[test]
    fn the_model_a_reply_came_from_beats_what_the_cli_reports() {
        // A container agent's CLI reports its settings (Sonnet) while its replies say they came from another model.
        let e = event(true, Some("sonnet"), Some("claude-sonnet-5-5"), false);
        let m = resolve(&Inputs { event: Some(&e), observed: Some("claude-fable-5-2"), running: true, ..Default::default() });
        assert_eq!((m.id.as_deref(), m.label.as_deref(), m.source), (Some("claude-fable-5-2"), Some("Fable 5.2"), ModelSource::Observed));
    }

    #[test]
    fn a_definition_that_pins_another_model_than_the_replies_shows_as_differing() {
        let e = event(true, Some("sonnet"), Some("claude-sonnet-5-5"), false);
        let m = resolve(&Inputs {
            event: Some(&e),
            observed: Some("claude-fable-5-2"),
            definition_model: Some("sonnet"),
            meta_model: Some("opus"),
            running: true,
            ..Default::default()
        });
        assert!(m.differs_from_definition, "the replies say fable, the definition pins sonnet");
        assert_eq!(m.definition_label.as_deref(), Some("Sonnet"), "the model it was asked to run is the definition's, not the picker's");
        let agrees = resolve(&Inputs { observed: Some("claude-sonnet-5-5"), definition_model: Some("sonnet"), running: true, ..Default::default() });
        assert!(!agrees.differs_from_definition);
    }

    #[test]
    fn with_no_pin_the_pickers_choice_is_what_it_was_asked_to_run() {
        let m = resolve(&Inputs { observed: Some("claude-fable-5-2"), meta_model: Some("sonnet"), running: true, ..Default::default() });
        assert!(m.differs_from_definition);
        assert_eq!(m.definition_label.as_deref(), Some("Sonnet"));
        let same = resolve(&Inputs { observed: Some("claude-sonnet-5-5"), meta_model: Some("sonnet"), running: true, ..Default::default() });
        assert!(!same.differs_from_definition);
        let blank = resolve(&Inputs { observed: Some("claude-sonnet-5-5"), meta_model: Some(" "), running: true, ..Default::default() });
        assert!(!blank.differs_from_definition, "a picker that names no model asks for nothing");
        // A switch waiting for the end of the turn: the reply that stands is the old model's, which is not a difference.
        let e = event(true, Some("fable"), None, true);
        let waiting = resolve(&Inputs { event: Some(&e), observed: Some("claude-fable-5-2"), meta_model: Some("sonnet"), running: true, ..Default::default() });
        assert!(!waiting.differs_from_definition && waiting.pending_label.is_some());
    }

    #[test]
    fn without_a_report_the_last_call_then_the_start_then_the_pane_s_memory_answer_in_that_order() {
        let e = event(true, Some("sonnet"), None, false);
        let observed = resolve(&Inputs { event: Some(&e), observed: Some("claude-sonnet-5-5"), running: true, ..Default::default() });
        assert_eq!((observed.source, observed.id.as_deref()), (ModelSource::Observed, Some("claude-sonnet-5-5")));
        let asked = resolve(&Inputs { event: Some(&e), running: true, ..Default::default() });
        assert_eq!((asked.source, asked.label.as_deref()), (ModelSource::Requested, Some("Sonnet")));
        let remembered = resolve(&Inputs { meta_model: Some("claude-opus-5-5"), ..Default::default() });
        assert_eq!((remembered.source, remembered.label.as_deref()), (ModelSource::Requested, Some("Opus 5.5")));
    }

    #[test]
    fn an_event_of_a_stopped_pane_reports_nothing_it_only_remembers() {
        let stopped = event(false, Some("sonnet"), Some("claude-opus-5-5"), false);
        let m = resolve(&Inputs { event: Some(&stopped), ..Default::default() });
        assert_eq!((m.source, m.id.as_deref()), (ModelSource::Unknown, None));
        assert!(m.why.unwrap().contains("no process"));
        let alive = resolve(&Inputs { running: true, ..Default::default() });
        assert!(alive.why.unwrap().contains("harness reports no model"));
    }

    #[test]
    fn a_route_names_the_model_its_gateway_sends_to_and_is_never_a_difference() {
        let e = event(true, Some("sonnet"), Some("claude-sonnet-5-5"), false);
        let m = resolve(&Inputs {
            event: Some(&e),
            route: Some(("example", "Example route", "example-large", "Example Large")),
            definition_model: Some("opus"),
            running: true,
            ..Default::default()
        });
        assert_eq!((m.source, m.id.as_deref(), m.label.as_deref()), (ModelSource::Route, Some("example-large"), Some("Example Large")));
        assert_eq!(m.route, Some(RouteFacts { id: "example".into(), label: "Example route".into() }));
        assert!(!m.differs_from_definition);
    }

    #[test]
    fn a_model_that_is_not_the_definitions_is_marked_and_an_alias_of_it_is_not() {
        let e = event(true, None, Some("claude-opus-5-5"), false);
        let differs = resolve(&Inputs { event: Some(&e), definition_model: Some("sonnet"), running: true, ..Default::default() });
        assert!(differs.differs_from_definition);
        let same = resolve(&Inputs { event: Some(&e), definition_model: Some("opus"), running: true, ..Default::default() });
        assert!(!same.differs_from_definition, "`opus` is the definition's name for claude-opus-5-5");
        let none = resolve(&Inputs { event: Some(&e), running: true, ..Default::default() });
        assert!(!none.differs_from_definition, "a definition that asks for nothing cannot differ");
    }

    #[test]
    fn a_switch_waiting_for_the_end_of_the_turn_is_flagged_and_the_effort_follows_the_report() {
        // The event's model is what the running process was started with (Sonnet); the model the change will run is
        // what the pane now asks for (its meta), so that is the one named.
        let mut e = event(true, Some("sonnet"), Some("claude-sonnet-5-5"), true);
        e.effective_effort = Some("high".to_string());
        e.effort = Some("low".to_string());
        let m = resolve(&Inputs { event: Some(&e), meta_model: Some("opus"), running: true, ..Default::default() });
        assert!(m.pending_switch);
        assert_eq!(m.label.as_deref(), Some("Sonnet 5.5"), "what it runs now is unchanged until the switch applies");
        assert_eq!(m.pending_label.as_deref(), Some("Opus"), "the model the change will run, by its short name");
        let effort_only = resolve(&Inputs { event: Some(&e), meta_model: Some("sonnet"), running: true, ..Default::default() });
        assert!(effort_only.pending_switch && effort_only.pending_label.is_none(), "an effort change names no model");
        let nothing_asked = resolve(&Inputs { event: Some(&e), running: true, ..Default::default() });
        assert!(nothing_asked.pending_switch && nothing_asked.pending_label.is_none());
        let applied = event(true, Some("opus"), Some("claude-opus-5-5"), false);
        let done = resolve(&Inputs { event: Some(&applied), meta_model: Some("opus"), running: true, ..Default::default() });
        assert!(!done.pending_switch && done.pending_label.is_none(), "once the switch applies nothing is pending");
        let routed = resolve(&Inputs {
            event: Some(&e),
            route: Some(("example", "Example route", "example-large", "Example Large")),
            meta_model: Some("opus"),
            running: true,
            ..Default::default()
        });
        assert!(routed.pending_label.is_none(), "an agent on a route runs the route's model whatever its pane asks for");
        let named = resolve(&Inputs { event: Some(&e), definition_model: Some("haiku"), running: true, ..Default::default() });
        assert_eq!(named.definition_label.as_deref(), Some("Haiku"));
        assert_eq!(m.definition_label, None);
        assert_eq!(m.effort.as_deref(), Some("high"), "the effective effort wins over the requested one");
        let remembered = resolve(&Inputs { meta_effort: Some("medium"), ..Default::default() });
        assert_eq!(remembered.effort.as_deref(), Some("medium"));
    }

    /// A pane stores a Claude alias until a model is picked. On another CLI it names no model, so the Fleet row shows none;
    /// the CLI's own model names stand, and Claude keeps its aliases.
    #[test]
    fn claudes_placeholder_is_no_model_of_another_harness() {
        use super::super::asked_by_pane;
        for provider in ["gemini", "codex", "copilot"] {
            for alias in ["sonnet", "opus", "haiku"] {
                assert_eq!(asked_by_pane(provider, Some(alias)), None, "{provider} {alias}");
            }
        }
        assert_eq!(asked_by_pane("gemini", Some("gemini-2.5-pro")), Some("gemini-2.5-pro"), "its own model stands");
        for provider in ["claude", "claude-code", ""] {
            assert_eq!(asked_by_pane(provider, Some("opus")), Some("opus"), "{provider:?}");
        }
        let m = resolve(&Inputs { meta_model: asked_by_pane("gemini", Some("sonnet")), running: true, ..Default::default() });
        assert_eq!((m.id, m.label, m.source), (None, None, ModelSource::Unknown));
    }

    /// The DeepSeek Harness's agent, which showed "Sonnet" (its pane's placeholder, source requested) for the model the harness
    /// itself names: the harness's name is what shows, and nothing says it differs from a model nobody asked for.
    #[test]
    fn the_deepseek_harness_shows_the_model_it_reports_not_its_panes_placeholder() {
        use super::super::asked_by_pane;
        assert_eq!(asked_by_pane("dsh", Some("sonnet")), None);
        assert_eq!(asked_by_pane("claude", Some("sonnet")), Some("sonnet"), "another harness keeps its pane's choice");
        let m = resolve(&Inputs { observed: Some("deepseek-flash"), meta_model: asked_by_pane("dsh", Some("sonnet")), running: true, ..Default::default() });
        assert_eq!((m.id.as_deref(), m.label.as_deref(), m.source, m.differs_from_definition), (Some("deepseek-flash"), Some("DeepSeek V4.1 Flash"), ModelSource::Observed, false));
        let retired = resolve(&Inputs { observed: Some("deepseek-v4-flash"), definition_model: Some("deepseek-flash"), running: true, ..Default::default() });
        assert_eq!((retired.label.as_deref(), retired.differs_from_definition), (Some("DeepSeek V4.1 Flash"), false), "the retired compatibility id is V4.1 Flash");
        let before = resolve(&Inputs { meta_model: Some("sonnet"), running: true, ..Default::default() });
        assert_eq!((before.source, before.label.as_deref()), (ModelSource::Requested, Some("Sonnet")), "what it showed before the harness reported");
    }
}
