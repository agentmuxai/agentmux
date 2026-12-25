// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The pre-ingest secret scan (§7.5): every line is checked by shape before it is written, and a value that
//! looks like a credential is withheld from the stored line and never kept in the report. The report names
//! where it was (tool, session, line) so the person can put it in the Vault; it never carries the value, so an
//! agent reading the report cannot learn it.
//!
//! The scan is the one shared implementation (`agentmux_common::redact::redact_secrets`): credential
//! prefixes, PEM private keys, authorization headers, `key: value` pairs, URL user info, JWTs and AWS secret
//! keys. It is deliberately best-effort, and the store's own withhold (srv-held values) runs on top of it when
//! the store is read.
//!
//! [`scan`] finds the values behind the same shapes so Move in can offer them as Vault requests. The values are
//! kept only in the plan's host-only `secrets.json`, never in a report, a stored line, a model prompt or a
//! route an agent can read.

use serde::{Deserialize, Serialize};

/// One credential-shaped value found in text, with the hint that shapes its Vault request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundSecret {
    /// The withheld value itself. Never put in a report or an API answer.
    pub value: String,
    /// The Vault kind this value best fits: `api-key`, `login` or `note`.
    pub kind: String,
    /// The key or name the value was found under, when there was one (`STRIPE_API_KEY`, `password`).
    pub hint: Option<String>,
    /// The shape pass that found it (`token`, `key-value`, `private-key`, ...).
    pub shape: String,
}

const REDACTED_HEADERS: &[&str] = &["authorization", "proxy-authorization", "x-api-key", "api-key", "cookie", "set-cookie"];
const SENSITIVE_KEY_SUBSTRINGS: &[&str] = &[
    "password", "passwd", "pwd", "secret", "token", "api_key", "apikey", "access_key", "private_key", "client_secret",
    "credential",
];

/// `text` with any secret-shaped value withheld, and whether one was found.
///
/// The scan matches credential prefixes only at a word start (a branch or slug such as
/// `disk-usage-report-weekly` is not a token), and a text the redactor rewrote only by normalizing line
/// endings comes back exactly as it was and is not counted: nothing in it was a secret.
pub fn scrub(text: &str) -> (String, bool) {
    let clean = agentmux_common::redact::redact_secrets_at_word_starts(text);
    if same_content(text, &clean) {
        return (text.to_string(), false);
    }
    (clean, true)
}

/// Whether two texts hold the same content: the redactor rebuilds a text through `lines()`, so a CRLF
/// message (or one ending in several blank lines) can differ only in its line endings.
fn same_content(before: &str, after: &str) -> bool {
    normalize(before) == normalize(after)
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n").trim_end_matches('\n').to_string()
}

/// Every credential-shaped value in `text`, in a stable order, deduplicated by value. The shapes match
/// `redact_secrets_at_word_starts` so every value returned here is also withheld by [`scrub`].
pub fn scan(text: &str) -> Vec<FoundSecret> {
    let mut found = Vec::new();
    scan_private_keys(text, &mut found);
    scan_headers(text, &mut found);
    scan_key_value_pairs(text, &mut found);
    scan_url_userinfo(text, &mut found);
    scan_jwts(text, &mut found);
    scan_aws_secret_key(text, &mut found);
    scan_prefixed_tokens(text, &mut found);
    found
}

fn push(found: &mut Vec<FoundSecret>, value: &str, kind: &str, hint: Option<String>, shape: &str) {
    let value = value.trim();
    if value.is_empty() || value.starts_with("[redacted") {
        return;
    }
    if found.iter().any(|f| f.value == value) {
        return;
    }
    found.push(FoundSecret {
        value: value.to_string(),
        kind: kind.to_string(),
        hint: hint.map(|h| h.trim().to_string()).filter(|h| !h.is_empty()),
        shape: shape.to_string(),
    });
}

fn shape_kind(what: &str) -> &'static str {
    match what {
        "private-key" => "note",
        "url-userinfo" => "login",
        _ => "api-key",
    }
}

fn scan_private_keys(text: &str, found: &mut Vec<FoundSecret>) {
    let mut from = 0;
    while let Some(found_at) = text[from..].find("-----BEGIN") {
        let start = from + found_at;
        let header_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        if !text[start..header_end].contains("PRIVATE KEY") {
            from = header_end;
            continue;
        }
        let end = text[start..]
            .find("-----END")
            .and_then(|i| text[start + i..].find("KEY-----").map(|j| start + i + j + "KEY-----".len()))
            .unwrap_or(text.len());
        push(found, &text[start..end], shape_kind("private-key"), Some("private key".to_string()), "private-key");
        from = end.max(start + 1);
    }
}

fn scan_headers(text: &str, found: &mut Vec<FoundSecret>) {
    for line in text.lines() {
        let trimmed = line.trim_start();
        let Some(colon) = trimmed.find(':') else { continue };
        let name = trimmed[..colon].trim();
        if !REDACTED_HEADERS.iter().any(|h| h.eq_ignore_ascii_case(name)) {
            continue;
        }
        let value = trimmed[colon + 1..].trim();
        push(found, value, shape_kind("header"), Some(name.to_string()), "header");
    }
}

fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase();
    SENSITIVE_KEY_SUBSTRINGS.iter().any(|s| lower.contains(s))
}

/// Whether the value under a sensitive-looking key is shaped like a credential, and not a number, a plain word, a type
/// name or a reference to where the value lives (`max_tokens=4096`, `token: string`, `$API_TOKEN`). Such text is still
/// withheld from the stored copy by [`scrub`]; it just does not ask the person for a Vault entry.
fn looks_like_credential(value: &str, quoted: bool) -> bool {
    let value = value.trim();
    if value.chars().count() < 6 {
        return false;
    }
    if matches!(value.chars().next(), Some('$' | '<' | '{' | '%' | '[')) {
        return false;
    }
    if ["process.env", "os.environ", "getenv"].iter().any(|r| value.contains(r)) {
        return false;
    }
    // In quotes the value is the text itself, and a bracket in it is one more character unless words stand
    // around it. Bare, `name(` is a call.
    if value.contains('(') && (if quoted { value.contains(char::is_whitespace) } else { is_call(value) }) {
        return false;
    }
    let has_digit = value.chars().any(|c| c.is_ascii_digit());
    let has_lower = value.chars().any(|c| c.is_ascii_lowercase());
    let upper_after_first = value.chars().skip(1).any(|c| c.is_ascii_uppercase());
    (has_digit && (has_lower || upper_after_first)) || (has_lower && upper_after_first)
}

/// Whether an unquoted value is a call: a name, or a path of names, right before a `(`.
fn is_call(value: &str) -> bool {
    value.split_once('(').is_some_and(|(name, _)| {
        let name = name.trim_start_matches(['&', '*', '!']);
        // A macro's `!` (`env!(`) is part of the name.
        let name = name.strip_suffix('!').filter(|n| n.chars().all(|c| c.is_ascii_lowercase() || c == '_')).unwrap_or(name);
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '?'))
    })
}

fn scan_key_value_pairs(text: &str, found: &mut Vec<FoundSecret>) {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut idx = 0usize;
    while idx < chars.len() {
        let ch = chars[idx].1;
        if ch != '=' && ch != ':' {
            idx += 1;
            continue;
        }
        let mut key_end_idx = idx;
        if key_end_idx > 0 && matches!(chars[key_end_idx - 1].1, '"' | '\'') {
            key_end_idx -= 1;
        }
        let mut key_start_idx = key_end_idx;
        while key_start_idx > 0 && is_key_char(chars[key_start_idx - 1].1) {
            key_start_idx -= 1;
        }
        if key_start_idx == key_end_idx {
            idx += 1;
            continue;
        }
        let key = &text[chars[key_start_idx].0..chars[key_end_idx].0];
        if !is_sensitive_key(key) {
            idx += 1;
            continue;
        }
        let mut v = idx + 1;
        while v < chars.len() && (chars[v].1 == ' ' || chars[v].1 == '\t') {
            v += 1;
        }
        let val_quote = if v < chars.len() && (chars[v].1 == '"' || chars[v].1 == '\'') { Some(chars[v].1) } else { None };
        let val_start = if val_quote.is_some() { v + 1 } else { v };
        let mut w = val_start;
        if let Some(vq) = val_quote {
            while w < chars.len() && chars[w].1 != vq {
                w += 1;
            }
        } else {
            while w < chars.len() && !matches!(chars[w].1, ' ' | '\t' | '\n' | '\r' | ',' | '}' | ')' | ';') {
                w += 1;
            }
        }
        let val_end = if w < chars.len() { chars[w].0 } else { text.len() };
        if val_start < w && looks_like_credential(&text[chars[val_start].0..val_end], val_quote.is_some()) {
            let value = &text[chars[val_start].0..val_end];
            let lower_key = key.to_ascii_lowercase();
            let kind = if lower_key.contains("password") || lower_key.contains("passwd") || lower_key.contains("pwd") {
                "login"
            } else {
                "api-key"
            };
            push(found, value, kind, Some(key.to_string()), "key-value");
        }
        idx = w.max(idx + 1);
    }
}

fn scan_url_userinfo(text: &str, found: &mut Vec<FoundSecret>) {
    let mut search_from = 0usize;
    while let Some(rel) = text[search_from..].find("://") {
        let scheme_end = search_from + rel + 3;
        let authority_end = text[scheme_end..]
            .find(|c: char| c == '/' || c == '?' || c == '#' || c.is_whitespace())
            .map(|i| scheme_end + i)
            .unwrap_or(text.len());
        let authority = &text[scheme_end..authority_end];
        if let Some(at_rel) = authority.find('@') {
            let userinfo = &authority[..at_rel];
            if let Some(colon_rel) = userinfo.find(':') {
                let password = &userinfo[colon_rel + 1..];
                push(found, password, "login", Some("url password".to_string()), "url-userinfo");
            }
        }
        search_from = authority_end.max(scheme_end + 1);
        if search_from >= text.len() {
            break;
        }
    }
}

fn is_base64url_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

fn scan_jwts(text: &str, found: &mut Vec<FoundSecret>) {
    let mut search_from = 0usize;
    while let Some(rel) = text[search_from..].find("eyJ") {
        let start = search_from + rel;
        let prev_is_url = start > 0 && is_base64url_char(text[..start].chars().next_back().unwrap());
        if prev_is_url {
            search_from = start + 3;
            continue;
        }
        let seg1_end = start + text[start..].find(|c: char| !is_base64url_char(c)).unwrap_or(text.len() - start);
        if seg1_end >= text.len() || text.as_bytes()[seg1_end] != b'.' {
            search_from = start + 3;
            continue;
        }
        let seg2_start = seg1_end + 1;
        let seg2_end = seg2_start + text[seg2_start..].find(|c: char| !is_base64url_char(c)).unwrap_or(text.len() - seg2_start);
        if seg2_end <= seg2_start || seg2_end >= text.len() || text.as_bytes()[seg2_end] != b'.' {
            search_from = start + 3;
            continue;
        }
        let seg3_start = seg2_end + 1;
        let seg3_end = seg3_start + text[seg3_start..].find(|c: char| !is_base64url_char(c)).unwrap_or(text.len() - seg3_start);
        if seg3_end > seg3_start {
            push(found, &text[start..seg3_end], "api-key", Some("JWT".to_string()), "jwt");
        }
        search_from = seg3_end.max(start + 3);
    }
}

fn is_base64_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '='
}

fn scan_aws_secret_key(text: &str, found: &mut Vec<FoundSecret>) {
    for line in text.lines() {
        if !line.to_ascii_lowercase().contains("aws_secret_access_key") {
            continue;
        }
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let mut i = 0usize;
        while i < chars.len() {
            if !is_base64_char(chars[i].1) {
                i += 1;
                continue;
            }
            let start = i;
            let mut j = i;
            while j < chars.len() && is_base64_char(chars[j].1) {
                j += 1;
            }
            if j - start == 40 {
                let end_byte = if j < chars.len() { chars[j].0 } else { line.len() };
                push(found, &line[chars[start].0..end_byte], "api-key", Some("aws_secret_access_key".to_string()), "aws-secret");
                break;
            }
            i = j;
        }
    }
}

fn scan_prefixed_tokens(text: &str, found: &mut Vec<FoundSecret>) {
    let word_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut prev_is_word = false;
    for (i, c) in text.char_indices() {
        let is_word = word_char(c);
        if is_word && !prev_is_word {
            let word_end = text[i..].find(|c: char| !word_char(c)).map_or(text.len(), |n| i + n);
            let word = &text[i..word_end];
            if agentmux_common::redact::SECRET_PREFIXES.iter().any(|p| word.starts_with(p) && word.len() - p.len() >= 16) {
                push(found, word, "api-key", None, "token");
            }
        }
        prev_is_word = is_word;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_credential_is_withheld_and_the_line_stays_json() {
        let line = r#"{"type":"user","session_id":"s1","message":{"role":"user","content":"key is sk-abcdefghijklmnopqrstuvwxyz012345"}}"#;
        let (clean, found) = scrub(line);
        assert!(found);
        assert!(!clean.contains("sk-abcdefghijklmnopqrstuvwxyz012345"), "{clean}");
        let parsed: serde_json::Value = serde_json::from_str(&clean).unwrap_or_else(|e| panic!("{e}: {clean}"));
        assert!(parsed.pointer("/message/content").is_some());
    }

    #[test]
    fn a_private_key_block_is_withheld() {
        // Built here, not written as a block in the file: a scanner reading this source should not see a key.
        let begin = ["-----BEGIN", "OPENSSH", "PRIVATE KEY-----"].join(" ");
        let end = ["-----END", "OPENSSH", "PRIVATE KEY-----"].join(" ");
        let line = format!(r#"{{"message":{{"content":"{begin}\nAAAA\n{end}"}}}}"#);
        let (clean, found) = scrub(&line);
        assert!(found);
        assert!(!clean.contains("AAAA"), "{clean}");
    }

    #[test]
    fn a_crlf_message_is_not_rewritten_when_nothing_is_secret() {
        let text = "line one\r\nline two\r\n\r\n";
        let (clean, found) = scrub(text);
        assert!(!found);
        assert_eq!(clean, text, "the message keeps its own line endings");
    }

    #[test]
    fn a_long_slug_that_holds_a_prefix_is_not_a_token() {
        let text = "pushed disk-usage-report-weekly to the branch";
        let (clean, found) = scrub(text);
        assert!(!found);
        assert_eq!(clean, text);
        assert!(scan(text).is_empty(), "a slug is not a secret");
    }

    #[test]
    fn ordinary_text_is_left_exactly_as_it_was() {
        let line = r#"{"message":{"content":"a weekly report and a monorepo path /work/agentmux"}}"#;
        let (clean, found) = scrub(line);
        assert!(!found);
        assert_eq!(clean, line);
        assert!(scan(line).is_empty());
    }

    #[test]
    fn scan_finds_the_value_and_the_kind_of_each_shape_without_changing_scrub() {
        let key = ["sk-ant", "-api03-", "MADEUPMADEUPMADEUPMADEUPMADEUP0123456789"].concat();
        let jwt = ["eyJ", "hbGciOiJIUzI1NiJ9", ".", "eyJzdWIiOiIxIn0", ".", "c2lnbmF0dXJl"].concat();
        let text = format!(
            "export STRIPE_API_KEY={key}\nAuthorization: Bearer {jwt}\npassword=hunter2hunter2\nhttps://alex:pw12345@example.com/x"
        );
        let found = scan(&text);
        assert!(found.iter().any(|f| f.value == key && f.kind == "api-key" && f.hint.as_deref() == Some("STRIPE_API_KEY")), "{found:?}");
        assert!(found.iter().any(|f| f.value == jwt && f.kind == "api-key"), "{found:?}");
        assert!(found.iter().any(|f| f.value == "hunter2hunter2" && f.kind == "login"), "{found:?}");
        assert!(found.iter().any(|f| f.value == "pw12345" && f.kind == "login"), "{found:?}");
        let (clean, _) = scrub(&text);
        for secret in &found {
            assert!(!clean.contains(&secret.value), "a scanned secret leaked into the scrubbed text: {clean}");
        }
    }

    #[test]
    fn settings_and_type_names_under_a_token_like_key_ask_for_no_vault_entry() {
        for text in [
            "max_tokens=4096, token: string",
            "max_tokens: 4096",
            "\"token\": \"String\"",
            "api_key = os.environ[\"API_KEY\"]",
            "password: $DB_PASSWORD and secret=<your secret here>",
            "token_budget = 1000000",
        ] {
            assert!(scan(text).is_empty(), "no request for {text:?}: {:?}", scan(text));
        }
        // The stored copy is kept as careful as it was.
        let (clean, _) = scrub("password=hunter2hunter2");
        assert!(!clean.contains("hunter2hunter2"));
        assert_eq!(scan("password=hunter2hunter2").len(), 1);
    }

    #[test]
    fn a_credential_with_a_bracket_asks_and_a_call_does_not() {
        for text in ["password=\"hunter2(backup)\"", "api_key: 'Zt9(q)Lm4x'", "password=Zt9!(qLm4x"] {
            assert_eq!(scan(text).len(), 1, "{text:?}: {:?}", scan(text));
        }
        for text in [
            "token=getToken(userId)",
            "api_key: client.readKey2(",
            "secret: Some(Secret)",
            "password: String::from(\"abc1\")",
            "token=env!(\"BUILD_TOKEN2\")",
            "password: \"Your password (at least 8 characters)\"",
        ] {
            assert!(scan(text).is_empty(), "no request for {text:?}: {:?}", scan(text));
        }
    }

    #[test]
    fn a_value_found_twice_is_one_request_value_and_placeholders_are_not_values() {
        let key = ["ghp_", "abcdefghijklmnopqrstuvwxyz012345"].concat();
        let text = format!("{key} and again {key}, already [redacted secret]");
        let found = scan(&text);
        assert_eq!(found.iter().filter(|f| f.value == key).count(), 1);
        assert!(found.iter().all(|f| !f.value.starts_with("[redacted")));
    }
}
