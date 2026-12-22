// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The map a swap leaves in `output.consol`, and what reads it: how a position in the old file
//! (a counted line, or a byte) is the same position in the new one
//! (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 9).
//!
//! A swap drops only fragment lines and blank lines, writes interrupted lines in place of
//! fragments and copies everything else as it was, so the whole change is a list of runs: where a
//! run of old lines (or bytes) stood, how many there were, and how many take their place. Inside a
//! kept line a position moves exactly; inside a run it moves to where the run started, so a reader
//! that was in the middle of dropped fragments sees the interrupted line, or the next kept line,
//! and never a piece of a line.

use serde_json::{json, Value};

use crate::backend::storage::filestore::FileStore;

/// The file the swaps are recorded in.
pub const CONSOL: &str = "output.consol";

/// A run of counted old lines the compact form dropped, and what stands in their place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    /// The first dropped line, as a counted line number of the old file.
    pub old_line: u64,
    pub dropped: u64,
    /// Lines written after the run in place of its fragments (interrupted replies).
    pub synthesized: u64,
}

/// The same run in bytes, which also holds the blank lines that were not carried over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRun {
    pub old_at: i64,
    pub old_len: i64,
    /// Bytes written in its place.
    pub new_len: i64,
}

/// One swap's map: from the file of generation `gen_before` to the file of `gen_after`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Map {
    pub gen_before: String,
    pub gen_after: String,
    pub runs: Vec<Run>,
    pub byte_runs: Vec<ByteRun>,
}

impl Map {
    /// The map line as it is written to `output.consol`.
    pub fn to_json(&self) -> Value {
        let runs: Vec<[u64; 3]> = self.runs.iter().map(|r| [r.old_line, r.dropped, r.synthesized]).collect();
        let bytes: Vec<[i64; 3]> = self.byte_runs.iter().map(|r| [r.old_at, r.old_len, r.new_len]).collect();
        json!({ "k": "map", "gen_before": self.gen_before, "gen_after": self.gen_after, "runs": runs, "bytes": bytes })
    }

    /// A map line of `output.consol`; `None` for any other line or one that does not parse.
    pub fn from_json(v: &Value) -> Option<Self> {
        if v.get("k").and_then(Value::as_str) != Some("map") {
            return None;
        }
        let triples = |key: &str| -> Option<Vec<[i64; 3]>> {
            v.get(key)?.as_array()?.iter().map(|t| {
                let t = t.as_array()?;
                Some([t.first()?.as_i64()?, t.get(1)?.as_i64()?, t.get(2)?.as_i64()?])
            }).collect()
        };
        Some(Self {
            gen_before: v.get("gen_before")?.as_str()?.to_string(),
            gen_after: v.get("gen_after")?.as_str()?.to_string(),
            runs: triples("runs")?.into_iter().map(|[a, b, c]| Run { old_line: a as u64, dropped: b as u64, synthesized: c as u64 }).collect(),
            byte_runs: triples("bytes").unwrap_or_default().into_iter().map(|[a, b, c]| ByteRun { old_at: a, old_len: b, new_len: c }).collect(),
        })
    }

    /// Where counted line `old` of the old file is in the new one (a position counts the lines before
    /// it, so a line count translates the same way).
    pub fn line(&self, old: u64) -> u64 {
        let mut delta: i64 = 0;
        for r in &self.runs {
            if r.old_line + r.dropped <= old {
                delta += r.synthesized as i64 - r.dropped as i64;
            } else {
                if r.old_line < old {
                    // Inside the run: where it started.
                    return (r.old_line as i64 + delta).max(0) as u64;
                }
                break;
            }
        }
        (old as i64 + delta).max(0) as u64
    }

    /// Where byte `old` of the old file is in the new one.
    pub fn byte(&self, old: i64) -> i64 {
        let mut delta: i64 = 0;
        for r in &self.byte_runs {
            if r.old_at + r.old_len <= old {
                delta += r.new_len - r.old_len;
            } else {
                if r.old_at < old {
                    return r.old_at + delta;
                }
                break;
            }
        }
        (old + delta).max(0)
    }
}

/// The swaps recorded for `zone`, oldest first. A line that is not a map is skipped. Empty when there
/// are none or the record cannot be read.
pub fn maps(fs: &FileStore, zone: &str) -> Vec<Map> {
    let Ok(Some(state)) = fs.line_state(zone, CONSOL) else { return Vec::new() };
    let Ok(raw) = fs.read_bytes_db(zone, CONSOL, 0, state.size) else { return Vec::new() };
    parse_maps(&raw)
}

/// The swaps in `raw`, the content of an `output.consol`, oldest first.
pub fn parse_maps(raw: &[u8]) -> Vec<Map> {
    String::from_utf8_lossy(raw).lines().filter(|l| l.contains("\"k\":\"map\"")).filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| Map::from_json(&v)).collect()
}

/// The swaps that took the file from generation `from` to `to`, in order, or `None` when the record
/// does not hold an unbroken chain (a swap too old to be kept, or a rewrite that was no swap).
pub fn chain(all: &[Map], from: &str, to: &str) -> Option<Vec<Map>> {
    let mut out = Vec::new();
    let mut at = from.to_string();
    while at != to {
        let next = all.iter().find(|m| m.gen_before == at)?;
        at = next.gen_after.clone();
        out.push(next.clone());
        if out.len() > 64 {
            return None;
        }
    }
    Some(out)
}

/// A counted line number of the file of generation `from`, in the file of generation `to`.
pub fn translate_line(all: &[Map], from: &str, to: &str, line: u64) -> Option<u64> {
    Some(chain(all, from, to)?.iter().fold(line, |l, m| m.line(l)))
}

/// A byte offset of the file of generation `from`, in the file of generation `to`.
pub fn translate_byte(all: &[Map], from: &str, to: &str, byte: i64) -> Option<i64> {
    Some(chain(all, from, to)?.iter().fold(byte, |b, m| m.byte(b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(gen_before: &str, gen_after: &str) -> Map {
        Map {
            gen_before: gen_before.into(),
            gen_after: gen_after.into(),
            // Lines 2 to 4 dropped (three fragments), then lines 10 to 11 dropped and one interrupted line in their place.
            runs: vec![Run { old_line: 2, dropped: 3, synthesized: 0 }, Run { old_line: 10, dropped: 2, synthesized: 1 }],
            // 100 bytes at 20 dropped; 40 bytes at 200 replaced by 25.
            byte_runs: vec![ByteRun { old_at: 20, old_len: 100, new_len: 0 }, ByteRun { old_at: 200, old_len: 40, new_len: 25 }],
        }
    }

    #[test]
    fn a_kept_line_moves_exactly_and_a_dropped_one_goes_to_where_its_run_began() {
        let m = map("a", "b");
        assert_eq!([0, 1, 2].map(|l| m.line(l)), [0, 1, 2], "before the first run");
        assert_eq!(m.line(3), 2, "inside a run: where it began");
        assert_eq!(m.line(4), 2);
        assert_eq!(m.line(5), 2, "the first line after the run");
        assert_eq!(m.line(9), 6);
        assert_eq!(m.line(10), 7, "the start of the second run");
        assert_eq!(m.line(11), 7, "inside it");
        assert_eq!(m.line(12), 8, "after it: two dropped, one written");
        assert_eq!(m.line(20), 16);
        assert_eq!([20, 120, 119, 121, 200, 240, 300].map(|b| m.byte(b)), [20, 20, 20, 21, 100, 125, 185]);
    }

    #[test]
    fn a_map_survives_its_json_and_other_lines_are_not_maps() {
        let m = map("a", "b");
        assert_eq!(Map::from_json(&m.to_json()), Some(m));
        assert_eq!(Map::from_json(&json!({ "k": "done", "gen_before": "a" })), None);
        assert_eq!(Map::from_json(&json!({ "k": "map", "gen_before": "a", "gen_after": "b", "runs": [[1, 2]] })), None, "a short triple is no map");
    }

    #[test]
    fn positions_cross_several_swaps_and_a_broken_chain_is_not_guessed() {
        let all = [map("a", "b"), map("b", "c")];
        assert_eq!(translate_line(&all, "a", "a", 12), Some(12), "the same file: no change");
        assert_eq!(translate_line(&all, "a", "b", 12), Some(8));
        assert_eq!(translate_line(&all, "a", "c", 20), Some(map("a", "b").line(map("a", "b").line(20))));
        assert_eq!(translate_line(&all, "z", "c", 5), None);
        assert_eq!(translate_line(&all[1..], "a", "c", 5), None, "a swap in the chain is missing");
        assert_eq!(translate_byte(&all, "b", "c", 300), Some(map("b", "c").byte(300)));
    }
}
