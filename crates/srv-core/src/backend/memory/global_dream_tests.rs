// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

fn entry(id: &str, name: &str, over: serde_json::Value) -> Bundle {
    let mut v = json!({ "id": id, "name": name, "is_global": true });
    v.as_object_mut().unwrap().extend(over.as_object().unwrap().clone());
    serde_json::from_value(v).unwrap()
}

#[test]
fn a_pass_sees_a_plain_global_entry_and_nothing_the_machine_owns_or_that_is_about_security() {
    assert!(eligible(&entry("a1", "Naming new agents: a nickname", json!({}))));
    assert!(!eligible(&entry("a1", "Not global", json!({ "is_global": false }))), "a private bundle is not Global Memory");
    assert!(!eligible(&entry("operator-config-app-api", "AgentMux Operator Config: MuxAPI", json!({ "is_system": true }))), "the AgentMux-owned tier");
    assert!(!eligible(&entry("seed-workspace-rules", "Git, PRs and review", json!({}))), "a seeded default is re-seeded at start");
}

#[test]
fn security_rules_and_what_is_written_for_outside_readers_are_protected_whatever_their_case() {
    for name in [
        "Jekt (agent-to-agent message) security rules, v2",
        "Brief for outside assistants (Connect an assistant): how an assistant works with this AgentMux",
        "BRIEF FOR OUTSIDE ASSISTANT",
        "Credentials, GitHub and AWS: escalate with a reason",
        "The test account's sign-in is in the Vault",
        "Public vs private repositories: never publish internal material",
        "Security notes",
    ] {
        assert!(protected(name), "{name}");
        assert!(!eligible(&entry("x", name, json!({}))), "{name}");
    }
    for name in ["Agent seats and how work flows", "Link everything you mention to the operator", "Product names"] {
        assert!(!protected(name), "{name}");
    }
}

#[test]
fn an_entry_is_a_file_named_after_its_id_and_only_a_plain_id_is_offered() {
    assert_eq!(file_name("19da501f-503b-455e-b6a9-544c1d69cc23").as_deref(), Some("19da501f-503b-455e-b6a9-544c1d69cc23.md"));
    assert_eq!(file_name("seed_rules-1").as_deref(), Some("seed_rules-1.md"));
    for bad in ["", "../x", "a/b", "a b", "a.b", "é"] {
        assert_eq!(file_name(bad), None, "{bad:?}");
    }
    assert_eq!(file_name(&"a".repeat(81)), None);
    assert_eq!(entry_id("abc-1.md"), Some("abc-1"));
    assert_eq!(entry_id("abc-1"), None);
    assert_eq!(entry_id("../x.md"), None);
    assert_eq!(entry_id(".md"), None);
}

#[test]
fn a_file_is_the_title_and_the_instructions_and_a_changed_title_is_refused() {
    let text = render("Naming agents", "Use a nickname.\n\nNever a product name.");
    assert_eq!(text, "# Naming agents\n\nUse a nickname.\n\nNever a product name.");
    assert_eq!(instructions_of(&text, "Naming agents").unwrap(), "Use a nickname.\n\nNever a product name.");
    assert_eq!(render("Empty", ""), "# Empty");
    assert_eq!(instructions_of("# Empty", "Empty").unwrap(), "");
    assert!(instructions_of("# Renamed\n\nUse a nickname.", "Naming agents").is_err(), "a pass never renames an entry");
    assert!(instructions_of("Use a nickname.", "Naming agents").is_err(), "no title");
    assert!(instructions_of("# Naming agentsX\n\nUse a nickname.", "Naming agents").is_err(), "a title that only starts like it");
}

#[test]
fn quoted_spans_are_the_words_inside_quotation_marks_straight_or_curly_within_a_paragraph() {
    assert_eq!(quoted_spans(r#"He said "lets go" and “do it now”."#), vec!["lets go", "do it now"]);
    assert_eq!(quoted_spans("no quotes here"), Vec::<String>::new());
    assert_eq!(quoted_spans(r#"empty "" is not a span"#), Vec::<String>::new());
    assert_eq!(quoted_spans("a stray \" mark\n\nand \"a real one\" later"), vec!["a real one"], "a span does not cross a blank line");
    assert_eq!(quoted_spans("two\nlines \"in one\nquote\" here"), vec!["in one\nquote"], "but may cross a line break");
}

#[test]
fn a_rewrite_that_keeps_every_quoted_span_is_allowed() {
    let old = "The operator said \"no builds on the shared box, use the build server\" on 12-08.\n\nSecond rule \"ask first\".";
    let new = "Rule one: \"no builds on the shared box, use the build server\" (the operator, 12-08).\n\nSecond rule: \"ask first\".";
    assert!(check_quotes(old, Some(new)).is_ok());
    assert!(check_quotes("no quotes at all", Some("anything else")).is_ok());
}

#[test]
fn a_rewrite_that_changes_drops_or_paraphrases_a_quoted_span_is_refused() {
    let old = "The operator said \"no builds on the shared box, use the build server\".";
    let changed = check_quotes(old, Some("The operator said \"no builds on the shared box, use the old box\".")).unwrap_err();
    assert!(changed.contains("1 quoted span") && changed.contains("no builds on the shared box, use the build server"), "{changed}");
    assert!(check_quotes(old, Some("The operator said not to build on the shared box.")).is_err(), "paraphrased");
    assert!(check_quotes(old, Some("The operator said no builds on the shared box, use the build server.")).is_err(), "kept but no longer quoted");
    assert!(check_quotes(old, Some("The operator said \"no builds on the shared box\".")).is_err(), "shortened");
    assert!(check_quotes(old, Some("The operator said “no builds on the shared box, use the build server”.")).is_ok(), "the same words in curly marks are the same words");
}

#[test]
fn each_quoted_span_must_be_kept_as_often_as_it_was_there() {
    let old = "\"ask first\" and again \"ask first\".";
    assert!(check_quotes(old, Some("\"ask first\".")).is_err(), "one kept of two");
    assert!(check_quotes(old, Some("\"ask first\" then \"ask first\", plus \"new\".")).is_ok(), "more is fine");
}

#[test]
fn removing_an_entry_that_has_quotes_is_refused_and_removing_one_without_is_not() {
    assert!(check_quotes("The operator said \"lets go\".", None).is_err());
    assert!(check_quotes("Plain rules, no quotes.", None).is_ok());
}

#[test]
fn a_long_lost_span_is_cut_in_what_is_shown() {
    let long = "w".repeat(100);
    let e = check_quotes(&format!("\"{long}\""), Some("gone")).unwrap_err();
    assert!(e.contains(&"w".repeat(60)) && !e.contains(&"w".repeat(61)) && e.contains('…'), "{e}");
}

#[test]
fn a_pass_leaves_an_entry_with_instructions_kept_per_provider_alone() {
    assert!(eligible(&entry("a1", "Plain", json!({ "instructions_by_provider": "{}" }))));
    assert!(!eligible(&entry("a1", "Per provider", json!({ "instructions_by_provider": "{\"codex\":\"x\"}" }))));
}

#[test]
fn an_entry_a_pass_removed_is_still_touchable_so_its_undo_can_put_it_back() {
    let removed = entry("a1", "Plain", json!({ "is_global": false }));
    assert!(!eligible(&removed) && touchable(&removed));
    assert!(!touchable(&entry("operator-config-x", "Owned", json!({ "is_system": true }))));
    assert!(!touchable(&entry("a1", "Jekt rules", json!({}))));
}

#[test]
fn the_title_of_a_file_text_is_its_first_line_without_the_mark() {
    assert_eq!(title_of("# Naming agents

Use a nickname."), Some("Naming agents"));
    assert_eq!(title_of("# Only a title"), Some("Only a title"));
    assert_eq!(title_of("No mark

text"), None);
    assert_eq!(title_of(""), None);
}

#[test]
fn a_global_pass_rewrites_and_removes_and_never_adds_or_merges() {
    let base = render("Naming", "Use a nickname.");
    assert!(check_op("rewrite", Some(&base), &render("Naming", "Use a short nickname.")).is_ok());
    assert!(check_op("remove", Some(&base), "").is_ok());
    assert!(check_op("add", None, &render("New", "x")).unwrap_err().contains("does not add"));
    assert!(check_op("rewrite", None, &render("New", "x")).is_err(), "an entry that is not there");
    assert!(check_op("merge", Some(&base), &base).unwrap_err().contains("not merge"));
}

#[test]
fn a_global_rewrite_that_renames_the_entry_or_changes_a_quote_is_refused() {
    let base = render("Rules", "The operator said \"no builds on the shared box\".");
    assert!(check_op("rewrite", Some(&base), &render("Other title", "The operator said \"no builds on the shared box\".")).unwrap_err().contains("title"));
    assert!(check_op("rewrite", Some(&base), &render("Rules", "The operator said \"no builds\".")).unwrap_err().contains("quoted span"));
    assert!(check_op("rewrite", Some(&base), &render("Rules", "Tidied. The operator said \"no builds on the shared box\" once.")).is_ok());
    assert!(check_op("remove", Some(&base), "").unwrap_err().contains("quoted span"), "removing drops the quote");
}

#[test]
fn a_proposal_is_an_entry_whose_words_are_kept_exactly_and_it_round_trips_through_its_file() {
    let text = proposal_text("  Ask before a lab  ", "The operator said \"ok\" first.\nThen run it.  ", &["Names"]).unwrap();
    assert_eq!(text, "# Ask before a lab\n\nThe operator said \"ok\" first.\nThen run it.");
    assert_eq!(title_of(&text), Some("Ask before a lab"));
    assert_eq!(instructions_of(&text, "Ask before a lab").unwrap(), "The operator said \"ok\" first.\nThen run it.");
    assert_eq!(quoted_spans(&text), vec!["ok".to_string()]);
}

#[test]
fn a_proposal_needs_a_one_line_title_and_short_instructions() {
    assert!(proposal_text("", "x", &[]).is_err());
    assert!(proposal_text("two\nlines", "x", &[]).is_err());
    assert!(proposal_text(&"t".repeat(MAX_TITLE_CHARS + 1), "x", &[]).is_err());
    assert!(proposal_text(&"t".repeat(MAX_TITLE_CHARS), "x", &[]).is_ok());
    assert!(proposal_text("Title", "   ", &[]).is_err());
    assert!(proposal_text("Title", &"i".repeat(MAX_PROPOSAL_CHARS + 1), &[]).is_err());
    assert!(proposal_text("Title", &"i".repeat(MAX_PROPOSAL_CHARS), &[]).is_ok());
}

#[test]
fn a_proposal_is_refused_when_it_is_about_security_repeats_an_entry_or_holds_a_secret() {
    assert!(proposal_text("Jekt security rules", "Verify the sender.", &[]).is_err());
    assert!(proposal_text("The test account's sign-in is in the Vault", "Use it.", &[]).is_err());
    assert!(proposal_text("names", "Use a nickname.", &["Names"]).unwrap_err().contains("already"));
    assert!(proposal_text("Deploys", "Use the key ghp_abcdefghij12 to deploy.", &[]).unwrap_err().contains("secret"));
    assert!(proposal_text("Deploys", "Ask the person before a deploy.", &["Names"]).is_ok());
}
