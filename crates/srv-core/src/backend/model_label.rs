// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A short name for a model id, for a person or an agent reading a list: `claude-sonnet-5-5` is
//! "Sonnet 5.5", `claude-opus-4-1-20250805` is "Opus 4.1", `sonnet[1m]` is "Sonnet (1M)". An id this does not
//! recognise is returned as it is, so a label is never a guess.

/// The current id for a model id that was retired or is kept as a compatibility alias. DeepSeek retired
/// `deepseek-v4-flash` when V4.1 Flash shipped; it still routes to DeepSeek V4.1 Flash temporarily, so a saved
/// choice or a session report of the old id names `deepseek-flash` (V4.1-Flash-1214).
pub fn canonical_model_id(model: &str) -> String {
    let id = model.trim();
    if id.eq_ignore_ascii_case("deepseek-v4-flash") { "deepseek-flash".to_string() } else { id.to_string() }
}

/// The model id of a DeepSeek Harness model choice value, which is the opaque pair `["provider","model"]`
/// (`["deepseek-official","deepseek-flash"]`); `None` when the value is not that shape.
pub fn dsh_pair_model(value: &str) -> Option<String> {
    let parts: Vec<String> = serde_json::from_str(value.trim()).ok()?;
    (parts.len() == 2 && !parts[0].is_empty() && !parts[1].trim().is_empty()).then(|| parts[1].trim().to_string())
}

/// A model choice value with a retired model id mapped to its current one, keeping a DeepSeek Harness opaque
/// pair in the same shape the harness lists it. A value this does not recognise is left as it was given.
pub fn canonical_choice_value(value: &str) -> String {
    let trimmed = value.trim();
    if let Ok(mut parts) = serde_json::from_str::<Vec<String>>(trimmed) {
        if parts.len() == 2 {
            let model = canonical_model_id(&parts[1]);
            if model != parts[1] {
                parts[1] = model;
                return serde_json::to_string(&parts).unwrap_or_else(|_| trimmed.to_string());
            }
            return trimmed.to_string();
        }
    }
    canonical_model_id(trimmed)
}

/// Two names for one model: equal, or one is the other's alias (`sonnet` and `claude-sonnet-5-5`), or a retired id
/// that now names the same model (`deepseek-v4-flash` and `deepseek-flash`).
pub fn same_model(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let s = s.trim().trim_end_matches("[1m]");
        canonical_model_id(s).to_ascii_lowercase()
    };
    let (a, b) = (norm(a), norm(b));
    !a.is_empty() && !b.is_empty() && (a == b || a.contains(&b) || b.contains(&a))
}

/// The label of `model`: see the module doc.
pub fn label_of(model: &str) -> String {
    let id = model.trim();
    let (id, long) = match id.strip_suffix("[1m]") {
        Some(rest) => (rest, true),
        None => (id, false),
    };
    let label = claude_label(id).or_else(|| deepseek_label(id)).unwrap_or_else(|| id.to_string());
    if long {
        format!("{label} (1M)")
    } else {
        label
    }
}

/// The DeepSeek Harness's model ids, as a person reads them: `deepseek-flash` is DeepSeek V4.1 Flash (the retired
/// `deepseek-v4-flash` alias maps to it), and `deepseek-v4-pro` is DeepSeek V4 Pro.
fn deepseek_label(id: &str) -> Option<String> {
    match canonical_model_id(id).to_ascii_lowercase().as_str() {
        "deepseek-flash" => Some("DeepSeek V4.1 Flash".to_string()),
        "deepseek-v4-pro" => Some("DeepSeek V4 Pro".to_string()),
        _ => None,
    }
}

/// `claude-<family>-<major>-<minor>[-<date>]` (or the older `claude-<major>-<minor>-<family>`), or a bare family alias.
fn claude_label(id: &str) -> Option<String> {
    let lower = id.to_ascii_lowercase();
    let rest = lower.strip_prefix("claude-").unwrap_or(&lower);
    let mut words: Vec<String> = Vec::new();
    let mut numbers: Vec<&str> = Vec::new();
    for token in rest.split('-') {
        match token {
            t if t.len() == 8 && t.bytes().all(|b| b.is_ascii_digit()) => {} // the snapshot date
            t if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) => numbers.push(t),
            t if !t.is_empty() && t.bytes().all(|b| b.is_ascii_lowercase()) => words.push(capitalised(t)),
            _ => return None,
        }
    }
    let known = ["Sonnet", "Opus", "Haiku", "Fable"];
    if words.is_empty() || !words.iter().all(|w| known.contains(&w.as_str())) {
        return None;
    }
    if rest == lower && numbers.is_empty() && words.len() != 1 {
        return None; // a bare word list that is not an alias: leave it
    }
    let mut label = words.join(" ");
    if !numbers.is_empty() {
        label.push(' ');
        label.push_str(&numbers.join("."));
    }
    Some(label)
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |c| c.to_ascii_uppercase().to_string() + chars.as_str())
}

#[cfg(test)]
mod tests {
    use super::{canonical_choice_value, canonical_model_id, dsh_pair_model, label_of, same_model};

    #[test]
    fn a_claude_id_reads_as_its_family_and_version() {
        assert_eq!(label_of("claude-sonnet-5-5"), "Sonnet 5.5");
        assert_eq!(label_of("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(label_of("claude-haiku-5-5"), "Haiku 5.5");
        assert_eq!(label_of("claude-fable-5-2"), "Fable 5.2");
        assert_eq!(label_of("claude-opus-4-1-20250805"), "Opus 4.1", "the snapshot date is dropped");
        assert_eq!(label_of("claude-3-5-sonnet-20241022"), "Sonnet 3.5", "the older order");
    }

    #[test]
    fn an_alias_and_the_long_context_mark_read_plainly() {
        assert_eq!(label_of("sonnet"), "Sonnet");
        assert_eq!(label_of("opus"), "Opus");
        assert_eq!(label_of("sonnet[1m]"), "Sonnet (1M)");
        assert_eq!(label_of("claude-sonnet-5-5[1m]"), "Sonnet 5.5 (1M)");
    }

    #[test]
    fn an_id_it_does_not_recognise_is_returned_as_it_is() {
        assert_eq!(label_of("gpt-5.1-codex"), "gpt-5.1-codex");
        assert_eq!(label_of("deepseek-chat"), "deepseek-chat");
        assert_eq!(label_of(""), "");
        assert_eq!(label_of("claude-mystery-9"), "claude-mystery-9");
    }

    #[test]
    fn deepseek_harness_models_read_as_their_version_including_the_retired_alias() {
        assert_eq!(label_of("deepseek-flash"), "DeepSeek V4.1 Flash");
        assert_eq!(label_of("deepseek-v4-flash"), "DeepSeek V4.1 Flash", "the retired compatibility id is V4.1 Flash");
        assert_eq!(label_of("deepseek-v4-pro"), "DeepSeek V4 Pro");
        assert_eq!(canonical_model_id("deepseek-v4-flash"), "deepseek-flash");
        assert_eq!(canonical_model_id("deepseek-v4-pro"), "deepseek-v4-pro");
        assert_eq!(canonical_choice_value("[\"deepseek-official\",\"deepseek-v4-flash\"]"), "[\"deepseek-official\",\"deepseek-flash\"]");
        assert_eq!(canonical_choice_value("[\"deepseek-official\",\"deepseek-v4-pro\"]"), "[\"deepseek-official\",\"deepseek-v4-pro\"]");
        assert_eq!(canonical_choice_value("deepseek-v4-flash"), "deepseek-flash");
        assert_eq!(dsh_pair_model("[\"deepseek-official\",\"deepseek-flash\"]").as_deref(), Some("deepseek-flash"));
        assert_eq!(dsh_pair_model("grok-4.7"), None);
        assert!(same_model("deepseek-v4-flash", "deepseek-flash"), "a saved choice of the retired id names the same model");
        assert!(!same_model("deepseek/deepseek-v4.1-flash-1017", "deepseek-flash"), "another id is not guessed");
    }
}
