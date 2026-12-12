// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The sign-in URL of a login run on plain pipes (`cli_login::run_cli_login`).
//!
//! The CLI may print it on either stream: Codex's "navigate to this URL" line goes to stderr. Both are read at the
//! same time. Read one after the other, a CLI that keeps stdout open and silent held the capture until its time ran
//! out, and the URL on stderr was never looked at ("no auth URL captured within 2s").

use agentmux_common::login_pty::extract_auth_url;
use tokio::io::{AsyncBufRead, Lines};

/// How many lines are looked at before giving up: a CLI that prints this much has not printed a URL to sign in with.
const MAX_LINES: usize = 60;

/// The next line of `stream`, or never once it has ended or failed (so the other stream keeps being read).
async fn next_line<R: AsyncBufRead + Unpin>(stream: &mut Option<Lines<R>>) -> String {
    if let Some(lines) = stream.as_mut() {
        if let Ok(Some(line)) = lines.next_line().await {
            return line;
        }
        *stream = None;
    }
    std::future::pending().await
}

/// The first sign-in URL either stream prints. The caller bounds the wait; this ends earlier only on a URL or when
/// `MAX_LINES` lines went by without one.
pub(super) async fn capture<A, B>(stdout: &mut Option<Lines<A>>, stderr: &mut Option<Lines<B>>) -> Option<String>
where
    A: AsyncBufRead + Unpin,
    B: AsyncBufRead + Unpin,
{
    for _ in 0..MAX_LINES {
        let line = tokio::select! {
            line = next_line(stdout) => line,
            line = next_line(stderr) => line,
        };
        if let Some(url) = extract_auth_url(&line) {
            return Some(url);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, BufReader};

    const URL_LINE: &str = "If your browser did not open, navigate to this URL to authenticate: https://auth.openai.com/oauth/authorize?client_id=x&state=y\n";

    fn lines(bytes: &'static [u8]) -> Option<Lines<BufReader<&'static [u8]>>> {
        Some(BufReader::new(bytes).lines())
    }

    #[tokio::test]
    async fn finds_a_url_on_stderr_while_stdout_stays_open_and_silent() {
        // The write half is kept, so stdout never reaches EOF and never prints.
        let (_keep_open, silent) = tokio::io::duplex(64);
        let mut stdout = Some(BufReader::new(silent).lines());
        let mut stderr = lines(URL_LINE.as_bytes());
        let got = tokio::time::timeout(std::time::Duration::from_secs(5), capture(&mut stdout, &mut stderr)).await;
        assert!(matches!(got, Ok(Some(ref u)) if u.starts_with("https://auth.openai.com/oauth/authorize")), "{got:?}");
    }

    #[tokio::test]
    async fn finds_a_url_on_stdout() {
        let mut stdout = lines(URL_LINE.as_bytes());
        let mut stderr: Option<Lines<BufReader<&[u8]>>> = None;
        assert!(capture(&mut stdout, &mut stderr).await.is_some());
    }

    #[tokio::test]
    async fn gives_up_after_many_lines_without_a_url() {
        let noise: &'static [u8] = Box::leak("starting\n".repeat(MAX_LINES + 5).into_boxed_str()).as_bytes();
        let mut stdout = lines(noise);
        let mut stderr: Option<Lines<BufReader<&[u8]>>> = None;
        assert_eq!(capture(&mut stdout, &mut stderr).await, None);
    }
}
