// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The folder name each skill gets under an agent's `.claude/skills/`. `build_config_files` writes a skill's
//! `SKILL.md` there, and a computer-use skill's other files must land in the same folder, so both ask here.

use std::collections::HashSet;

use crate::backend::agent_config::{unique_skill_slug, SKILL_TYPE_AGENT_SKILL};
use crate::backend::skill_command;
use crate::backend::storage::AgentSkill;

/// Whether a skill is written as a `SKILL.md`: an Agent Skill, and a slash command whose trigger names no command, which
/// would otherwise have no file at all and reach the agent as a name alone. One with no text has nothing to write.
pub(crate) fn is_written_as_skill_md(skill: &AgentSkill) -> bool {
    !skill.content.is_empty() && (skill.skill_type == SKILL_TYPE_AGENT_SKILL || skill_command::file_stem(&skill.trigger).is_none())
}

/// The folder name (`.claude/skills/<slug>`) each skill gets: `Some` for one written as a `SKILL.md`, `None` for the
/// rest. Slugs are made unique in the order given, so whatever writes a skill's files beside its `SKILL.md` must use
/// this and not work the slug out again.
pub(crate) fn agent_skill_slugs(skills: &[AgentSkill]) -> Vec<Option<String>> {
    let mut used: HashSet<String> = HashSet::new();
    skills
        .iter()
        .map(|s| is_written_as_skill_md(s).then(|| unique_skill_slug(&s.name, &mut used)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::agent_config::{build_config_files, skills_index_text};

    fn skill(name: &str, trigger: &str, content: &str) -> AgentSkill {
        AgentSkill {
            id: format!("skill-{name}"),
            agent_id: "agent-1".into(),
            name: name.into(),
            trigger: trigger.into(),
            skill_type: "prompt".into(),
            description: String::new(),
            content: content.into(),
            created_at: 0,
        }
    }

    /// What an instruction set's own "add private skill" saved: a name and a text.
    #[test]
    fn a_skill_of_only_a_name_and_a_text_gets_a_skill_md_that_says_what_it_is_for() {
        let skills = [skill("House Style", "", "# Write plainly\n\nShort sentences."), skill("Review", "review", "Steps")];
        let files = build_config_files(&Default::default(), &skills, "Aria", "agent-1", "aria", "/tmp/aria", "claude");
        let md = files.iter().find(|f| f.filename == ".claude/skills/house-style/SKILL.md").expect("the skill has a file");
        assert!(md.content.contains("description: \"Write plainly\"") && md.content.ends_with("Short sentences."), "{}", md.content);
        assert!(files.iter().any(|f| f.filename == ".claude/commands/review.md"), "a command stays a command");
        assert_eq!(skills_index_text(&skills, "claude"), "", "Claude lists both by their files");
        assert!(skills_index_text(&skills, "codex").contains("**House Style** (file: `.claude/skills/house-style/SKILL.md`)"));
    }

    #[test]
    fn a_skill_with_no_text_has_no_folder() {
        assert_eq!(agent_skill_slugs(&[skill("Empty", "", "")]), [None]);
    }
}
