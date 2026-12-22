// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const URL: &str = "http://ollama.example.org:11434/v1";

fn written(existing: Option<&str>, url: Option<&str>, model: Option<&str>) -> String {
    match edit(existing, url, model, false) {
        Edit::Write(text) => text,
        Edit::Keep => panic!("expected a write"),
    }
}

#[test]
fn an_agent_with_an_endpoint_and_no_file_gets_a_custom_provider_block_between_its_markers() {
    let text = written(None, Some(URL), Some("qwen3:32b"));
    assert!(text.starts_with(BEGIN) && text.trim_end().ends_with(END), "{text}");
    assert!(text.contains("model:\n  provider: custom\n  base_url: \"http://ollama.example.org:11434/v1\"\n  default: \"qwen3:32b\"\n"), "{text}");
}

#[test]
fn the_model_is_left_out_when_the_agent_names_none() {
    let text = written(None, Some(URL), None);
    assert!(!text.contains("default:"), "{text}");
    assert!(!written(None, Some(URL), Some("  ")).contains("default:"), "blank is none");
}

#[test]
fn a_file_the_person_wrote_is_kept_byte_for_byte_and_the_block_is_appended() {
    let theirs = "# my settings\nterminal:\n  backend: local\n";
    let text = written(Some(theirs), Some(URL), None);
    assert!(text.starts_with(theirs), "their text is untouched, in front");
    assert!(text[theirs.len()..].starts_with(BEGIN));
    let no_newline = written(Some("display:\n  skin: dark"), Some(URL), None);
    assert!(no_newline.starts_with("display:\n  skin: dark\n# agentmux:model begin"), "a last line without a newline gets one");
}

#[test]
fn a_crlf_file_gets_a_crlf_block() {
    let text = written(Some("terminal:\r\n  backend: local\r\n"), Some(URL), None);
    assert!(text.starts_with("terminal:\r\n  backend: local\r\n# agentmux:model begin"));
    assert!(!text.replace("\r\n", "").contains('\n'), "no bare newline was added");
}

#[test]
fn a_model_key_of_the_persons_own_is_never_overridden() {
    for theirs in ["model:\n  provider: openrouter\n", "model: gpt\n", "\"model\":\n  default: x\n", "'model' :\n  default: x\n", "a: 1\nmodel:\n  default: x\n"] {
        assert_eq!(edit(Some(theirs), Some(URL), Some("m"), false), Edit::Keep, "{theirs:?}");
    }
    assert!(matches!(edit(Some("models:\n  x: 1\n  model: indented is not top level\n"), Some(URL), None, false), Edit::Write(_)), "another key, or an indented one, is not theirs to protect");
}

#[test]
fn a_file_that_is_not_one_plain_mapping_is_left_alone() {
    for theirs in ["{terminal: {backend: local}}\n", "[a, b]\n", "a: 1\n---\nb: 2\n", "a: 1\n...\n"] {
        assert_eq!(edit(Some(theirs), Some(URL), None, false), Edit::Keep, "{theirs:?}");
    }
    assert!(matches!(edit(Some("---\na: 1\n"), Some(URL), None, false), Edit::Write(_)), "a leading document start is one document");
    assert!(matches!(edit(Some("# only a comment\n"), Some(URL), None, false), Edit::Write(_)));
}

#[test]
fn our_own_block_follows_the_agent_and_the_rest_of_the_file_is_untouched() {
    let first = written(Some("terminal:\n  backend: local\n"), Some(URL), Some("a"));
    let after = written(Some(&format!("{first}display:\n  skin: dark\n")), Some("https://llm.example.org/v1"), Some("b"));
    assert!(after.starts_with("terminal:\n  backend: local\n# agentmux:model begin"));
    assert!(after.contains("base_url: \"https://llm.example.org/v1\"") && after.contains("default: \"b\"") && !after.contains("11434") && !after.contains("\"a\""));
    assert!(after.ends_with("# agentmux:model end\ndisplay:\n  skin: dark\n"), "what the person added after it stays: {after}");
    assert_eq!(after.matches("model:\n  provider").count(), 1, "one block");
    assert_eq!(edit(Some(&after), Some("https://llm.example.org/v1"), Some("b"), false), Edit::Keep, "the same answer writes nothing");
}

#[test]
fn an_agent_that_no_longer_names_an_endpoint_loses_only_its_block() {
    let with = written(Some("terminal:\n  backend: local\n"), Some(URL), None);
    assert_eq!(edit(Some(&with), None, None, false), Edit::Write("terminal:\n  backend: local\n".to_string()));
    assert_eq!(edit(Some("terminal:\n  backend: local\n"), None, None, false), Edit::Keep, "no block, no endpoint: nothing to do");
    assert_eq!(edit(None, None, None, false), Edit::Keep);
    let alone = written(None, Some(URL), None);
    assert_eq!(edit(Some(&alone), None, None, false), Edit::Write(String::new()), "a file that held only our block is emptied");
}

#[test]
fn a_block_with_no_end_marker_is_not_touched() {
    let torn = format!("{BEGIN}\nmodel:\n  provider: custom\n");
    assert_eq!(edit(Some(&torn), Some(URL), None, false), Edit::Keep);
    assert_eq!(edit(Some(&torn), None, None, false), Edit::Keep);
}

#[test]
fn only_a_plain_http_address_is_written_and_values_are_quoted() {
    for bad in ["", "ftp://x/v1", "localhost:11434/v1", "http://a b/v1", "http://x/v1\nmodel: evil", "javascript:alert(1)"] {
        assert_eq!(edit(None, Some(bad), None, false), Edit::Keep, "{bad:?}");
    }
    let text = written(None, Some("https://x.example/v1?a=\"b\"\\c"), Some("m\"1"));
    assert!(text.contains("base_url: \"https://x.example/v1?a=\\\"b\\\"\\\\c\"") && text.contains("default: \"m\\\"1\""), "{text}");
    assert_eq!(edit(None, Some(URL), Some("bad\nmodel: x"), false), Edit::Keep, "a model with a line break is refused whole");
}

#[test]
fn the_block_names_the_environment_key_as_the_endpoints_key_when_the_launch_has_one() {
    // Hermes sends `no-key-required` to a custom endpoint unless the config names the key: a route agent's gateway token is
    // OPENAI_API_KEY, so the block hands it over by reference, and the token itself is never written.
    let with = match edit(None, Some(URL), Some("m"), true) {
        Edit::Write(text) => text,
        Edit::Keep => panic!("expected a write"),
    };
    assert!(with.contains("  default: \"m\"\n  api_key: \"${OPENAI_API_KEY}\"\n# agentmux:model end"), "{with}");
    let without = written(None, Some(URL), Some("m"));
    assert!(!without.contains("api_key"), "no key in the launch: no reference Hermes could not expand: {without}");
    // A block an earlier build wrote has no key line: the next start adds it, and the same launch again writes nothing.
    assert_eq!(edit(Some(&with), Some(URL), Some("m"), true), Edit::Keep);
    assert!(matches!(edit(Some(&without), Some(URL), Some("m"), true), Edit::Write(t) if t == with));
    assert!(matches!(edit(Some(&with), Some(URL), Some("m"), false), Edit::Write(t) if t == without), "a launch with no key takes the line out again");
}

#[test]
fn a_person_with_a_model_key_of_their_own_keeps_it_and_gets_no_key_line() {
    let theirs = "model:\n  default: x\n  api_key: secret\n";
    assert_eq!(edit(Some(theirs), Some(URL), Some("m"), true), Edit::Keep);
}
