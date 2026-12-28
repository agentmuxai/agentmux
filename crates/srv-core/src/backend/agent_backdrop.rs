// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The backdrop an agent's panes are born with, kept with the agent as `ui:backdrop` in the per-agent content store
//! (`docs/specs/SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md` §9.1). It follows the agent's border colour until the
//! person picks a backdrop on one of its panes; from then on it is that pick, None included. The frontend reads the
//! same values (`frontend/app/backdrop/agent-backdrop.ts`), and a pane keeps the record it was born with as block
//! meta `backdrop`.

use serde_json::{json, Value};

use crate::backend::agent_color::is_valid_agent_color;
use crate::backend::obj::{self, MetaMapType};
use crate::backend::palette::{slot_by_id, slot_of_hsl_hue, snap_hex};
use crate::backend::storage::store::{AgentContent, Store};

pub const CONTENT_TYPE: &str = "ui:backdrop";
/// The block meta key a pane's own backdrop is under.
pub const META_KEY: &str = "backdrop";
/// The same hue as the border.
pub const FOLLOW_BORDER: &str = "border";
pub const NONE: &str = "none";

/// What a saved value means for a pane whose border is `color_hex`: the record for its meta, or `None` for no
/// backdrop. A black or white border has none, as does a value this build can't read.
pub fn record_for(stored: &str, color_hex: &str) -> Option<Value> {
    match stored.trim() {
        NONE => None,
        FOLLOW_BORDER => snap_hex(color_hex)
            .filter(|slot| slot.neutral.is_none())
            .map(|slot| json!({ "kind": "builtin", "id": slot.id, "polarity": "follow", "version": 1 })),
        other => serde_json::from_str::<Value>(other).ok().as_ref().and_then(readable),
    }
}

/// A backdrop record this build can read, in the shape meta keeps (the frontend's `parseBackdrop`). Images are not
/// among them: nothing resolves one yet.
pub fn readable(record: &Value) -> Option<Value> {
    let map = record.as_object()?;
    if map.get("version").map_or(Some(1), Value::as_i64)? != 1 {
        return None;
    }
    let polarity = map.get("polarity").map_or(Some("follow"), Value::as_str)?;
    if !matches!(polarity, "follow" | "dark" | "light") {
        return None;
    }
    match map.get("kind")?.as_str()? {
        "builtin" => {
            let slot = slot_by_id(map.get("id")?.as_str()?)?;
            Some(json!({ "kind": "builtin", "id": slot.id, "polarity": polarity, "version": 1 }))
        }
        "color" => {
            let hex = map.get("hex")?.as_str().filter(|h| is_valid_agent_color(h))?;
            Some(json!({ "kind": "color", "hex": hex.to_ascii_lowercase(), "polarity": polarity, "version": 1 }))
        }
        _ => None,
    }
}

/// Whether `value` is one `ui:backdrop` can hold: what an agent that arrives from another computer is checked against.
pub fn is_valid_stored(value: &str) -> bool {
    matches!(value.trim(), FOLLOW_BORDER | NONE) || record_for(value, "").is_some()
}

/// The colour of a pane's own border pick: `frame:color`, or an older HSL `frame:hue`. The frontend ranks it above
/// the agent's colour (`resolvePaneIdentity`).
pub fn own_pick(pane: &MetaMapType) -> Option<String> {
    let pick = obj::meta_get_string(pane, "frame:color", "");
    if !pick.is_empty() {
        // A slot id or a `#rrggbb`.
        return Some(slot_by_id(&pick).map_or(pick, |slot| slot.hex.clone()));
    }
    pane.get("frame:hue").and_then(Value::as_f64).and_then(slot_of_hsl_hue).map(|slot| slot.hex.clone())
}

/// A pane keeps its own border pick when an agent is opened into it, so a backdrop that follows the border takes
/// that hue in `patch`, the meta about to be merged in (none for a black or white pick).
pub fn follow_own_pick(store: &Store, pane: &MetaMapType, patch: &mut serde_json::Map<String, Value>) {
    let Some(hex) = own_pick(pane) else { return };
    let text = |key: &str| patch.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    // A terminal takes no backdrop.
    if text("view") == "term" {
        return;
    }
    let saved = store.agent_content_get(&text("agentId"), CONTENT_TYPE).ok().flatten();
    if saved.is_some_and(|c| c.content.trim() == FOLLOW_BORDER) {
        patch.insert(META_KEY.to_string(), record_for(FOLLOW_BORDER, &hex).unwrap_or(Value::Null));
    }
}

/// The record a new pane of this agent is born with: its saved choice, saved as "follows the border" the first time
/// (assign-if-missing). A template gets none, and nothing is saved for it.
pub fn for_new_pane(store: &Store, agent_id: &str, is_template: bool, color_hex: &str) -> Option<Value> {
    if is_template {
        return None;
    }
    let stored = store
        .agent_content_get(agent_id, CONTENT_TYPE)
        .ok()?
        .map(|c| c.content.trim().to_string())
        .filter(|c| !c.is_empty());
    let stored = stored.unwrap_or_else(|| {
        // Best-effort: a store error leaves it unsaved, and the next open saves it. Given, not set: the agent's shared
        // definition may be newer than this data folder's copy, and may already hold a choice.
        store
            .agent_content_give(&AgentContent {
                agent_id: agent_id.to_string(),
                content_type: CONTENT_TYPE.to_string(),
                content: FOLLOW_BORDER.to_string(),
                updated_at: agentmux_common::time::now_ms(),
            })
            .unwrap_or_else(|_| FOLLOW_BORDER.to_string())
    });
    record_for(&stored, color_hex)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::palette::slots;
    use crate::backend::storage::agents::test_agent_def;

    fn hex(id: &str) -> String {
        slot_by_id(id).unwrap().hex.clone()
    }

    fn hue(id: &str) -> Value {
        json!({ "kind": "builtin", "id": id, "polarity": "follow", "version": 1 })
    }

    #[test]
    fn follows_the_border_hue_and_neutrals_have_none() {
        assert_eq!(record_for(FOLLOW_BORDER, &hex("teal")), Some(hue("teal")));
        for slot in slots().iter().filter(|s| s.neutral.is_some()) {
            assert_eq!(record_for(FOLLOW_BORDER, &slot.hex), None);
        }
        assert_eq!(record_for(FOLLOW_BORDER, ""), None);
    }

    #[test]
    fn none_and_a_pick_hold_whatever_the_border_is() {
        assert_eq!(record_for(NONE, &hex("teal")), None);
        let pick = json!({ "kind": "builtin", "id": "rose", "polarity": "dark", "version": 1 });
        assert_eq!(record_for(&pick.to_string(), &hex("teal")), Some(pick));
    }

    #[test]
    fn a_value_that_cannot_be_read_is_none() {
        for bad in ["{", "teal", r#"{"kind":"builtin","id":"nope"}"#, r#"{"kind":"builtin","id":"teal","version":2}"#, "null"] {
            assert_eq!(record_for(bad, &hex("teal")), None, "{bad}");
            assert!(!is_valid_stored(bad), "{bad}");
        }
        assert!(is_valid_stored(FOLLOW_BORDER));
        assert!(is_valid_stored(NONE));
    }

    fn store_with_agent() -> (Store, String) {
        let store = Store::open_in_memory().unwrap();
        let mut def = test_agent_def("agent-1", "Korp", "claude", "host", 1, "");
        store.agent_def_insert(&mut def).unwrap();
        (store, def.id)
    }

    fn saved(store: &Store, id: &str) -> Option<String> {
        store.agent_content_get(id, CONTENT_TYPE).unwrap().map(|c| c.content)
    }

    #[test]
    fn a_first_pane_saves_that_the_agent_follows_its_border() {
        let (store, id) = store_with_agent();
        assert_eq!(for_new_pane(&store, &id, false, &hex("teal")), Some(hue("teal")));
        assert_eq!(saved(&store, &id).as_deref(), Some(FOLLOW_BORDER));
    }

    #[test]
    fn none_stays_none_in_a_new_pane() {
        let (store, id) = store_with_agent();
        store
            .agent_content_set(&AgentContent {
                agent_id: id.clone(),
                content_type: CONTENT_TYPE.to_string(),
                content: NONE.to_string(),
                updated_at: 1,
            })
            .unwrap();
        assert_eq!(for_new_pane(&store, &id, false, &hex("teal")), None);
        assert_eq!(saved(&store, &id).as_deref(), Some(NONE));
    }

    #[test]
    fn a_template_gets_none_and_nothing_saved() {
        let (store, id) = store_with_agent();
        assert_eq!(for_new_pane(&store, &id, true, &hex("teal")), None);
        assert_eq!(saved(&store, &id), None);
    }
}
