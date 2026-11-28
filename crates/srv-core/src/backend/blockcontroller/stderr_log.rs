// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The one place an agent CLI's stderr line is logged. A CLI's stderr can carry conversation text (an API error that
//! quotes the request, a tool's output), and no log level carries that
//! (`docs/specs/SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 3 row 10), so the log gets the block, the
//! source and the line's length. The line itself still goes to the failure classification and the resume
//! recovery, which read it where it is read.

/// Logs that a stderr line arrived from `source` ("persistent", "ACP agent", ...): at warn when `warn`, else info.
pub(crate) fn log_stderr_line(block_id: &str, source: &str, line: &str, warn: bool) {
    let line_len = line.len();
    if warn {
        tracing::warn!(block_id = %block_id, line_len, "{source} stderr");
    } else {
        tracing::info!(block_id = %block_id, line_len, "{source} stderr");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stderr_line_is_logged_by_length_never_by_text() {
        const MARKER: &str = "STDERR-MARKER-quoted-request-text";
        let line = format!("API Error: {MARKER}");
        for warn in [true, false] {
            let log = crate::test_support::captured_log(|| log_stderr_line("block-1", "persistent", &line, warn));
            assert!(log.contains("persistent stderr") && log.contains("block-1"), "{log}");
            assert!(log.contains(&format!("line_len={}", line.len())), "{log}");
            assert!(!log.contains(MARKER) && !log.contains("API Error"), "{log}");
        }
    }
}
