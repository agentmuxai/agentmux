// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which element a snapshot's `scope` given by role and name stands for.

use serde_json::Value;

use super::{find_candidates, shown_role, str_of, ElementQuery};

/// The element a `scope` given by role and name narrows a snapshot to: the
/// first match, as `find` would list it. A word given alone that is a role as a
/// snapshot line writes it (`main`, `tabpanel`) is the first element with that
/// role; where there is none, it is a name.
pub fn first_match(nodes: &[Value], q: &ElementQuery) -> Option<i64> {
    let backend = |n: &Value| n.get("backendDOMNodeId").and_then(|v| v.as_i64());
    if q.role().is_none() && !q.exact {
        let word = q.name.trim();
        let by_role = ElementQuery {
            role: Some(word.to_string()),
            ..Default::default()
        };
        let found = find_candidates(nodes, &by_role)
            .into_iter()
            .filter(|n| shown_role(str_of(n, "role"), None) == word)
            .find_map(backend);
        if found.is_some() {
            return found;
        }
    }
    find_candidates(nodes, q).into_iter().find_map(backend)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn n(
        id: &str,
        parent: Option<&str>,
        role: &str,
        name: &str,
        backend: i64,
        kids: &[&str],
    ) -> Value {
        let mut v = json!({ "nodeId": id, "role": { "value": role }, "name": { "value": name }, "childIds": kids, "backendDOMNodeId": backend });
        if let Some(p) = parent {
            v["parentId"] = json!(p);
        }
        v
    }

    fn q(role: Option<&str>, name: &str, exact: bool) -> ElementQuery {
        ElementQuery {
            role: role.map(str::to_string),
            name: name.to_string(),
            exact,
        }
    }

    #[test]
    fn a_bare_role_scopes_to_the_first_element_with_it() {
        let nodes = vec![
            n("root", None, "RootWebArea", "", 1, &["m", "p1", "p2", "b"]),
            n("m", Some("root"), "main", "", 30, &[]),
            n("p1", Some("root"), "tabpanel", "Files", 31, &[]),
            n("p2", Some("root"), "tabpanel", "Domain main", 32, &[]),
            n("b", Some("root"), "button", "Search", 33, &[]),
        ];
        assert_eq!(
            first_match(&nodes, &q(None, "main", false)),
            Some(30),
            "the role comes before a name holding the word"
        );
        assert_eq!(first_match(&nodes, &q(None, "tabpanel", false)), Some(31));
        // A word that is no role on the page is still a name, and so is one not written as a snapshot writes the role.
        assert_eq!(first_match(&nodes, &q(None, "files", false)), Some(31));
        assert_eq!(first_match(&nodes, &q(None, "Main", false)), Some(32));
        assert_eq!(first_match(&nodes, &q(None, "Search", false)), Some(33));
        // A role with a name is as it was, and nothing matching is still nothing.
        assert_eq!(
            first_match(&nodes, &q(Some("tabpanel"), "main", false)),
            Some(32)
        );
        assert_eq!(first_match(&nodes, &q(None, "navigation", false)), None);
    }
}
