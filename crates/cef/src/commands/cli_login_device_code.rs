// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A device-code login (`grok login --device-auth`, `copilot login --device-code`) prints its sign-in URL, and a code the
// person confirms on that page: a few lines later (Grok), or on the URL's own line (Copilot). The login capture (cli_login.rs) reads the URL; this reads the code, so the page the host
// opens has the code filled in and nobody has to type one.

use agentmux_common::login_pty::strip_terminal_codes;
use tokio::sync::oneshot::{channel, Receiver, Sender};

/// Copilot prints the URL and the code together: "To authenticate, visit <url> and enter code ABCD-1234"; Pi's
/// `auth login --no-browser` prints "Open <url> and enter code: ABCD-1234".
const INLINE_PROMPT: &str = "enter code";

/// The code is on the line after one of these prompts (Grok Build, xai-grok-login `prompt_and_poll`).
const PROMPTS: [&str; 2] = ["Confirm this code in your browser:", "Then enter this code:"];

/// How long the capture waits for the code once it has the URL: Grok prints it a few lines later.
const WAIT_SECS: u64 = 3;

fn is_prompt(line: &str) -> bool {
    let clean = strip_terminal_codes(line).text;
    PROMPTS.iter().any(|p| clean.contains(p))
}

/// The code on `line`: capital letters, digits and hyphens, 4 to 32 of them (what Grok accepts from the server).
fn code_of(line: &str) -> Option<String> {
    let clean = strip_terminal_codes(line).text;
    let code = clean.trim();
    let shaped = (4..=32).contains(&code.len())
        && code.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-');
    shaped.then(|| code.to_string())
}

/// The code after "enter code " on `line`, when the URL and the code share a line (Copilot).
fn inline_code(line: &str) -> Option<String> {
    let clean = strip_terminal_codes(line).text;
    let after = clean[clean.find(INLINE_PROMPT)? + INLINE_PROMPT.len()..].trim_start_matches(':');
    code_of(after.split_whitespace().next()?.trim_end_matches(['.', ',']))
}

/// The sign-in URL with the code in it when the URL doesn't carry it: the page then opens with the code filled in.
/// Grok's own terminal UI does the same when the server sends no pre-filled URL.
fn url_with_user_code(url: &str, code: &str) -> String {
    if url.contains("user_code=") || url.contains(code) {
        return url.to_string();
    }
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}user_code={code}")
}

/// Reads a login's output line by line for its device code.
pub(super) struct DeviceCodeScan {
    tx: Option<Sender<Option<String>>>,
    awaiting: bool,
}

impl DeviceCodeScan {
    /// A scan for a login run with these args, and the receiver its code arrives on. Any other login gets a scan
    /// that never matches and no receiver.
    pub(super) fn for_login(login_args: &[String]) -> (Self, Option<Receiver<Option<String>>>) {
        if !login_args.iter().any(|a| matches!(a.as_str(), "--device-auth" | "--device-code" | "--no-browser")) {
            return (Self { tx: None, awaiting: false }, None);
        }
        let (tx, rx) = channel();
        (Self { tx: Some(tx), awaiting: false }, Some(rx))
    }

    /// Takes the next output line. True when it is the code, so the caller keeps it out of the host log.
    pub(super) fn feed(&mut self, line: &str) -> bool {
        if self.tx.is_none() {
            return false;
        }
        let code = if self.awaiting { code_of(line) } else { inline_code(line) };
        if !self.awaiting && code.is_none() {
            self.awaiting = is_prompt(line);
        }
        let Some(code) = code else { return false };
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(code));
        }
        true
    }
}

/// `url` with the code Grok printed after it, waiting a moment for it. The URL as it was when there is no code to
/// wait for (not a device-code login) or none comes.
pub(super) async fn with_captured_code(url: Option<String>, rx: Option<Receiver<Option<String>>>) -> Option<String> {
    let (Some(url), Some(rx)) = (url.as_ref(), rx) else { return url };
    let wait = std::time::Duration::from_secs(WAIT_SECS);
    match tokio::time::timeout(wait, rx).await.ok().and_then(|r| r.ok()).flatten() {
        Some(code) => Some(url_with_user_code(url, &code)),
        None => {
            tracing::warn!("run_cli_login_pty: no device code seen after the URL; the page will ask for it");
            Some(url.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn knows_the_two_prompts_grok_prints_before_its_code() {
        assert!(is_prompt("Confirm this code in your browser:"));
        assert!(is_prompt("\u{1b}[1mThen enter this code:\u{1b}[0m"));
        assert!(!is_prompt("Waiting for authorization..."));
    }

    #[test]
    fn reads_a_code_and_nothing_else_as_one() {
        assert_eq!(code_of("  ABCD-EFGH  \r\n").as_deref(), Some("ABCD-EFGH"));
        assert_eq!(code_of("\u{1b}[1m  WXYZ-1234\u{1b}[0m").as_deref(), Some("WXYZ-1234"));
        for not_a_code in [
            "",
            "   ",
            "abc",
            "Waiting for authorization...",
            "To sign in, open this URL in your browser:",
            "https://auth.x.ai/device",
            "abcd-efgh",
        ] {
            assert_eq!(code_of(not_a_code), None, "{not_a_code:?}");
        }
    }

    #[test]
    fn puts_the_code_in_a_url_that_lacks_it() {
        assert_eq!(url_with_user_code("https://auth.x.ai/device", "ABCD-EFGH"), "https://auth.x.ai/device?user_code=ABCD-EFGH");
        assert_eq!(
            url_with_user_code("https://auth.x.ai/device?client=1", "ABCD-EFGH"),
            "https://auth.x.ai/device?client=1&user_code=ABCD-EFGH"
        );
    }

    #[test]
    fn leaves_a_url_that_already_carries_the_code() {
        for url in [
            "https://auth.x.ai/device?user_code=ABCD-EFGH",
            "https://auth.x.ai/device/ABCD-EFGH",
            "https://auth.x.ai/device?code=ABCD-EFGH",
        ] {
            assert_eq!(url_with_user_code(url, "ABCD-EFGH"), url);
        }
    }

    #[test]
    fn reads_the_code_that_shares_a_line_with_the_url() {
        assert_eq!(
            inline_code("To authenticate, visit https://github.com/login/device and enter code 6E53-41CF").as_deref(),
            Some("6E53-41CF")
        );
        assert_eq!(inline_code("\u{1b}[1m... and enter code ABCD-1234.\u{1b}[0m").as_deref(), Some("ABCD-1234"));
        assert_eq!(
            inline_code("Open https://github.com/login/device and enter code: 6E53-41CF").as_deref(),
            Some("6E53-41CF")
        );
        assert_eq!(
            inline_code("Open https://auth.openai.com/codex/device and enter code: ABCD-12345").as_deref(),
            Some("ABCD-12345")
        );
        assert_eq!(inline_code("Waiting for authorization..."), None);
        assert_eq!(inline_code("and enter code please"), None);
    }

    #[test]
    fn a_device_code_login_takes_the_inline_code() {
        let (mut scan, rx) = DeviceCodeScan::for_login(&args(&["login", "--device-code"]));
        let mut rx = rx.expect("a device-code login has a receiver");
        assert!(!scan.feed("Waiting for authorization..."));
        assert!(scan.feed("To authenticate, visit https://github.com/login/device and enter code 6E53-41CF"));
        assert_eq!(rx.try_recv().ok().flatten().as_deref(), Some("6E53-41CF"));
    }

    #[test]
    fn a_pi_login_without_a_browser_takes_the_inline_code() {
        let (mut scan, rx) = DeviceCodeScan::for_login(&args(&["auth", "login", "--no-browser", "github-copilot"]));
        let mut rx = rx.expect("a login without a browser has a receiver");
        assert!(scan.feed("Open https://github.com/login/device and enter code: 6E53-41CF"));
        assert_eq!(rx.try_recv().ok().flatten().as_deref(), Some("6E53-41CF"));
    }

    #[test]
    fn only_a_device_auth_login_is_scanned() {
        let (mut scan, rx) = DeviceCodeScan::for_login(&args(&["login"]));
        assert!(rx.is_none());
        assert!(!scan.feed("Then enter this code:"));
        assert!(!scan.feed("ABCD-EFGH"));
    }

    #[test]
    fn finds_the_code_after_its_prompt_and_says_which_line_it_was() {
        let (mut scan, rx) = DeviceCodeScan::for_login(&args(&["login", "--device-auth"]));
        let mut rx = rx.expect("a device-auth login has a receiver");
        // A code-shaped line before the prompt is not the code.
        assert!(!scan.feed("WXYZ-0000"));
        assert!(!scan.feed("Confirm this code in your browser:"));
        assert!(!scan.feed(""));
        assert!(scan.feed("  ABCD-EFGH"));
        assert_eq!(rx.try_recv().ok().flatten().as_deref(), Some("ABCD-EFGH"));
        // Once it has the code, later lines are left alone.
        assert!(!scan.feed("ZZZZ-9999"));
    }

    #[tokio::test]
    async fn the_url_gets_the_code_when_it_comes_and_stays_as_it_was_when_none_does() {
        let url = || Some("https://auth.x.ai/device".to_string());
        let (tx, rx) = channel();
        tx.send(Some("ABCD-EFGH".to_string())).unwrap();
        assert_eq!(
            with_captured_code(url(), Some(rx)).await.as_deref(),
            Some("https://auth.x.ai/device?user_code=ABCD-EFGH")
        );
        let (tx, rx) = channel::<Option<String>>();
        drop(tx);
        assert_eq!(with_captured_code(url(), Some(rx)).await, url());
        // Not a device-code login, or no URL: nothing to wait for.
        assert_eq!(with_captured_code(url(), None).await, url());
        let (_tx, rx) = channel::<Option<String>>();
        assert_eq!(with_captured_code(None, Some(rx)).await, None);
    }
}
