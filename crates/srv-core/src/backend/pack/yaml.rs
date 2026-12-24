// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The YAML a `pack.yaml` is written in: one document of mappings, lists and text. What two readers could read
//! differently (a key set twice, an anchor, an alias, a tag, a second document) is refused, so this reads the
//! events of the file rather than a finished value, which would have resolved them already.

use saphyr_parser::{Event, Parser, ScalarStyle, ScanError, Span};

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// Text as written. `quoted` is false for a bare word, which may also read as a number, a yes/no or nothing.
    Text { value: String, quoted: bool },
    List(Vec<Node>),
    Map(Vec<(String, Node)>),
}

/// Deeper than any manifest goes; a stop for a file built to nest without end.
const MAX_DEPTH: usize = 16;

const ANCHOR: &str = "uses an anchor or an alias (& or *), which a pack.yaml may not";
const TAG: &str = "uses a tag (!), which a pack.yaml may not";

pub fn parse(text: &str) -> Result<Node, String> {
    let mut events = Parser::new_from_str(text.strip_prefix('\u{feff}').unwrap_or(text));
    if !matches!(next(&mut events)?, Event::StreamStart) {
        return Err("isn't YAML this reads".to_string());
    }
    match next(&mut events)? {
        Event::StreamEnd => return Err("is empty".to_string()),
        Event::DocumentStart(_) => {}
        _ => return Err("isn't YAML this reads".to_string()),
    }
    let first = next(&mut events)?;
    let root = node(first, &mut events, 0)?;
    if !matches!(next(&mut events)?, Event::DocumentEnd) {
        return Err("isn't YAML this reads".to_string());
    }
    match next(&mut events)? {
        Event::StreamEnd => Ok(root),
        _ => Err("holds more than one document".to_string()),
    }
}

fn next<'a>(events: &mut impl Iterator<Item = Result<(Event<'a>, Span), ScanError>>) -> Result<Event<'a>, String> {
    match events.next() {
        Some(Ok((event, _))) => Ok(event),
        Some(Err(e)) => Err(format!("isn't YAML this reads: {e}")),
        None => Err("ends before it is finished".to_string()),
    }
}

fn node<'a>(event: Event<'a>, events: &mut impl Iterator<Item = Result<(Event<'a>, Span), ScanError>>, depth: usize) -> Result<Node, String> {
    if depth > MAX_DEPTH {
        return Err("nests too deeply".to_string());
    }
    match event {
        Event::Alias(_) => Err(ANCHOR.to_string()),
        Event::Scalar(value, style, anchor, tag) => {
            plain_node(anchor, tag.is_some())?;
            Ok(Node::Text { value: value.into_owned(), quoted: !matches!(style, ScalarStyle::Plain) })
        }
        Event::SequenceStart(anchor, tag) => {
            plain_node(anchor, tag.is_some())?;
            let mut items = Vec::new();
            loop {
                let event = next(events)?;
                if matches!(event, Event::SequenceEnd) {
                    return Ok(Node::List(items));
                }
                items.push(node(event, events, depth + 1)?);
            }
        }
        Event::MappingStart(anchor, tag) => {
            plain_node(anchor, tag.is_some())?;
            let mut entries: Vec<(String, Node)> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            loop {
                let event = next(events)?;
                if matches!(event, Event::MappingEnd) {
                    return Ok(Node::Map(entries));
                }
                let Node::Text { value: key, .. } = node(event, events, depth + 1)? else {
                    return Err("has a key that isn't text".to_string());
                };
                if !seen.insert(key.clone()) {
                    return Err(format!("sets {key:?} twice"));
                }
                let first = next(events)?;
                let value = node(first, events, depth + 1)?;
                entries.push((key, value));
            }
        }
        _ => Err("isn't YAML this reads".to_string()),
    }
}

/// An anchor's id is 0 when there is none.
fn plain_node(anchor: usize, tagged: bool) -> Result<(), String> {
    if anchor != 0 {
        return Err(ANCHOR.to_string());
    }
    if tagged {
        return Err(TAG.to_string());
    }
    Ok(())
}
