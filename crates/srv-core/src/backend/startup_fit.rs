// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Fits an agent's startup instructions into what its harness reads from one file.
//!
//! Antigravity's CLI (`agy`) reads `AGENTS.md` as an always-on rule, but caps each rule file at 24,000 bytes and cuts the
//! rest off at a line boundary (its own rules documentation, and a measured run). An agent's file is Soul, AgentMD, Global
//! Memory and the skills index, often 90 KB or more, so the cut dropped every `[Workspace]` entry and the Jekt security
//! rules at the end. For a harness with such a cap the file is composed to fit: the opening, the Jekt security rules and
//! the skills index first, then entries in their order while they fit; what does not fit goes to a second file the first
//! one lists by title and tells the agent to read before it acts. Nothing is dropped, and what the agent must have is
//! never the part cut off.

/// The second file an over-long startup file spills into, beside the startup file in the agent's folder.
pub const STARTUP_OVERFLOW_FILENAME: &str = ".agentmux/startup-more.md";

/// The rule between two entries of the startup file (`GLOBAL_SECTION_SEPARATOR`).
const SEPARATOR: &str = "\n\n---\n\n";

/// The heading that opens the skills index.
const SKILLS_ANCHOR: &str = "\n# Available Skills\n";

/// Sections (by a phrase in their first line) that stay in the startup file whatever their place in it.
const PINNED_HEADINGS: &[&str] = &["Jekt (agent-to-agent message) security rules", "Available Skills"];

/// agy's cap on one rule file, in bytes (its documentation: "Per-File Limit (24 KB / 24,000 bytes)").
const AGY_RULE_FILE_CAP_BYTES: usize = 24_000;

/// Room left under a cap for the marker line the writer puts first in the file, and for a rounding of the cut.
const MARGIN_BYTES: usize = 500;

/// The most bytes of one title in the list of what moved.
const TITLE_MAX_BYTES: usize = 100;

/// The most titles the startup file lists of what moved; the rest are counted. The list is part of the file the cap bounds, so
/// it cannot grow with the number of entries.
const POINTER_TITLES_MAX: usize = 30;

/// The least of the opening that stays when the pinned sections would take all the room.
const MIN_OPENING_BYTES: usize = 2_000;

/// What the harness of `provider_id` reads from its startup file, in bytes, when it reads only so much.
pub fn startup_file_cap(provider_id: &str) -> Option<usize> {
    // An agent stored under an alias (`agy-cli`, `antigravity-cli`) runs the same harness.
    match crate::backend::providers::resolve_provider_alias(provider_id.trim()) {
        "agy" => Some(AGY_RULE_FILE_CAP_BYTES - MARGIN_BYTES),
        _ => None,
    }
}

/// Whether `path` (relative to the agent's folder, with `/`) is the file a startup file spills into.
pub fn is_startup_overflow_filename(path: &str) -> bool {
    path == STARTUP_OVERFLOW_FILENAME
}

/// The files of a launch for the startup instructions `text`: the startup file `filename`, composed to fit what the harness
/// of `provider_id` reads from it, and the second file when some of it did not fit.
pub fn startup_files(filename: &str, provider_id: &str, text: String) -> Vec<crate::backend::agent_config::AgentConfigFile> {
    use crate::backend::agent_config::AgentConfigFile;
    let (text, overflow) = match startup_file_cap(provider_id) {
        Some(cap) => fit(&text, cap),
        None => (text, None),
    };
    let mut files = vec![AgentConfigFile { filename: filename.to_string(), content: text }];
    files.extend(overflow.map(|content| AgentConfigFile { filename: STARTUP_OVERFLOW_FILENAME.to_string(), content }));
    files
}

/// `text` as the startup file (at most `cap` bytes) and, when it did not fit, the file for the rest.
pub fn fit(text: &str, cap: usize) -> (String, Option<String>) {
    if text.len() <= cap {
        return (text.to_string(), None);
    }
    let mut sections = split_sections(text);
    // The opening has to start the file. When it alone is more than the file can hold, its first lines stay and the rest of it
    // is the first thing in the second file.
    let room = cap.saturating_sub(pointer_reserve(sections.len()));
    // The pinned sections are set aside before the opening is cut: a long opening must not push out what must stay.
    let pinned_bytes: usize = sections[1..].iter().filter(|s| is_pinned(s)).map(|s| SEPARATOR.len() + s.len()).sum();
    let opening_room = room.saturating_sub(pinned_bytes).max(MIN_OPENING_BYTES.min(room));
    let mut spilled_head: Option<String> = None;
    if sections[0].len() > opening_room {
        let cut = line_boundary_before(&sections[0], opening_room);
        spilled_head = Some(sections[0][cut..].trim_start_matches('\n').to_string());
        sections[0].truncate(cut);
    }
    let mut kept = vec![false; sections.len()];
    kept[0] = true;
    let mut used = sections[0].len();
    let order = priority_order(&sections);
    for i in order {
        if kept[i] {
            continue;
        }
        let need = SEPARATOR.len() + sections[i].len();
        if used + need <= room {
            kept[i] = true;
            used += need;
        }
    }
    let mut inline: Vec<&str> = Vec::new();
    let mut moved: Vec<&str> = Vec::new();
    for (i, section) in sections.iter().enumerate() {
        if kept[i] {
            inline.push(section);
        } else {
            moved.push(section);
        }
    }
    let mut titles: Vec<String> = Vec::new();
    if let Some(head) = &spilled_head {
        titles.push(format!("(the rest of the opening) {}", title_of(head)));
    }
    titles.extend(moved.iter().map(|s| title_of(s)));
    if titles.is_empty() {
        return (inline.join(SEPARATOR), None);
    }
    let mut first = inline.join(SEPARATOR);
    first.push_str(SEPARATOR);
    first.push_str(&pointer_block(&titles));
    let mut rest: Vec<&str> = Vec::new();
    if let Some(head) = &spilled_head {
        rest.push(head);
    }
    rest.extend(moved);
    let second = format!(
        "# More of your startup instructions\n\nThe file that starts your instructions is longer than your harness reads from one file. This is the rest. It is as binding as that file.\n\n{}",
        rest.join(SEPARATOR)
    );
    (first, Some(second))
}

/// The entries of `text` in order. A rule between two entries splits only where an entry's heading follows, so a rule inside
/// an entry stays in it; the skills index is an entry of its own.
fn split_sections(text: &str) -> Vec<String> {
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    for (i, _) in text.match_indices(SEPARATOR) {
        if text[i + SEPARATOR.len()..].starts_with("# ") {
            cuts.push((i, i + SEPARATOR.len()));
        }
    }
    if let Some(i) = text.find(SKILLS_ANCHOR) {
        // The index follows its entry's last line directly, with no rule: a cut before its heading, unless a rule is there.
        if !cuts.iter().any(|&(_, resume)| resume == i + 1) {
            cuts.push((i, i + 1));
        }
    }
    cuts.sort_unstable();
    let mut sections = Vec::new();
    let mut from = 0;
    for (end, resume) in cuts {
        if end < from {
            continue;
        }
        sections.push(text[from..end].to_string());
        from = resume;
    }
    sections.push(text[from..].to_string());
    sections
}

/// The sections to try to keep, first to last: the pinned ones, then the rest in their order.
fn priority_order(sections: &[String]) -> Vec<usize> {
    let mut order: Vec<usize> = (1..sections.len()).filter(|&i| is_pinned(&sections[i])).collect();
    order.extend((1..sections.len()).filter(|&i| !is_pinned(&sections[i])));
    order
}

/// Whether `section` is one that stays in the startup file whatever its place in it.
fn is_pinned(section: &str) -> bool {
    PINNED_HEADINGS.iter().any(|p| first_line(section).contains(*p))
}

/// An upper bound for the pointer block that lists what moved, for `count` sections: the titles it lists are at most
/// `POINTER_TITLES_MAX`, and a line says how many more there are.
fn pointer_reserve(count: usize) -> usize {
    SEPARATOR.len() + 520 + 120 + count.min(POINTER_TITLES_MAX) * (TITLE_MAX_BYTES + 6)
}

fn pointer_block(titles: &[String]) -> String {
    let mut out = format!(
        "# More startup instructions: read them first\n\nYour instructions are longer than this file can hold. The rest of them are in `{STARTUP_OVERFLOW_FILENAME}` in your working folder. Read that file in full before your first action, and again after a restart: it holds standing rules you must follow. It holds these entries:\n\n"
    );
    for title in titles.iter().take(POINTER_TITLES_MAX) {
        out.push_str("- ");
        out.push_str(title);
        out.push('\n');
    }
    if titles.len() > POINTER_TITLES_MAX {
        out.push_str(&format!("- ... and {} more entries, in order, in that file\n", titles.len() - POINTER_TITLES_MAX));
    }
    out
}

fn first_line(section: &str) -> &str {
    section.trim_start().lines().next().unwrap_or("")
}

/// A section's first line without its heading marks, at most `TITLE_MAX_BYTES` long.
fn title_of(section: &str) -> String {
    let line = first_line(section).trim_start_matches('#').trim();
    if line.len() <= TITLE_MAX_BYTES {
        return line.to_string();
    }
    let mut end = TITLE_MAX_BYTES;
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &line[..end])
}

/// The index just after the last line break in the first `limit` bytes of `text` (or `limit` when it holds none).
fn line_boundary_before(text: &str, limit: usize) -> usize {
    let mut end = limit.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    match text[..end].rfind('\n') {
        Some(i) => i + 1,
        None => end,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(title: &str, bytes: usize) -> String {
        let mut body = format!("# {title}\n\n");
        while body.len() < bytes {
            body.push_str("a line of an entry that is written for the test\n");
        }
        body
    }

    fn file_of(entries: &[(&str, usize)], skills: bool) -> String {
        let mut parts: Vec<String> = entries.iter().map(|(t, n)| entry(t, *n)).collect();
        let mut text = format!("# Memory\nopening words\n\n---\n\n{}", parts.remove(0));
        for p in parts {
            text.push_str(SEPARATOR);
            text.push_str(&p);
        }
        if skills {
            text.push_str("\n# Available Skills\n\n- **one** (trigger: /one): does one thing\n");
        }
        text
    }

    #[test]
    fn a_file_that_fits_is_left_whole() {
        let text = file_of(&[("First", 500), ("Second", 500)], true);
        assert_eq!(fit(&text, 23_500), (text.clone(), None));
    }

    #[test]
    fn a_long_file_keeps_the_opening_the_security_rules_and_the_skills_first() {
        let text = file_of(
            &[
                ("[AgentMux System] One", 7000),
                ("[AgentMux System] Two", 7000),
                ("[Workspace] Three", 7000),
                ("[Workspace] Four", 7000),
                ("[Workspace] Jekt (agent-to-agent message) security rules, v2", 4000),
            ],
            true,
        );
        assert!(text.len() > 28_000);
        let (first, rest) = fit(&text, 23_500);
        assert!(first.len() <= 23_500, "the file is {} bytes", first.len());
        assert!(first.starts_with("# Memory\nopening words"));
        assert!(first.contains("# [Workspace] Jekt (agent-to-agent message) security rules, v2"));
        assert!(first.contains("# Available Skills"));
        assert!(first.contains("- **one** (trigger: /one)"));
        let rest = rest.expect("a second file");
        // What does not fit is in the second file, whole, and the first file lists it by title.
        for title in ["[Workspace] Three", "[Workspace] Four"] {
            assert!(!first.contains(&format!("# {title}\n")), "{title} moved");
            assert!(rest.contains(&format!("# {title}\n")), "{title} is in the second file");
            assert!(first.contains(&format!("- {title}\n")), "{title} is listed");
        }
        assert!(first.contains(STARTUP_OVERFLOW_FILENAME));
        assert!(!rest.contains("security rules"));
    }

    #[test]
    fn every_byte_of_an_entry_lands_in_one_of_the_two_files() {
        let text = file_of(&[("A", 9000), ("B", 9000), ("C", 9000), ("D", 9000)], false);
        let (first, rest) = fit(&text, 23_500);
        let rest = rest.expect("a second file");
        for line in text.lines().filter(|l| l.starts_with("a line of an entry")) {
            assert!(first.contains(line) || rest.contains(line));
        }
        let entry_lines = |s: &str| s.matches("a line of an entry that is written for the test").count();
        assert_eq!(entry_lines(&first) + entry_lines(&rest), entry_lines(&text));
    }

    #[test]
    fn a_rule_inside_an_entry_does_not_split_it() {
        let inner = format!("# Entry\n\nbefore{SEPARATOR}a rule, then words, not a heading\n");
        let text = format!("# Memory\nopening{SEPARATOR}{inner}{SEPARATOR}# Next\n\nend\n");
        let sections = split_sections(&text);
        assert_eq!(sections.len(), 3);
        assert!(sections[1].contains("a rule, then words"));
    }

    #[test]
    fn an_opening_longer_than_the_file_is_cut_at_a_line_and_its_rest_moves() {
        let text = format!("{}{SEPARATOR}{}", entry("Opening", 30_000), entry("Later", 3000));
        let (first, rest) = fit(&text, 23_500);
        assert!(first.len() <= 23_500);
        assert!(first.starts_with("# Opening"));
        let rest = rest.expect("a second file");
        assert!(rest.contains("# Later"));
        // The cut is on a line: the first file ends with a whole line, never half of one.
        let before_pointer = first.split(SEPARATOR).next().unwrap();
        assert!(before_pointer.ends_with("written for the test\n") || before_pointer.ends_with("written for the test"));
    }

    /// The launch's files: agy gets the startup file composed to fit and the second file, every other harness the whole file.
    #[test]
    fn a_launch_for_agy_writes_two_files_and_any_other_harness_one() {
        let memory = (0..8).map(|i| entry(&format!("[Workspace] Entry {i}"), 6000)).collect::<Vec<_>>().join(SEPARATOR);
        let mut content = std::collections::HashMap::new();
        content.insert("memory".to_string(), memory);
        let files_for = |provider: &str| crate::backend::agent_config::build_config_files(&content, &[], "Ani", "id-1", "ani", "/work", provider);

        let agy = files_for("agy");
        let startup = agy.iter().find(|f| f.filename == "AGENTS.md").expect("AGENTS.md");
        assert!(startup.content.len() <= 23_500, "{} bytes", startup.content.len());
        let more = agy.iter().find(|f| is_startup_overflow_filename(&f.filename)).expect("the second file");
        assert!(more.content.contains("# [Workspace] Entry 7") || startup.content.contains("# [Workspace] Entry 7"));

        let codex = files_for("codex");
        assert!(codex.iter().any(|f| f.filename == "AGENTS.md" && f.content.len() > 40_000));
        assert!(!codex.iter().any(|f| is_startup_overflow_filename(&f.filename)));
    }

    /// A long opening used to be cut to nearly the whole room before the pinned sections were considered, so they moved to the
    /// second file though they fit.
    #[test]
    fn a_long_opening_leaves_room_for_the_security_rules_and_the_skills() {
        let jekt = "[Workspace] Jekt (agent-to-agent message) security rules, v2";
        let text = format!(
            "{}{SEPARATOR}{}{SEPARATOR}{}\n# Available Skills\n\n- **one** (trigger: /one): does one thing\n",
            entry("Opening", 30_000),
            entry(jekt, 4_000),
            entry("[Workspace] Other", 6_000)
        );
        let (first, rest) = fit(&text, 23_500);
        assert!(first.len() <= 23_500, "{} bytes", first.len());
        assert!(first.contains(&format!("# {jekt}\n")), "the security rules stay in the first file");
        assert!(first.contains("- **one** (trigger: /one)"), "so does the skills index");
        assert!(rest.expect("a second file").contains("# [Workspace] Other"));
    }

    /// With very many entries the list of titles is bounded, so the first file never passes the cap.
    #[test]
    fn many_entries_keep_the_first_file_under_the_cap() {
        let long = "x".repeat(110);
        let entries: Vec<String> = (0..250).map(|i| entry(&format!("[Workspace] Entry {i} {long}"), 400)).collect();
        let text = format!("# Memory\nopening words{SEPARATOR}{}", entries.join(SEPARATOR));
        let (first, rest) = fit(&text, 23_500);
        assert!(first.len() <= 23_500, "{} bytes", first.len());
        assert!(first.contains(" more entries, in order, in that file"));
        let rest = rest.expect("a second file");
        for i in [0, 120, 249] {
            assert!(rest.contains(&format!("# [Workspace] Entry {i} ")) || first.contains(&format!("# [Workspace] Entry {i} ")), "entry {i}");
        }
    }

    #[test]
    fn an_agent_stored_under_an_alias_gets_the_same_cap() {
        for alias in ["agy-cli", "antigravity-cli", " agy "] {
            assert_eq!(startup_file_cap(alias), Some(23_500), "{alias}");
        }
    }

    #[test]
    fn only_agy_has_a_cap() {
        assert_eq!(startup_file_cap("agy"), Some(23_500));
        assert_eq!(startup_file_cap("codex"), None);
        assert_eq!(startup_file_cap("claude"), None);
        assert!(is_startup_overflow_filename(".agentmux/startup-more.md"));
        assert!(!is_startup_overflow_filename("AGENTS.md"));
    }

    #[test]
    fn a_long_title_is_cut_on_a_character() {
        let long = format!("# {}", "é".repeat(80));
        let title = title_of(&long);
        assert!(title.len() <= TITLE_MAX_BYTES + 3);
        assert!(title.ends_with('…'));
    }
}
