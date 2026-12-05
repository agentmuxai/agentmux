//! The streaming parser: bytes in, [`Event`]s out, any split of the stream.
//!
//! The protocol is line based. A command's answer is a block: `%begin time number flags`, the
//! lines of the answer, then `%end time number flags` or `%error time number flags`. Inside a
//! block every line is the answer's text, even one that reads like `%exit`, until a line that
//! closes it with the same three numbers as the `%begin`. Outside a block a line starting with
//! `%` is a notification.
//!
//! `tmux -CC` wraps the stream in a terminal control string: `ESC P 1000 p` before the first line
//! and `ESC \` after the last. The parser drops both. Lines end with `\n`, or `\r\n` on a pty.

use super::event::{Event, Notification, Reply, ReplyStatus};
use super::ids::parse_u64;
use super::notify::parse_notification;

/// The start of a `tmux -CC` stream.
const DCS_START: &[u8] = b"\x1bP1000p";
/// The end of a `tmux -CC` stream, the string terminator.
const DCS_END: &[u8] = b"\x1b\\";
/// How much of a line that was too long is kept to show.
const START_KEPT: usize = 64;

/// Default most bytes of one line. A pane's output is split by tmux into lines far below this.
pub const DEFAULT_MAX_LINE: usize = 4 << 20;
/// Default most bytes of one reply's body (a `capture-pane` of a big history).
pub const DEFAULT_MAX_BODY: usize = 64 << 20;

/// Reads the server's side of a control-mode session.
#[derive(Debug)]
pub struct Parser {
    /// The line being read, up to `max_line` bytes of it.
    line: Vec<u8>,
    /// Bytes of the current line seen in all, counting those dropped over the limit.
    line_len: usize,
    block: Option<Block>,
    max_line: usize,
    max_body: usize,
}

#[derive(Debug)]
struct Block {
    time: u64,
    number: u64,
    flags: u32,
    body: Vec<u8>,
    lines: usize,
    truncated: bool,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_MAX_LINE, DEFAULT_MAX_BODY)
    }

    /// A parser that keeps at most `max_line` bytes of a line and `max_body` of a reply's body;
    /// the rest is dropped and said so (`LineTooLong`, `Reply::truncated`).
    pub fn with_limits(max_line: usize, max_body: usize) -> Self {
        Self {
            line: Vec::new(),
            line_len: 0,
            block: None,
            max_line,
            max_body,
        }
    }

    /// Whether a reply block is open.
    pub fn in_reply(&self) -> bool {
        self.block.is_some()
    }

    /// Feeds bytes, as many or as few as arrived, and appends what they complete to `out`.
    pub fn feed(&mut self, mut bytes: &[u8], out: &mut Vec<Event>) {
        while let Some(i) = memchr::memchr(b'\n', bytes) {
            self.push(&bytes[..i]);
            self.end_line(out);
            bytes = &bytes[i + 1..];
        }
        self.push(bytes);
    }

    /// The stream ended: what is half read is handed out (a partial line is a line; an open
    /// reply ends as [`ReplyStatus::Incomplete`]).
    pub fn finish(&mut self, out: &mut Vec<Event>) {
        if self.line_len > 0 {
            self.end_line(out);
        }
        if let Some(b) = self.block.take() {
            out.push(Event::Reply(b.into_reply(ReplyStatus::Incomplete)));
        }
    }

    fn push(&mut self, part: &[u8]) {
        self.line_len += part.len();
        let room = self.max_line.saturating_sub(self.line.len());
        self.line.extend_from_slice(&part[..part.len().min(room)]);
    }

    fn end_line(&mut self, out: &mut Vec<Event>) {
        let mut line = std::mem::take(&mut self.line);
        let full_len = std::mem::take(&mut self.line_len);
        let too_long = full_len > line.len();
        if line.last() == Some(&b'\r') && !too_long {
            line.pop();
        }
        self.handle(line, too_long.then_some(full_len), out);
    }

    fn handle(&mut self, mut line: Vec<u8>, cut_from: Option<usize>, out: &mut Vec<Event>) {
        if let Some(mut block) = self.block.take() {
            if cut_from.is_none() {
                if let Some(status) = closes(&line, &block) {
                    out.push(Event::Reply(block.into_reply(status)));
                    return;
                }
            }
            block.add_line(&line, cut_from.is_some(), self.max_body);
            self.block = Some(block);
            return;
        }
        // The control string of `-CC` is only ever outside a reply.
        if let Some(rest) = line.strip_prefix(DCS_START) {
            line = rest.to_vec();
        }
        if line == DCS_END {
            return;
        }
        if let Some(len) = cut_from {
            let start = line[..line.len().min(START_KEPT)].to_vec();
            out.push(Event::Notification(Notification::LineTooLong {
                len,
                start,
            }));
            return;
        }
        if let Some(block) = open_block(&line) {
            self.block = Some(block);
        } else if line.first() == Some(&b'%') {
            out.push(Event::Notification(parse_notification(&line)));
        } else {
            out.push(Event::Stray(line));
        }
    }
}

impl Block {
    fn add_line(&mut self, line: &[u8], cut: bool, max_body: usize) {
        if self.body.len() + line.len() + 1 > max_body {
            self.truncated = true;
            return;
        }
        if self.lines > 0 {
            self.body.push(b'\n');
        }
        self.body.extend_from_slice(line);
        self.lines += 1;
        self.truncated |= cut;
    }

    fn into_reply(self, status: ReplyStatus) -> Reply {
        Reply {
            time: self.time,
            number: self.number,
            flags: self.flags,
            status,
            body: self.body,
            truncated: self.truncated,
        }
    }
}

/// `%begin time number flags` and nothing else on the line.
fn open_block(line: &[u8]) -> Option<Block> {
    let (time, number, flags) = guard(line.strip_prefix(b"%begin ")?)?;
    Some(Block {
        time,
        number,
        flags: u32::try_from(flags).ok()?,
        body: Vec::new(),
        lines: 0,
        truncated: false,
    })
}

/// `%end` or `%error` with the numbers of the open block.
fn closes(line: &[u8], block: &Block) -> Option<ReplyStatus> {
    let (status, rest) = if let Some(rest) = line.strip_prefix(b"%end ") {
        (ReplyStatus::Ok, rest)
    } else {
        (ReplyStatus::Error, line.strip_prefix(b"%error ")?)
    };
    let (time, number, flags) = guard(rest)?;
    let same = time == block.time && number == block.number && flags == u64::from(block.flags);
    same.then_some(status)
}

/// `time number flags`: three decimal numbers.
fn guard(s: &[u8]) -> Option<(u64, u64, u64)> {
    let mut parts = s.split(|&b| b == b' ');
    let time = parse_u64(parts.next()?)?;
    let number = parse_u64(parts.next()?)?;
    let flags = parse_u64(parts.next()?)?;
    parts.next().is_none().then_some((time, number, flags))
}
