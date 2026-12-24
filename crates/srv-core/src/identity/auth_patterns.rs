// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Per-provider stdout/stderr pattern matchers for the pre-launch
//! OAuth flow. The `auth login` subprocess of each CLI provider
//! emits an OAuth URL (or device code) to stdout/stderr in a slightly
//! different shape. This module knows how to extract them.
//!
//! See `docs/specs/SPEC_PRE_LAUNCH_OAUTH_FLOW_2026_05_14.md` §4.

/// What a pattern matcher extracted from a single line of provider output.
#[derive(Debug, Clone, PartialEq)]
pub enum AuthPatternMatch {
    /// CLI emitted an OAuth URL the user should open in a browser.
    OAuthUrl(String),
    /// CLI emitted a device-code pair (GitHub Copilot style).
    DeviceCode {
        /// The pairing code the user types into the verification URL.
        code: String,
        /// Where the user goes to enter the code.
        verification_url: String,
    },
    /// CLI emitted a "logged in as <email>" line. Used to know we're
    /// done and to populate the bundle's display name.
    LoginSuccess { email: Option<String> },
}

/// Try every pattern for the given provider against a single line of
/// captured output. Returns the FIRST match found — patterns are
/// listed by descending specificity in `patterns_for(provider_id)`.
pub fn match_line(provider_id: &str, line: &str) -> Option<AuthPatternMatch> {
    // Terminal codes (colours, OSC-8 hyperlinks) come out first.
    let t = agentmux_common::login_pty::strip_terminal_codes(line);
    let from_text = match_clean_line(provider_id, &t.text);
    // A device code, a success or a failure is only in the visible text:
    // it wins (Copilot prints "visit <link> and enter code ABCD-1234").
    if from_text.as_ref().is_some_and(|m| !matches!(m, AuthPatternMatch::OAuthUrl(_))) {
        return from_text;
    }
    // For a URL, a link's target beats the visible text, which a PTY can wrap.
    t.link_uris
        .iter()
        .find_map(|uri| match match_clean_line(provider_id, uri) {
            Some(url @ AuthPatternMatch::OAuthUrl(_)) => Some(url),
            _ => None,
        })
        .or(from_text)
}

/// [`match_line`] on a line with no terminal codes in it.
fn match_clean_line(provider_id: &str, line: &str) -> Option<AuthPatternMatch> {
    for matcher in patterns_for(provider_id) {
        if let Some(m) = matcher(line) {
            return Some(m);
        }
    }
    // Universal fallback — any oauth-ish https URL gets surfaced for
    // user paste-back if the specific matcher missed it. Skipped
    // entirely for API-key providers because their onboarding output
    // ("get your key at https://.../auth") would otherwise be
    // mis-classified as OAuth and drive the wrong UI branch.
    // (reagent P1 + codex P2 on PR #840.)
    if is_api_key_provider(provider_id) {
        return None;
    }
    if let Some(url) = extract_first_https_url(line) {
        if looks_like_oauth_url(&url) {
            return Some(AuthPatternMatch::OAuthUrl(url));
        }
    }
    None
}

/// A harness whose sign-in links are read only by its own matchers, never by the universal fallback: Pi (other
/// companies' sign-ins, most of which are not allowed in it) and Hermes (the Nous Portal only).
fn is_api_key_provider(provider_id: &str) -> bool {
    matches!(provider_id, "pi" | "hermes")
}

type LineMatcher = fn(&str) -> Option<AuthPatternMatch>;

fn patterns_for(provider_id: &str) -> &'static [LineMatcher] {
    match provider_id {
        "claude" => &[match_claude_url, match_logged_in_as],
        "codex" => &[match_codex_device_code, match_codex_url, match_logged_in_as],
        "gemini" => &[match_gemini_url, match_logged_in_as],
        "copilot" => &[match_copilot_device_code, match_logged_in_as],
        // The device code is on the line after a prompt, so the session pairs it
        // with the URL. A code-shaped line on its own is not the code.
        "grok" => &[match_grok_url, match_logged_in_as],
        // API-key providers don't OAuth — these patterns never match.
        // Listed here so the dispatch is exhaustive and adding a new
        // provider always lands a code edit in this table.
        // Pi fronts other companies' sign-ins. Only ChatGPT's (OpenAI's host) is read: an OAuth link, or without a
        // browser a link and a code on one line. Any other link it prints is not read as OAuth, and neither is
        // another vendor's (`is_api_key_provider`, `PI_SIGN_IN_HOST`).
        "pi" => &[match_pi_device_code, match_pi_url],
        // `hermes auth add nous --no-browser`: the link (with the code in it) on one line, the code on the next.
        "hermes" => &[match_hermes_device_code, match_hermes_url],
        _ => &[],
    }
}

// ────────────────────────────────────────────────────────────────────
// Per-provider matchers
// ────────────────────────────────────────────────────────────────────

fn match_claude_url(line: &str) -> Option<AuthPatternMatch> {
    // Claude Code emits something like:
    //   "Open this URL in your browser to authorize:"
    //   "https://claude.com/cai/oauth/authorize?code=true&client_id=..."
    // (earlier versions: "https://console.anthropic.com/oauth/authorize?...").
    if let Some(url) = extract_first_https_url(line) {
        if url.contains("claude.com/cai/oauth")
            || url.contains("claude.ai/oauth")
            || url.contains("anthropic.com/oauth")
            || url.contains("console.anthropic.com")
        {
            return Some(AuthPatternMatch::OAuthUrl(url));
        }
    }
    None
}

fn match_codex_url(line: &str) -> Option<AuthPatternMatch> {
    if let Some(url) = extract_first_https_url(line) {
        if url.contains("auth.openai.com")
            || url.contains("platform.openai.com")
            || url.contains("openai.com/oauth")
        {
            return Some(AuthPatternMatch::OAuthUrl(url));
        }
    }
    None
}

/// `codex login --device-auth` prints the verification link on one line and the one-time code on a
/// line of its own ("RC63-52E85"). The code line stands alone, so only a line that is exactly a
/// code matches; the link is the one captured before it (`AuthSessionManager::record_line`).
fn match_codex_device_code(line: &str) -> Option<AuthPatternMatch> {
    let code = line.trim();
    let (head, tail) = code.split_once('-')?;
    let part = |s: &str, len: std::ops::RangeInclusive<usize>| len.contains(&s.len()) && s.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    (part(head, 4..=5) && part(tail, 4..=6)).then(|| AuthPatternMatch::DeviceCode { code: code.to_string(), verification_url: String::new() })
}

fn match_gemini_url(line: &str) -> Option<AuthPatternMatch> {
    if let Some(url) = extract_first_https_url(line) {
        if url.contains("accounts.google.com") || url.contains("oauth2.googleapis.com") {
            return Some(AuthPatternMatch::OAuthUrl(url));
        }
    }
    None
}

fn match_grok_url(line: &str) -> Option<AuthPatternMatch> {
    let url = extract_first_https_url(line)?;
    url.contains("auth.x.ai").then(|| AuthPatternMatch::OAuthUrl(url))
}

/// Grok prints one of these, then the device code on a later line (`grok login --device-auth`).
pub(crate) fn grok_device_prompt(line: &str) -> bool {
    agentmux_common::login_pty::is_device_code_prompt(line)
}

/// The code on `line`: capitals, digits and hyphens, 4 to 32 of them. The whole line, not a token inside prose.
pub(crate) fn grok_device_code(line: &str) -> Option<String> {
    agentmux_common::login_pty::device_code_line(line)
}

pub(crate) use agentmux_common::login_pty::url_with_user_code;

fn match_copilot_device_code(line: &str) -> Option<AuthPatternMatch> {
    // GitHub device flow output:
    //   "! First copy your one-time code: XXXX-YYYY"
    //   "Then press Enter to open github.com in your browser..."
    //   or
    //   "Please visit https://github.com/login/device and enter code XXXX-YYYY"
    let line_low = line.to_lowercase();
    let mentions_device = line_low.contains("github.com/login/device")
        || line_low.contains("one-time code")
        || line_low.contains("enter code");
    if !mentions_device {
        return None;
    }
    let code = extract_device_code(line);
    if let Some(code) = code {
        // The URL is constant for GitHub device flow.
        return Some(AuthPatternMatch::DeviceCode {
            code,
            verification_url: "https://github.com/login/device".to_string(),
        });
    }
    None
}

/// Whether `url` is on exactly the host `host` (no other host, no user-info trick such as `https://host@other/`).
fn has_host(url: &str, host: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|h| h.eq_ignore_ascii_case(host))
}

/// The only host whose sign-in link a Pi sign-in shows. A third-party harness gets a vendor's subscription sign-in
/// only where that vendor allows it (OpenAI, for ChatGPT plan use in an open-source local app). Anthropic does not
/// allow a Claude subscription in a harness other than Claude Code, and GitHub names OpenCode, not Pi, for Copilot:
/// a link from any other host is not shown as a sign-in, whatever Pi prints.
const PI_SIGN_IN_HOST: &str = "auth.openai.com";

/// The only host whose link a Hermes sign-in shows: the Nous Portal, Hermes's own maker. Hermes can also sign in to
/// other vendors' subscriptions (xAI's, for one) that those vendors do not name Hermes for; AgentMux shows none.
const HERMES_SIGN_IN_HOST: &str = "portal.nousresearch.com";

/// `pi auth login openai-codex --no-browser` prints
/// "Open https://auth.openai.com/codex/device and enter code: ABCD-12345".
fn match_pi_device_code(line: &str) -> Option<AuthPatternMatch> {
    let verification_url = extract_first_https_url(line).filter(|u| has_host(u, PI_SIGN_IN_HOST))?;
    let (_, after) = line.split_once("enter code")?;
    let code = after.trim_start_matches(':').split_whitespace().next()?.trim_end_matches(['.', ',']);
    let shaped = (4..=32).contains(&code.len()) && code.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-');
    shaped.then(|| AuthPatternMatch::DeviceCode { code: code.to_string(), verification_url })
}

/// `pi auth login openai-codex` prints "Open this URL to sign in:" and the provider's OAuth link.
fn match_pi_url(line: &str) -> Option<AuthPatternMatch> {
    let url = extract_first_https_url(line)?;
    (has_host(&url, PI_SIGN_IN_HOST) && url.contains("/oauth/authorize")).then(|| AuthPatternMatch::OAuthUrl(url))
}

/// `hermes auth add nous --type oauth --no-browser` prints "  1. Open: https://portal.nousresearch.com/manage-subscription?user_code=ABCD-1234".
fn match_hermes_url(line: &str) -> Option<AuthPatternMatch> {
    let url = extract_first_https_url(line)?;
    (has_host(&url, HERMES_SIGN_IN_HOST) && url.contains("user_code=")).then(|| AuthPatternMatch::OAuthUrl(url))
}

/// ...and on the next line "  2. If prompted, enter code: ABCD-1234". The link is the line before's, which the session pairs it with.
fn match_hermes_device_code(line: &str) -> Option<AuthPatternMatch> {
    let (_, after) = line.split_once("enter code")?;
    let code = after.trim_start_matches(':').split_whitespace().next()?.trim_end_matches(['.', ',']);
    let shaped = (4..=32).contains(&code.len()) && code.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-');
    shaped.then(|| AuthPatternMatch::DeviceCode { code: code.to_string(), verification_url: String::new() })
}

fn match_logged_in_as(line: &str) -> Option<AuthPatternMatch> {
    let line_low = line.to_lowercase();
    // Negative forms ("not authenticated", "not logged in", "isn't
    // authenticated", "n't logged in", "failed to authenticate") are
    // status messages, not success — fall through. Reagent caught the
    // bare `contains("authenticated")` matching error lines on PR #840.
    if line_low.contains("not authenticated")
        || line_low.contains("not logged in")
        || line_low.contains("n't authenticated")
        || line_low.contains("n't logged in")
        || line_low.contains("failed to authenticate")
        || line_low.contains("authentication failed")
    {
        return None;
    }
    if !line_low.contains("logged in") && !line_low.contains("authenticated") {
        return None;
    }
    // Heuristic email extraction. We don't gate on it — `email`
    // can be None and the bundle gets a default name.
    let email = extract_email(line);
    Some(AuthPatternMatch::LoginSuccess { email })
}

// ────────────────────────────────────────────────────────────────────
// Generic helpers
// ────────────────────────────────────────────────────────────────────

fn extract_first_https_url(line: &str) -> Option<String> {
    agentmux_common::login_pty::first_https_url(line)
}

fn looks_like_oauth_url(url: &str) -> bool {
    let u = url.to_lowercase();
    u.contains("oauth")
        || u.contains("/authorize")
        || u.contains("/login")
        || u.contains("/auth")
        || u.contains("device")
}

fn extract_email(line: &str) -> Option<String> {
    // Conservative email extractor: find a token containing '@' with
    // valid surrounding chars. Skips placeholders like "<email>".
    for token in line.split_whitespace() {
        let token = token.trim_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '.' && c != '-' && c != '_' && c != '+');
        if !token.contains('@') {
            continue;
        }
        // `if let` (not `?`) — `?` would exit the function and abort
        // the search instead of just skipping this token. The `@`
        // check above means split_once should always be Some here in
        // practice, but the safe pattern is to never `?` inside a
        // for-loop unless the function-exit semantics are intended.
        // (reagent P1 / codex P2 on PR #840.)
        let Some((local, domain)) = token.split_once('@') else {
            continue;
        };
        if local.is_empty() || domain.is_empty() {
            continue;
        }
        if !domain.contains('.') {
            continue;
        }
        return Some(token.to_string());
    }
    None
}

fn extract_device_code(line: &str) -> Option<String> {
    // GitHub device codes look like XXXX-YYYY (uppercase alphanumeric).
    // Find a token of the form `[A-Z0-9]{4}-[A-Z0-9]{4}`.
    for token in line.split(|c: char| c.is_whitespace() || c == ':' || c == ',' || c == '.') {
        if token.len() == 9 {
            let bytes = token.as_bytes();
            let is_code = bytes[4] == b'-'
                && bytes[..4]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && bytes[5..]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
            if is_code {
                return Some(token.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_url_matched() {
        let line = "Open this URL in your browser to authorize: https://console.anthropic.com/oauth/authorize?response_type=code&state=xyz";
        let m = match_line("claude", line);
        assert!(matches!(m, Some(AuthPatternMatch::OAuthUrl(_))));
        if let Some(AuthPatternMatch::OAuthUrl(u)) = m {
            assert!(u.contains("anthropic.com/oauth"));
            assert!(u.contains("response_type=code"));
        }
    }

    #[test]
    fn codex_url_matched() {
        let line = "Please visit https://auth.openai.com/u/login/identifier?state=abc to continue";
        let m = match_line("codex", line);
        assert!(matches!(m, Some(AuthPatternMatch::OAuthUrl(u)) if u.contains("openai.com")));
    }

    #[test]
    fn gemini_url_matched() {
        let line = "Visit https://accounts.google.com/o/oauth2/auth?client_id=abc&scope=...";
        let m = match_line("gemini", line);
        assert!(matches!(m, Some(AuthPatternMatch::OAuthUrl(u)) if u.contains("google.com")));
    }

    #[test]
    fn copilot_device_code_matched() {
        let line = "! First copy your one-time code: ABCD-1234";
        let m = match_line("copilot", line);
        if let Some(AuthPatternMatch::DeviceCode { code, verification_url }) = m {
            assert_eq!(code, "ABCD-1234");
            assert_eq!(verification_url, "https://github.com/login/device");
        } else {
            panic!("expected DeviceCode, got {m:?}");
        }
    }

    #[test]
    fn copilot_device_url_line_matched() {
        let line = "Please visit https://github.com/login/device and enter code WXYZ-5678";
        let m = match_line("copilot", line);
        if let Some(AuthPatternMatch::DeviceCode { code, .. }) = m {
            assert_eq!(code, "WXYZ-5678");
        } else {
            panic!("expected DeviceCode, got {m:?}");
        }
    }

    #[test]
    fn login_success_with_email() {
        let m = match_line("claude", "Successfully logged in as asaf@example.com");
        if let Some(AuthPatternMatch::LoginSuccess { email }) = m {
            assert_eq!(email.as_deref(), Some("asaf@example.com"));
        } else {
            panic!("expected LoginSuccess, got {m:?}");
        }
    }

    #[test]
    fn login_success_without_email() {
        let m = match_line("claude", "You are now authenticated.");
        assert!(matches!(m, Some(AuthPatternMatch::LoginSuccess { email: None })));
    }

    #[test]
    fn login_success_skips_negative_forms() {
        // Reagent P2 on PR #840: bare `contains("authenticated")`
        // matched "Error: not authenticated" and "Authentication
        // failed" lines, falsely promoting them to LoginSuccess.
        for line in [
            "Error: not authenticated",
            "you are not authenticated",
            "user isn't authenticated yet",
            "You aren't logged in",
            "failed to authenticate",
            "Authentication failed",
        ] {
            let m = match_line("claude", line);
            assert!(m.is_none(), "expected None for {line:?}, got {m:?}");
        }
    }

    #[test]
    fn fallback_https_matches_for_unknown_providers() {
        // Unknown provider, but the line has an OAuth-ish URL. The
        // fallback should still catch it so the user gets the paste
        // option in the UI.
        let line = "Open https://example.com/oauth/authorize?state=x";
        let m = match_line("future-provider", line);
        assert!(matches!(m, Some(AuthPatternMatch::OAuthUrl(_))));
    }

    #[test]
    fn fallback_skips_non_oauth_https() {
        // A line with an https URL that doesn't look like OAuth (e.g.
        // a documentation link) shouldn't false-positive.
        let line = "See https://docs.example.com/getting-started for details.";
        let m = match_line("future-provider", line);
        assert!(m.is_none());
    }

    #[test]
    fn api_key_providers_match_nothing() {
        // pi doesn't have an OAuth flow. Even if their output includes
        // an https URL during onboarding, we don't want to misinterpret
        // it as OAuth.
        for provider in ["pi", "hermes"] {
            let m = match_line(provider, "Get your API key at https://example.com/keys");
            assert!(m.is_none(), "provider {provider} unexpectedly matched");
        }
    }

    #[test]
    fn pi_sign_in_links_and_codes_are_matched() {
        let openai = "  https://auth.openai.com/oauth/authorize?response_type=code&client_id=abc&originator=pi";
        assert_eq!(match_line("pi", openai), Some(AuthPatternMatch::OAuthUrl(openai.trim().to_string())));
        assert_eq!(
            match_line("pi", "Open https://auth.openai.com/codex/device and enter code: ABCD-12345"),
            Some(AuthPatternMatch::DeviceCode { code: "ABCD-12345".to_string(), verification_url: "https://auth.openai.com/codex/device".to_string() })
        );
        // The prompts around them are not matches.
        assert_eq!(match_line("pi", "Open this URL to sign in:"), None);
        assert_eq!(match_line("pi", "Waiting for authentication..."), None);
        assert_eq!(match_line("pi", "and enter code please"), None);
    }

    #[test]
    fn pi_and_hermes_show_no_sign_in_link_of_a_vendor_that_does_not_allow_them() {
        // A Claude subscription is for Claude Code only; GitHub names OpenCode, not Pi, for Copilot; xAI names
        // OpenCode, not Pi or Hermes, for SuperGrok. Whatever the harness prints, none of these is shown.
        let others = [
            "  https://claude.ai/oauth/authorize?code=true&client_id=abc&response_type=code&state=xyz",
            "  https://claude.com/cai/oauth/authorize?code=true&client_id=abc&state=xyz",
            "  https://console.anthropic.com/oauth/authorize?response_type=code&state=xyz",
            "  https://accounts.x.ai/oauth2/device?user_code=ABCD-1234",
            "  https://auth.x.ai/oauth/authorize?response_type=code",
            "Open https://github.com/login/device and enter code: B3FC-8DA8",
            "  https://auth.openai.com.evil.example/oauth/authorize?state=x",
            "  https://auth.openai.com@evil.example/oauth/authorize?state=x",
        ];
        for line in others {
            assert_eq!(match_line("pi", line), None, "pi: {line}");
        }
        for line in ["  1. Open: https://accounts.x.ai/oauth2/device?user_code=ABCD-1234", "  1. Open: https://example.com/x?user_code=ABCD-1234"] {
            assert_eq!(match_line("hermes", line), None, "hermes: {line}");
        }
    }

    #[test]
    fn url_extraction_trims_trailing_punctuation() {
        // Period, comma, semicolon, !, ? at the END of a URL are
        // almost certainly sentence terminators, not URL chars.
        // The browser would reject the URL with them attached.
        // (reagent P1 on PR #840.)
        let cases = [
            ("Go to https://example.com/login.", "https://example.com/login"),
            ("Open https://example.com/auth, then press Enter", "https://example.com/auth"),
            ("Visit https://example.com/login!", "https://example.com/login"),
            ("Done at https://example.com/oauth?state=xyz?", "https://example.com/oauth?state=xyz"),
        ];
        for (line, expected) in cases {
            let url = extract_first_https_url(line).expect("url");
            assert_eq!(url, expected, "for line: {line}");
        }
    }

    #[test]
    fn url_extraction_preserves_internal_punctuation() {
        // Make sure we don't over-trim — query strings legitimately
        // have `&` and `=`, paths can have `.`, etc.
        let line = "Open https://example.com/path.html?key=value&other=v2";
        let url = extract_first_https_url(line).expect("url");
        assert_eq!(url, "https://example.com/path.html?key=value&other=v2");
    }

    #[test]
    fn api_key_provider_fallback_returns_none() {
        // Reagent P1 + codex P2 on PR #840: the universal fallback
        // used to run for API-key providers. Their onboarding output
        // ("get your key at https://.../auth") would mis-classify
        // as OAuth and drive the wrong UI branch. Now: no fallback
        // for pi at all.
        for provider in ["pi"] {
            let line = "Get your API key at https://example.com/auth/keys";
            assert!(match_line(provider, line).is_none(), "{provider} matched");
        }
        // Whereas an unknown provider still gets the fallback.
        let m = match_line("unknown-provider", "Open https://example.com/oauth/authorize");
        assert!(matches!(m, Some(AuthPatternMatch::OAuthUrl(_))));
    }

    #[test]
    fn email_extractor_ignores_placeholders() {
        // `<email>` is a typical CLI placeholder shown in help text.
        assert!(extract_email("Sign in as <email>").is_none());
        // Plain "@example" with no TLD shouldn't match.
        assert!(extract_email("Twitter handle: @example").is_none());
    }

    #[test]
    fn device_code_extractor_recognises_correct_shape() {
        assert_eq!(extract_device_code("code: ABCD-1234"), Some("ABCD-1234".to_string()));
        assert_eq!(extract_device_code("the code is XYZW-0987 right here"), Some("XYZW-0987".to_string()));
        // Wrong length, wrong separator — should miss.
        assert_eq!(extract_device_code("code: ABC-1234"), None);
        assert_eq!(extract_device_code("code: ABCD_1234"), None);
        // Lowercase — GitHub uses uppercase only.
        assert_eq!(extract_device_code("code: abcd-1234"), None);
    }

    const CLAUDE_AUTHORIZE: &str =
        "https://claude.com/cai/oauth/authorize?code=true&client_id=abc-123&code_challenge=xyz&state=st-789";

    #[test]
    fn claude_matches_its_current_authorize_url() {
        let line = format!("If the browser didn't open, visit: {CLAUDE_AUTHORIZE}");
        assert_eq!(match_line("claude", &line), Some(AuthPatternMatch::OAuthUrl(CLAUDE_AUTHORIZE.to_string())));
    }

    #[test]
    fn a_url_inside_colour_codes_is_matched_without_them() {
        let line = format!("\x1b[1;34m{CLAUDE_AUTHORIZE}\x1b[0m");
        assert_eq!(match_line("claude", &line), Some(AuthPatternMatch::OAuthUrl(CLAUDE_AUTHORIZE.to_string())));
    }

    #[test]
    fn an_osc8_link_target_wins_over_wrapped_visible_text() {
        // The visible text was cut short by a wrap; the link target is whole.
        let line = format!("\x1b]8;;{CLAUDE_AUTHORIZE}\x07https://claude.com/cai/oauth/auth\x1b]8;;\x07");
        assert_eq!(match_line("claude", &line), Some(AuthPatternMatch::OAuthUrl(CLAUDE_AUTHORIZE.to_string())));
    }

    #[test]
    fn a_device_code_in_the_visible_text_wins_over_a_link_target() {
        let line = "Please visit ]8;;https://github.com/login/devicehttps://github.com/login/device]8;; and enter code ABCD-1234";
        assert!(matches!(match_line("copilot", line), Some(AuthPatternMatch::DeviceCode { ref code, .. }) if code == "ABCD-1234"), "{:?}", match_line("copilot", line));
    }

    #[test]
    fn a_non_ascii_email_on_a_coloured_success_line_survives() {
        let line = "[32mSuccessfully logged in as josé@example.com[0m";
        assert_eq!(match_line("claude", line), Some(AuthPatternMatch::LoginSuccess { email: Some("josé@example.com".to_string()) }));
    }

    /// `codex login --device-auth`: the link on one line, the code alone on another.
    #[test]
    fn codex_device_auth_code_line_is_a_code_and_only_that() {
        assert_eq!(
            match_line("codex", "   RC63-52E85"),
            Some(AuthPatternMatch::DeviceCode { code: "RC63-52E85".into(), verification_url: String::new() })
        );
        assert!(matches!(match_line("codex", "   https://auth.openai.com/codex/device"), Some(AuthPatternMatch::OAuthUrl(_))));
        for text in ["2. Enter this one-time code (expires in 15 minutes)", "Device codes are a common phishing target.", "gpt-5-codex", "rc63-52e85", ""] {
            assert!(match_line("codex", text).is_none(), "{text}");
        }
        // Only codex's output has this shape.
        assert!(match_line("claude", "RC63-52E85").is_none());
    }

    #[test]
    fn grok_url_is_its_authorize_page() {
        assert_eq!(
            match_line("grok", "Visit https://auth.x.ai/device"),
            Some(AuthPatternMatch::OAuthUrl("https://auth.x.ai/device".into()))
        );
        // The code is paired by the session, after a prompt. A bare code line is not a match.
        assert!(match_line("grok", "ABCD-EFGH").is_none());
    }

    #[test]
    fn a_grok_link_with_the_next_words_glued_on_gives_the_clean_code_link() {
        // The link's line ended with an escape sequence, not a space, so "Confirm this code" ran into it (#49960).
        let m = match_line("grok", "https://accounts.x.ai/oauth2/device?user_code=NKWS-98BM\u{1b}[0mConfirm this code in your browser:");
        assert!(matches!(&m, Some(AuthPatternMatch::OAuthUrl(u)) if u == "https://accounts.x.ai/oauth2/device?user_code=NKWS-98BM"), "{m:?}");
    }

    #[test]
    fn grok_device_prompt_and_code_match_the_printed_lines() {
        assert!(grok_device_prompt("Confirm this code in your browser:"));
        assert!(grok_device_prompt("\x1b[1;32mThen enter this code:\x1b[0m"));
        assert!(!grok_device_prompt("https://auth.x.ai/device"));
        assert_eq!(grok_device_code("  ABCD-EFGH"), Some("ABCD-EFGH".into()));
        assert_eq!(grok_device_code("\x1b[1;34mWXYZ-1234\x1b[0m"), Some("WXYZ-1234".into()));
        for text in ["", "abcd-efgh", "enter ABCD-EFGH", "https://auth.x.ai/device"] {
            assert!(grok_device_code(text).is_none(), "{text}");
        }
    }

    #[test]
    fn hermes_link_and_code_are_read_from_its_two_lines() {
        let url = "  1. Open: https://portal.nousresearch.com/manage-subscription?user_code=G2WL-BA5T";
        assert!(matches!(match_line("hermes", url), Some(AuthPatternMatch::OAuthUrl(u)) if u.ends_with("user_code=G2WL-BA5T")));
        let code = "  2. If prompted, enter code: G2WL-BA5T";
        assert!(matches!(match_line("hermes", code), Some(AuthPatternMatch::DeviceCode { code, verification_url }) if code == "G2WL-BA5T" && verification_url.is_empty()));
        // Its other lines are neither: the portal address with no code, and the wait.
        for other in ["Starting Hermes login via Nous Portal...", "Portal: https://portal.nousresearch.comTo continue:", "Waiting for approval (polling every 1s)..."] {
            assert!(match_line("hermes", other).is_none(), "{other}");
        }
    }

    #[test]
    fn hermes_code_waits_for_its_link_in_the_session() {
        let mgr = crate::identity::auth_session::AuthSessionManager::new();
        let s = mgr.start_session("hermes".to_string(), None);
        mgr.record_line(&s.session_id, "  1. Open: https://portal.nousresearch.com/manage-subscription?user_code=G2WL-BA5T");
        mgr.record_line(&s.session_id, "  2. If prompted, enter code: G2WL-BA5T");
        let polled = mgr.poll_session(&s.session_id).expect("session");
        assert!(matches!(
            polled.status,
            crate::identity::auth_session::AuthSessionStatus::CodeEmitted { ref device_code, ref verification_url }
                if device_code == "G2WL-BA5T" && verification_url.contains("portal.nousresearch.com")
        ));
    }

    #[test]
    fn grok_user_code_is_added_to_the_url_once() {
        assert_eq!(url_with_user_code("https://auth.x.ai/device", "ABCD-EFGH"), "https://auth.x.ai/device?user_code=ABCD-EFGH");
        assert_eq!(
            url_with_user_code("https://auth.x.ai/device?foo=1", "ABCD-EFGH"),
            "https://auth.x.ai/device?foo=1&user_code=ABCD-EFGH"
        );
        let filled = "https://auth.x.ai/device?user_code=ABCD-EFGH";
        assert_eq!(url_with_user_code(filled, "ABCD-EFGH"), filled);
    }
}
