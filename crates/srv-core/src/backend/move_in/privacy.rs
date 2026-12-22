// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who set a group's private mark, and which of the person's marks an agent has removed. A private group's chats never reach
//! a model (§11); the approval cards name every group the person marked that an agent has opened up since, whether it took the
//! mark off or moved chats out from under it.

use serde::{Deserialize, Serialize};

use super::domains::{apply, Domain, DomainState, Edit};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Marks {
    /// Groups whose private mark an agent set. Every other mark is the person's.
    pub agent_set: Vec<String>,
    /// The person's marks an agent removed.
    pub removed: Vec<Removed>,
}

/// A group of the person's an agent opened up: its id, and its name as it was then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removed {
    pub id: String,
    pub name: String,
}

/// Who is editing the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Editor {
    Person,
    Agent,
}

/// A group the person marked private, as it was before an edit.
struct Marked {
    id: String,
    name: String,
    chats: Vec<(String, String)>,
}

fn holds(domain: &Domain, chats: &[(String, String)]) -> bool {
    domain.sessions.iter().any(|s| chats.iter().any(|(tool, id)| *tool == s.tool && *id == s.session_id))
}

/// [`apply`] by `editor`, keeping the record of the marks.
pub fn apply_as(state: &mut DomainState, edit: &Edit, editor: Editor) -> Result<(), String> {
    let marked: Vec<Marked> = state
        .domains
        .iter()
        .filter(|d| d.private && !state.privacy.agent_set.contains(&d.id))
        .map(|d| Marked { id: d.id.clone(), name: d.name.clone(), chats: d.sessions.iter().map(|s| (s.tool.clone(), s.session_id.clone())).collect() })
        .collect();
    let private_before: Vec<String> = state.domains.iter().filter(|d| d.private).map(|d| d.id.clone()).collect();
    apply(state, edit)?;

    // A group that now holds what the person marked carries the person's mark.
    let persons = |d: &Domain| {
        marked.iter().any(|m| holds(d, &m.chats)) || matches!(edit, Edit::Merge { from, into } if *into == d.id && marked.iter().any(|m| m.id == *from))
    };
    let domains = &state.domains;
    state.privacy.agent_set.retain(|id| domains.iter().any(|d| d.id == *id && d.private && !persons(d)));

    match editor {
        Editor::Agent => {
            let set: Vec<String> = domains.iter().filter(|d| d.private && !private_before.contains(&d.id) && !persons(d)).map(|d| d.id.clone()).collect();
            state.privacy.agent_set.extend(set);
            for m in &marked {
                let opened = domains.iter().any(|d| !d.private && (d.id == m.id || holds(d, &m.chats)));
                if opened && !state.privacy.removed.iter().any(|r| r.id == m.id) {
                    state.privacy.removed.push(Removed { id: m.id.clone(), name: m.name.clone() });
                }
            }
        }
        // The person's own say on a group's mark: it is theirs now, and there is nothing left to tell them about it.
        Editor::Person => {
            if let Edit::Private { id, .. } = edit {
                state.privacy.agent_set.retain(|set| set != id);
                state.privacy.removed.retain(|r| r.id != *id);
            }
        }
    }
    Ok(())
}

/// What an approval card adds about the person's marks an agent removed; empty when there are none.
pub fn removed_note(state: &DomainState) -> String {
    if state.privacy.removed.is_empty() {
        return String::new();
    }
    let names: Vec<String> = state.privacy.removed.iter().map(|r| r.name.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    format!(" You had marked these groups private, and an agent has removed the mark: {}.", names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::super::domains::{Confidence, SessionRef};
    use super::*;

    fn group(id: &str, chats: &[&str]) -> Domain {
        Domain {
            id: id.into(),
            name: format!("{id} work"),
            key: format!("/w/{id}"),
            folders: vec![],
            sessions: chats
                .iter()
                .map(|s| SessionRef { tool: "codex".into(), session_id: (*s).into(), path: format!("/h/{s}"), cwd: None, started_ms: None, ended_ms: None, messages: 1 })
                .collect(),
            first_ms: None,
            last_ms: None,
            confidence: Confidence::Clear,
            private: false,
            skipped: false,
        }
    }

    fn map() -> DomainState {
        DomainState { version: 1, plan_id: "p1".into(), updated_ms: 1, domains: vec![group("a", &["s1"]), group("b", &["s2"])], privacy: Marks::default() }
    }

    fn private(id: &str, value: bool) -> Edit {
        Edit::Private { id: id.into(), value }
    }

    #[test]
    fn a_mark_the_person_set_and_an_agent_removed_is_named_until_the_person_says_again() {
        let mut state = map();
        apply_as(&mut state, &private("a", true), Editor::Person).unwrap();
        assert_eq!(removed_note(&state), "");
        apply_as(&mut state, &private("a", false), Editor::Agent).unwrap();
        apply_as(&mut state, &Edit::Rename { id: "a".into(), name: "misc".into() }, Editor::Agent).unwrap();
        assert!(removed_note(&state).ends_with("removed the mark: a work."), "{}", removed_note(&state));
        apply_as(&mut state, &private("a", true), Editor::Person).unwrap();
        assert_eq!(removed_note(&state), "");
    }

    #[test]
    fn moving_chats_out_from_under_the_mark_is_named_too() {
        let mut state = map();
        apply_as(&mut state, &private("a", true), Editor::Person).unwrap();
        apply_as(&mut state, &Edit::Move { tool: "codex".into(), session_id: "s1".into(), to: "b".into() }, Editor::Agent).unwrap();
        assert!(removed_note(&state).contains("a work"), "{}", removed_note(&state));
    }

    #[test]
    fn an_agents_own_mark_is_not_the_persons() {
        let mut state = map();
        apply_as(&mut state, &private("a", true), Editor::Agent).unwrap();
        apply_as(&mut state, &private("a", false), Editor::Agent).unwrap();
        assert_eq!(removed_note(&state), "");
    }

    #[test]
    fn the_persons_mark_goes_with_what_it_covers() {
        let mut state = map();
        apply_as(&mut state, &private("b", true), Editor::Agent).unwrap();
        apply_as(&mut state, &private("a", true), Editor::Person).unwrap();
        // Merged into the group the agent had marked: that mark is the person's now.
        apply_as(&mut state, &Edit::Merge { from: "a".into(), into: "b".into() }, Editor::Agent).unwrap();
        assert_eq!(removed_note(&state), "");
        apply_as(&mut state, &private("b", false), Editor::Agent).unwrap();
        assert!(removed_note(&state).contains("b work"), "{}", removed_note(&state));
    }

    #[test]
    fn the_persons_own_moves_are_not_reported() {
        let mut state = map();
        apply_as(&mut state, &private("a", true), Editor::Person).unwrap();
        apply_as(&mut state, &Edit::Move { tool: "codex".into(), session_id: "s1".into(), to: "b".into() }, Editor::Person).unwrap();
        assert_eq!(removed_note(&state), "");
    }
}
