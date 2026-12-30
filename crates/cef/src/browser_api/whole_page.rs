// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a page holds something that a snapshot withholds (`hidden_secrets`), for `Browser` `eval`: a script reads the whole page, so
//! the whole page is judged, not what fits a snapshot. By the snapshot's own rule, on two readings of the page:
//!
//! - all text a script can reach (`tree` of `scripts/read_guard.js`), drawn or not, in frames of the page's site, open shadow roots
//!   and templates; and
//! - what a snapshot itself reads, the accessibility tree, in the page and those frames.

use std::collections::HashSet;

use serde_json::{json, Value};

use super::cdp::CdpSession;
use super::visibility::{self, Layout};
use super::{frames, hidden_secrets};

/// More frames of the page's site than this aren't read one by one: the page is refused.
const MOST_FRAMES: usize = 32;
const UNREAD: &str = "eval is refused on this page: AgentMux couldn't check all of it for secrets; use snapshot, find or watch";

/// Whether text in `tree` (of `read_guard.js`) is withheld by the snapshot's rule. Text that isn't drawn is judged like drawn text here.
pub(super) fn holds_secret(tree: &Value) -> Result<bool, String> {
    let mut nodes = nodes_of(tree).ok_or(UNREAD)?;
    Ok(hidden_secrets::withhold(&mut nodes, &HashSet::new(), false) > 0)
}

/// The nodes of `tree` as an accessibility tree has them. `None`: too much, or not a tree.
fn nodes_of(tree: &Value) -> Option<Vec<Value>> {
    if tree.get("many").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    let list = |key: &str| tree.get(key).and_then(Value::as_array);
    let (parents, roles, names) = (list("parents")?, list("roles")?, list("names")?);
    if parents.len() != roles.len() || parents.len() != names.len() {
        return None;
    }
    let mut children: Vec<Vec<String>> = vec![Vec::new(); parents.len()];
    for (i, parent) in parents.iter().enumerate() {
        if let Ok(p) = usize::try_from(parent.as_i64()?) {
            children.get_mut(p)?.push(i.to_string());
        }
    }
    let node = |(i, kids): (usize, Vec<String>)| {
        let mut node = json!({ "nodeId": i.to_string(), "role": { "value": roles[i] }, "name": { "value": names[i] }, "childIds": kids });
        if parents[i].as_i64().is_some_and(|p| p >= 0) {
            node["parentId"] = json!(parents[i].to_string());
        }
        node
    };
    let mut nodes: Vec<Value> = children.into_iter().enumerate().map(node).collect();
    // As in an accessibility tree, the lines of a text are nodes under it that say the same words: so a text that names its own key
    // ("Your key: ...") is in a row that says so.
    for i in 0..nodes.len() {
        if roles[i] == "StaticText" {
            let id = format!("{i}t");
            nodes[i]["childIds"] = json!([id]);
            let line = json!({ "nodeId": id, "parentId": i.to_string(), "role": { "value": "InlineTextBox" }, "name": { "value": names[i] }, "childIds": [] });
            nodes.push(line);
        }
    }
    Some(nodes)
}

/// The page's layout: what is drawn in it. A page that has none that can be read is refused.
pub(super) async fn layout_of(cdp: &mut CdpSession) -> Result<Layout, String> {
    let layout = visibility::capture(cdp).await;
    if layout.unknown { Err(UNREAD.to_string()) } else { Ok(layout) }
}

/// Whether a snapshot of the page, whole and with what is hidden, would withhold anything.
pub(super) async fn snapshot_withholds(cdp: &mut CdpSession, layout: &Layout) -> Result<bool, String> {
    let pages = frames::flatten(&cdp.call("Page.getFrameTree", json!({})).await?, None);
    let top = pages.first().ok_or(UNREAD)?.origin.clone();
    // Frames of another site are closed to a script; one without an address is its page's.
    let mine: Vec<&str> = pages.iter().skip(1).filter(|f| f.origin == top || f.url.is_empty() || f.url.starts_with("about:")).map(|f| f.id.as_str()).collect();
    if mine.len() > MOST_FRAMES {
        return Err(UNREAD.to_string());
    }
    for frame in std::iter::once(None).chain(mine.into_iter().map(Some)) {
        let ask = frame.map_or_else(|| json!({}), |f| json!({ "frameId": f }));
        let mut tree = cdp.call("Accessibility.getFullAXTree", ask).await?;
        let nodes = tree.get_mut("nodes").and_then(Value::as_array_mut).ok_or(UNREAD)?;
        if hidden_secrets::withhold(nodes, &layout.hidden, false) > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(nodes: &[(i64, &str, &str)]) -> Value {
        json!({
            "many": false,
            "parents": nodes.iter().map(|n| n.0).collect::<Vec<_>>(),
            "roles": nodes.iter().map(|n| n.1).collect::<Vec<_>>(),
            "names": nodes.iter().map(|n| n.2).collect::<Vec<_>>(),
        })
    }

    const KEY: &str = "mAde-Up_0nce-4f8Zq2Lr7Vx";

    #[test]
    fn a_key_in_a_row_named_like_a_secret_is_one_and_elsewhere_it_is_text() {
        let row = |says: &str| tree(&[(-1, "document", ""), (0, "generic", ""), (1, "StaticText", says), (1, "generic", ""), (3, "StaticText", KEY)]);
        assert_eq!(holds_secret(&row("Your key")), Ok(true));
        assert_eq!(holds_secret(&row("Your order")), Ok(false));
        let named = tree(&[(-1, "document", ""), (0, "generic", "API token"), (1, "StaticText", KEY)]);
        assert_eq!(holds_secret(&named), Ok(true));
        let one_text = |text: &str| tree(&[(-1, "document", ""), (0, "generic", ""), (1, "StaticText", text)]);
        assert_eq!(holds_secret(&one_text(&format!("Your key: {KEY}"))), Ok(true));
        assert_eq!(holds_secret(&one_text(&format!("Your order: {KEY}"))), Ok(false));
    }

    #[test]
    fn a_page_that_cant_be_judged_is_an_error() {
        for tree in [json!({ "many": true }), json!({}), Value::Null, json!({ "many": false, "parents": [-1], "roles": [], "names": [""] }), json!({ "many": false, "parents": [7], "roles": ["x"], "names": [""] })] {
            assert_eq!(holds_secret(&tree), Err(UNREAD.to_string()), "{tree}");
        }
    }
}
