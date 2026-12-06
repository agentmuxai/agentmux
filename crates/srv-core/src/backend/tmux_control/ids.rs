//! The three kinds of id tmux prints: `%3` (a pane), `@1` (a window) and `$0` (a session).

use std::fmt;
use std::str::FromStr;

macro_rules! tmux_id {
    ($(#[$doc:meta])* $name:ident, $sigil:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub u32);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($sigil, "{}"), self.0)
            }
        }

        impl FromStr for $name {
            type Err = IdError;

            fn from_str(s: &str) -> Result<Self, IdError> {
                Self::parse(s.as_bytes()).ok_or(IdError)
            }
        }

        impl $name {
            /// Reads `<sigil><digits>` from raw bytes; `None` for anything else (no sign, no
            /// spaces, at least one digit, fits a `u32`).
            pub fn parse(s: &[u8]) -> Option<Self> {
                let digits = s.strip_prefix($sigil.as_bytes())?;
                parse_u32(digits).map(Self)
            }
        }
    };
}

tmux_id!(
    /// A pane, `%N`.
    PaneId,
    "%"
);
tmux_id!(
    /// A window, `@N`.
    WindowId,
    "@"
);
tmux_id!(
    /// A session, `$N`.
    SessionId,
    "$"
);

/// The text was not an id of the kind asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdError;

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a tmux id")
    }
}

impl std::error::Error for IdError {}

/// Decimal digits only, at least one, no overflow.
pub(super) fn parse_u32(digits: &[u8]) -> Option<u32> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// Decimal digits only, at least one, no overflow.
pub(super) fn parse_u64(digits: &[u8]) -> Option<u64> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}
