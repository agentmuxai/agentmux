// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a log may hold of a web address: its scheme, host and port. Never its user info, path, query or fragment, and for an
//! Incognito pane nothing of it at all. The window's side of this is `frontend/util/log-address.ts`.

/// Schemes named on their own when an address has no host. Anything else without a host is text typed into an address bar, whose
/// first word could be what stands before its colon.
const HOSTLESS: [&str; 8] = ["about", "blob", "chrome", "data", "file", "javascript", "mailto", "view-source"];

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
        ] {
            assert_eq!(trim_addresses(text), kept, "{text}");
        }
        for same in ["ref e3", "Click #submit?", "ls /tmp/file?.txt", "what happened? a/b", "data: loaded", "two  spaces\nand a line"] {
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
