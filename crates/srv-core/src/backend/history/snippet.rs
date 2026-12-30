// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Finding a search's words in a text, and the part of the text to show around them.

use std::borrow::Cow;

use crate::backend::transcript::withhold;

/// Max characters of matched text returned per hit.
///
/// A single history message can be hundreds of KB, and this tool must never be
/// the reason a caller blows its own context window — the problem it exists to
/// solve is an agent not being able to audit itself, which is made worse, not
/// better, by an answer too large to read. Not theoretical: the
/// `GetAgentTranscript` call that motivated
/// `SPEC_AGENT_HISTORY_SEARCH_2026_09_17.md` returned 112 KB and had to be
/// spilled to a file.
pub(super) const SNIPPET_MAX_CHARS: usize = 400;
/// Characters of leading context kept before the match inside a snippet.
const SNIPPET_LEAD_CHARS: usize = 120;

/// Case-insensitive substring search returning a byte offset into the
/// **original** haystack, not into a lowercased copy of it.
///
/// The naive version of this (`haystack.to_lowercase().find(needle)`, then
/// slice `haystack` at the result) is wrong, and wrong in a way that can
/// panic: lowercasing is not length-preserving. Turkish `İ` (U+0130, 2 bytes)
/// lowercases to `i̇` (3 bytes), so every such character before the match
/// shifts the two strings out of alignment — slicing the original at an offset
/// derived from the lowercased copy can land mid-character and panic, or
/// silently return a misaligned snippet. Caught by reagentx P1 on PR #3321.
///
/// So the lowercase mapping is built explicitly, recording which original byte
/// each lowercased byte came from.
pub(super) fn find_case_insensitive(haystack: &str, needle_lower: &str) -> Option<usize> {
    if needle_lower.is_empty() {
        return None;
    }
    // Lowercasing ASCII keeps every byte in its place. A tool call can carry a whole file, so the mapping below, eight bytes
    // for each of its own, is made only for a text that needs it.
    if haystack.is_ascii() {
        return haystack.to_ascii_lowercase().find(needle_lower);
    }
    let mut lowered = String::with_capacity(haystack.len());
    // lowered-byte-offset -> original-byte-offset
    let mut origin: Vec<usize> = Vec::with_capacity(haystack.len() + 1);
    for (orig_idx, ch) in haystack.char_indices() {
        for lc in ch.to_lowercase() {
            let mut buf = [0u8; 4];
            let encoded = lc.encode_utf8(&mut buf);
            for _ in 0..encoded.len() {
                origin.push(orig_idx);
            }
            lowered.push_str(encoded);
        }
    }
    origin.push(haystack.len());
    let at = lowered.find(needle_lower)?;
    // Always a char boundary in the original: every entry is the start index
    // of the char that produced it.
    origin.get(at).copied()
}

/// Bound a matched region to something a caller can actually read, keeping a
/// little context before the match so the hit is interpretable.
pub(super) fn snippet_around(haystack: &str, match_at: usize) -> String {
    let start = haystack[..match_at]
        .char_indices()
        .rev()
        .take(SNIPPET_LEAD_CHARS)
        .last()
        .map(|(i, _)| i)
        .unwrap_or(match_at);
    let tail: String = haystack[start..].chars().take(SNIPPET_MAX_CHARS).collect();
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.push_str(&tail);
    if start + tail.len() < haystack.len() {
        out.push('…');
    }
    out
}

/// The part of `text` to show around the first place `needle` stands in it, if it does. A value AgentMux holds secret is
/// neither shown nor found. The text is withheld only after a match, so a search pays for it only then.
pub(super) fn matched(text: &str, needle: &str) -> Option<String> {
    let at = find_case_insensitive(text, needle)?;
    let shown = match withhold::text(text) {
        Cow::Borrowed(same) => return Some(snippet_around(same, at)),
        Cow::Owned(shown) => shown,
    };
    // Between the marks only: a mark is not part of the text.
    let mut start = 0;
    for part in shown.split(withhold::MARK) {
        if let Some(at) = find_case_insensitive(part, needle) {
            return Some(snippet_around(&shown, start + at));
        }
        start += part.len() + withhold::MARK.len();
    }
    None
}

/// The start of `text`, for a hit that is not on its words. A value AgentMux holds secret is not shown.
pub(super) fn opening(text: &str) -> String {
    snippet_around(&withhold::text(text), 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_text_and_one_that_changes_length_in_lowercase_are_searched_alike() {
        assert_eq!(find_case_insensitive("Deploy The Fix", "the fix"), Some(7));
        assert_eq!(find_case_insensitive("Deploy The Fix", "é"), None);
        assert_eq!(find_case_insensitive("İİ The Fix", "the fix"), Some(5));
    }

    #[test]
    fn case_insensitive_find_reports_offsets_into_the_original_string() {
        // Direct unit coverage of the helper every search relies on.
        assert_eq!(find_case_insensitive("Hello World", "world"), Some(6));
        assert_eq!(find_case_insensitive("abc", "zzz"), None);
        assert_eq!(find_case_insensitive("abc", ""), None);

        // 'İ' is 2 bytes and lowercases to 3, so a naive lowercased-offset
        // would report 3 here instead of the correct 2.
        let s = "İX";
        assert_eq!(find_case_insensitive(s, "x"), Some(2));
        assert!(s.is_char_boundary(find_case_insensitive(s, "x").unwrap()));
    }
}
