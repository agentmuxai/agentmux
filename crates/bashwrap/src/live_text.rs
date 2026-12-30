// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/// What a drained line publishes to the live log: whether it opened with a `\r` (a spinner frame,
/// published without it), and its text as written, line break included. The pane joins chunks back
/// into lines, since a chunk may be a partial flush, so a missing break glues two lines together.
pub(crate) fn live_text(bytes: &[u8]) -> (bool, String) {
    let text = String::from_utf8_lossy(bytes);
    match text.strip_prefix('\r') {
        Some(frame) => (true, frame.to_owned()),
        None => (false, text.into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_line_break() {
        assert_eq!(live_text(b"total 8\n"), (false, "total 8\n".to_string()));
        assert_eq!(live_text(b"\n"), (false, "\n".to_string()), "a blank line stays");
        assert_eq!(live_text(b"Building"), (false, "Building".to_string()), "a partial flush has none to keep");
        assert_eq!(live_text(b"\rframe 2"), (true, "frame 2".to_string()));
    }

    /// Windows ends lines with "\r\n"; the reader makes them "\n" before a line is drained.
    #[test]
    fn gets_windows_line_ends_as_newlines() {
        for (read, live) in [(&b"total 8\r\n"[..], (false, "total 8\n")), (&b"\r 45%\r\n"[..], (true, " 45%\n"))] {
            let mut pending = read.to_vec();
            crate::held_lines::collapse_cr(&mut pending);
            assert_eq!(live_text(&pending), (live.0, live.1.to_string()));
        }
    }
}
