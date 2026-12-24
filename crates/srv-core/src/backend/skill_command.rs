// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A slash-command skill's trigger is the name of its command and of the file that holds it (`.claude/commands/<name>.md`).
//! What a person types is checked when the skill is saved ([`to_save`]); what an older version saved is read as the name it
//! can be, or as none ([`file_stem`]), so one skill never stops an agent from starting.

/// The longest name: with the `.md` and a temporary file's ending it stays under a file system's 255.
const MAX_CHARS: usize = 60;
/// What no file name may hold on Windows, and `/` and `\` anywhere.
const REFUSED: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

/// The command name in `trigger`, with a leading `/` and the space around it taken off. `None` when it can't be a file's
/// name on every system: the agent's folder can be on any of them, and be synced to another.
pub fn file_stem(trigger: &str) -> Option<&str> {
    let name = trigger.trim();
    let name = name.strip_prefix('/').unwrap_or(name).trim();
    let fits = !name.is_empty()
        && name.chars().count() <= MAX_CHARS
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.chars().any(|c| c.is_control() || REFUSED.contains(&c))
        && !is_device(name);
    fits.then_some(name)
}

/// A name Windows keeps for a device, with any ending.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| ('1'..='9').contains(&c)))
}

/// What to keep of `trigger` for a new or edited slash-command skill: the command's name, or the empty text it was. The error
/// is a sentence for the person.
pub fn to_save(trigger: &str) -> Result<String, String> {
    if trigger.trim().is_empty() {
        return Ok(String::new());
    }
    match file_stem(trigger) {
        Some(name) if !name.contains(char::is_whitespace) => Ok(name.to_string()),
        _ => Err(format!("The trigger is the command's name, like review for /review: one word of at most {MAX_CHARS} characters, without / \\ : * ? \" < > |")),
    }
}

/// What a skill with no description is for, as far as its text says: its first line with words in it, without the marks of a
/// heading, a list or a quote.
pub fn first_words(text: &str) -> Option<&str> {
    text.lines().map(|l| l.trim().trim_start_matches(['#', '-', '*', '>']).trim()).find(|l| l.chars().any(char::is_alphanumeric))
}

/// Whether `path`, relative to the agent's folder, is a skill's own file. One that can't be written is left out with a warning;
/// the agent starts without it.
pub fn is_skill_file(path: &str) -> bool {
    path.starts_with(".claude/commands/") || path.starts_with(".claude/skills/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_named_without_its_slash() {
        for (typed, name) in [("review", "review"), ("/review", "review"), (" /code-review ", "code-review"), ("v1.2", "v1.2"), ("überprüfen", "überprüfen")] {
            assert_eq!(file_stem(typed), Some(name), "{typed:?}");
            assert_eq!(to_save(typed).as_deref(), Ok(name), "{typed:?}");
        }
    }

    #[test]
    fn a_name_no_file_can_have_on_every_system_is_none_and_is_refused_on_saving() {
        let long = "x".repeat(MAX_CHARS + 1);
        for typed in ["When reviewing a PR?", "a:b", "a*", "\"a\"", "<a>", "a|b", "../evil", "sub/evil", "sub\\evil", "//x", ".", "..", ".hidden", "a.", "a\nb", "CON", "nul.txt", "com1", long.as_str()] {
            assert_eq!(file_stem(typed), None, "{typed:?}");
            assert!(to_save(typed).unwrap_err().contains("like review for /review"), "{typed:?}");
        }
        assert_eq!(file_stem("/"), None);
    }

    /// A trigger of several words was a file before and stays one; a new one is asked to be a command's name.
    #[test]
    fn several_words_keep_their_file_and_are_refused_on_saving() {
        assert_eq!(file_stem("on a PDF"), Some("on a PDF"));
        assert!(to_save("on a PDF").is_err());
        assert_eq!(to_save("  ").as_deref(), Ok(""), "no trigger is as it was");
    }
}
