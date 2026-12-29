// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The tests of `withhold.rs`.

#[test]
fn each_line_of_a_value_of_several_lines_is_withheld_but_not_a_keys_frame() {
    let key = "-----BEGIN KEY-----\nfirst-line-of-the-key-1a\nsecond-line-of-the-key-2b\n-----END KEY-----";
    super::hold("lines-test", key, None);
    let middle = super::text("  2: second-line-of-the-key-2b").into_owned();
    let frame = super::text("-----BEGIN KEY-----").into_owned();
    super::release("lines-test");
    assert_eq!(middle, format!("  2: {}", super::MARK));
    assert_eq!(frame, "-----BEGIN KEY-----");
}

#[test]
fn a_line_srv_builds_or_compares_is_left_as_it_is_while_matching_is_closed() {
    let closed = super::Built { small: Some(super::Matcher::Closed), large: Default::default(), extra: Default::default() };
    assert_eq!(super::unless_closed(Some(&closed), "one line"), "one line");
    assert_eq!(super::replaced(&closed, "one line"), super::MARK);
}

#[test]
fn a_line_of_a_value_is_withheld_from_the_length_the_vault_scrubs_one() {
    super::hold("short-lines-test", "first-line-of-three-7c1\nq7Zk2Lm\nzz9qp", None);
    let second = super::text(r#"{"content":"got q7Zk2Lm here"}"#).into_owned();
    let shorter = super::text("got zz9qp here").into_owned();
    super::release("short-lines-test");
    assert_eq!(second, format!(r#"{{"content":"got {} here"}}"#, super::MARK));
    assert_eq!(shorter, "got zz9qp here");
}

#[test]
fn the_words_around_a_key_stay_readable() {
    let account = "{\n  \"type\": \"service_account\",\n  \"private_key\": \"-----BEGIN KEY-----\\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCwq3pLm9x\\n-----END KEY-----\",\n  \"token_uri\": \"https://oauth2.example.com/token\"\n}";
    super::hold("words-test", account, None);
    let ordinary = ["\"type\": \"service_account\",", "\"token_uri\": \"https://oauth2.example.com/token\""];
    let kept: Vec<String> = ordinary.iter().map(|l| super::text(l).into_owned()).collect();
    let key_line = account.lines().find(|l| l.contains("private_key")).unwrap().trim();
    let hidden = super::text(&format!("3: {key_line}")).into_owned();
    super::release("words-test");
    assert_eq!(kept, ordinary);
    assert_eq!(hidden, format!("3: {}", super::MARK));
}

#[test]
fn a_value_too_long_for_the_pattern_adds_no_needle_per_line() {
    let value = "Aa1-bundle-line-of-a-large-value\n".repeat(super::MAX_POOLED_LEN / 16);
    assert_eq!(super::spellings(&value).len(), crate::backend::vault::scrub::forms(&value).len());
}

use super::*;
use base64::Engine as _;

// The registry is process-wide and tests run in parallel: every test registers values of its own.

#[test]
fn a_registered_value_is_withheld_in_every_ordinary_spelling() {
    let value = "canary-withhold-0001-aB3dE";
    register(value);
    let hex: String = value.bytes().map(|b| format!("{b:02x}")).collect();
    for shown in [
        value.to_string(),
        base64::engine::general_purpose::STANDARD.encode(value),
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value),
        hex,
    ] {
        let line = format!(r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","content":"env: KEY={shown}"}}]}}}}"#);
        let out = text(&line);
        assert!(!out.contains(&shown), "{shown} reached the line: {out}");
        assert!(out.contains(MARK), "{out}");
        assert!(serde_json::from_str::<serde_json::Value>(&out).is_ok(), "the line stays JSON: {out}");
    }
}

#[test]
fn a_value_with_json_special_characters_is_withheld_as_json_holds_it() {
    let value = "canary\"withhold\\0002/ö-xY";
    register(value);
    let line = serde_json::json!({ "type": "user", "content": format!("echo {value}") }).to_string();
    assert!(!line.contains(value), "the stored form is escaped, not the plain value");
    let out = text(&line);
    assert!(out.contains(MARK) && !out.contains("withhold"), "{out}");
    assert!(serde_json::from_str::<serde_json::Value>(&out).is_ok(), "{out}");
}

#[test]
fn text_with_no_registered_value_is_returned_as_it_is() {
    register("canary-withhold-0003-zQ9");
    assert!(matches!(text("an ordinary line"), Cow::Borrowed(_)));
    assert!(matches!(lines(b"{\"type\":\"result\"}\n"), Cow::Borrowed(_)));
    assert!(matches!(lines(&[0xff, 0xfe, 0x00]), Cow::Borrowed(_)), "bytes that are not text are left alone");
}

#[test]
fn a_value_too_short_to_match_safely_is_not_registered() {
    register("shorty");
    assert_eq!(text("shorty and shorty"), "shorty and shorty");
}

#[test]
fn a_value_registered_later_is_withheld_from_then_on() {
    let before = "canary-withhold-0004-late";
    assert_eq!(text(&format!("key {before}")), format!("key {before}"));
    register(before);
    assert_eq!(text(&format!("key {before}")), format!("key {MARK}"));
    register(before);
    assert_eq!(text(&format!("{before}{before}")), format!("{MARK}{MARK}"), "a value registered twice is one value");
}

#[test]
fn lines_and_in_place_withhold_what_text_does() {
    let value = "canary-withhold-0005-lines";
    register(value);
    let out = lines(format!("a {value}\nb {value}\n").as_bytes()).into_owned();
    assert_eq!(String::from_utf8(out).unwrap(), format!("a {MARK}\nb {MARK}\n"));
    let mut many = vec![format!("x {value}"), "clean".to_string()];
    in_place(&mut many);
    assert_eq!(many, vec![format!("x {MARK}"), "clean".to_string()]);
}

// The tests below use a registry of their own and a clock they set, so they say nothing about the process-wide one.

fn shows(registry: &mut Registry, now: i64, value: &str) -> bool {
    let line = format!("KEY={value}");
    registry.matcher(now).map_or(line.clone(), |m| replaced(&m, &line).into_owned()).contains(value)
}

fn big(n: usize) -> String {
    format!("canary-big-{n:04}-{}", "x".repeat(MAX_VALUE_LEN))
}

#[test]
fn a_value_is_dropped_at_its_expiry_and_a_live_one_stays() {
    let mut registry = Registry::default();
    registry.add(Some("short"), "canary-expiry-0001-short", Some(1_000));
    registry.add(Some("long"), "canary-expiry-0002-long", Some(9_000));
    registry.add(None, "canary-expiry-0003-forever", None);
    for value in ["canary-expiry-0001-short", "canary-expiry-0002-long", "canary-expiry-0003-forever"] {
        assert!(!shows(&mut registry, 999, value), "{value} is withheld before any expiry");
    }
    assert!(shows(&mut registry, 1_000, "canary-expiry-0001-short"), "an expired value is dropped");
    assert!(!shows(&mut registry, 1_000, "canary-expiry-0002-long"), "a live one stays");
    assert!(!shows(&mut registry, 1_000, "canary-expiry-0003-forever"), "one with no expiry stays");
    assert_eq!(registry.entries.len(), 2, "the expired value is not kept");
    assert!(shows(&mut registry, 9_000, "canary-expiry-0002-long"));
    assert!(!shows(&mut registry, 9_000, "canary-expiry-0003-forever"));
}

#[test]
fn a_released_owner_is_dropped_and_the_others_stay() {
    let mut registry = Registry::default();
    registry.add(Some("container:a"), "canary-release-0001-a", None);
    registry.add(Some("container:b"), "canary-release-0002-b", None);
    registry.release("container:a");
    assert!(shows(&mut registry, 0, "canary-release-0001-a"), "a revoked value is no longer matched");
    assert!(!shows(&mut registry, 0, "canary-release-0002-b"));
    registry.release("container:a");
    registry.release("no-such-owner");
    assert_eq!(registry.entries.len(), 1, "releasing what is not held changes nothing");
}

#[test]
fn an_owner_given_a_new_value_holds_only_that_one() {
    let mut registry = Registry::default();
    registry.add(Some("signin:acct:refresh"), "canary-replace-0001-old", None);
    registry.add(Some("signin:acct:refresh"), "canary-replace-0002-new", None);
    assert!(shows(&mut registry, 0, "canary-replace-0001-old"), "the value that was replaced is dropped");
    assert!(!shows(&mut registry, 0, "canary-replace-0002-new"));
    registry.add(Some("signin:acct:refresh"), "short", None);
    assert!(registry.entries.is_empty(), "a value too short to match holds nothing, and the old one is gone");
}

#[test]
fn a_value_held_again_with_a_later_expiry_is_kept_to_that_expiry() {
    let mut registry = Registry::default();
    registry.add(Some("github:a"), "canary-again-0001-token", Some(1_000));
    registry.add(Some("github:a"), "canary-again-0001-token", Some(5_000));
    assert_eq!(registry.entries.len(), 1);
    assert!(!shows(&mut registry, 2_000, "canary-again-0001-token"));
    assert!(shows(&mut registry, 5_000, "canary-again-0001-token"));
}

#[test]
fn a_renewed_value_does_not_end_the_withholding_of_the_one_it_replaced_before_that_one_expires() {
    let mut registry = Registry::default();
    // What hold_until does: one owner per expiry.
    registry.add(Some("github:a#3600"), "canary-renew-0001-first", Some(3_600));
    registry.add(Some("github:a#7200"), "canary-renew-0002-second", Some(7_200));
    assert!(!shows(&mut registry, 3_599, "canary-renew-0001-first"), "the replaced one still works");
    assert!(!shows(&mut registry, 3_599, "canary-renew-0002-second"));
    assert!(shows(&mut registry, 3_600, "canary-renew-0001-first"), "dropped at its own expiry");
    assert!(!shows(&mut registry, 3_600, "canary-renew-0002-second"));
    assert_eq!(registry.entries.len(), 1, "the registry holds only what can still be used");
    assert!(shows(&mut registry, 7_200, "canary-renew-0002-second"));
    assert!(registry.entries.is_empty());
}

#[test]
fn kept_values_stay_until_the_cap_and_then_the_oldest_goes() {
    let mut registry = Registry::default();
    for n in 0..KEPT_PER_OWNER + 2 {
        registry.add_kept("acct:a", &format!("canary-kept-{n:04}-value"));
        registry.add_kept("acct:a", &format!("canary-kept-{n:04}-value"));
    }
    registry.add_kept("acct:b", "canary-kept-other-value");
    assert_eq!(registry.entries.iter().filter(|e| e.owner.as_deref() == Some("acct:a")).count(), KEPT_PER_OWNER);
    assert!(shows(&mut registry, 0, "canary-kept-0000-value"), "the oldest was dropped");
    assert!(shows(&mut registry, 0, "canary-kept-0001-value"));
    assert!(!shows(&mut registry, 0, "canary-kept-0002-value"));
    assert!(!shows(&mut registry, 0, &format!("canary-kept-{:04}-value", KEPT_PER_OWNER + 1)));
    assert!(!shows(&mut registry, 0, "canary-kept-other-value"), "another owner's values are its own");
    assert!(!shows(&mut registry, u64::MAX as i64, "canary-kept-0002-value"), "no expiry");
    registry.release("acct:a");
    assert!(shows(&mut registry, 0, "canary-kept-0002-value"));
}

#[test]
fn release_prefix_drops_every_owner_under_the_prefix_and_no_other() {
    let mut registry = Registry::default();
    registry.add(Some("acct:a:access#100"), "canary-prefix-0001-first", Some(100));
    registry.add_kept("acct:a:refresh", "canary-prefix-0002-second");
    registry.add(Some("acct:b:refresh"), "canary-prefix-0003-other", None);
    registry.release_prefix("acct:a:");
    assert_eq!(registry.entries.len(), 1);
    assert!(!shows(&mut registry, 0, "canary-prefix-0003-other"));
}

#[test]
fn one_oversized_registration_is_refused_and_leaves_every_other_value_withheld() {
    let mut registry = Registry::default();
    registry.add(Some("acct:ok"), "canary-oversize-0001-ok", None);
    registry.add(Some("acct:evil"), &big(1), None);
    registry.add_kept("acct:evil", &big(2));
    registry.add(None, &big(3), None);
    assert_eq!(registry.entries.len(), 1, "an oversized value is refused, whoever registers it and however");
    assert!(!shows(&mut registry, 0, "canary-oversize-0001-ok"));
    assert!(REFUSED.load(Ordering::Relaxed) >= 3, "each refusal is counted");
}

#[test]
fn a_value_over_the_pooled_length_is_withheld_by_an_exact_search_and_the_small_values_keep_the_pattern() {
    use base64::Engine as _;
    let mut registry = Registry::default();
    let large = format!("canary-large-0001-{}", "z".repeat(100 * 1024));
    registry.add(Some("acct:small"), "canary-large-small-0001", None);
    registry.add(Some("acct:large"), &large, None);
    let built = registry.matcher(0).unwrap();
    assert!(matches!(built.small, Some(Matcher::Pattern(_))), "the small values still go through the pattern");
    assert!(built.large.len() >= 2, "the large one is held apart, in its spellings");
    assert!(!shows(&mut registry, 0, &large), "a 100 KiB value is withheld");
    assert!(!shows(&mut registry, 0, "canary-large-small-0001"));
    let spelled = base64::engine::general_purpose::STANDARD.encode(&large);
    assert!(!replaced(&built, &format!("out: {spelled}")).contains("canary-large"), "also as base64");
    // Every spelling the pooled values have: percent-encoded, hex, URL-safe base64, as JSON holds it.
    for form in crate::backend::vault::scrub::forms(&large) {
        assert_eq!(replaced(&built, &format!("out: {form}")), "out: [withheld]", "a spelling of the large value shows");
    }
    assert!(replaced(&built, "an ordinary line").as_ref() == "an ordinary line");
}

/// A matcher in use, the way a reader gets it.
fn in_use(registry: &Registry) -> Built {
    registry.matcher.clone().expect("a matcher is in use")
}

#[test]
fn while_a_matcher_is_built_off_the_lock_readers_use_the_one_they_had_and_what_is_registered_is_withheld_at_once() {
    let mut registry = Registry::default();
    registry.add(Some("acct:old"), "canary-swap-0001-old", None);
    registry.matcher(0);
    let large = format!("canary-swap-0002-{}", "l".repeat(100 * 1024));
    registry.add(Some("acct:large"), &large, None);

    // The build begins; the lock is free and a reader gets a matcher that already covers the large value.
    let job = registry.begin_build(0).expect("the values changed, so a build is due");
    assert!(registry.begin_build(0).is_none(), "one build at a time");
    assert!(registry.building);
    assert_eq!(replaced(&in_use(&registry), &format!("x {large}")), "x [withheld]");
    assert_eq!(replaced(&in_use(&registry), "KEY=canary-swap-0001-old"), "KEY=[withheld]", "the old one still");

    // A value registered while it is being built is withheld at once, small or large.
    registry.add(Some("acct:during"), "canary-swap-0003-during", None);
    let large_during = format!("canary-swap-0004-{}", "m".repeat(50 * 1024));
    registry.add(Some("acct:during-large"), &large_during, None);
    assert_eq!(replaced(&in_use(&registry), "KEY=canary-swap-0003-during"), "KEY=[withheld]");
    assert_eq!(replaced(&in_use(&registry), &format!("x {large_during}")), "x [withheld]");
    assert!(holds_in(&in_use(&registry), "canary-swap-0003-during"));

    // The matcher is swapped in; what came during the build is still covered, and a build is still due.
    let built = job.run();
    registry.finish_build(built);
    assert!(!registry.building);
    assert!(registry.stale, "the values changed during the build, so another is due");
    assert_eq!(replaced(&in_use(&registry), "KEY=canary-swap-0003-during"), "KEY=[withheld]");
    assert_eq!(replaced(&in_use(&registry), "KEY=canary-swap-0001-old"), "KEY=[withheld]");

    let built = registry.matcher(0).unwrap();
    assert!(built.extra.values.is_empty(), "the next matcher holds everything");
    for line in ["canary-swap-0001-old", "canary-swap-0003-during", large.as_str(), large_during.as_str()] {
        assert_eq!(replaced(&built, line), MARK, "{} bytes", line.len());
    }
}

#[test]
fn a_reader_that_finds_a_build_running_uses_the_matcher_in_use_with_what_was_registered_since() {
    let lock = RwLock::new(Registry::default());
    with_write_in(&lock, |r| r.add(Some("acct:a"), "canary-prod-0001-old", None));
    assert!(read_from(&lock, false).is_some());
    with_write_in(&lock, |r| r.add(Some("acct:b"), "canary-prod-0002-new", None));
    let job = with_write_in(&lock, |r| r.begin_build(0)).expect("a build is due");

    // The production path: no waiting, the old matcher and the new value.
    let read = read_from(&lock, false).expect("a matcher");
    assert_eq!(replaced(&read, "a canary-prod-0001-old b canary-prod-0002-new"), "a [withheld] b [withheld]");

    with_write_in(&lock, |r| {
        let built = job.run();
        r.finish_build(built);
    });
    assert!(!lock.read().unwrap().building);
}

#[test]
fn what_is_registered_while_a_matcher_is_out_of_date_is_bounded_and_past_the_bound_every_line_is_the_mark() {
    let lock = RwLock::new(Registry::default());
    with_write_in(&lock, |r| r.add(Some("acct:first"), "canary-bound-0001-first", None));
    assert!(read_from(&lock, false).is_some());
    // Values registered with no reader to rebuild: the interim values stop at the bound.
    for n in 0..EXTRA_COUNT + 10 {
        with_write_in(&lock, |r| r.add(Some(&format!("acct:{n}")), &format!("canary-bound-{n:05}-v"), None));
    }
    {
        let registry = lock.read().unwrap();
        assert!(registry.extra_bytes <= EXTRA_LIMIT && registry.extra.len() <= EXTRA_COUNT);
        assert!(registry.overflow, "past the bound the matcher cannot be relied on");
    }
    let job = with_write_in(&lock, |r| r.begin_build(0)).expect("a build is due");
    let read = read_from(&lock, false).expect("a matcher");
    assert_eq!(replaced(&read, "an ordinary line"), MARK, "closed while the new matcher is built");
    assert!(holds_in(&read, "canary-bound-0001-first"));
    with_write_in(&lock, |r| {
        let built = job.run();
        r.finish_build(built);
    });
    let read = read_from(&lock, false).expect("a matcher");
    assert_eq!(replaced(&read, "an ordinary line"), "an ordinary line", "open again once it is swapped in");
    assert_eq!(replaced(&read, "KEY=canary-bound-0001-first"), "KEY=[withheld]");
}

#[test]
fn a_value_registered_since_that_lies_inside_an_older_one_or_around_it_leaves_neither_exposed() {
    let mut registry = Registry::default();
    let large = format!("canary-span-0002-{}", "k".repeat(40 * 1024));
    registry.add(Some("acct:old"), "canary-span-0001-secret-suffix", None);
    registry.add(Some("acct:old-large"), &large, None);
    registry.matcher(0);
    // A shorter value registered during the next build, inside an older one; and a longer one around a large one.
    registry.add(Some("acct:inner"), "canary-span-0001", None);
    let outer = format!("{large}-and-more-private-text");
    registry.add(Some("acct:outer"), &outer, None);
    let _job = registry.begin_build(0).unwrap();
    let built = registry.interim().unwrap();
    assert!(!built.extra.values.is_empty(), "the interim values are what covers them");
    assert_eq!(replaced(&built, "a canary-span-0001-secret-suffix b"), "a [withheld] b", "the suffix is not left");
    assert_eq!(replaced(&built, &format!("a {outer} b")), "a [withheld] b", "none of the longer value is left");
    assert_eq!(replaced(&built, "a canary-span-0001 b"), "a [withheld] b");
    assert_eq!(replaced(&built, "an ordinary line"), "an ordinary line");
}

#[test]
fn the_reader_that_built_the_matcher_reads_closed_when_registrations_overflowed_during_the_build() {
    let mut registry = Registry::default();
    registry.add(Some("acct:a"), "canary-over-0001-value", None);
    registry.matcher(0);
    registry.add(Some("acct:b"), "canary-over-0002-value", None);
    let job = registry.begin_build(0).unwrap();
    for n in 0..EXTRA_COUNT + 10 {
        registry.add(Some(&format!("acct:n{n}")), &format!("canary-over-{n:05}-v"), None);
    }
    assert!(registry.overflow);
    let read = registry.finish_and_read(job.run()).expect("never nothing");
    assert_eq!(replaced(&read, "an ordinary line"), MARK, "closed until a later build covers them");
}

#[test]
fn a_reader_that_finds_a_build_running_and_no_matcher_in_use_gets_the_mark() {
    let lock = RwLock::new(Registry::default());
    with_write_in(&lock, |r| {
        r.add(Some("acct:a"), "canary-none-0001-value", None);
        r.matcher = None;
        r.stale = true;
        r.building = true;
    });
    let read = read_from(&lock, false).expect("closed, never nothing");
    assert_eq!(replaced(&read, "an ordinary line"), MARK);
    assert!(holds_in(&read, "canary-none-0001-value"));
}

#[test]
fn a_lost_build_leaves_a_build_due_and_what_it_covered_uncovered() {
    let mut registry = Registry::default();
    registry.add(Some("acct:a"), "canary-lost-0001-value", None);
    registry.matcher(0);
    registry.overflow = true;
    registry.add(Some("acct:b"), "canary-lost-0002-value", None);
    let _lost = registry.begin_build(0).unwrap();
    assert!(registry.building && !registry.stale && registry.overflow_pre);
    registry.lost_build();
    assert!(!registry.building && registry.stale && registry.overflow && !registry.overflow_pre);
    let built = registry.matcher(0).unwrap();
    assert_eq!(replaced(&built, "canary-lost-0002-value"), MARK);
    assert!(!registry.overflow);
}

#[test]
fn a_registry_with_no_matcher_yet_builds_the_first_one_for_the_reader() {
    let mut registry = Registry::default();
    registry.add(Some("acct:first"), "canary-first-0001-value", None);
    assert!(registry.matcher.is_none());
    let built = registry.matcher(0).unwrap();
    assert_eq!(replaced(&built, "canary-first-0001-value"), MARK);
    assert!(!registry.building);
}

#[test]
fn a_reader_that_waits_for_a_build_in_progress_does_not_find_a_released_value_withheld() {
    let lock = RwLock::new(Registry::default());
    with_write_in(&lock, |r| {
        r.add(Some("acct:released"), "canary-wait-0001-released", None);
        r.add(Some("acct:kept"), "canary-wait-0002-kept", None);
    });
    let first = read_from(&lock, true).expect("a matcher");
    assert!(holds_in(&first, "canary-wait-0001-released"));

    // Another reader's build has begun on the values as they are; then the owner is released.
    with_write_in(&lock, |r| r.add(Some("acct:other"), "canary-wait-0003-other", None));
    let job = with_write_in(&lock, |r| r.begin_build(0)).expect("a build is due");
    with_write_in(&lock, |r| r.release("acct:released"));

    // The build is still open here, whatever the scheduler does: nothing finishes it until the worker below runs.
    let meanwhile = read_from(&lock, false).expect("a matcher");
    assert!(holds_in(&meanwhile, "canary-wait-0001-released"), "a reader that does not wait uses the matcher it had");

    let lock = &lock;
    std::thread::scope(|s| {
        // The pause only makes it likely that the reader below finds the build running; the outcome is the same if
        // the build has finished by then.
        s.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(80));
            let built = job.run();
            with_write_in(lock, |r| r.finish_and_read(built));
        });
        let waited = read_from(lock, true).expect("a matcher");
        assert!(!holds_in(&waited, "canary-wait-0001-released"), "a reader that waits finds it released");
        assert!(holds_in(&waited, "canary-wait-0002-kept") && holds_in(&waited, "canary-wait-0003-other"));
    });
}

#[test]
fn a_reader_that_waits_does_not_use_the_matcher_a_running_build_replaces() {
    let lock = RwLock::new(Registry::default());
    with_write_in(&lock, |r| r.add(Some("acct:released"), "canary-begun-0001-released", None));
    assert!(holds_in(&read_from(&lock, true).expect("a matcher"), "canary-begun-0001-released"));

    // The owner is released first, then another reader begins the build: it covers every change, so none is due.
    with_write_in(&lock, |r| r.release("acct:released"));
    let job = with_write_in(&lock, |r| r.begin_build(0)).expect("a build is due");
    let meanwhile = read_from(&lock, false).expect("a matcher");
    assert!(holds_in(&meanwhile, "canary-begun-0001-released"), "a reader that does not wait uses the matcher it had");

    let lock = &lock;
    std::thread::scope(|s| {
        // As above: the pause only makes it likely that the reader finds the build running.
        s.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(80));
            let built = job.run();
            with_write_in(lock, |r| r.finish_and_read(built));
        });
        let waited = read_from(lock, true);
        assert!(!waited.is_some_and(|built| holds_in(&built, "canary-begun-0001-released")), "a reader that waits finds it released");
    });
}

/// Whether `built` finds a value in `text`, as [`holds`] does.
fn holds_in(built: &Built, text: &str) -> bool {
    replaced(built, text).as_ref() != text
}

#[test]
fn a_large_value_that_holds_a_pooled_value_is_withheld_whole() {
    let mut registry = Registry::default();
    let large = format!("canary-contained-0001{}", "p".repeat(40 * 1024));
    registry.add(Some("acct:small"), "canary-contained-0001", None);
    registry.add(Some("acct:large"), &large, None);
    let built = registry.matcher(0).unwrap();
    for line in [large.clone(), format!("KEY={large} and canary-contained-0001")] {
        let out = replaced(&built, &line);
        assert!(!out.contains('p'), "none of the large value is left: {} bytes", out.len());
        assert!(!out.contains("canary-contained"));
    }
    assert!(!shows(&mut registry, 0, &large));
}

#[test]
fn the_large_values_have_a_total_of_their_own_and_the_oldest_owned_make_room() {
    let mut registry = Registry::default();
    let each = "q".repeat(1024 * 1024);
    for n in 0..40 {
        registry.add(Some(&format!("acct:{n}")), &format!("canary-lgroom-{n:04}-{each}"), None);
    }
    let large: usize = registry.entries.iter().filter(|e| e.value.len() > MAX_POOLED_LEN).map(|e| e.value.len()).sum();
    assert!(large <= MAX_LARGE_BYTES);
    assert!(registry.entries.iter().any(|e| e.value.starts_with("canary-lgroom-0039")), "the newest is held");
    assert!(!registry.entries.iter().any(|e| e.value.starts_with("canary-lgroom-0000")), "the oldest made room");
}

#[test]
fn the_registry_holds_a_bounded_total_and_the_oldest_owned_values_make_room() {
    let mut registry = Registry::default();
    let each = "y".repeat(MAX_POOLED_LEN - 64);
    for n in 0..100 {
        registry.add(Some(&format!("acct:{n}")), &format!("canary-room-{n:04}-{each}"), None);
    }
    assert!(registry.bytes() <= MAX_TOTAL_BYTES);
    assert!(shows(&mut registry, 0, &format!("canary-room-0000-{each}")), "the oldest made room");
    assert!(!shows(&mut registry, 0, &format!("canary-room-0099-{each}")), "the newest is held");

    // Values kept for the process cannot make room: the one that does not fit is refused, the others stay.
    let mut registry = Registry::default();
    for n in 0..100 {
        registry.add(None, &format!("canary-forever-{n:04}-{each}"), None);
    }
    assert!(registry.bytes() <= MAX_TOTAL_BYTES);
    assert!(!shows(&mut registry, 0, &format!("canary-forever-0000-{each}")));
}

#[test]
fn values_that_stop_being_held_to_make_room_are_counted() {
    let before = EVICTED.load(Ordering::Relaxed);
    let mut registry = Registry::default();
    let each = "y".repeat(MAX_POOLED_LEN - 64);
    for n in 0..100 {
        registry.add(Some(&format!("acct:{n}")), &format!("canary-count-{n:04}-{each}"), None);
    }
    assert!(EVICTED.load(Ordering::Relaxed) - before >= 30, "each value made to make room is counted");
    assert!(health().evicted >= 30);
}

#[test]
fn a_replacement_that_is_refused_leaves_what_its_owner_held_and_every_other_value_hidden() {
    // Too long to be taken at all.
    let mut registry = Registry::default();
    registry.add(Some("acct:a"), "canary-keep-0001-first", None);
    registry.add(Some("acct:b"), "canary-keep-0002-other", None);
    registry.add(Some("acct:a"), &big(1), None);
    registry.add(Some("acct:a"), &big(2), Some(1_000));
    assert!(!shows(&mut registry, 0, "canary-keep-0001-first"), "the owner's value is still held");
    assert!(!shows(&mut registry, 0, "canary-keep-0002-other"));

    // No room, because values kept for the process fill the registry: nothing is evicted for a value that
    // cannot be kept.
    let mut registry = Registry::default();
    registry.add(Some("acct:a"), "canary-keep-0003-first", None);
    registry.add(Some("acct:b"), "canary-keep-0004-other", None);
    let fixed = "z".repeat(MAX_POOLED_LEN);
    for n in 0..63 {
        registry.add(None, &format!("{n:04}{}", &fixed[4..]), None);
    }
    registry.add(None, &"w".repeat(20_000), None);
    let before = registry.entries.len();
    registry.add(Some("acct:a"), &format!("canary-keep-0005-{}", "v".repeat(19_000)), None);
    assert_eq!(registry.entries.len(), before, "refused: nothing changed");
    assert!(!shows(&mut registry, 0, "canary-keep-0003-first"), "the owner's value is still held");
    assert!(!shows(&mut registry, 0, "canary-keep-0004-other"), "another owner's value is still held");
}

#[test]
fn a_matcher_that_cannot_be_built_as_one_pattern_is_replaced_by_an_exact_search() {
    let mut registry = Registry::default();
    registry.add(Some("acct:a"), "canary-exact-0001-first", None);
    registry.add(Some("acct:b"), "canary-exact-0002-second", None);
    registry.limits = Some((0, EXACT_LIMIT));
    let line = "KEY=canary-exact-0001-first and canary-exact-0002-second";
    assert!(matches!(registry.matcher(0).unwrap().small, Some(Matcher::Exact(_))), "the pattern is over its limit");
    assert!(!shows(&mut registry, 0, "canary-exact-0001-first") && !shows(&mut registry, 0, "canary-exact-0002-second"));
    assert!(registry.alerts.iter().any(|a| a.contains("degraded to exact")), "one signal, with the counts: {:?}", registry.alerts);

    // The exact search withholds what the pattern does, in every spelling.
    let exact = registry.matcher(0).unwrap();
    registry.limits = None;
    registry.stale = true;
    let pattern = registry.matcher(0).unwrap();
    assert!(matches!(pattern.small, Some(Matcher::Pattern(_))));
    let spelled = base64::engine::general_purpose::STANDARD.encode("canary-exact-0001-first");
    let line = format!("{line} {spelled}");
    assert_eq!(replaced(&exact, &line), replaced(&pattern, &line));
    assert!(!replaced(&exact, &line).contains("canary-exact"));
}

#[test]
fn when_even_the_exact_search_is_over_its_limit_every_line_reads_as_the_mark() {
    let mut registry = Registry::default();
    registry.add(Some("acct:a"), "canary-closed-0001-value", None);
    registry.limits = Some((0, 1));
    assert!(registry.matcher(0).unwrap().closed());
    assert!(registry.alerts.iter().any(|a| a.contains("degraded to closed")), "{:?}", registry.alerts);
    let closed = Built { small: Some(Matcher::Closed), large: Arc::new(Vec::new()), extra: Arc::default() };
    assert_eq!(replaced(&closed, "an ordinary line"), MARK, "never the text");
    assert_eq!(replaced(&closed, "KEY=canary-closed-0001-value"), MARK);
}

#[test]
fn an_expiry_beyond_the_longest_a_value_is_trusted_to_work_holds_it_as_one_with_no_expiry() {
    let day = 24 * 60 * 60 * 1000;
    let now = 1_800_000_000_000;
    let mut registry = Registry::default();
    registry.add_until("acct:far", "canary-far-0001-value", now + 365 * day, now);
    registry.add_until("acct:far", "canary-far-0002-value", now + 3_600_000, now);
    assert!(registry.entries.iter().any(|e| e.expires_at.is_none() && e.owner.as_deref() == Some("acct:far")), "held as kept");
    assert!(registry.entries.iter().any(|e| e.expires_at.is_some()), "a believable expiry is kept as one");
    assert!(!shows(&mut registry, now + 400 * day, "canary-far-0001-value"), "it never runs out");
    assert!(shows(&mut registry, now + 2 * 3_600_000, "canary-far-0002-value"), "the other does, at its own time");
}

#[test]
fn an_owner_holds_at_most_a_set_number_of_values_with_an_expiry_and_the_one_just_held_stays() {
    let now = 1_800_000_000_000;
    let evicted = EVICTED.load(Ordering::Relaxed);
    let mut registry = Registry::default();
    for n in 0..40 {
        registry.add_until("acct:cap", &format!("canary-cap-{n:04}-value"), now + 3_600_000 + n * 1000, now);
    }
    let held = registry.entries.iter().filter(|e| e.owner.as_deref().is_some_and(|o| o.starts_with("acct:cap#"))).count();
    assert_eq!(held, UNTIL_PER_OWNER);
    assert!(!shows(&mut registry, now, "canary-cap-0039-value"), "the latest is held");
    assert!(shows(&mut registry, now, "canary-cap-0000-value"), "the one that expires first made room");
    assert!(EVICTED.load(Ordering::Relaxed) - evicted >= 24, "the ones dropped are counted");
    // A value that expires sooner than all the rest is not the one dropped.
    registry.add_until("acct:cap", "canary-cap-0100-value", now + 1_800_000, now);
    assert!(!shows(&mut registry, now, "canary-cap-0100-value"));
}

#[test]
fn a_flood_of_values_for_one_owner_leaves_every_other_owners_value_hidden() {
    let now = 1_800_000_000_000;
    let mut registry = Registry::default();
    registry.add(Some("acct:real"), "canary-flood-real-0001-value", None);
    registry.add_kept("acct:real-kept", "canary-flood-real-0002-value");
    registry.add_until("acct:real-until", "canary-flood-real-0003-value", now + 3_600_000, now);
    let filler = "f".repeat(4096);
    for n in 0..1000 {
        registry.add_until("acct:flood", &format!("canary-flood-{n:05}-{filler}"), now + 3_600_000 + n, now);
        registry.add_until("acct:flood-far", &format!("canary-flood-far-{n:05}-{filler}"), now + 400 * 24 * 3_600_000, now);
    }
    assert!(registry.bytes() <= MAX_TOTAL_BYTES);
    for value in ["canary-flood-real-0001-value", "canary-flood-real-0002-value", "canary-flood-real-0003-value"] {
        assert!(!shows(&mut registry, now, value), "{value} is still hidden");
    }
}

#[test]
fn an_owner_whose_name_starts_with_another_owners_base_is_not_counted_or_released_with_it() {
    let now = 1_800_000_000_000;
    let mut registry = Registry::default();
    registry.add_kept("s:key#extra", "canary-base-0001-kept");
    for n in 0..3 {
        registry.add_until("s:key#extra", &format!("canary-base-0002-{n}-until"), now + 3_600_000 + n, now);
    }
    // Another base that is a prefix of that owner's name, given more than the cap.
    for n in 0..40 {
        registry.add_until("s", &format!("canary-base-0003-{n:02}-until"), now + 3_600_000 + n, now);
    }
    let of = |registry: &Registry, base: &str| registry.entries.iter().filter(|e| e.is_until_of(base)).count();
    assert_eq!(of(&registry, "s"), UNTIL_PER_OWNER, "the cap is on what `s` holds");
    assert_eq!(of(&registry, "s:key#extra"), 3, "none of the other owner's values was dropped for it");
    assert!(!shows(&mut registry, now, "canary-base-0001-kept"), "its kept value is still hidden");

    registry.release_all("s");
    assert_eq!(of(&registry, "s"), 0);
    assert_eq!(of(&registry, "s:key#extra"), 3, "released with its own owner only");
    assert!(!shows(&mut registry, now, "canary-base-0001-kept"));
    registry.release_all("s:key#extra");
    assert!(registry.entries.is_empty());
}

#[test]
fn release_all_drops_every_value_an_owner_holds_and_no_other_owners() {
    let mut registry = Registry::default();
    registry.add(Some("acct:a#100"), "canary-all-0001-first", Some(100));
    registry.add(Some("acct:a#200"), "canary-all-0002-second", Some(200));
    registry.add(Some("acct:a"), "canary-all-0003-plain", None);
    registry.add(Some("acct:ab#200"), "canary-all-0004-other", Some(200));
    registry.release_all("acct:a");
    assert_eq!(registry.entries.len(), 1, "another owner whose name starts the same stays");
    assert!(!shows(&mut registry, 0, "canary-all-0004-other"));
}

#[test]
fn a_batch_of_registrations_builds_the_matcher_once() {
    let mut registry = Registry::default();
    for i in 0..200 {
        registry.add(None, &format!("canary-batch-{i:04}-value"), None);
        registry.add(Some(&format!("owner-{i}")), &format!("canary-batch-held-{i:04}-value"), Some(100_000));
    }
    assert_eq!(registry.rebuilds, 0, "nothing is built until a line needs it");
    for _ in 0..5 {
        assert!(registry.matcher(0).is_some());
    }
    assert_eq!(registry.rebuilds, 1, "400 registrations and five lines cost one build");
    registry.add(None, "canary-batch-late-value", None);
    registry.matcher(0);
    assert_eq!(registry.rebuilds, 2, "a later change builds again, once");
    registry.matcher(0);
    assert_eq!(registry.rebuilds, 2, "and a registration that changes nothing builds nothing");
    registry.add(None, "canary-batch-late-value", None);
    registry.matcher(0);
    assert_eq!(registry.rebuilds, 2);
}

#[test]
fn the_process_wide_registry_drops_an_owner_that_is_released() {
    let value = "canary-global-release-0001";
    hold("withhold-test:global-release", value, None);
    assert_eq!(text(&format!("k {value}")), format!("k {MARK}"));
    release("withhold-test:global-release");
    assert_eq!(text(&format!("k {value}")), format!("k {value}"));
}

#[test]
fn the_process_wide_registry_drops_a_value_after_its_expiry() {
    let value = "canary-global-expiry-0001";
    let now = agentmux_common::time::now_ms();
    hold("withhold-test:global-expiry", value, Some(now + 600_000));
    assert_eq!(text(&format!("k {value}")), format!("k {MARK}"));
    hold("withhold-test:global-expiry", value, Some(now - 1));
    assert_eq!(text(&format!("k {value}")), format!("k {value}"), "a value held to a time already past is not withheld");
}
