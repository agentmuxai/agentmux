// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a log may hold of a web address: its scheme, host and port. Never its user info, path, query or fragment, and for an
//! Incognito pane nothing of it at all. The window's side of this is `frontend/util/log-address.ts`.
//!
//! A saved record of what was done on a page (the browser pane's action log) keeps the path too: [`trim_address`].

/// Schemes named on their own when an address has no host. Anything else without a host is text typed into an address bar, whose
/// first word could be what stands before its colon.
const HOSTLESS: [&str; 8] = ["about", "blob", "chrome", "data", "file", "javascript", "mailto", "view-source"];

/// Schemes a browser reads as an address however its slashes are written, or left out.
const WEB: [&str; 5] = ["http:", "https:", "ws:", "wss:", "ftp:"];

/// `url` as a log may hold it.
pub fn log_address(url: &str, incognito: bool) -> String {
    if incognito {
        return "incognito".to_string();
    }
    if url.trim().is_empty() {
        return String::new();
    }
    let Ok(parsed) = url::Url::parse(url.trim()) else { return "(not an address)".to_string() };
    let scheme = parsed.scheme();
    match parsed.host_str().filter(|h| !h.is_empty()) {
        Some(host) => match parsed.port() {
            Some(port) => format!("{scheme}://{host}:{port}"),
            None => format!("{scheme}://{host}"),
        },
        None if HOSTLESS.contains(&scheme) => format!("{scheme}:"),
        None => "(not an address)".to_string(),
    }
}

/// `address` as a saved record may hold it: with its path, never its user info, query or fragment. An address that is its own
/// content (`data:`, `javascript:`, `mailto:`) is named by its scheme.
pub fn trim_address(address: &str) -> String {
    let address = address.trim();
    let lower = address.to_ascii_lowercase();
    if let Some(scheme) = ["data:", "javascript:", "mailto:"].into_iter().find(|s| lower.starts_with(s)) {
        return scheme.to_string();
    }
    if let Some(wrapper) = ["blob:", "view-source:"].into_iter().find(|w| lower.starts_with(w)) {
        return format!("{wrapper}{}", trim_address(&address[wrapper.len()..]));
    }
    // A name or password is found as a browser finds it (`https:/user@host`, `https:user@host`, backslashes), not by
    // looking for `://`.
    if let Ok(mut url) = url::Url::parse(address) {
        if !url.username().is_empty() || url.password().is_some() {
            let _ = url.set_username("");
            let _ = url.set_password(None);
            url.set_query(None);
            url.set_fragment(None);
            return url.to_string();
        }
    }
    let kept = &address[..address.find(['?', '#']).unwrap_or(address.len())];
    let Some(start) = kept.find("://").map(|i| i + 3) else {
        // `user:password@host` with no scheme at all.
        let authority = &kept[..kept.find(['/', '\\']).unwrap_or(kept.len())];
        return match authority.rfind('@') {
            Some(at) if authority[..at].contains(':') => kept[at + 1..].to_string(),
            _ => kept.to_string(),
        };
    };
    let rest = &kept[start..];
    let authority = &rest[..rest.find(['/', '\\']).unwrap_or(rest.len())];
    match authority.rfind('@') {
        Some(at) => format!("{}{}", &kept[..start], &rest[at + 1..]),
        None => kept.to_string(),
    }
}

/// `text` with every address in it cut as [`trim_address`] cuts one.
pub fn trim_addresses(text: &str) -> String {
    text.split_inclusive(char::is_whitespace)
        .map(|piece| {
            let word = piece.trim_end_matches(char::is_whitespace);
            format!("{}{}", trim_word(word), &piece[word.len()..])
        })
        .collect()
}

/// One word of a sentence, with the quotes and punctuation around an address left where they are.
fn trim_word(word: &str) -> String {
    const OPEN: [char; 8] = ['"', '\'', '(', '[', '{', '<', '`', '“'];
    const CLOSE: [char; 13] = ['"', '\'', ')', ']', '}', '>', '`', '.', ',', ';', ':', '!', '”'];
    let start = match word.find("://") {
        // Back over the scheme, so that `page=https://…` keeps its `page=`.
        Some(i) => word[..i]
            .char_indices()
            .rev()
            .find(|(_, c)| !(c.is_ascii_alphanumeric() || "+.-:".contains(*c)))
            .map_or(0, |(j, c)| j + c.len_utf8()),
        None => web_start(word).unwrap_or_else(|| word.len() - word.trim_start_matches(OPEN).len()),
    };
    let (before, rest) = word.split_at(start);
    if !looks_like_an_address(rest) {
        return word.to_string();
    }
    let address = rest.trim_end_matches(CLOSE);
    let kept = trim_address(address);
    if kept == address {
        return word.to_string();
    }
    format!("{before}{kept}{}", &rest[address.len()..])
}

/// Where a web scheme starts in `word`: at its start, or after something that is not part of a longer word.
fn web_start(word: &str) -> Option<usize> {
    let lower = word.to_ascii_lowercase();
    WEB.iter()
        .flat_map(|scheme| lower.match_indices(scheme).map(|(i, _)| i))
        .filter(|i| !lower[..*i].ends_with(|c: char| c.is_ascii_alphanumeric()))
        .min()
}

/// A word with a scheme that can carry content, or a host and path written without one (`example.com/a?b`).
fn looks_like_an_address(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    if word.contains("://") || ["data:", "javascript:", "mailto:"].iter().chain(&WEB).any(|s| lower.starts_with(s)) {
        return true;
    }
    let Some((host, _)) = word.split_once('/') else { return false };
    let dotted = host.split('.').count() > 1 && host.split('.').all(|label| label.starts_with(|c: char| c.is_alphanumeric()));
    dotted && word.contains(['?', '#'])
}

#[cfg(test)]
mod tests {
    use super::{log_address, trim_address, trim_addresses};

    #[test]
    fn a_record_keeps_the_path_and_no_user_info_query_or_fragment() {
        for (address, kept) in [
            ("https://example.com/a/b?code=s3cret", "https://example.com/a/b"),
            ("https://example.com/a#access_token=s3cret", "https://example.com/a"),
            ("https://someone:s3cret@example.com:8443/a", "https://example.com:8443/a"),
            ("https://example.com/", "https://example.com/"),
            ("https://example.com?code=s3cret", "https://example.com"),
            ("blob:https://example.com/id?x=s3cret", "blob:https://example.com/id"),
            ("view-source:https://s3cret@example.com/a", "view-source:https://example.com/a"),
            ("data:text/html,s3cret", "data:"),
            ("JavaScript:alert('s3cret')", "javascript:"),
            ("mailto:someone@example.com?body=s3cret", "mailto:"),
            ("about:blank", "about:blank"),
            ("example.com/a?code=s3cret", "example.com/a"),
            // The other spellings a browser takes for the same address.
            ("https:/someone:s3cret@example.com/p?q=s3cret", "https://example.com/p"),
            ("https:someone:s3cret@example.com/p#s3cret", "https://example.com/p"),
            (r"https:\\someone:s3cret@example.com\p", "https://example.com/p"),
            ("HTTPS:////s3cret@Example.com/p", "https://example.com/p"),
            ("ht\ttps://someone:s3cret@example.com/a", "https://example.com/a"),
            ("someone:s3cret@example.com/p?q=s3cret", "example.com/p"),
            ("", ""),
        ] {
            assert_eq!(trim_address(address), kept, "{address}");
        }
    }

    #[test]
    fn addresses_inside_a_sentence_are_cut_the_same_way() {
        for (text, kept) in [
            ("off the pane's sites: https://a.example/x?t=s3cret was added", "off the pane's sites: https://a.example/x was added"),
            ("Click \"https://u:s3cret@a.example/p#s3cret\"", "Click \"https://a.example/p\""),
            ("evil.test/?token=s3cret is not on this pane's list", "evil.test/ is not on this pane's list"),
            ("(see https://a.example/p?s3cret).", "(see https://a.example/p)."),
            ("opened data:text/html,s3cret", "opened data:"),
            ("page=https://a.example/p?s3cret", "page=https://a.example/p"),
            ("Open https:/u:s3cret@a.example/p now", "Open https://a.example/p now"),
            ("page=https:u:s3cret@a.example/p", "page=https://a.example/p"),
        ] {
            assert_eq!(trim_addresses(text), kept, "{text}");
        }
        for same in ["news: a@b.example?", "https: the protocol", "ref e3", "Click #submit?", "ls /tmp/file?.txt", "what happened? a/b", "data: loaded", "two  spaces\nand a line"] {
            assert_eq!(trim_addresses(same), same);
        }
    }

    #[test]
    fn keeps_scheme_host_and_port_only() {
        for (url, shown) in [
            ("https://example.com/reset/abc?code=s3cret", "https://example.com"),
            ("https://example.com/callback#access_token=s3cret", "https://example.com"),
            ("https://someone:s3cret@example.com:8443/a", "https://example.com:8443"),
            ("blob:https://example.com/s3cret", "blob:"),
            ("data:text/html,s3cret", "data:"),
            ("file:///home/someone/s3cret.txt", "file:"),
        ] {
            assert_eq!(log_address(url, false), shown, "{url}");
        }
    }

    #[test]
    fn gives_back_nothing_of_text_that_is_not_an_address() {
        for typed in ["how to reset s3cret", "s3cret:pass", "example.com/s3cret"] {
            assert_eq!(log_address(typed, false), "(not an address)", "{typed}");
        }
        assert_eq!(log_address("", false), "");
    }

    #[test]
    fn an_incognito_address_is_not_named_at_all() {
        assert_eq!(log_address("https://example.com/a?code=s3cret", true), "incognito");
    }
}
