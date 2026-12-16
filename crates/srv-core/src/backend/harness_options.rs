// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model and reasoning effort an ACP harness offers and runs, as the harness itself reports them.
//!
//! An ACP harness lists its settings as `configOptions` in the answer to `session/new`, `session/load` and `session/resume`,
//! again in a `config_option_update` notification and in the answer to `session/set_config_option`. The option whose category
//! is `model` is its model select and the one whose category is `thought_level` its effort select; each choice is a
//! `{value, name}` pair, listed flat or under groups. Nothing here names a model: the list is whatever the harness said last.
//!
//! A harness that lists no model option may still list its models in the older `models` block of the same answer
//! (`availableModels[]` with `modelId` and `name`, and `currentModelId`; Hermes Agent does so): that is read as the model
//! select, and a switch to one of its models is `session/set_model` (`switch_request`), not `session/set_config_option`.
//!
//! The lists are kept per harness (`record`, in memory and in a file under the data directory) so the create-agent form, which
//! has no session to ask, offers the models the harness reported the last time it ran. Each pane's own model and effort,
//! with the levels it can take, are written to its block meta (`agent:harness-options`) for the agent pane to show.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::backend::model_catalog::CatalogModel;
use crate::backend::model_label::{canonical_choice_value, canonical_model_id, dsh_pair_model};

/// The block meta key holding the pane's reported model and effort (`pane_meta`).
pub const META_KEY: &str = "agent:harness-options";
/// The block meta key holding what the person picked for the pane (`{"model": ..., "effort": ...}`), applied again each time
/// the harness opens a session.
pub const CHOICE_META_KEY: &str = "agent:harness-choice";

/// A value the harness accepts for a setting, with the name it shows for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    pub name: String,
}

/// One select option: the id its switch is addressed by, what it is set to now and what it can be set to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Select {
    pub config_id: String,
    pub current: String,
    pub choices: Vec<Choice>,
}

impl Select {
    /// Whether the harness lists `value` as a choice.
    pub fn offers(&self, value: &str) -> bool {
        self.choices.iter().any(|c| c.value == value)
    }

    /// The listed choice value `value` asks for: the same one, or the one a retired model id maps to (including the
    /// DeepSeek Harness's retired `deepseek-v4-flash` inside its opaque `["provider","model"]` value, or a saved bare
    /// model id beside those pairs). `None` when the harness does not list it.
    pub fn resolve_value(&self, value: &str) -> Option<String> {
        if self.offers(value) {
            return Some(value.to_string());
        }
        let wanted = canonical_choice_value(value);
        if self.offers(&wanted) {
            return Some(wanted);
        }
        if dsh_pair_model(&wanted).is_some() {
            return None;
        }
        let wanted_id = canonical_model_id(&wanted);
        self.choices
            .iter()
            .find(|c| dsh_pair_model(&c.value).is_some_and(|id| canonical_model_id(&id).eq_ignore_ascii_case(&wanted_id)))
            .map(|c| c.value.clone())
    }

    /// What is sent to switch to the listed `value`. Hermes Agent lists a model of its plain `custom` provider as
    /// `custom:<model>` and takes the same text back, but reads `custom:<a>:<b>` as the named provider `custom:<a>` with the
    /// model `<b>`: an Ollama tag (`custom:gpt-oss:20b`) went to the endpoint as `20b` (404). Given the model alone it keeps
    /// its current provider, so a tag is sent as its name. A named provider's `custom:<name>:<model>` is not that shape (the
    /// choice's name is the model alone) and is sent as listed.
    pub fn wire_value(&self, value: &str) -> String {
        let bare = self.choices.iter().find(|c| c.value == value).map(|c| c.name.as_str());
        match bare {
            Some(name) if self.config_id == MODELS_BLOCK_ID && name.contains(':') && value.strip_prefix("custom:") == Some(name) => name.to_string(),
            _ => value.to_string(),
        }
    }
}

/// The model and effort selects of one answer; either is absent when the harness lists none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    pub model: Option<Select>,
    pub effort: Option<Select>,
}

impl Options {
    /// What is sent to move the select addressed by `config_id` to the listed `value` (see [`Select::wire_value`]).
    pub fn wire_value(&self, config_id: &str, value: &str) -> String {
        [&self.model, &self.effort]
            .into_iter()
            .flatten()
            .find(|s| s.config_id == config_id)
            .map_or_else(|| value.to_string(), |s| s.wire_value(value))
    }
}

/// The `config_id` of a model select read from the older `models` block: not an option id, the marker that its switch is
/// `session/set_model`.
pub const MODELS_BLOCK_ID: &str = "session/set_model";

/// The `configOptions` of a JSON-RPC message: a result's, or a `config_option_update`'s.
pub fn config_options_of(json: &Value) -> Option<&Value> {
    json.pointer("/result/configOptions").or_else(|| {
        json.pointer("/params/update")
            .filter(|u| u.get("sessionUpdate").and_then(|k| k.as_str()) == Some("config_option_update"))
            .and_then(|u| u.get("configOptions"))
    })
}

/// The model and effort selects a JSON-RPC message carries: its `configOptions`, and for a model the older `models` block of
/// a result when the options list no model select. `None` when it carries neither.
pub fn options_in(json: &Value) -> Option<Options> {
    let listed = config_options_of(json).map(options_of);
    let from_block = json.get("result").and_then(models_block_select);
    match (listed, from_block) {
        (None, None) => None,
        (Some(options), None) => Some(options),
        (None, Some(model)) => Some(Options { model: Some(model), effort: None }),
        (Some(options), Some(model)) => Some(Options { model: options.model.or(Some(model)), effort: options.effort }),
    }
}

/// The model select of a result's `models` block (`currentModelId`, `availableModels[]` of `{modelId, name}`).
fn models_block_select(result: &Value) -> Option<Select> {
    let block = result.get("models")?;
    let current = block.get("currentModelId").and_then(|v| v.as_str())?;
    let choices: Vec<Choice> = block
        .get("availableModels")?
        .as_array()?
        .iter()
        .filter_map(|m| {
            let value = m.get("modelId").and_then(|v| v.as_str())?.to_string();
            let name = m.get("name").and_then(|n| n.as_str()).map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&value).to_string();
            Some(Choice { value, name })
        })
        .collect();
    (!choices.is_empty()).then(|| Select { config_id: MODELS_BLOCK_ID.to_string(), current: current.to_string(), choices })
}

/// The request that moves `session` to `value` for the setting addressed by `config_id`: `session/set_model` for a model
/// read from the `models` block, `session/set_config_option` for an option.
pub fn switch_request(id: u64, session: &str, config_id: &str, value: &str) -> Value {
    if config_id == MODELS_BLOCK_ID {
        return json!({ "jsonrpc": "2.0", "id": id, "method": "session/set_model", "params": { "sessionId": session, "modelId": value } });
    }
    json!({ "jsonrpc": "2.0", "id": id, "method": "session/set_config_option", "params": { "sessionId": session, "configId": config_id, "value": value } })
}

/// The model and effort selects in a `configOptions` array.
pub fn options_of(config_options: &Value) -> Options {
    let selects = config_options.as_array().map(Vec::as_slice).unwrap_or_default();
    let by = |category: &str, id: &str| {
        selects
            .iter()
            .find(|o| o.get("category").and_then(|c| c.as_str()) == Some(category))
            .or_else(|| selects.iter().find(|o| o.get("id").and_then(|c| c.as_str()) == Some(id)))
            .and_then(select_of)
    };
    Options { model: by("model", "model"), effort: by("thought_level", "reasoning_effort") }
}

fn select_of(option: &Value) -> Option<Select> {
    let config_id = option.get("id").and_then(|v| v.as_str())?.to_string();
    let current = option.get("currentValue").and_then(|v| v.as_str().or_else(|| v.get("value").and_then(|x| x.as_str())))?;
    let listed = option.get("options")?.as_array()?;
    // A choice is `{value, name}`; a group is `{group, name, options: [choice, ...]}`.
    let choices: Vec<Choice> = listed
        .iter()
        .flat_map(|c| c.get("options").and_then(|o| o.as_array()).map_or(vec![c], |inner| inner.iter().collect()))
        .filter_map(|c| {
            let value = c.get("value").and_then(|v| v.as_str())?.to_string();
            let name = c.get("name").and_then(|n| n.as_str()).map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&value).to_string();
            Some(Choice { value, name })
        })
        .collect();
    (!choices.is_empty()).then(|| Select { config_id, current: current.to_string(), choices })
}

/// The models the answer lists, for a menu: each choice of the model select, with the efforts a harness says that model takes
/// (Grok Build's `models.availableModels[]._meta.reasoningEfforts`) when its answer has them. Empty when it lists no model select.
pub fn catalog_models(result: &Value, options: &Options) -> Vec<CatalogModel> {
    let Some(model) = options.model.as_ref() else { return Vec::new() };
    let described = result.pointer("/models/availableModels").and_then(|m| m.as_array()).map(Vec::as_slice).unwrap_or_default();
    model
        .choices
        .iter()
        .map(|c| {
            let meta = described.iter().find(|m| m.get("modelId").and_then(|v| v.as_str()) == Some(&c.value)).and_then(|m| m.get("_meta"));
            let levels = meta.and_then(|m| m.get("reasoningEfforts")).and_then(|e| e.as_array()).map(Vec::as_slice).unwrap_or_default();
            let efforts: Vec<String> = levels.iter().filter_map(|l| l.get("value").and_then(|v| v.as_str())).map(str::to_string).collect();
            let default_effort = levels
                .iter()
                .find(|l| l.get("default").and_then(|d| d.as_bool()) == Some(true))
                .and_then(|l| l.get("value").and_then(|v| v.as_str()))
                .map(str::to_string)
                .or_else(|| meta.and_then(|m| m.get("reasoningEffort")).and_then(|v| v.as_str()).map(str::to_string));
            CatalogModel { id: c.value.clone(), display_name: c.name.clone(), efforts, default_effort }
        })
        .collect()
}

/// What a pane's block meta carries (`META_KEY`): the model it runs, and the effort it runs at with the levels it can take.
pub fn pane_meta(options: &Options) -> Value {
    let mut meta = serde_json::Map::new();
    if let Some(m) = &options.model {
        meta.insert("model".into(), json!({ "config_id": m.config_id, "current": m.current }));
    }
    if let Some(e) = &options.effort {
        let levels: Vec<Value> = e.choices.iter().map(|c| json!({ "value": c.value, "label": c.name })).collect();
        meta.insert("effort".into(), json!({ "config_id": e.config_id, "current": e.current, "levels": levels }));
    }
    Value::Object(meta)
}

/// The settings among a pane's choice (`CHOICE_META_KEY`) the harness offers and does not already run, as
/// `(config_id, value)` pairs to switch. A value the harness does not list (a default the pane was created with, a model
/// of another harness) is left alone.
pub fn switches_to_apply(options: &Options, choice: Option<&Value>) -> Vec<(String, String)> {
    let wanted = |key: &str| choice.and_then(|c| c.get(key)).and_then(|v| v.as_str());
    let mut out = Vec::new();
    for (select, key) in [(&options.model, "model"), (&options.effort, "effort")] {
        let (Some(select), Some(value)) = (select, wanted(key)) else { continue };
        let Some(resolved) = select.resolve_value(value) else { continue };
        if select.current != resolved {
            out.push((select.config_id.clone(), resolved));
        }
    }
    out
}

/// Between a provider id and the sign-in its list came from, in the registry's keys (`agy#vertex`).
const SIGN_IN_SEP: char = '#';

/// The models each harness last reported, by provider id and sign-in.
#[derive(Debug, Default)]
pub struct Registry {
    models: HashMap<String, Vec<CatalogModel>>,
}

impl Registry {
    /// Keep `models` as `provider`'s list. An answer that lists a model without the efforts it takes (a
    /// `config_option_update` carries no `models` block) keeps the efforts the last list had for it. Whether the list changed.
    pub fn record(&mut self, provider: &str, mut models: Vec<CatalogModel>) -> bool {
        if models.is_empty() {
            return false;
        }
        if let Some(before) = self.models.get(provider) {
            for m in models.iter_mut().filter(|m| m.efforts.is_empty()) {
                if let Some(known) = before.iter().find(|b| b.id == m.id) {
                    m.efforts = known.efforts.clone();
                    m.default_effort = m.default_effort.take().or_else(|| known.default_effort.clone());
                }
            }
        }
        if self.models.get(provider) == Some(&models) {
            return false;
        }
        self.models.insert(provider.to_string(), models);
        true
    }

    /// What `provider`'s harness lists: the models of every sign-in it was seen on (`record_for`), each once, the first list's
    /// order first. An agy agent on Vertex lists models another agy sign-in does not, so one sign-in's list must not stand for
    /// the others.
    pub fn models(&self, provider: &str) -> Vec<CatalogModel> {
        let prefix = format!("{provider}{SIGN_IN_SEP}");
        let mut keys: Vec<&String> = self.models.keys().filter(|k| k.as_str() == provider || k.starts_with(&prefix)).collect();
        keys.sort();
        let mut out: Vec<CatalogModel> = Vec::new();
        for key in keys {
            for model in &self.models[key] {
                match out.iter_mut().find(|seen| seen.id == model.id) {
                    Some(seen) if seen.efforts.is_empty() => {
                        seen.efforts = model.efforts.clone();
                        seen.default_effort = seen.default_effort.take().or_else(|| model.default_effort.clone());
                    }
                    Some(_) => {}
                    None => out.push(model.clone()),
                }
            }
        }
        out
    }

    fn to_json(&self) -> String {
        serde_json::to_string(&self.models).unwrap_or_default()
    }

    fn from_json(text: &str) -> Self {
        Self { models: serde_json::from_str(text).unwrap_or_default() }
    }
}

const FILE_NAME: &str = "harness-models.json";

fn file_path() -> Option<std::path::PathBuf> {
    agentmux_common::DataPaths::from_env().map(|p| p.data_dir.join(FILE_NAME))
}

static REGISTRY: Mutex<Option<Registry>> = Mutex::new(None);

fn with_registry<T>(f: impl FnOnce(&mut Registry) -> T) -> T {
    let mut guard = REGISTRY.lock().unwrap();
    let registry = guard.get_or_insert_with(|| {
        file_path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Registry::from_json(&t)).unwrap_or_default()
    });
    f(registry)
}

/// Remember the models `provider`'s harness reported, here and in the data directory, so the next start of the app still
/// offers them before any session has opened.
pub fn record(provider: &str, models: Vec<CatalogModel>) {
    let saved = with_registry(|r| r.record(provider, models).then(|| r.to_json()));
    let (Some(text), Some(path)) = (saved, file_path()) else { return };
    if let Err(e) = std::fs::write(&path, text) {
        tracing::warn!(provider, error = %e, "could not save the models the harness reported");
    }
}

/// The sign-in an ACP harness runs on, as its list of models depends on it: only agy's differ (its own sign-in, a Gemini API key, or
/// Google Cloud's Application Default Credentials for Vertex), and `""` is the default for every other.
pub fn sign_in_of(provider: &str, env: &HashMap<String, String>) -> &'static str {
    if provider != "agy" {
        return "";
    }
    let adc = env.get("AGY_ADC_AUTH").is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"));
    if adc {
        "vertex"
    } else if env.get("GEMINI_API_KEY").is_some_and(|v| !v.trim().is_empty()) {
        "key"
    } else {
        ""
    }
}

/// [`record`] for the models `provider`'s harness reported on `sign_in` (`sign_in_of`): each sign-in keeps its own list, so a
/// session on one does not replace what another reported.
pub fn record_for(provider: &str, sign_in: &str, models: Vec<CatalogModel>) {
    if sign_in.is_empty() {
        return record(provider, models);
    }
    record(&format!("{provider}{SIGN_IN_SEP}{sign_in}"), models);
}

/// The models `provider`'s harness last reported, on every sign-in; empty when none has yet.
pub fn models_for(provider: &str) -> Vec<CatalogModel> {
    with_registry(|r| r.models(provider))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<Value> {
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn grok() -> Vec<Value> {
        lines(include_str!("blockcontroller/acp_fixtures/grok-1.0.92-signed-in-model-options.jsonl"))
    }

    #[test]
    fn grok_reports_its_models_and_efforts_in_the_session_answer() {
        let answer = &grok()[0];
        let options = options_of(config_options_of(answer).unwrap());
        let model = options.model.as_ref().unwrap();
        assert_eq!((model.config_id.as_str(), model.current.as_str()), ("model", "grok-4.7"));
        assert_eq!(model.choices.iter().map(|c| c.value.as_str()).collect::<Vec<_>>(), ["grok-4.7", "grok-4.7-build-fast", "grok-4.6", "grok-4.5"]);
        assert_eq!(model.choices[1].name, "Grok 4.7 Fast");
        let effort = options.effort.as_ref().unwrap();
        assert_eq!((effort.config_id.as_str(), effort.current.as_str()), ("reasoning_effort", "high"));
        assert_eq!(effort.choices.iter().map(|c| c.value.as_str()).collect::<Vec<_>>(), ["xhigh", "high", "medium", "low"]);
    }

    #[test]
    fn each_model_takes_the_efforts_the_harness_lists_for_it() {
        let answer = &grok()[0];
        let models = catalog_models(&answer["result"], &options_of(config_options_of(answer).unwrap()));
        assert_eq!(models.len(), 4);
        assert_eq!(models[0].efforts, ["xhigh", "high", "medium", "low"]);
        let last = models.iter().find(|m| m.id == "grok-4.5").unwrap();
        assert_eq!(last.efforts, ["high", "medium", "low"], "grok-4.5 has no xhigh");
        assert_eq!(last.default_effort.as_deref(), Some("high"));
    }

    #[test]
    fn the_update_after_a_switch_and_the_answer_to_it_carry_the_same_options() {
        let rows = grok();
        let update = options_of(config_options_of(&rows[1]).unwrap());
        let answer = options_of(config_options_of(&rows[2]).unwrap());
        assert_eq!(update, answer);
        assert_eq!(update.model.unwrap().current, "grok-4.7");
        assert!(config_options_of(&rows[3]).is_none(), "a refusal has no options");
    }

    #[test]
    fn grouped_choices_are_listed_flat_and_a_missing_name_falls_back_to_the_value() {
        let grouped = json!([{ "id": "model", "category": "model", "type": "select", "currentValue": "b",
            "options": [{ "group": "g1", "name": "One", "options": [{ "value": "a", "name": "A" }] }, { "value": "b" }] }]);
        let model = options_of(&grouped).model.unwrap();
        assert_eq!(model.choices, [Choice { value: "a".into(), name: "A".into() }, Choice { value: "b".into(), name: "b".into() }]);
        assert!(options_of(&json!([{ "id": "mode", "category": "mode", "currentValue": "x", "options": [{ "value": "x" }] }])).model.is_none());
        assert!(options_of(&json!([{ "id": "model", "currentValue": "x", "options": [] }])).model.is_none(), "no choices, no select");
    }

    #[test]
    fn recorded_harnesses_with_a_model_select_are_read() {
        for (name, text) in [
            ("opencode", include_str!("blockcontroller/acp_fixtures/opencode-1.19.6-signed-out.jsonl")),
            ("dsh", include_str!("blockcontroller/acp_fixtures/dsh-0.2.2-rc.5-signed-out.jsonl")),
        ] {
            let answers: Vec<Value> = lines(text).into_iter().filter(|l| config_options_of(l).is_some()).collect();
            if answers.is_empty() {
                continue;
            }
            let options = options_of(config_options_of(&answers[0]).unwrap());
            assert!(options.model.is_some_and(|m| m.offers(&m.current)), "{name}: its current model is one of its choices");
        }
    }

    fn hermes() -> Vec<Value> {
        lines(include_str!("blockcontroller/acp_fixtures/hermes-0.19.0-custom-endpoint.jsonl"))
    }

    fn hermes_session_answer() -> Value {
        hermes().into_iter().find(|l| l.pointer("/result/sessionId").is_some()).expect("the session answer")
    }

    #[test]
    fn a_harness_that_lists_its_models_only_in_the_models_block_gets_a_model_select_from_it() {
        let answer = hermes_session_answer();
        assert!(config_options_of(&answer).is_none(), "Hermes sends no configOptions");
        let options = options_in(&answer).expect("the models block is read");
        let model = options.model.as_ref().unwrap();
        assert_eq!((model.config_id.as_str(), model.current.as_str()), (MODELS_BLOCK_ID, "custom:mock-model"));
        assert_eq!(model.choices, [Choice { value: "custom:mock-model".into(), name: "mock-model".into() }]);
        assert!(options.effort.is_none(), "no effort is invented");
        let listed = catalog_models(answer.get("result").unwrap(), &options);
        assert_eq!(listed.iter().map(|m| (m.id.as_str(), m.display_name.as_str())).collect::<Vec<_>>(), [("custom:mock-model", "mock-model")]);
    }

    #[test]
    fn a_listed_model_option_wins_over_the_models_block() {
        let answer = &grok()[0];
        assert!(answer.pointer("/result/models/availableModels").is_some(), "the recorded answer has both");
        let model = options_in(answer).unwrap().model.unwrap();
        assert_eq!(model.config_id, "model", "its option, switched with set_config_option");
        let blank = json!({ "result": { "configOptions": [{ "id": "mode", "category": "mode", "currentValue": "x", "options": [{ "value": "x" }] }], "models": { "currentModelId": "m", "availableModels": [{ "modelId": "m" }] } } });
        let from_block = options_in(&blank).unwrap().model.unwrap();
        assert_eq!((from_block.config_id.as_str(), from_block.current.as_str()), (MODELS_BLOCK_ID, "m"), "options with no model select fall back to the block");
        assert_eq!(from_block.choices[0].name, "m", "a missing name falls back to the id");
    }

    #[test]
    fn an_answer_that_lists_no_model_anywhere_has_no_options() {
        assert!(options_in(&json!({ "result": { "sessionId": "s" } })).is_none());
        assert!(options_in(&json!({ "result": { "models": { "currentModelId": "m", "availableModels": [] } } })).is_none(), "no choices, no select");
        assert!(options_in(&json!({ "result": { "models": { "availableModels": [{ "modelId": "m" }] } } })).is_none(), "no current model, no select");
        assert!(options_in(&json!({ "method": "session/update", "params": { "update": { "sessionUpdate": "usage_update" } } })).is_none());
    }

    #[test]
    fn a_model_from_the_models_block_is_switched_with_set_model_and_an_option_with_set_config_option() {
        assert_eq!(
            switch_request(7, "s1", MODELS_BLOCK_ID, "openrouter:a/b"),
            json!({ "jsonrpc": "2.0", "id": 7, "method": "session/set_model", "params": { "sessionId": "s1", "modelId": "openrouter:a/b" } })
        );
        assert_eq!(
            switch_request(8, "s1", "model", "grok-4.6"),
            json!({ "jsonrpc": "2.0", "id": 8, "method": "session/set_config_option", "params": { "sessionId": "s1", "configId": "model", "value": "grok-4.6" } })
        );
        let options = options_in(&hermes_session_answer()).unwrap();
        let running = json!({ "model": "custom:mock-model", "effort": "high" });
        assert!(switches_to_apply(&options, Some(&running)).is_empty(), "already running it, and no effort to move");
        let unlisted = json!({ "model": "custom:other" });
        assert!(switches_to_apply(&options, Some(&unlisted)).is_empty(), "a model the harness does not list is left alone");
    }

    /// Pi resumes a session on the model it began with, and its menu lists the route's model beside its own: the pane's
    /// switch to the route's model is a `session/set_config_option` on the `model` option (what Pi answered when checked).
    #[test]
    fn a_pi_session_begun_off_the_route_is_moved_to_the_routes_model() {
        let answer = json!({ "result": { "sessionId": "s1", "configOptions": [{
            "type": "select", "id": "model", "category": "model", "currentValue": "amazon-bedrock/us.example-model",
            "options": [{ "value": "amazon-bedrock/us.example-model", "name": "amazon-bedrock/Example" }, { "value": "agentmux/a/model", "name": "agentmux/A (Route)" }]
        }] } });
        let options = options_in(&answer).unwrap();
        let wanted = json!({ "model": crate::backend::model_gateway::launch::route_model_in_menu("pi", "a/model").unwrap() });
        let switches = switches_to_apply(&options, Some(&wanted));
        assert_eq!(switches, vec![("model".to_string(), "agentmux/a/model".to_string())]);
        assert_eq!(
            switch_request(3, "s1", &switches[0].0, &options.wire_value(&switches[0].0, &switches[0].1)),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "session/set_config_option", "params": { "sessionId": "s1", "configId": "model", "value": "agentmux/a/model" } })
        );
        let running = json!({ "model": "agentmux/a/model" });
        let on_it = json!({ "result": { "configOptions": [{ "type": "select", "id": "model", "category": "model", "currentValue": "agentmux/a/model", "options": [{ "value": "agentmux/a/model", "name": "A" }] }] } });
        assert!(switches_to_apply(&options_in(&on_it).unwrap(), Some(&running)).is_empty(), "a session already on it is not switched");
    }

    #[test]
    fn an_ollama_tag_is_sent_to_hermes_as_its_name_so_the_colon_is_not_read_as_a_named_provider() {
        let select = Select {
            config_id: MODELS_BLOCK_ID.to_string(),
            current: "custom:gemma4:12b".into(),
            choices: vec![
                Choice { value: "custom:gemma4:12b".into(), name: "gemma4:12b".into() },
                Choice { value: "custom:plain".into(), name: "plain".into() },
                Choice { value: "custom:local:qwen".into(), name: "qwen".into() },
            ],
        };
        assert_eq!(select.wire_value("custom:gemma4:12b"), "gemma4:12b");
        assert_eq!(select.wire_value("custom:plain"), "custom:plain", "no colon in the model: as listed");
        assert_eq!(select.wire_value("custom:local:qwen"), "custom:local:qwen", "a named provider: as listed");
        assert_eq!(select.wire_value("custom:unlisted:x"), "custom:unlisted:x");
        let options = Options { model: Some(select.clone()), effort: None };
        assert_eq!(options.wire_value(MODELS_BLOCK_ID, "custom:gemma4:12b"), "gemma4:12b");
        assert_eq!(options.wire_value("model", "custom:gemma4:12b"), "custom:gemma4:12b", "another select is not touched");
        // An option of a harness's own list is never rewritten.
        let option = Select { config_id: "model".into(), ..select };
        assert_eq!(option.wire_value("custom:gemma4:12b"), "custom:gemma4:12b");
    }

    #[test]
    fn the_pane_carries_the_model_and_the_levels_it_can_take() {
        let answer = &grok()[0];
        let meta = pane_meta(&options_of(config_options_of(answer).unwrap()));
        assert_eq!(meta["model"], json!({ "config_id": "model", "current": "grok-4.7" }));
        assert_eq!(meta["effort"]["current"], "high");
        assert_eq!(meta["effort"]["levels"][0], json!({ "value": "xhigh", "label": "Extra High" }));
    }

    #[test]
    fn a_saved_deepseek_v4_flash_choice_maps_to_the_listed_deepseek_flash_and_v4_pro_is_offered() {
        let answer = json!({ "result": { "sessionId": "s", "configOptions": [{
            "id": "model", "category": "model", "type": "select",
            "currentValue": "[\"deepseek-official\",\"deepseek-flash\"]",
            "options": [{ "group": "deepseek-official", "name": "DeepSeek", "options": [
                { "value": "[\"deepseek-official\",\"deepseek-flash\"]", "name": "DeepSeek-V4.1-Flash" },
                { "value": "[\"deepseek-official\",\"deepseek-v4-pro\"]", "name": "DeepSeek-V4-Pro" }
            ]}]
        }]}});
        let options = options_in(&answer).unwrap();
        let model = options.model.as_ref().unwrap();
        let flash = "[\"deepseek-official\",\"deepseek-flash\"]";
        let pro = "[\"deepseek-official\",\"deepseek-v4-pro\"]";
        assert_eq!(model.resolve_value("[\"deepseek-official\",\"deepseek-v4-flash\"]").as_deref(), Some(flash));
        assert_eq!(model.resolve_value("deepseek-v4-flash").as_deref(), Some(flash), "a saved bare retired id");
        assert_eq!(model.resolve_value("deepseek-flash").as_deref(), Some(flash), "a saved bare current id");
        assert_eq!(model.resolve_value(pro).as_deref(), Some(pro), "deepseek-v4-pro is listed and pickable");
        let old_pair = json!({ "model": "[\"deepseek-official\",\"deepseek-v4-flash\"]" });
        assert!(switches_to_apply(&options, Some(&old_pair)).is_empty(), "the retired pair is the model already running");
        let old_bare = json!({ "model": "deepseek-v4-flash" });
        assert!(switches_to_apply(&options, Some(&old_bare)).is_empty(), "the retired bare id is the model already running");
        let pick_pro = json!({ "model": pro });
        assert_eq!(switches_to_apply(&options, Some(&pick_pro)), vec![("model".to_string(), pro.to_string())]);
        assert!(switches_to_apply(&options, Some(&json!({ "model": "deepseek-chat" }))).is_empty(), "an unlisted model is left alone");
        // A harness that lists the raw retired id as its own choice still matches it exactly.
        let raw = json!({ "result": { "configOptions": [{
            "id": "model", "category": "model", "type": "select", "currentValue": "deepseek-v4-pro",
            "options": [{ "value": "deepseek-v4-flash", "name": "deepseek-v4-flash" }, { "value": "deepseek-v4-pro", "name": "deepseek-v4-pro" }]
        }]}});
        let raw_options = options_in(&raw).unwrap();
        assert_eq!(raw_options.model.as_ref().unwrap().resolve_value("deepseek-v4-flash").as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(
            switches_to_apply(&raw_options, Some(&json!({ "model": "deepseek-v4-flash" }))),
            vec![("model".to_string(), "deepseek-v4-flash".to_string())],
            "a listed raw id is switched to as listed"
        );
    }

    #[test]
    fn only_a_listed_choice_that_differs_from_what_runs_is_switched_to() {
        let answer = &grok()[0];
        let options = options_of(config_options_of(answer).unwrap());
        let pick = |v: Value| switches_to_apply(&options, Some(&v));
        assert_eq!(pick(json!({ "model": "grok-4.6", "effort": "low" })), [("model".into(), "grok-4.6".into()), ("reasoning_effort".into(), "low".into())]);
        assert!(pick(json!({ "model": "grok-4.7", "effort": "high" })).is_empty(), "already running it");
        assert!(pick(json!({ "model": "opus", "effort": "max" })).is_empty(), "not what this harness lists");
        assert!(switches_to_apply(&options, None).is_empty());
    }

    #[test]
    fn a_later_list_without_efforts_keeps_the_ones_known_for_each_model() {
        let rows = grok();
        let first = &rows[0];
        let mut registry = Registry::default();
        assert!(registry.record("grok", catalog_models(&first["result"], &options_of(config_options_of(first).unwrap()))));
        let update = &rows[1];
        let bare = catalog_models(&update["params"], &options_of(config_options_of(update).unwrap()));
        assert!(bare.iter().all(|m| m.efforts.is_empty()), "the update has no models block");
        assert!(!registry.record("grok", bare), "the same models: nothing to save");
        assert_eq!(registry.models("grok").iter().find(|m| m.id == "grok-4.5").unwrap().efforts, ["high", "medium", "low"]);
        assert!(!registry.record("grok", Vec::new()), "an empty list never replaces one");
        assert!(registry.models("pi").is_empty());
    }

    #[test]
    fn each_sign_in_keeps_its_own_list_and_the_provider_offers_all_of_them() {
        let model = |id: &str| CatalogModel { id: id.into(), display_name: id.into(), ..Default::default() };
        let mut registry = Registry::default();
        registry.record("agy", vec![model("gemini-4-hydrogen")]);
        registry.record("agy#vertex", vec![model("gemini-4-carbon"), model("gemini-4-neon"), model("gemini-4-hydrogen")]);
        // A later session on the first sign-in does not take the Vertex agent's models away.
        registry.record("agy", vec![model("gemini-4-hydrogen"), model("gemini-3.5-flash")]);
        let ids: Vec<String> = registry.models("agy").into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["gemini-4-hydrogen", "gemini-3.5-flash", "gemini-4-carbon", "gemini-4-neon"]);
        assert!(registry.models("ag").is_empty(), "a provider whose id is the start of another's is not it");
    }

    #[test]
    fn only_agys_sign_in_changes_its_list() {
        let env = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>();
        assert_eq!(sign_in_of("agy", &env(&[("AGY_ADC_AUTH", "true")])), "vertex");
        assert_eq!(sign_in_of("agy", &env(&[("GEMINI_API_KEY", "x")])), "key");
        assert_eq!(sign_in_of("agy", &env(&[("GEMINI_API_KEY", " ")])), "");
        assert_eq!(sign_in_of("agy", &env(&[])), "");
        assert_eq!(sign_in_of("grok", &env(&[("AGY_ADC_AUTH", "true")])), "");
    }

    #[test]
    fn the_saved_file_reads_back() {
        let mut registry = Registry::default();
        registry.record("grok", vec![CatalogModel { id: "grok-4.7".into(), display_name: "Grok 4.7".into(), ..Default::default() }]);
        let back = Registry::from_json(&registry.to_json());
        assert_eq!(back.models("grok"), registry.models("grok"));
        assert!(Registry::from_json("not json").models("grok").is_empty());
    }
}
