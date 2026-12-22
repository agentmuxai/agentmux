// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Takes members and items out of a JSON text and leaves every other byte as it was: the key order, the indentation
//! and the line endings a person's file has, which reading it into a value and writing it again would not keep.

use std::ops::Range;

/// One value of the text and where it stands.
pub(crate) struct Node {
    start: usize,
    end: usize,
    /// The first byte of the value: `{`, `[`, `"` or the first of a number or word.
    open: u8,
    text: Option<String>,
    parts: Vec<Part>,
}

/// A member of an object or an item of an array; `start` is where its key, or for an item its value, begins.
pub(crate) struct Part {
    pub(crate) key: Option<String>,
    start: usize,
    pub(crate) value: Node,
}

impl Node {
    pub(crate) fn is_object(&self) -> bool {
        self.open == b'{'
    }

    pub(crate) fn is_array(&self) -> bool {
        self.open == b'['
    }

    /// The text of a string value.
    pub(crate) fn as_str(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// The value of an object's `key` (the last, as a reader of the file takes it).
    pub(crate) fn member(&self, key: &str) -> Option<&Node> {
        self.parts.iter().rev().find(|p| p.key.as_deref() == Some(key)).map(|p| &p.value)
    }

    /// What stands between the braces or brackets.
    pub(crate) fn inside(&self) -> Range<usize> {
        self.start + 1..self.end - 1
    }
}

/// `text` as places, or `None` when it is not JSON, or is nested deeper than `serde_json` reads into a value (128).
pub(crate) fn read(text: &str) -> Option<Node> {
    // Read as a value first: that stops at a fixed depth, which keeps `value`'s recursion off the end of the stack.
    // (Skipping over the text, as `IgnoredAny` does, has no such limit.)
    serde_json::from_str::<serde_json::Value>(text).ok()?;
    Some(value(text, &mut 0))
}

/// Marks in `cuts` the parts of `node` that `gone` says to take out, with their commas. True when that is every part of
/// a node that has any: nothing is marked for them then, and the caller takes out the whole node.
pub(crate) fn sweep(node: &Node, cuts: &mut Vec<Range<usize>>, mut gone: impl FnMut(&Part, &mut Vec<Range<usize>>) -> bool) -> bool {
    let parts = &node.parts;
    let flags: Vec<bool> = parts.iter().map(|part| gone(part, cuts)).collect();
    let Some(last_kept) = flags.iter().rposition(|gone| !gone) else { return !flags.is_empty() };
    // Before the last one kept, a part goes with what parts it from the next; after it, with what parts it from the one before.
    for i in (0..last_kept).filter(|&i| flags[i]) {
        cuts.push(parts[i].start..parts[i + 1].start);
    }
    if last_kept + 1 < parts.len() {
        cuts.push(parts[last_kept].value.end..parts[parts.len() - 1].value.end);
    }
    false
}

/// `text` without the stretches in `cuts`, which don't overlap.
pub(crate) fn apply(text: &str, mut cuts: Vec<Range<usize>>) -> String {
    cuts.sort_by_key(|cut| std::cmp::Reverse(cut.start));
    let mut out = text.to_string();
    for cut in cuts {
        out.replace_range(cut, "");
    }
    out
}

fn skip_space(bytes: &[u8], at: &mut usize) {
    while matches!(bytes.get(*at), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        *at += 1;
    }
}

/// The string that opens at `at`, which is left after its closing quote.
fn string(text: &str, at: &mut usize) -> String {
    let bytes = text.as_bytes();
    let from = *at;
    *at += 1;
    while bytes[*at] != b'"' {
        *at += if bytes[*at] == b'\\' { 2 } else { 1 };
    }
    *at += 1;
    serde_json::from_str(&text[from..*at]).unwrap_or_default()
}

/// The value at `at`. `read` has read the text as JSON, so neither its shape nor its depth is checked again.
fn value(text: &str, at: &mut usize) -> Node {
    let bytes = text.as_bytes();
    skip_space(bytes, at);
    let start = *at;
    let mut node = Node { start, end: start, open: bytes[start], text: None, parts: Vec::new() };
    match node.open {
        b'{' | b'[' => {
            let close = if node.is_object() { b'}' } else { b']' };
            *at += 1;
            loop {
                skip_space(bytes, at);
                if bytes[*at] == close {
                    *at += 1;
                    break;
                }
                if bytes[*at] == b',' {
                    *at += 1;
                    continue;
                }
                let part_start = *at;
                let key = node.is_object().then(|| {
                    let key = string(text, at);
                    skip_space(bytes, at);
                    *at += 1; // the colon
                    key
                });
                let value = value(text, at);
                node.parts.push(Part { key, start: part_start, value });
            }
        }
        b'"' => node.text = Some(string(text, at)),
        _ => {
            while bytes.get(*at).is_some_and(|b| !matches!(b, b',' | b']' | b'}' | b' ' | b'\t' | b'\r' | b'\n')) {
                *at += 1;
            }
        }
    }
    node.end = *at;
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_nested_past_any_stack_is_refused_not_walked() {
        let deep = |n: usize| "[".repeat(n) + &"]".repeat(n);
        assert!(read(&deep(100_000)).is_none());
        assert!(read(&format!("{{\"a\":{}}}", deep(100_000))).is_none());
        assert!(read(&deep(100)).is_some());
    }
}
