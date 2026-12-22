// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn file(name: &str, text: &str) -> MemoryFile {
    MemoryFile { name: name.into(), hash: format!("h-{name}"), text: text.into() }
}

#[test]
fn an_index_is_the_main_one_or_a_conflict_copy_of_it() {
    assert!(is_index("MEMORY.md"));
    assert!(is_index("MEMORY__conflict_92da5321.md"));
    assert!(!is_index("tests.md"));
    assert!(!is_index("tests__conflict_ab12.md"));
    assert!(is_conflict_copy("tests__conflict_ab12.md"));
    assert!(!is_conflict_copy("MEMORY.md"));
}

#[test]
fn a_line_names_each_plain_memory_file_it_links() {
    assert_eq!(links("- [Gates](gates.md) — the checks, see [tests](tests.md#one)"), ["gates.md", "tests.md"]);
    for none in ["- [Site](https://example.test/a.md)", "- [Up](../x.md)", "- [Dir](sub/x.md)", "- [Text](notes.txt)", "no link here", "- [Open](gates.md"] {
        assert!(links(none).is_empty(), "{none}");
    }
}

#[test]
fn the_notes_a_text_names_are_listed_once_in_order() {
    let text = "# Index\n- [B](b.md) — b\n- [A](a.md) — a\n- [B again](b.md) — b\n";
    assert_eq!(named(text), ["b.md", "a.md"]);
}

#[test]
fn merging_indexes_keeps_the_survivor_and_adds_only_what_it_lacks() {
    let survivor = "# Memory\n- [Gates](gates.md) — checks\n- [Tests](tests.md) — one at a time\n";
    let older = "# Memory\n- [Tests](tests.md) — older words\n- [Vault](vault.md) — sign in from the vault\n- [Names](names.md) — nicknames\n";
    let merged = merge_indexes(survivor, &[older]);
    assert_eq!(
        merged,
        "# Memory\n- [Gates](gates.md) — checks\n- [Tests](tests.md) — one at a time\n- [Vault](vault.md) — sign in from the vault\n- [Names](names.md) — nicknames\n"
    );
    assert_eq!(named(&merged), ["gates.md", "tests.md", "vault.md", "names.md"]);
}

#[test]
fn a_line_with_no_link_is_kept_once_so_nothing_an_index_said_is_lost() {
    let merged = merge_indexes("- [A](a.md)\n", &["Note: read the vault entry first.\n- [B](b.md)\n", "Note: read the vault entry first.\n"]);
    assert_eq!(merged, "- [A](a.md)\nNote: read the vault entry first.\n- [B](b.md)\n");
}

#[test]
fn merging_two_indexes_loses_none_of_the_entries_of_either() {
    // The first real test: an older index of 55 notes whose entries the current index did not have.
    let current: String = (0..71).map(|i| format!("- [Note {i}](note-{i}.md) — current\n")).collect();
    let older: String = (50..105).map(|i| format!("- [Note {i}](note-{i}.md) — older\n")).collect();
    let merged = merge_indexes(&current, &[&older]);
    let names = named(&merged);
    assert_eq!(names.len(), 105);
    for i in 0..105 {
        assert!(names.contains(&format!("note-{i}.md")), "note-{i}.md");
    }
    // A duplicate keeps the survivor's own line.
    assert!(merged.contains("- [Note 60](note-60.md) — current"));
    assert!(!merged.contains("— older\n- [Note 60]"));
}

#[test]
fn merging_into_an_empty_survivor_starts_at_the_first_line() {
    assert_eq!(merge_indexes("", &["- [A](a.md)\n"]), "- [A](a.md)\n");
}

#[test]
fn an_index_line_is_built_from_the_notes_own_frontmatter() {
    let f = file("vault.md", "---\nname: Vault sign-in\ndescription: \"Sign in from the Vault, never ask for a password\"\nmetadata:\n  type: feedback\n---\n\nBody text.\n");
    assert_eq!(index_line(&f), "- [Vault sign-in](vault.md) — Sign in from the Vault, never ask for a password");
}

#[test]
fn a_note_without_frontmatter_gets_its_file_name_and_first_body_line() {
    let f = file("names.md", "# Names\n\nUse a nickname, never a product name.\nMore.\n");
    assert_eq!(index_line(&f), "- [names](names.md) — Use a nickname, never a product name.");
    assert_eq!(index_line(&file("empty.md", "")), "- [empty](empty.md)");
}

#[test]
fn a_built_line_is_one_bounded_line() {
    let long = "x".repeat(400);
    let line = index_line(&file("long.md", &format!("---\nname: Long\ndescription: {long}\n---\n")));
    assert!(!line.contains('\n'));
    assert_eq!(line.chars().count(), "- [Long](long.md) — ".chars().count() + 150);
}

#[test]
fn the_missing_lines_are_for_the_notes_no_index_names() {
    let files = vec![
        file("MEMORY.md", "- [Gates](gates.md)\n"),
        file("gates.md", "Run the gates.\n"),
        file("landing.md", "---\nname: Landing\ndescription: ships on ship\n---\n"),
        file("MEMORY__conflict_1.md", "- [Old](old.md)\n"),
    ];
    let indexed: HashSet<String> = ["gates.md".to_string()].into_iter().collect();
    assert_eq!(missing_lines(&files, &indexed), ["- [Landing](landing.md) — ships on ship"]);
    assert_eq!(with_lines("- [Gates](gates.md)\n", &missing_lines(&files, &indexed)), "- [Gates](gates.md)\n- [Landing](landing.md) — ships on ship\n");
}
