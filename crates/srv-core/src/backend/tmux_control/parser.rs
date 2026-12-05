//! The streaming parser: bytes in, [`Event`]s out, any split of the stream.
//!
//! The protocol is line based. A command's answer is a block: `%begin time number flags`, the
//! lines of the answer, then `%end time number flags` or `%error time number flags`. Inside a
//! block every line is the answer's text, even one that reads like `%exit`, until a line that
//! ends with the closing guard carrying the same three numbers as the `%begin` (usually a line
//! of its own; after a last body line that has no line break, tmux writes it on that line).
//! Outside a block a line starting with `%` is a notification.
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
/// How much of the end of every line is kept: room for `%error`, a 20 digit time, a 20 digit
/// command number and the flags.
const TAIL_KEPT: usize = 64;

/// What is known of a line that went over the limit: its full length and its last bytes.
struct Cut {
    len: usize,
    tail: Vec<u8>,
}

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
    /// The last [`TAIL_KEPT`] bytes of the current line, kept when the middle is dropped.
    tail: Vec<u8>,
    block: Option<Block>,
    max_line: usize,
    max_body: usize,
}

#[derive(Debug)]
struct Block {
    time: u64,
    number: u64,
    flags: u32,
    /// The bytes that end the block, `%end time number flags`, and `%error ...` likewise.
    end_tail: Vec<u8>,
    error_tail: Vec<u8>,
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
            tail: Vec::new(),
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
        // The end of the line is kept too, whatever the limit: a closing guard that follows
        // the last body line directly sits there.
        self.tail
            .extend_from_slice(&part[part.len().saturating_sub(TAIL_KEPT)..]);
        if self.tail.len() > TAIL_KEPT {
            self.tail.drain(..self.tail.len() - TAIL_KEPT);
        }
    }

    fn end_line(&mut self, out: &mut Vec<Event>) {
        let mut line = std::mem::take(&mut self.line);
        let mut tail = std::mem::take(&mut self.tail);
        let full_len = std::mem::take(&mut self.line_len);
        let too_long = full_len > line.len();
        if line.last() == Some(&b'\r') && !too_long {
            line.pop();
        }
        if tail.last() == Some(&b'\r') {
            tail.pop();
        }
        let cut = too_long.then_some(Cut {
            len: full_len,
            tail,
        });
        self.handle(line, cut, out);
    }

    fn handle(&mut self, mut line: Vec<u8>, cut: Option<Cut>, out: &mut Vec<Event>) {
        if let Some(mut block) = self.block.take() {
            // A line over the limit is closed by the guard at the end of its tail: the text
            // before it is gone (the reply says it was cut).
            let seen = cut.as_ref().map_or(&line, |c| &c.tail);
            if let Some((status, before)) = closes(seen, &block) {
                if cut.is_some() {
                    block.add_line(&line, true, self.max_body);
                } else if before > 0 {
                    block.add_line(&line[..before], false, self.max_body);
                }
                out.push(Event::Reply(block.into_reply(status)));
                return;
            }
            block.add_line(&line, cut.is_some(), self.max_body);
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
        if let Some(cut) = cut {
            let start = line[..line.len().min(START_KEPT)].to_vec();
            out.push(Event::Notification(Notification::LineTooLong {
                len: cut.len,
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
    let flags = u32::try_from(flags).ok()?;
    Some(Block {
        time,
        number,
        flags,
        end_tail: tail("%end", time, number, flags),
        error_tail: tail("%error", time, number, flags),
        body: Vec::new(),
        lines: 0,
        truncated: false,
    })
}

/// `%end` or `%error` with the numbers of the open block, and how many bytes of the line come
/// before it. That is 0 for a line of its own. It is more when the body's last line has no line
/// break of its own: `capture-pane -p` of a pane whose bottom row holds text ends its text
/// without one, and tmux writes the guard right after it (recorded in
/// `fixtures/builders-C.raw`). The guard has to be the end of the line and carry the block's
/// own time, number and flags.
fn closes(line: &[u8], block: &Block) -> Option<(ReplyStatus, usize)> {
    for (status, tail) in [
        (ReplyStatus::Ok, &block.end_tail),
        (ReplyStatus::Error, &block.error_tail),
    ] {
        if let Some(before) = line.strip_suffix(tail.as_slice()) {
            return Some((status, before.len()));
        }
    }
    None
}

/// `%end 1796491965 283 1`, the line that closes a block opened with those numbers.
fn tail(word: &str, time: u64, number: u64, flags: u32) -> Vec<u8> {
    format!("{word} {time} {number} {flags}").into_bytes()
}

/// `time number flags`: three decimal numbers.
fn guard(s: &[u8]) -> Option<(u64, u64, u64)> {
    let mut parts = s.split(|&b| b == b' ');
    let time = parse_u64(parts.next()?)?;
    let number = parse_u64(parts.next()?)?;
    let flags = parse_u64(parts.next()?)?;
    parts.next().is_none().then_some((time, number, flags))
}
