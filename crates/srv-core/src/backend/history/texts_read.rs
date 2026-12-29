// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A search that also says when it could not read every text.

use std::cell::Cell;

use super::adapter::{HistoryError, HistorySession};
use super::index::{search_candidates, HistorySearchOptions, HistorySearchOutcome, SearchCandidate};
use crate::backend::transcript::withhold;

/// What an answer that could not read every text tells the caller.
const HINT: &str = "AgentMux could not read every text when it searched, so no hit does not mean it did not happen. Ask again in a minute.";

/// [`search_candidates`], whose answer is not complete when texts could not be read while it ran.
pub(super) fn search(
    candidates: &[SearchCandidate],
    opts: &HistorySearchOptions,
    load: &dyn Fn(&SearchCandidate) -> Result<Option<HistorySession>, HistoryError>,
) -> HistorySearchOutcome {
    search_while(candidates, opts, load, &withhold::is_closed)
}

/// [`search`], with `closed` saying whether texts can't be read now. It is asked around each session, and what it says goes
/// into the answer whatever was searched for and whatever was found.
fn search_while(
    candidates: &[SearchCandidate],
    opts: &HistorySearchOptions,
    load: &dyn Fn(&SearchCandidate) -> Result<Option<HistorySession>, HistoryError>,
    closed: &dyn Fn() -> bool,
) -> HistorySearchOutcome {
    let not_read = Cell::new(false);
    let ask = || not_read.set(not_read.get() || closed());
    let mut outcome = search_candidates(candidates, opts, &|candidate| {
        ask();
        let session = load(candidate);
        ask();
        session
    });
    ask();
    if not_read.get() && outcome.sessions_scanned > 0 {
        outcome.incomplete_reasons.push("texts_not_read");
        outcome.complete = false;
        outcome.hint = outcome.hint.or(Some(HINT));
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::super::adapter::{HistoryMessage, SessionMeta};
    use super::super::index::{Attribution, Source};
    use super::*;

    fn candidate(id: &str) -> SearchCandidate {
        let meta = SessionMeta {
            session_id: id.into(),
            file_path: String::new(),
            provider: "claude".into(),
            model: String::new(),
            slug: String::new(),
            working_directory: String::new(),
            created_at: 0,
            modified_at: 0,
            message_count: 1,
            first_user_message: String::new(),
            file_size_bytes: 0,
            git_branch: String::new(),
            total_tokens: 0,
            subagent_count: 0,
            identity_id: String::new(),
            starts_undated: false,
        };
        SearchCandidate { meta, source: Source::Transcript, attribution: Attribution::AgentRecord }
    }

    /// Searches two sessions for `query`, with `closed` answering for each time it is asked.
    fn run(query: &str, closed: &dyn Fn() -> bool) -> HistorySearchOutcome {
        let opts = HistorySearchOptions { query: query.into(), limit: 50, ..Default::default() };
        let load = |c: &SearchCandidate| -> Result<Option<HistorySession>, HistoryError> {
            let message =
                HistoryMessage { role: "user".into(), content: "deploy it".into(), timestamp: 1, tool_uses: vec![], origin: None };
            Ok(Some(HistorySession { meta: c.meta.clone(), messages: vec![message], skipped_records: 0 }))
        };
        search_while(&[candidate("s1"), candidate("s2")], &opts, &load, closed)
    }

    #[test]
    fn an_answer_that_could_not_read_every_text_says_so_whatever_was_asked() {
        for query in ["deploy", "nothing like it"] {
            let out = run(query, &|| true);
            assert!(!out.complete, "{query}");
            assert_eq!(out.incomplete_reasons, vec!["texts_not_read"], "{query}");
            assert_eq!(out.hint, Some(HINT), "{query}");

            let out = run(query, &|| false);
            assert!(out.complete && out.incomplete_reasons.is_empty() && out.hint.is_none(), "{query}: {out:?}");
        }
    }

    #[test]
    fn texts_that_could_not_be_read_for_part_of_a_search_make_the_answer_incomplete() {
        let asked = Cell::new(0);
        let out = run("deploy", &|| {
            asked.set(asked.get() + 1);
            asked.get() == 3
        });
        assert_eq!(out.incomplete_reasons, vec!["texts_not_read"], "asked {} times", asked.get());
        assert_eq!(out.sessions_scanned, 2);
    }

    #[test]
    fn a_search_with_nothing_to_read_is_complete() {
        let opts = HistorySearchOptions { query: "deploy".into(), limit: 50, ..Default::default() };
        assert!(search_while(&[], &opts, &|_| Ok(None), &|| true).complete);
    }
}
