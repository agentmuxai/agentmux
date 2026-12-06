// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A tmux version, as `tmux -V` prints it, and the two floors the spec sets (§3.3).

use std::fmt;

/// The oldest tmux the fallback (part 2) works with: `new-session -A`, `-L`, `prefix None`, `mouse`.
pub const FALLBACK_MIN: (u32, u32) = (2, 1);

/// The oldest tmux control mode (part 3) works with, for the reasons in §3.3.
pub const CONTROL_MIN: (u32, u32) = (3, 2);

/// A tmux version: `tmux 3.4`, `tmux 3.2a`, `tmux 3.5.1`, `tmux next-3.5`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    /// The patch after a second dot (`3.5.1`); `0` when the release has none.
    pub patch: u32,
    /// The letter some releases carry after the minor (`3.2a`).
    pub suffix: Option<char>,
}

impl Version {
    /// Read the whole of `tmux -V`'s output. `None` for anything that is not a version tmux
    /// prints, so a damaged line is reported rather than guessed at.
    pub fn parse(output: &str) -> Option<Version> {
        let text = output.trim();
        // A development build prints `tmux next-3.5`.
        let text = text.strip_prefix("tmux ")?;
        let text = text.strip_prefix("next-").unwrap_or(text);
        let mut rest = text;
        let major = take_digits(&mut rest)?;
        rest = rest.strip_prefix('.')?;
        let minor = take_digits(&mut rest)?;
        let mut patch = 0;
        let mut suffix = None;
        match rest.chars().next() {
            Some('.') => {
                rest = &rest[1..];
                patch = take_digits(&mut rest)?;
            }
            Some(c) if c.is_ascii_alphabetic() => {
                suffix = Some(c);
                rest = &rest[c.len_utf8()..];
                if let Some(tail) = rest.strip_prefix('.') {
                    rest = tail;
                    patch = take_digits(&mut rest)?;
                }
            }
            _ => {}
        }
        if !rest.is_empty() {
            return None;
        }
        Some(Version {
            major,
            minor,
            patch,
            suffix,
        })
    }

    /// Whether this version is at least `major.minor`; the suffix does not matter to a floor
    /// (`3.2a` meets 3.2).
    pub fn at_least(&self, major: u32, minor: u32) -> bool {
        (self.major, self.minor) >= (major, minor)
    }

    /// Whether the fallback (part 2) can use it.
    pub fn supports_fallback(&self) -> bool {
        self.at_least(FALLBACK_MIN.0, FALLBACK_MIN.1)
    }

    /// Whether control mode (part 3) can use it.
    pub fn supports_control_mode(&self) -> bool {
        self.at_least(CONTROL_MIN.0, CONTROL_MIN.1)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)?;
        if let Some(suffix) = self.suffix {
            write!(f, "{suffix}")?;
        }
        if self.patch > 0 {
            write!(f, ".{}", self.patch)?;
        }
        Ok(())
    }
}

fn take_digits(text: &mut &str) -> Option<u32> {
    let len = text.chars().take_while(|c| c.is_ascii_digit()).count();
    if len == 0 {
        return None;
    }
    let (digits, rest) = text.split_at(len);
    *text = rest;
    digits.parse().ok()
}
