// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_proposal::label;

fn span(id: &str, ended: bool) -> SessionSpan {
    SessionSpan { session_id: id.into(), first_ms: 1, last_ms: 2, ended, cwd: None }
}

fn line(pos: u32, who: &'static str, text: &str) -> RecordLine {
    RecordLine { pos, ms: 10 + i64::from(pos), label: who, text: text.into() }
}

fn lines() -> Vec<RecordLine> {
    vec![
        line(0, label::PERSON, "please keep the nightly pass off on battery"),
        line(2, label::AGENT, "I will skip the pass while the machine runs on battery"),
        line(5, label::PERSON, "and tell me in the status bar when you skip one"),
    ]
}

fn claim<'a>(first: u32, last: u32, quote: &'a str) -> Claim<'a> {
    Claim { session_id: "s1", first_pos: first, last_pos: last, quote }
}

#[test]
fn a_quote_found_in_a_trusted_line_of_the_range_of_an_ended_session_holds() {
    let sessions = [span("s1", true)];
    assert_eq!(verify(&claim(0, 2, "skip the pass while the machine runs on battery"), &sessions, &lines()), Ok(()));
    assert_eq!(verify(&claim(2, 2, "I will skip the pass"), &sessions, &lines()), Ok(()), "a range of one line");
    assert_eq!(verify(&claim(5, 9, "tell me in the status bar"), &sessions, &lines()), Ok(()), "the range may run past the last line");
}

#[test]
fn a_session_the_record_does_not_list_or_that_is_still_running_has_no_link() {
    let l = lines();
    assert_eq!(verify(&claim(0, 2, "keep the nightly pass off"), &[span("other", true)], &l), Err(LinkError::NoSuchSession));
    assert_eq!(verify(&claim(0, 2, "keep the nightly pass off"), &[span("s1", false)], &l), Err(LinkError::SessionRunning));
}

#[test]
fn a_reversed_range_or_one_with_no_trusted_line_in_it_fails() {
    let sessions = [span("s1", true)];
    assert_eq!(verify(&claim(5, 2, "tell me in the status bar"), &sessions, &lines()), Err(LinkError::RangeReversed));
    // Positions 3 and 4 are messages of tool calls and results, which are not trusted text and not in the lines.
    assert_eq!(verify(&claim(3, 4, "keep the nightly pass off"), &sessions, &lines()), Err(LinkError::EmptyRange));
    assert_eq!(verify(&claim(0, 2, "keep the nightly pass off"), &sessions, &[]), Err(LinkError::EmptyRange));
}

#[test]
fn a_short_quote_or_one_that_is_not_in_the_range_fails() {
    let sessions = [span("s1", true)];
    assert_eq!(verify(&claim(0, 2, "pass"), &sessions, &lines()), Err(LinkError::QuoteTooShort));
    assert_eq!(verify(&claim(0, 2, "   "), &sessions, &lines()), Err(LinkError::QuoteTooShort));
    // Said, but at position 5, outside this range.
    assert_eq!(verify(&claim(0, 2, "tell me in the status bar"), &sessions, &lines()), Err(LinkError::QuoteNotFound));
}

#[test]
fn a_quote_is_word_for_word_not_a_paraphrase_and_not_joined_across_two_lines() {
    let sessions = [span("s1", true)];
    assert_eq!(verify(&claim(0, 2, "keep the nightly pass switched off on battery"), &sessions, &lines()), Err(LinkError::QuoteNotFound));
    assert_eq!(verify(&claim(0, 2, "on battery I will skip the pass while"), &sessions, &lines()), Err(LinkError::QuoteNotFound));
    assert_eq!(verify(&claim(0, 2, "Keep The Nightly Pass Off"), &sessions, &lines()), Err(LinkError::QuoteNotFound), "case counts");
}

#[test]
fn every_failure_has_its_own_name_for_the_record() {
    let all = [
        LinkError::NoSuchSession,
        LinkError::SessionRunning,
        LinkError::RangeReversed,
        LinkError::EmptyRange,
        LinkError::QuoteTooShort,
        LinkError::QuoteNotFound,
    ];
    let mut names: Vec<_> = all.iter().map(|e| e.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), all.len());
}
