// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `Browser fill` says after filling a whole saved card.

use serde_json::Value;

/// A whole card's fill: which parts went in, and which did not and why, so the agent can finish the form. Part names only.
pub(super) fn card_fill_text(r: &str, body: &Value, filled: &[Value]) -> String {
    let d = |k: &str| body.pointer(&format!("/data/{k}")).and_then(Value::as_str).unwrap_or("");
    let filled: Vec<&str> = filled.iter().filter_map(Value::as_str).collect();
    let filled = if filled.is_empty() { "no part".to_string() } else { filled.join(", ") };
    let mut out = format!(
        "BrowserFill {r}: filled from the Vault entry {} (the values stay hidden: they are not shown to you, in snapshots or in read-backs) on {}. Filled: {filled}.",
        d("filled_from_vault"),
        d("site")
    );
    for (key, lead) in [("parts_left", "Left empty"), ("parts_failed", "Failed")] {
        let parts: Vec<String> = body
            .pointer(&format!("/data/{key}"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|p| {
                let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("");
                format!("{} ({})", s("part"), s("why"))
            })
            .collect();
        if !parts.is_empty() {
            out.push_str(&format!(" {lead}: {}.", parts.join("; ")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_card_fill_answer_names_the_parts_filled_left_and_failed() {
        let body = serde_json::json!({ "ok": true, "data": {
            "filled_from_vault": "card-made-up", "value": "[secret: hidden]", "site": "https://shop.example",
            "parts_filled": ["number", "expiry"],
            "parts_left": [{ "part": "ZIP", "why": "the card has no billing ZIP saved" }],
            "parts_failed": [{ "part": "name", "why": "the field is disabled" }],
        } });
        let said = super::super::vault_fill_text("e3", &body);
        assert!(said.contains("card-made-up") && said.contains("Filled: number, expiry."), "{said}");
        assert!(said.contains("Left empty: ZIP (the card has no billing ZIP saved)."), "{said}");
        assert!(said.contains("Failed: name (the field is disabled)."), "{said}");
        assert!(!said.contains("field \"\""), "{said}");
        let whole = serde_json::json!({ "data": { "filled_from_vault": "card-made-up", "site": "https://shop.example", "parts_filled": ["number"] } });
        let said = super::super::vault_fill_text("e3", &whole);
        assert!(!said.contains("Left empty") && !said.contains("Failed"), "{said}");
    }
}
