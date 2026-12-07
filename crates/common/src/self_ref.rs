// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! How a sentence names the thing an agent acts on when that thing is the agent itself.
//!
//! A notice, toast, audit line or history line built as "<actor> <verb> <target>" reads wrongly when the actor and the
//! target are the same agent: "Tansy gave Tansy Gmail read". AgentMux calls an agent "it", so the sentence says
//! "Tansy gave itself Gmail read" and "Tansy turned off its own Gmail". Every such sentence takes its target's words
//! from here, so the rule is written once.
//!
//! The comparison is by id (an agent's uid or slug, whichever both sides use), never by display name: two agents can
//! share a name, and one agent's name changes. An empty id never matches, so a caller with no id (the operator, an
//! unknown peer) is not mistaken for the target. Only the sentence changes: the audit's machine fields keep both ids.

/// Whether the actor and the target are the same agent: both ids are given and equal.
pub fn same_agent(actor_id: &str, target_id: &str) -> bool {
    !actor_id.is_empty() && actor_id == target_id
}

/// The target as the object of the verb: "itself" when the actor acts on itself, otherwise the target's name.
/// "Tansy gave {object} Gmail read" reads "Tansy gave itself Gmail read" or "Tansy gave Parlo Gmail read".
pub fn object(actor_id: &str, target_id: &str, target_name: &str) -> String {
    if same_agent(actor_id, target_id) {
        "itself".to_string()
    } else {
        target_name.to_string()
    }
}

/// The target's possession: "its own" when the actor acts on itself, otherwise "<name>'s".
/// "Tansy turned off {possessive} Gmail" reads "Tansy turned off its own Gmail" or "Tansy turned off Parlo's Gmail".
pub fn possessive(actor_id: &str, target_id: &str, target_name: &str) -> String {
    if same_agent(actor_id, target_id) {
        "its own".to_string()
    } else {
        format!("{target_name}'s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_id_is_the_same_agent_and_an_empty_id_is_nobody() {
        assert!(same_agent("a1", "a1"));
        assert!(!same_agent("a1", "a2"));
        assert!(!same_agent("", ""), "no id on either side is not a match");
        assert!(!same_agent("", "a1"));
    }

    #[test]
    fn the_target_is_itself_or_its_name() {
        assert_eq!(object("a1", "a1", "Tansy"), "itself");
        assert_eq!(object("a1", "a2", "Parlo"), "Parlo");
        assert_eq!(object("", "", "Parlo"), "Parlo", "the operator has no id, so never itself");
    }

    #[test]
    fn two_agents_with_one_name_are_told_apart_by_id() {
        assert_eq!(object("a1", "a2", "Tansy"), "Tansy");
        assert_eq!(possessive("a1", "a2", "Tansy"), "Tansy's");
    }

    #[test]
    fn the_possessive_is_its_own_or_the_names() {
        assert_eq!(possessive("a1", "a1", "Tansy"), "its own");
        assert_eq!(possessive("a1", "a2", "Parlo"), "Parlo's");
    }
}
