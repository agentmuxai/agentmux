// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The check that every entry of the history layer points at something that was said (SPEC_DREAMS_V2 §5.4, "Links back").
//! An entry carries a **source range**: a session id and the first and last position of its messages in the condensed record,
//! and a **literal quote** from the person's or the agent's own text. srv checks the claim before the entry is recorded; an
//! entry that fails is dropped and counted, never kept with a link that leads nowhere.
//!
//! A claim holds when: the session is one the record lists and it has ended (a running session is not read); the range is
//! ordered and holds at least one line of trusted text; and the quote, at least as long as v1's minimum, is found word for
//! word in the text of one trusted line inside the range. Tool calls and results are not trusted text and are never in the
//! lines this is given, so an entry cannot be backed by them.
//!
//! Pure: it takes the sessions and the lines a read of the record returned (`dream_record`), so it needs no store.

use super::dream_proposal::MIN_QUOTE_CHARS;
use super::dream_record::{RecordLine, SessionSpan};

/// What an entry says about where it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claim<'a> {
    pub session_id: &'a str,
    /// The first and last message position of the range, both inclusive.
    pub first_pos: u32,
    pub last_pos: u32,
    pub quote: &'a str,
}

/// Why a claim does not hold. Each is counted by name in the pass's record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    /// The record lists no such session.
    NoSuchSession,
    /// The session is still running, so it is not read.
    SessionRunning,
    /// The last position comes before the first.
    RangeReversed,
    /// No line of trusted text lies in the range.
    EmptyRange,
    /// The quote is shorter than the minimum.
    QuoteTooShort,
    /// The quote is not found, word for word, in one trusted line of the range.
    QuoteNotFound,
}

impl LinkError {
    /// The name the record keeps it under.
    pub fn name(self) -> &'static str {
        match self {
            LinkError::NoSuchSession => "no_such_session",
            LinkError::SessionRunning => "session_running",
            LinkError::RangeReversed => "range_reversed",
            LinkError::EmptyRange => "empty_range",
            LinkError::QuoteTooShort => "quote_too_short",
            LinkError::QuoteNotFound => "quote_not_found",
        }
    }
}

/// Checks `claim` against the record's sessions of the agent and the trusted lines read from the claimed session.
pub fn verify(claim: &Claim, sessions: &[SessionSpan], lines: &[RecordLine]) -> Result<(), LinkError> {
    let session = sessions.iter().find(|s| s.session_id == claim.session_id).ok_or(LinkError::NoSuchSession)?;
    if !session.ended {
        return Err(LinkError::SessionRunning);
    }
    if claim.last_pos < claim.first_pos {
        return Err(LinkError::RangeReversed);
    }
    let in_range: Vec<&RecordLine> = lines.iter().filter(|l| (claim.first_pos..=claim.last_pos).contains(&l.pos)).collect();
    if in_range.is_empty() {
        return Err(LinkError::EmptyRange);
    }
    let quote = claim.quote.trim();
    if quote.chars().count() < MIN_QUOTE_CHARS {
        return Err(LinkError::QuoteTooShort);
    }
    if in_range.iter().any(|l| l.text.contains(quote)) {
        Ok(())
    } else {
        Err(LinkError::QuoteNotFound)
    }
}

#[cfg(test)]
#[path = "history_links_tests.rs"]
mod tests;
