// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a viewing computer holds of a remote agent's conversation
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §4, D13): the host's lines
//! as its feed gave them, by their line number in the host's transcript, in memory only and at most [`RING_BYTES`].
//! Past that the oldest lines go; scrolling up reads them again from the host (`older`).
//!
//! Also the feed's own framing ([`SseParser`]): the host's server-sent events, read off the stream.

use std::collections::VecDeque;

/// The most a ring holds, in bytes of lines (D13).
pub const RING_BYTES: usize = 20 * 1024 * 1024;

/// One remote agent's lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ring {
    cap: usize,
    /// The host transcript's generation the lines belong to.
    gen: String,
    /// The line number of the first line held.
    from_line: u64,
    lines: VecDeque<String>,
    bytes: usize,
}

/// Why an append could not follow on from what the ring holds: the feed must start over from a snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    /// The host's transcript is another generation now.
    Gen,
    /// Lines are missing between what is held and what came.
    Missing,
}

impl Ring {
    pub fn new(cap: usize) -> Self {
        Self { cap, gen: String::new(), from_line: 0, lines: VecDeque::new(), bytes: 0 }
    }

    pub fn gen(&self) -> &str {
        &self.gen
    }

    /// The line number of the first line held.
    pub fn from_line(&self) -> u64 {
        self.from_line
    }

    /// The line number after the last line held.
    pub fn next_line(&self) -> u64 {
        self.from_line + self.lines.len() as u64
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Where the feed stands, as its `Last-Event-ID`: `gen:next line`. `None` before any snapshot.
    pub fn event_id(&self) -> Option<String> {
        (!self.gen.is_empty()).then(|| format!("{}:{}", self.gen, self.next_line()))
    }

    /// A snapshot: the ring holds these lines, from `from_line`, and nothing else.
    pub fn snapshot(&mut self, gen: &str, from_line: u64, lines: Vec<String>) {
        self.gen = gen.to_string();
        self.from_line = from_line;
        self.bytes = lines.iter().map(String::len).sum();
        self.lines = lines.into();
        self.trim_oldest();
    }

    /// Lines the feed appended, from `line`. Lines already held are skipped. Returns the line number of the first
    /// new one and how many there are.
    pub fn append(&mut self, gen: &str, line: u64, lines: Vec<String>) -> Result<(u64, usize), Gap> {
        // The first lines of a transcript the snapshot found empty name its generation.
        if self.gen.is_empty() && self.lines.is_empty() && self.from_line == 0 {
            self.gen = gen.to_string();
        }
        if gen != self.gen {
            return Err(Gap::Gen);
        }
        let next = self.next_line();
        if line > next {
            return Err(Gap::Missing);
        }
        let skip = ((next - line) as usize).min(lines.len());
        let new: Vec<String> = lines.into_iter().skip(skip).collect();
        let count = new.len();
        for l in new {
            self.bytes += l.len();
            self.lines.push_back(l);
        }
        self.trim_oldest();
        Ok((next, count))
    }

    /// An older page the host gave, ending just before the first line held (`before`): as much of it as fits, the
    /// newest of it first. Nothing when it doesn't end where the ring starts (a newer snapshot came meanwhile).
    /// Returns how many lines were added.
    pub fn older(&mut self, gen: &str, before: u64, lines: Vec<String>) -> usize {
        if gen != self.gen || before != self.from_line || lines.len() as u64 > before {
            return 0;
        }
        let mut added = 0;
        for l in lines.into_iter().rev() {
            if self.bytes + l.len() > self.cap {
                break;
            }
            self.bytes += l.len();
            self.lines.push_front(l);
            self.from_line -= 1;
            added += 1;
        }
        added
    }

    /// Up to `limit` held lines from line `offset` on (from the first held line when `offset` is before it), and
    /// the line number of the first one given.
    pub fn range(&self, offset: u64, limit: usize) -> (u64, Vec<String>) {
        let start = offset.max(self.from_line);
        let skip = (start - self.from_line) as usize;
        (start, self.lines.iter().skip(skip).take(limit).cloned().collect())
    }

    /// Drops the oldest lines past the cap (the newest is always kept, however long).
    fn trim_oldest(&mut self) {
        while self.bytes > self.cap && self.lines.len() > 1 {
            if let Some(l) = self.lines.pop_front() {
                self.bytes -= l.len();
                self.from_line += 1;
            }
        }
    }
}

/// One server-sent event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub name: String,
    pub id: Option<String>,
    pub data: String,
}

/// Reads server-sent events off a byte stream, chunk by chunk.
#[derive(Debug, Default)]
pub struct SseParser {
    buf: Vec<u8>,
    /// How much of `buf` is known to hold no event's end, so a long event isn't searched again from its start for
    /// every chunk.
    searched: usize,
}

/// The most an event may be before the stream is given up as broken (the host caps a frame well below it).
pub const MAX_EVENT_BYTES: usize = 8 * 1024 * 1024;

impl SseParser {
    /// The events `chunk` completes. `Err` when an event grows past [`MAX_EVENT_BYTES`].
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<SseEvent>, String> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        loop {
            // The end may straddle the last chunk's edge: search from one byte before where the last search ended.
            let from = self.searched.saturating_sub(1);
            let Some(at) = self.buf[from..].windows(2).position(|w| w == b"\n\n") else {
                self.searched = self.buf.len();
                break;
            };
            let end = from + at;
            // A finished event is held to the limit too, whatever chunks it came in.
            if end > MAX_EVENT_BYTES {
                return Err("the host sent an event too large to read".into());
            }
            self.searched = 0;
            let frame: Vec<u8> = self.buf.drain(..end + 2).collect();
            let frame = String::from_utf8_lossy(&frame);
            let (mut name, mut id, mut data) = (String::new(), None, Vec::new());
            for line in frame.lines() {
                if let Some(v) = line.strip_prefix("event:") {
                    name = v.trim_start().to_string();
                } else if let Some(v) = line.strip_prefix("id:") {
                    id = Some(v.trim_start().to_string());
                } else if let Some(v) = line.strip_prefix("data:") {
                    data.push(v.strip_prefix(' ').unwrap_or(v).to_string());
                }
            }
            // A comment (a heartbeat) or `retry:` alone is no event.
            if !name.is_empty() || !data.is_empty() {
                out.push(SseEvent { name: if name.is_empty() { "message".into() } else { name }, id, data: data.join("\n") });
            }
        }
        if self.buf.len() > MAX_EVENT_BYTES {
            return Err("the host sent an event too large to read".into());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(range: std::ops::Range<u64>) -> Vec<String> {
        range.map(|n| format!("{{\"n\":{n}}}")).collect()
    }

    #[test]
    fn appends_follow_on_skip_what_is_held_and_refuse_a_gap_or_another_generation() {
        let mut ring = Ring::new(RING_BYTES);
        assert_eq!(ring.event_id(), None);
        ring.snapshot("g1", 10, lines(10..13));
        assert_eq!((ring.from_line(), ring.next_line(), ring.event_id().as_deref()), (10, 13, Some("g1:13")));
        assert_eq!(ring.append("g1", 12, lines(12..15)), Ok((13, 2)), "line 12 was held");
        assert_eq!(ring.append("g1", 13, lines(13..15)), Ok((15, 0)), "all held already");
        assert_eq!(ring.append("g1", 16, lines(16..17)), Err(Gap::Missing));
        assert_eq!(ring.append("g2", 15, lines(15..16)), Err(Gap::Gen));
        assert_eq!(ring.range(0, 3), (10, lines(10..13)));
        assert_eq!(ring.range(14, 10), (14, lines(14..15)));
    }

    #[test]
    fn an_empty_transcript_takes_the_generation_of_its_first_lines() {
        let mut ring = Ring::new(RING_BYTES);
        ring.snapshot("", 0, Vec::new());
        assert_eq!(ring.append("g7", 0, lines(0..2)), Ok((0, 2)));
        assert_eq!(ring.event_id().as_deref(), Some("g7:2"));
    }

    #[test]
    fn past_the_cap_the_oldest_go_and_an_older_page_fills_back_only_what_fits() {
        let one = lines(0..1)[0].len();
        let mut ring = Ring::new(one * 3);
        ring.snapshot("g", 0, lines(0..2));
        ring.append("g", 2, lines(2..5)).unwrap();
        assert_eq!((ring.from_line(), ring.next_line()), (2, 5), "the two oldest went");
        assert!(ring.bytes() <= one * 3);
        assert_eq!(ring.older("g", 2, lines(0..2)), 0, "full: nothing fits");

        let mut ring = Ring::new(one * 4);
        ring.snapshot("g", 3, lines(3..5));
        assert_eq!(ring.older("g", 2, lines(0..2)), 0, "not where the ring starts");
        assert_eq!(ring.older("h", 3, lines(1..3)), 0, "another generation");
        assert_eq!(ring.older("g", 3, lines(0..3)), 2, "the newest two of the page fit");
        assert_eq!(ring.range(0, 10), (1, lines(1..5)));
    }

    #[test]
    fn events_are_read_across_chunks_and_heartbeats_are_not_events() {
        let mut p = SseParser::default();
        assert!(p.push(b"retry: 3000\n\n: hb\n\nevent: snap").unwrap().is_empty());
        let got = p.push(b"shot\nid: g:3\ndata: {\"a\":1}\n\nevent: reset\ndata: {}\n\n").unwrap();
        assert_eq!(
            got,
            [
                SseEvent { name: "snapshot".into(), id: Some("g:3".into()), data: "{\"a\":1}".into() },
                SseEvent { name: "reset".into(), id: None, data: "{}".into() },
            ]
        );
        // An event's end split across two chunks.
        assert!(p.push(b"event: status\ndata: {}\n").unwrap().is_empty());
        assert_eq!(p.push(b"\n").unwrap(), [SseEvent { name: "status".into(), id: None, data: "{}".into() }]);
        assert!(p.push(&vec![b'x'; MAX_EVENT_BYTES + 1]).is_err());

        // Just under the limit, then a chunk that both passes it and ends the event: still refused.
        let mut p = SseParser::default();
        let mut head = b"data: ".to_vec();
        head.resize(MAX_EVENT_BYTES - 8, b'x');
        assert!(p.push(&head).unwrap().is_empty());
        let mut tail = vec![b'x'; 32];
        tail.extend_from_slice(b"\n\n");
        assert!(p.push(&tail).is_err());
    }
}
