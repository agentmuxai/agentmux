// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `model:` block of a Hermes agent's `config.yaml` for a custom OpenAI-compatible endpoint
//! (SPEC_HERMES_AGENT_HARNESS_2026_12_09.md section 5).
//!
//! Hermes reads the address of a custom endpoint only from `model.base_url` in `config.yaml`: started with
//! `OPENAI_BASE_URL` in its environment and no such file, it still pointed its client at OpenRouter's address (measured
//! on 0.19.0), where an `OPENAI_API_KEY` would be sent. So the agent's `OPENAI_BASE_URL` (and `HERMES_MODEL`, the model
//! the endpoint serves) are written as a `model:` block into the agent's own `HERMES_HOME` (`hermes_home::prepare_home`).
//!
//! The person's file is never rewritten: the block lies between two comment lines of its own, only that part is ever
//! replaced or removed, and nothing is written when the file already has a `model:` key of the person's (what they set
//! with `hermes model` wins) or is not a plain one-document mapping. The edit is textual (srv has no YAML parser), the
//! same way as the DeepSeek harness's patch file.

const BEGIN: &str = "# agentmux:model begin (written from OPENAI_BASE_URL and HERMES_MODEL; delete these lines to set the model with `hermes model`)";
const END: &str = "# agentmux:model end";
const BEGIN_PREFIX: &str = "# agentmux:model begin";
const MAX_VALUE: usize = 2048;

/// What to do with the file.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Edit {
    /// Leave it as it is.
    Keep,
    /// Replace its text (or create it) with this.
    Write(String),
}

/// A `config.yaml` named by `existing` (`None` when there is none), and the endpoint and model the agent names: what to do.
/// Every byte outside our own block is kept as it was.
pub(super) fn edit(existing: Option<&str>, base_url: Option<&str>, model: Option<&str>) -> Edit {
    let text = existing.unwrap_or("");
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let wanted = base_url.and_then(|url| block(url, model));
    let raw: Vec<&str> = text.split_inclusive('\n').collect();
    let lines: Vec<&str> = raw.iter().map(|l| l.trim_end_matches(['\r', '\n'])).collect();
    let begin = lines.iter().position(|l| l.trim_end().starts_with(BEGIN_PREFIX));
    let end = begin.and_then(|b| lines[b..].iter().position(|l| l.trim_end() == END).map(|e| b + e));
    if let (Some(begin), Some(end)) = (begin, end) {
        // Our block: the only part ever replaced.
        let mut out: String = raw[..begin].concat();
        out.push_str(&lines_of(&wanted.unwrap_or_default(), newline));
        out.push_str(&raw[end + 1..].concat());
        return if out == text { Edit::Keep } else { Edit::Write(out) };
    }
    let Some(wanted) = wanted else { return Edit::Keep };
    if begin.is_some() || has_own_model_key(&lines) || !plain_mapping(&lines) {
        return Edit::Keep;
    }
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(newline);
    }
    out.push_str(&lines_of(&wanted, newline));
    Edit::Write(out)
}

pub(super) fn lines_of(lines: &[String], newline: &str) -> String {
    lines.iter().map(|l| format!("{l}{newline}")).collect()
}

/// The lines of the block, or `None` when the address is not a plain http(s) URL.
fn block(base_url: &str, model: Option<&str>) -> Option<Vec<String>> {
    let url = base_url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.contains(char::is_whitespace) {
        return None;
    }
    let mut lines = vec![BEGIN.to_string(), "model:".to_string(), "  provider: custom".to_string(), format!("  base_url: {}", quoted(url)?)];
    if let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) {
        lines.push(format!("  default: {}", quoted(model)?));
    }
    lines.push(END.to_string());
    Some(lines)
}

/// `value` as a YAML double-quoted scalar; `None` for a control character or an overlong value.
pub(super) fn quoted(value: &str) -> Option<String> {
    if value.len() > MAX_VALUE || value.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// Whether the person's own text has a top-level `model` key.
fn has_own_model_key(lines: &[&str]) -> bool {
    lines.iter().any(|l| {
        let key = l.trim_end();
        ["model", "\"model\"", "'model'"].iter().any(|k| key.strip_prefix(k).is_some_and(|rest| rest.trim_start().starts_with(':')))
    })
}

/// Whether the text is one block-style document: no flow-style top level, no second document.
pub(super) fn plain_mapping(lines: &[&str]) -> bool {
    let content: Vec<&&str> = lines.iter().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')).collect();
    let flow = content.first().is_some_and(|l| l.starts_with('{') || l.starts_with('['));
    let markers = content.iter().enumerate().filter(|(_, l)| l.trim_end() == "---" || l.trim_end() == "...").map(|(i, _)| i).collect::<Vec<_>>();
    !flow && markers.iter().all(|i| *i == 0)
}

#[cfg(test)]
#[path = "hermes_model_block_tests.rs"]
mod tests;
