// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! A value the store shows as withheld is found again in a provider file, so an import writes it masked too. The list of
//! values ([`withhold`]) is in memory only, and after a restart it does not hold every value the store was masked for.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::Path;

use serde_json::Value;

use super::withhold;

/// How much text a stored string keeps around its marks to be looked for: less than this matches too much.
const MIN_LITERAL: usize = 6;

/// Every string in `v`.
pub(super) fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(a) => a.iter().for_each(|e| strings(e, out)),
        Value::Object(m) => m.values().for_each(|e| strings(e, out)),
        _ => {}
    }
}

/// Whether a stored string has a mark and says enough around it to be found again.
pub(super) fn telling(stored: &str) -> bool {
    stored.contains(withhold::MARK) && stored.replace(withhold::MARK, "").len() >= MIN_LITERAL
}

/// What stands in `theirs` where `stored` has its marks, when the two are otherwise the same text.
fn under_marks<'a>(stored: &str, theirs: &'a str) -> Option<Vec<&'a str>> {
    let mut literals = stored.split(withhold::MARK);
    let mut rest = theirs.strip_prefix(literals.next()?)?;
    let mut literals: Vec<&str> = literals.collect();
    let last = literals.pop()?;
    let mut found = Vec::new();
    for literal in literals {
        // Two marks with nothing between them can't be told apart.
        let at = rest.find(literal).filter(|_| !literal.is_empty())?;
        found.push(&rest[..at]);
        rest = &rest[at + literal.len()..];
    }
    found.push(rest.strip_suffix(last)?);
    Some(found)
}

/// Holds, until dropped, every value the store's marks show to stand in some provider lines.
pub(super) struct Learned(String);

impl Learned {
    /// `marked` are the stored strings with a mark ([`telling`]); `files` are line records; `owner` names this holding.
    pub(super) fn from_files(owner: String, files: &[&Path], marked: &[String]) -> Result<Self, String> {
        let mut values = BTreeSet::new();
        for path in files.iter().filter(|_| !marked.is_empty()) {
            let reader = BufReader::new(std::fs::File::open(path).map_err(|e| e.to_string())?);
            for line in reader.split(b'\n') {
                let line = line.map_err(|e| e.to_string())?;
                let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
                let mut theirs = Vec::new();
                strings(&v, &mut theirs);
                for their in theirs {
                    let found = marked.iter().filter_map(|stored| under_marks(stored, their)).flatten();
                    values.extend(found.filter(|v| v.len() >= withhold::MIN_LEN).map(str::to_string));
                }
            }
        }
        for (i, value) in values.iter().enumerate() {
            withhold::hold(&format!("{owner}{i}"), value, None);
        }
        Ok(Self(owner))
    }
}

impl Drop for Learned {
    fn drop(&mut self) {
        withhold::release_prefix(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_stands_under_each_mark_is_found_only_in_the_same_text() {
        assert_eq!(under_marks("key [withheld] and [withheld].", "key abc and def."), Some(vec!["abc", "def"]));
        assert_eq!(under_marks("token [withheld]", "token s3cret"), Some(vec!["s3cret"]));
        assert_eq!(under_marks("token [withheld]", "other s3cret"), None);
        assert_eq!(under_marks("no mark", "no mark"), None);
        assert!(!telling("[withheld]") && telling("token [withheld]"));
    }
}
