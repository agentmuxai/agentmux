// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The names no agent may have: ones that read as the person using AgentMux or as AgentMux itself.
//!
//! One list ([`RESERVED`]), one check ([`check`]). Every way an agent comes to exist or to be called
//! something else (create, spawn, rename, define, import, fork) refuses a reserved id, slug or display
//! name with [`check_all`]. An agent that already has such a name is left alone (see [`reserved_in`]).
//!
//! A name is compared case-insensitively, after trimming, with look-alike characters folded to the letter
//! they imitate (fullwidth forms, the Cyrillic and Greek letters that copy Latin ones, and the digits and
//! signs that stand in for letters), and with separators dropped: `Op3rator`, `оperator` (Cyrillic о),
//! `O.P.E.R.A.T.O.R` and `operator-2` all read as `operator`.

/// Words that read as the person or the system, and the names AgentMux uses for its own senders.
pub const RESERVED: &[&str] = &[
    // The person.
    "operator", "user", "human", "person", "owner", "admin", "administrator", "root",
    // The system.
    "system", "agentmux", "unproven", "unknown", "window", "host", "srv",
    // The names AgentMux already uses for its own senders and notes.
    "githubconsumer", "muxreview", "reagent", "swarmforward", "swarm", "supervisor", "broadcast", "bulletin",
    "jekt", "cron", "drone", "slack", "discord", "telegram", "whatsapp",
    // The words the records use for the person and the system as actors.
    "you", "vault", "failover", "scheduler", "watchdog", "loop", "armory",
];

/// A letter a look-alike character stands for, or the character itself lower-cased.
fn fold(c: char) -> char {
    let c = match c as u32 {
        0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        _ => c,
    };
    match c.to_lowercase().next().unwrap_or(c) {
        // Cyrillic and Greek letters that copy Latin ones.
        'а' | 'α' => 'a',
        'е' | 'є' | 'ε' => 'e',
        'о' | 'ο' | 'σ' => 'o',
        'р' | 'ρ' => 'p',
        'с' | 'ϲ' => 'c',
        'у' | 'γ' => 'y',
        'х' | 'χ' => 'x',
        'і' | 'ї' | 'ι' => 'i',
        'ѕ' => 's',
        'ј' => 'j',
        'ԁ' => 'd',
        'ո' | 'ν' => 'n',
        'τ' => 't',
        'μ' | 'м' => 'm',
        'н' | 'η' => 'h',
        'к' | 'κ' => 'k',
        'т' => 't',
        'в' | 'β' => 'b',
        // Digits and signs that stand in for letters.
        '0' => 'o',
        '1' | '|' | '!' => 'i',
        '3' => 'e',
        '4' | '@' => 'a',
        '5' | '$' => 's',
        '7' => 't',
        '8' => 'b',
        other => other,
    }
}

/// The letters of `name` as a reader takes them: look-alikes folded, everything that is not a letter dropped.
fn letters(name: &str) -> String {
    name.trim()
        .chars()
        .filter(|c| !matches!(*c, '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}' | '\u{00AD}' | '\u{202A}'..='\u{202E}'))
        .map(fold)
        .filter(|c| c.is_alphabetic())
        .collect()
}

/// The reserved word `name` reads as when an agent is to have it, or `None`: a reserved word ([`word_in`]), or the name a computer signs
/// its own messages with, as an agent called so would sign with the computer's key.
pub fn check(name: &str) -> Option<&'static str> {
    if crate::backend::lan::swarm_broadcast::is_sender_id(name) {
        return Some("swarm");
    }
    word_in(name)
}

/// The reserved word `name` reads as, or `None`: the whole name, or that word with a counting number after
/// it (`admin2`, `user-3`).
pub fn word_in(name: &str) -> Option<&'static str> {
    // The name as typed, and without a counting number or separators after it.
    let counted = name.trim().trim_end_matches(|c: char| c.is_ascii_digit() || !c.is_alphanumeric());
    [letters(name), letters(counted)]
        .iter()
        .filter(|read| !read.is_empty())
        .find_map(|read| RESERVED.iter().copied().find(|word| read == word))
}

/// What an id, slug or display name is refused with: the name is reserved, and what to do instead.
pub fn refusal(name: &str, word: &str) -> String {
    format!("the name \"{name}\" is reserved (it reads as \"{word}\"): pick a nickname for the agent, a name that reads as a person's")
}

/// `Err` with the refusal for the first of `names` that is reserved. Empty names are skipped: a missing
/// name is another check's business.
pub fn check_all(names: &[&str]) -> Result<(), String> {
    for name in names {
        if let Some(word) = check(name) {
            return Err(refusal(name, word));
        }
    }
    Ok(())
}

/// The registry's own check, whatever path brought a name there: an agent registers under no name that reads as
/// the person or as AgentMux's own senders, display name or stable alias, so a marker's `FROM` or `EDITED_BY` with
/// such a name can never be an agent's. `kept` holds the names the stored agent of this registration already has
/// (see [`kept_names`]): an agent keeps a reserved name it had, and only a new one is refused. A pane with no
/// stored agent, a plain shell, has none.
pub fn check_registration(display: &str, stable: Option<&str>, kept: &[String]) -> Result<(), String> {
    let new: Vec<&str> = [display, stable.unwrap_or_default()].into_iter().filter(|n| !kept.iter().any(|k| k.eq_ignore_ascii_case(n))).collect();
    check_all(&new)
}

/// The names of one stored agent (its slug and name, as route names) that read as reserved: the ones it keeps.
pub fn kept_names(slug: &str, name: &str) -> Vec<String> {
    let routed = [slug, name].map(|n| agentmux_common::slug::agent_route_name(n));
    routed.into_iter().filter(|n| check(n).is_some()).collect()
}

/// The names among `names` that read as reserved, for listing the agents that already have one.
pub fn reserved_in<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    names.into_iter().filter(|n| check(n).is_some()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reserved_word_is_refused_in_any_case_and_after_trimming() {
        for word in RESERVED {
            assert_eq!(check(word), Some(*word), "{word}");
            assert_eq!(check(&format!("  {}  ", word.to_uppercase())), Some(*word), "{word}");
        }
        // The hyphenated forms AgentMux itself uses.
        assert_eq!(check("github-consumer"), Some("githubconsumer"));
        assert_eq!(check("Swarm Forward"), Some("swarmforward"));
        assert_eq!(check("AgentMux"), Some("agentmux"));
    }

    #[test]
    fn look_alike_characters_and_separators_do_not_get_a_name_past() {
        for name in ["operator-3", "admin2", "user_10", "Op3rator", "0perator", "оperator", "ｏｐｅｒａｔｏｒ", "O.P.E.R.A.T.O.R", "oper\u{200B}ator", "sys_tem", "@dmin", "us3r", "hum@n", "agent-mux", "ΑgentMux"] {
            assert!(check(name).is_some(), "{name:?} slipped through");
        }
    }

    #[test]
    fn the_name_a_computer_signs_with_is_no_agents() {
        for name in ["swarm-desk-0a1b2c3d", "Swarm Desk 0A1B2C3D"] {
            assert_eq!(check(name), Some("swarm"), "{name}");
        }
    }

    #[test]
    fn a_nickname_is_accepted() {
        for name in ["Wren", "Winny", "Pulp", "Clamk", "Loap-3", "Naki #2", "AgentY", "AgentX", "Opaz", "QTest", "Hostess", "Userland", "Administrate", "wren2", ""] {
            assert_eq!(check(name), None, "{name:?} refused");
        }
    }

    #[test]
    fn the_refusal_says_the_name_is_reserved_and_to_pick_a_nickname() {
        let e = check_all(&["fine", "Operator"]).unwrap_err();
        assert!(e.contains("reserved") && e.contains("nickname") && e.contains("\"Operator\""), "{e}");
        assert!(check_all(&["Wren", "wren"]).is_ok());
    }

    #[test]
    fn a_stored_agent_keeps_the_reserved_names_it_has_and_a_new_one_is_refused() {
        assert_eq!(kept_names("admin", "Admin"), vec!["admin".to_string(), "Admin".to_string()]);
        assert_eq!(kept_names("wren", "Wren"), Vec::<String>::new());
        let kept = kept_names("admin", "Admin");
        assert!(check_registration("admin", None, &kept).is_ok());
        assert!(check_registration("ADMIN", Some("admin"), &kept).is_ok());
        assert!(check_registration("admin", None, &[]).is_err());
        assert!(check_registration("wren", Some("operator"), &kept).is_err());
        assert!(check_registration("wren", Some("wren-2"), &[]).is_ok());
    }

    #[test]
    fn the_agents_that_already_have_a_reserved_name_are_listed() {
        assert_eq!(reserved_in(["wren", "Admin", "agentmux", "pulp"]), vec!["Admin", "agentmux"]);
    }
}
