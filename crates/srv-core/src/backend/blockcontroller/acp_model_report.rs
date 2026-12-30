// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model an ACP harness says it runs, read from its answer to `session/new` or `session/resume`.

use crate::backend::harness_options;

/// The model select of an ACP answer's `configOptions` (category `model`, else id `model`), when it lists one.
fn model_select_of(json: &serde_json::Value) -> Option<&serde_json::Value> {
    json.pointer("/result/configOptions")?
        .as_array()?
        .iter()
        .find(|o| o.get("category").and_then(|c| c.as_str()) == Some("model") || o.get("id").and_then(|c| c.as_str()) == Some("model"))
}

/// The model a harness says it runs in its `session/new` or `session/resume` answer, for the harnesses whose answer is read for it.
/// Only the DeepSeek Harness's: its model is the model id in its opaque choice value `["provider","model"]`, else the
/// name of the choice its `currentValue` selects when that is plain text, and its pane has no model of its own to show.
/// Another harness's model is read from its options as they are (`harness_options`) and told as the CLI's own report.
pub(super) fn model_the_harness_reports(provider: &str, json: &serde_json::Value) -> Option<String> {
    if provider != "dsh" {
        return None;
    }
    model_select_of(json)
        .and_then(|option| option.get("currentValue"))
        .and_then(|v| v.as_str())
        .and_then(crate::backend::model_label::dsh_pair_model)
        .or_else(|| model_of_config_options(json))
}

/// The model an ACP harness runs, from the `configOptions` of its `session/new` or `session/resume` answer: the option whose
/// category is `model`, shown as the name of the choice its `currentValue` selects (the harness's own name for it), else the
/// `currentValue` itself when it is plain text. `None` when the answer lists no model option.
pub(super) fn model_of_config_options(json: &serde_json::Value) -> Option<String> {
    let option = model_select_of(json)?;
    let current = option.get("currentValue").and_then(|v| v.as_str())?;
    // A choice is `{value, name}`, listed flat or under groups (`{group, name, options: [...]}`).
    let choices = option.get("options")?.as_array()?;
    let named = choices
        .iter()
        .flat_map(|c| c.get("options").and_then(|o| o.as_array()).map_or(vec![c], |inner| inner.iter().collect()))
        .find(|c| c.get("value").and_then(|v| v.as_str()) == Some(current));
    let name = named.and_then(|c| c.get("name")).and_then(|n| n.as_str()).map(str::trim).filter(|n| !n.is_empty());
    name.map(str::to_string).or_else(|| (!current.trim().is_empty() && !current.trim_start().starts_with('[')).then(|| current.trim().to_string()))
}

/// The pane note key for "the model this agent was asked to run is not one its harness offers".
pub(super) const MODEL_FALLBACK_NOTE_KEY: &str = "harness-model-fallback";

/// The warning to hold in the pane when the model the pane asks for is not one the harness lists: the
/// harness runs its own instead, silently otherwise. How a local provider the harness left out (an
/// Ollama one without its `apiKey`, say) looked like success while the agent ran a hosted model (#49470).
pub(super) fn model_fallback_warning(choice: &serde_json::Value, options: &harness_options::Options) -> Option<String> {
    let asked = choice.get("model").and_then(|v| v.as_str()).map(str::trim).filter(|m| !m.is_empty())?;
    let select = options.model.as_ref()?;
    // The harness already runs the asked model (or one a retired id maps to), even if its list leaves that model out:
    // nothing was replaced.
    if select.resolve_value(asked).is_some() || select.current == asked {
        return None;
    }
    let name_of = |value: &str| select.choices.iter().find(|c| c.value == value).map_or_else(|| value.to_string(), |c| c.name.clone());
    let mut listed: Vec<String> = select.choices.iter().map(|c| c.name.clone()).collect();
    let more = listed.len().saturating_sub(12);
    listed.truncate(12);
    let listed = if more > 0 { format!("{} and {more} more", listed.join(", ")) } else { listed.join(", ") };
    Some(format!(
        "This agent is set to run {asked}, but its harness does not list that model and is running {} instead. It lists: {listed}. A local provider (such as Ollama) is left out of a harness's model list when its own configuration is incomplete.",
        name_of(&select.current)
    ))
}
