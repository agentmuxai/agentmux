// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model an ACP harness says it runs, read from its answer to `session/new` or `session/resume`.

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
