// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The streamed text of an ACP harness, in the compact form.
//!
//! A harness that speaks the Agent Client Protocol (copilot, dsh, grok, pi, opencode, and Muse over its own session
//! protocol) streams a reply as one `session/update` notification per piece of it: `agent_message_chunk` for the reply,
//! `agent_thought_chunk` for its reasoning, each carrying `params.update.content.text`. The store keeps every one as a
//! line, so a chatty agent adds a hundred megabytes an hour of lines that say, a few words at a time, what one line can.
//!
//! The compact form joins a **run** of such lines into one: consecutive lines that are the same notification in every
//! respect but the text (the same method, session, kind, content type and every other field, equal as JSON values) become
//! the first line of the run with the text of all of them, concatenated exactly. Nothing else changes: a tool call, a
//! tool call update, a plan, a usage update, the answer to the prompt, a line of any other kind, and a chunk whose
//! envelope differs from its neighbour's are kept byte for byte, and they end the run. A line that is not JSON is not a chunk.
//!
//! What is kept is every character of the text, in order; what is not is where the harness cut the stream. The merged
//! line is a chunk like the ones it replaces, so a reader that appends chunks (the pane's translator, the usage and
//! audit readers) sees the same conversation.
//!
//! Pure: lines in, lines out. [`canonical`] is the check's own reading: both the old and the new lines, with every run
//! joined the same way, must be the same lines.

use serde_json::Value;

use super::compact::WindowEnd;

/// A line that is one piece of a streamed reply or of its reasoning.
struct Chunk {
    /// The line as JSON, with its text emptied: what two lines of one run must have in common.
    shape: Value,
    text: String,
}

/// The kinds of `sessionUpdate` that stream text.
const KINDS: [&str; 2] = ["agent_message_chunk", "agent_thought_chunk"];

/// The marks a line must contain to be worth parsing: a cheap look before the JSON is read.
pub const MARKS: [&str; 2] = ["\"agent_message_chunk\"", "\"agent_thought_chunk\""];

fn chunk_of(line: &str) -> Option<Chunk> {
    if !line.starts_with('{') || !MARKS.iter().any(|m| line.contains(m)) {
        return None;
    }
    let mut shape: Value = serde_json::from_str(line).ok()?;
    if shape.get("method").and_then(Value::as_str) != Some("session/update") {
        return None;
    }
    let update = shape.pointer_mut("/params/update")?;
    if !KINDS.contains(&update.get("sessionUpdate")?.as_str()?) {
        return None;
    }
    let content = update.get_mut("content")?.as_object_mut()?;
    if content.get("type")?.as_str()? != "text" {
        return None;
    }
    let text = content.get("text")?.as_str()?.to_string();
    content.insert("text".to_string(), Value::String(String::new()));
    Some(Chunk { shape, text })
}

/// The line a run of chunks becomes: the shape with the joined text.
fn joined(shape: &Value, text: String) -> String {
    let mut line = shape.clone();
    if let Some(content) = line.pointer_mut("/params/update/content").and_then(Value::as_object_mut) {
        content.insert("text".to_string(), Value::String(text));
    }
    // A withheld value can reach across pieces that were each clean: the joined line is masked as a whole.
    super::withhold::text_while_open(&line.to_string()).into_owned()
}

/// One run of two or more chunks: the lines `first..=last` of the window, and the line that stands for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub first: usize,
    pub last: usize,
    pub line: String,
}

/// Where the runs of `lines` are, and their joined lines, in order. Under [`WindowEnd::Open`] a run that reaches the last
/// line of the window is left as it is: more of it may come in the next window, where it is joined with what follows.
pub fn runs<S: AsRef<str>>(lines: &[S], end: WindowEnd) -> Vec<Run> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(head) = chunk_of(lines[i].as_ref()) else {
            i += 1;
            continue;
        };
        let (mut text, mut last) = (head.text, i);
        while let Some(next) = lines.get(last + 1).and_then(|l| chunk_of(l.as_ref())).filter(|c| c.shape == head.shape) {
            text.push_str(&next.text);
            last += 1;
        }
        let touches_end = last + 1 == lines.len();
        if last > i && !(end == WindowEnd::Open && touches_end) {
            out.push(Run { first: i, last, line: joined(&head.shape, text) });
        }
        i = last + 1;
    }
    out
}

/// `lines` with every run of two or more chunks joined, whether or not a plan did it: the one form a store's lines and
/// its old lines are compared in. A lone chunk, and every other line, stays as it is.
pub fn canonical<S: AsRef<str>>(lines: &[S]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].as_ref();
        let Some(head) = chunk_of(line) else {
            out.push(line.to_string());
            i += 1;
            continue;
        };
        let (mut text, mut last) = (head.text, i);
        while let Some(next) = lines.get(last + 1).and_then(|l| chunk_of(l.as_ref())).filter(|c| c.shape == head.shape) {
            text.push_str(&next.text);
            last += 1;
        }
        out.push(if last > i { joined(&head.shape, text) } else { line.to_string() });
        i = last + 1;
    }
    out
}

/// [`canonical`] over a stream of lines: every run of chunks is joined as it ends. Each line has a tag (where it is in its
/// file) and a run is tagged with its first line's. A line that is not text is passed on in its place. Used to compare a
/// copy with the store, which may have joined the same chunks in other windows.
#[derive(Default)]
pub struct Joiner {
    run: Option<Pending>,
}

struct Pending {
    shape: Value,
    text: String,
    first: String,
    tag: u64,
    count: usize,
}

impl Joiner {
    pub fn push(&mut self, tag: u64, line: &str, out: &mut dyn FnMut(u64, &[u8])) {
        let Some(chunk) = chunk_of(line) else {
            self.finish(out);
            return out(tag, line.as_bytes());
        };
        if let Some(run) = self.run.as_mut().filter(|r| r.shape == chunk.shape) {
            run.text.push_str(&chunk.text);
            run.count += 1;
            return;
        }
        self.finish(out);
        self.run = Some(Pending { shape: chunk.shape, text: chunk.text, first: line.to_string(), tag, count: 1 });
    }

    /// A line that is not valid text: it ends a run and is passed on as it is.
    pub fn pass(&mut self, tag: u64, line: &[u8], out: &mut dyn FnMut(u64, &[u8])) {
        self.finish(out);
        out(tag, line);
    }

    /// The run in progress, if any, is complete.
    pub fn finish(&mut self, out: &mut dyn FnMut(u64, &[u8])) {
        if let Some(run) = self.run.take() {
            let line = if run.count > 1 { joined(&run.shape, run.text) } else { run.first };
            out(run.tag, line.as_bytes());
        }
    }
}

/// How many chunk lines `lines` holds that a pass would join with a neighbour.
pub fn joinable<S: AsRef<str>>(lines: &[S]) -> usize {
    runs(lines, WindowEnd::Final).iter().map(|r| r.last - r.first + 1).sum()
}

#[cfg(test)]
#[path = "coalesce_tests.rs"]
mod tests;
