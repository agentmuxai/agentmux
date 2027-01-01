// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A value the store shows as withheld is taken from the provider's copy of **the same record**, so an import writes it
//! masked too. The list of values ([`withhold`]) is in memory, so it may not hold every value a stored line was masked
//! for.
//!
//! A provider record is the same record as a stored one when they share an id (`uuid`, message id, tool use id) or,
//! where the stored one has none, when it stands at the same position between two exactly matched records. A record with
//! an exact match of its own is never learned from. When it is not certain that a value is safe to take, or that an
//! import would then write it masked, the session is kept: nothing is imported and nothing is removed.

use std::collections::{BTreeSet, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

use super::provider::{items_of, record, result_text, Item, Matcher, Record, StoreIndex};
use super::withhold;

const DOUBT: &str = "a record may hold a value the store has withheld: the session is kept";

/// One block of a record, as it is compared with the other side's.
struct Part {
    kind: String,
    ids: Vec<String>,
    body: Value,
}

/// A stored block that shows a mark.
pub(super) struct Marked {
    part: Part,
    item: Item,
    /// Its position among the store's items.
    at: usize,
}

/// The ids that name a block: its tool use id, else its record's `uuid` and message id.
fn ids(v: &Value, tool: Option<&str>) -> Vec<String> {
    if let Some(tool) = tool {
        return vec![format!("tool:{tool}")];
    }
    let uuid = v.get("uuid").and_then(Value::as_str).map(|u| format!("uuid:{u}"));
    let message = v.pointer("/message/id").and_then(Value::as_str).map(|m| format!("message:{m}"));
    uuid.into_iter().chain(message).collect()
}

fn block_part(v: &Value, role: &str, b: &Value) -> Part {
    let get = |key: &str| b.get(key).cloned().unwrap_or(Value::Null);
    let id = |key: &str| b.get(key).and_then(Value::as_str).filter(|s| !s.is_empty());
    let (kind, tool, body) = match b.get("type").and_then(Value::as_str).unwrap_or("") {
        "text" => (format!("{role}-text"), None, get("text")),
        "thinking" => ("thinking".to_string(), None, get("thinking")),
        "tool_use" => ("tool_use".to_string(), id("id"), get("input")),
        "tool_result" => ("tool_result".to_string(), id("tool_use_id"), Value::String(result_text(&get("content")))),
        _ => ("block".to_string(), None, b.clone()),
    };
    Part { kind, ids: ids(v, tool), body }
}

/// The blocks of a record, one for each of its items, in the order of [`items_of`].
fn parts_of(v: &Value) -> Vec<Part> {
    let whole = |kind: String, body: Value| Part { kind, ids: ids(v, None), body };
    match v.get("type").and_then(Value::as_str).unwrap_or("") {
        role @ ("user" | "assistant") => match v.pointer("/message/content") {
            Some(Value::String(s)) if !s.is_empty() => vec![whole(format!("{role}-text"), Value::String(s.clone()))],
            Some(Value::Array(blocks)) => blocks.iter().map(|b| block_part(v, role, b)).collect(),
            _ => Vec::new(),
        },
        "summary" => v.get("summary").filter(|s| s.is_string()).map(|s| whole("summary".to_string(), s.clone())).into_iter().collect(),
        "system" => {
            let meta = v.get("compact_metadata").or_else(|| v.get("compactMetadata"));
            vec![whole("system".to_string(), json!({ "content": v.get("content"), "meta": meta }))]
        }
        _ => Vec::new(),
    }
}

fn has_mark(v: &Value) -> bool {
    match v {
        Value::String(s) => s.contains(withhold::MARK),
        Value::Array(a) => a.iter().any(has_mark),
        Value::Object(m) => m.values().any(has_mark),
        _ => false,
    }
}

/// The blocks of a stored record that show a mark; `base` is the store position of its first item.
pub(super) fn marked(v: &Value, base: usize) -> Vec<Marked> {
    let blocks = parts_of(v).into_iter().zip(items_of(v)).enumerate();
    blocks.filter(|(_, (part, _))| has_mark(&part.body)).map(|(i, (part, item))| Marked { part, item, at: base + i }).collect()
}

/// What stands in `theirs` where `stored` has its marks, when the two are otherwise the same text.
pub(super) fn under_marks<'a>(stored: &str, theirs: &'a str) -> Option<Vec<&'a str>> {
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

/// [`under_marks`] for every string of two values of one shape. `false` when they differ anywhere else.
fn values_under<'a>(stored: &Value, theirs: &'a Value, out: &mut Vec<&'a str>) -> bool {
    match (stored, theirs) {
        (Value::String(s), Value::String(t)) if s == t => true,
        (Value::String(s), Value::String(t)) => under_marks(s, t).map(|found| out.extend(found)).is_some(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(s, t)| values_under(s, t, out)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(k, s)| b.get(k).is_some_and(|t| values_under(s, t, out))),
        _ => stored == theirs,
    }
}

/// A key printed with its `BEGIN` and `END` lines.
fn is_key(value: &str) -> bool {
    let is = |line: Option<&str>, head: &str| line.map(str::trim).is_some_and(|l| l.starts_with(head) && l.ends_with("-----"));
    is(value.trim().lines().next(), "-----BEGIN ") && is(value.trim().lines().last(), "-----END ")
}

/// Whether text found under a mark can be taken for a withheld value: ordinary words cannot.
fn credible(value: &str) -> bool {
    value.len() >= withhold::MIN_LEN && !value.contains(withhold::MARK) && (!value.contains(char::is_whitespace) || is_key(value))
}

/// The values `theirs` holds where `stored` shows marks, when the two otherwise agree and every one is credible.
fn taken(stored: &Part, theirs: &Part) -> Option<Vec<String>> {
    let mut found = Vec::new();
    if !values_under(&stored.body, &theirs.body, &mut found) {
        return None;
    }
    found.retain(|v| *v != withhold::MARK);
    found.iter().all(|v| credible(v)).then(|| found.into_iter().map(str::to_string).collect())
}

/// Each line record of a file, as [`super::provider_end`] reads it. A line that is not UTF-8 is passed over: its file is
/// imported whole, and refused there if it holds a withheld value.
fn each_record(path: &Path, mut f: impl FnMut(Record) -> Result<(), String>) -> Result<(), String> {
    let mut reader = BufReader::new(std::fs::File::open(path).map_err(|e| e.to_string())?);
    let mut buf = Vec::new();
    let mut n = 0;
    loop {
        buf.clear();
        if reader.read_until(b'\n', &mut buf).map_err(|e| e.to_string())? == 0 {
            return Ok(());
        }
        n += 1;
        while matches!(buf.last(), Some(b'\n' | b'\r')) {
            buf.pop();
        }
        match std::str::from_utf8(&buf) {
            Ok(text) if !text.is_empty() => f(record(n, text))?,
            _ => {}
        }
    }
}

/// For each record of a file that has items, the store positions it matches at, when it does.
fn matched_positions(path: &Path, index: &StoreIndex) -> Result<Vec<Option<Vec<usize>>>, String> {
    let mut matcher = Matcher::new(index);
    let mut out = Vec::new();
    each_record(path, |r| {
        if !r.items.is_empty() {
            out.push(matcher.positions(&r));
        }
        Ok(())
    })?;
    Ok(out)
}

/// Whether record `here` of a file stands where the stored item `at` does: the record before it matched the item before,
/// and the record after it the item after.
fn between(matched: &[Option<Vec<usize>>], here: usize, at: usize) -> bool {
    let side = |i: Option<usize>| i.and_then(|i| matched.get(i)).and_then(Option::as_ref);
    let before = side(here.checked_sub(1)).and_then(|p| p.last());
    let after = side(Some(here + 1)).and_then(|p| p.first());
    before.is_some_and(|p| p + 1 == at) && after.is_some_and(|p| *p == at + 1)
}

/// What the records taken as the same as stored ones give.
#[derive(Default)]
struct Found {
    values: BTreeSet<String>,
    /// (the record's line, which of its items, the stored item it must read as).
    check: Vec<(String, usize, Item)>,
}

/// Take what one provider record shows under the marks of `open`, the stored blocks no record matches.
fn examine(r: &Record, matched: &[Option<Vec<usize>>], here: usize, open: &[&Marked], index: &StoreIndex, found: &mut Found) -> Result<(), String> {
    let Some(value) = r.value.as_ref() else { return Ok(()) };
    for (i, (part, item)) in parts_of(value).iter().zip(&r.items).enumerate() {
        if index.holds(item) {
            continue; // it has an exact match of its own
        }
        let kind: Vec<&&Marked> = open.iter().filter(|m| m.part.kind == part.kind).collect();
        let same: Vec<&&&Marked> = kind
            .iter()
            .filter(|m| m.part.ids.iter().any(|id| part.ids.contains(id)) || (m.part.ids.is_empty() && r.items.len() == 1 && between(matched, here, m.at)))
            .collect();
        if same.is_empty() {
            // A record that could be an unnamed stored one, with a value where its mark is, but not shown to be it.
            if kind.iter().any(|m| m.part.ids.is_empty() && taken(&m.part, part).is_some_and(|v| !v.is_empty())) {
                return Err(DOUBT.to_string());
            }
            continue;
        }
        let Some((stored, values)) = same.iter().find_map(|m| taken(&m.part, part).map(|v| (m, v))) else {
            return Err(DOUBT.to_string());
        };
        if !values.is_empty() {
            found.values.extend(values);
            found.check.push((r.line.clone(), i, stored.item));
        }
    }
    Ok(())
}

/// Tells apart two holdings of one session's values.
static HOLDINGS: AtomicU64 = AtomicU64::new(0);

/// Holds, until dropped, the values the store's marks show to stand in a session's line files.
pub(super) struct Learned(String);

impl Learned {
    fn holding(sid: &str, values: &BTreeSet<String>) -> Self {
        let owner = format!("session-end:{sid}:{}:", HOLDINGS.fetch_add(1, Ordering::Relaxed));
        for (i, value) in values.iter().enumerate() {
            withhold::hold(&format!("{owner}{i}"), value, None);
        }
        Self(owner)
    }
}

impl Drop for Learned {
    fn drop(&mut self) {
        withhold::release_prefix(&self.0);
    }
}

/// Hold the values the store's marks show to stand in the session's line records. An `Err` means the session is to be
/// kept as it is: a value may stand in a record that an import would write unmasked.
pub(super) fn learn(sid: &str, files: &[&Path], index: &StoreIndex) -> Result<Learned, String> {
    let mut found = Found::default();
    if !index.marked().is_empty() {
        let matched = files.iter().map(|f| matched_positions(f, index)).collect::<Result<Vec<_>, _>>()?;
        let accounted: HashSet<usize> = matched.iter().flatten().flatten().flatten().copied().collect();
        let open: Vec<&Marked> = index.marked().iter().filter(|m| !accounted.contains(&m.at)).collect();
        for (path, matched) in files.iter().zip(&matched).filter(|_| !open.is_empty()) {
            let mut here = 0;
            each_record(path, |r| {
                if r.items.is_empty() {
                    return Ok(());
                }
                here += 1;
                examine(&r, matched, here - 1, &open, index, &mut found)
            })?;
        }
    }
    let learned = Learned::holding(sid, &found.values);
    // Each record taken as the same must now read as the stored one, or an import could still write the value.
    if found.check.iter().any(|(line, i, item)| record(0, line).items.get(*i) != Some(item)) {
        return Err(DOUBT.to_string());
    }
    Ok(learned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_stands_under_each_mark_is_found_only_in_the_same_text() {
        assert_eq!(under_marks("key [withheld] and [withheld].", "key abc and def."), Some(vec!["abc", "def"]));
        assert_eq!(under_marks("token [withheld]", "token s3cret"), Some(vec!["s3cret"]));
        assert_eq!(under_marks("token [withheld]", "other s3cret"), None);
        assert_eq!(under_marks("no mark", "no mark at all"), None);
    }

    #[test]
    fn ordinary_words_are_not_taken_for_a_value_but_a_whole_key_is() {
        assert!(credible("s3cret-value-41c"));
        assert!(!credible("bucket limits are per agent") && !credible("short"));
        assert!(credible("-----BEGIN KEY-----\nabc\n-----END KEY-----"));
        assert!(!credible("-----BEGIN KEY-----\nabc and the rest"));
    }
}
