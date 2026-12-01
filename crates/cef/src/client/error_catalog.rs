// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Human-readable copy for CEF/Chromium `cef_errorcode_t` values, in the
//! style of Chrome's own `net_error_info` strings ("This site can't be
//! reached", "Your connection isn't private", ...).
//!
//! Before this module existed, the browser-pane / dev-frontend load-error
//! page had no `<title>` element at all, so the window/tab title fell back
//! to the page's own `data:text/html;base64,...` URI — unreadable. Every
//! variant below fills BOTH the `<title>` and the on-page heading, so no
//! error path can regress back to a raw data URI as the visible title.
//!
//! Coverage is deliberately not 1:1 with every `ERR_*` constant CEF exposes
//! (there are ~190). The common navigation-facing failures (DNS, TCP
//! connect/reset, TLS/cert, HTTP, blocking) are named explicitly; anything
//! else falls through to a generic-but-still-descriptive default that uses
//! CEF's own `error_text` for the detail line, so an unmapped code still
//! never surfaces as a blank or URI-shaped title.

use cef::sys::cef_errorcode_t as E;

/// Human copy for one error page: window/tab title, on-page heading, and the
/// detail sentence shown under the failed URL.
pub(crate) struct ErrorCopy {
    pub title: &'static str,
    pub heading: &'static str,
    pub detail: &'static str,
}

const fn copy(title: &'static str, heading: &'static str, detail: &'static str) -> ErrorCopy {
    ErrorCopy { title, heading, detail }
}

/// One row of the catalog: the error codes that get one page, the words that are
/// both its window/tab title and its on-page heading, and its detail sentence.
/// The codes are raw `i32`s, matching how `on_load_error` carries the code.
type Row = (&'static [i32], &'static str, &'static str);

const CATALOG: &[Row] = &[
    // --- DNS -------------------------------------------------------
    (&[E::ERR_NAME_NOT_RESOLVED as i32], "This site can't be reached", "The server's DNS address could not be found."),
    (&[E::ERR_NAME_RESOLUTION_FAILED as i32], "This site can't be reached", "DNS lookup failed."),
    (&[E::ERR_ICANN_NAME_COLLISION as i32], "This site can't be reached", "The requested name collides with an internal name."),

    // --- TCP connect / reset ----------------------------------------
    (&[E::ERR_CONNECTION_TIMED_OUT as i32], "This site can't be reached", "The server took too long to respond."),
    (&[E::ERR_TIMED_OUT as i32], "This site can't be reached", "The operation timed out."),
    (&[E::ERR_CONNECTION_REFUSED as i32], "This site can't be reached", "The server refused to connect."),
    (&[E::ERR_CONNECTION_RESET as i32], "This site can't be reached", "The connection was reset."),
    (&[E::ERR_CONNECTION_CLOSED as i32], "This site can't be reached", "The connection was closed unexpectedly."),
    (&[E::ERR_CONNECTION_ABORTED as i32], "This site can't be reached", "The connection was aborted."),
    (&[E::ERR_CONNECTION_FAILED as i32], "This site can't be reached", "The connection failed."),
    (&[E::ERR_ADDRESS_UNREACHABLE as i32], "This site can't be reached", "The server's address is unreachable."),
    (&[E::ERR_ADDRESS_INVALID as i32], "This site can't be reached", "The server's address is invalid."),
    (&[E::ERR_SOCKET_NOT_CONNECTED as i32], "This site can't be reached", "The connection is not established."),
    (&[E::ERR_EMPTY_RESPONSE as i32], "This site can't be reached", "The server didn't send any data."),

    // --- Offline / network -------------------------------------------
    (&[E::ERR_INTERNET_DISCONNECTED as i32], "No internet connection", "Check your network cable, modem, and router, then try again."),
    (&[E::ERR_NETWORK_CHANGED as i32], "Network changed", "The network connection changed while the page was loading."),
    (&[E::ERR_NETWORK_IO_SUSPENDED as i32], "Network unavailable", "The network I/O was suspended (e.g. system sleep)."),
    (&[E::ERR_NETWORK_ACCESS_DENIED as i32], "Network access denied", "The operating system denied network access to this request."),

    // --- TLS / certificate --------------------------------------------
    (&[E::ERR_SSL_PROTOCOL_ERROR as i32], "Your connection isn't private", "A TLS/SSL protocol error occurred while connecting."),
    (&[E::ERR_CERT_COMMON_NAME_INVALID as i32, E::ERR_CERT_AUTHORITY_INVALID as i32, E::ERR_CERT_DATE_INVALID as i32, E::ERR_CERT_INVALID as i32, E::ERR_CERT_REVOKED as i32, E::ERR_CERT_WEAK_SIGNATURE_ALGORITHM as i32, E::ERR_CERT_WEAK_KEY as i32, E::ERR_CERT_CONTAINS_ERRORS as i32], "Your connection isn't private", "The site's security certificate is not trusted."),
    (&[E::ERR_SSL_VERSION_OR_CIPHER_MISMATCH as i32], "Your connection isn't private", "The site uses an unsupported TLS version or cipher."),
    (&[E::ERR_TLS13_DOWNGRADE_DETECTED as i32], "Your connection isn't private", "A possible TLS downgrade attack was detected."),
    (&[E::ERR_SSL_CLIENT_AUTH_CERT_NEEDED as i32], "Client certificate required", "The server requires a client certificate to continue."),

    // --- HTTP / response -----------------------------------------------
    (&[E::ERR_TOO_MANY_REDIRECTS as i32], "This page isn't working", "The page redirected too many times."),
    (&[E::ERR_INVALID_RESPONSE as i32], "This page isn't working", "The server sent an invalid response."),
    (&[E::ERR_RESPONSE_HEADERS_TOO_BIG as i32], "This page isn't working", "The server's response headers were too large."),
    (&[E::ERR_CONTENT_LENGTH_MISMATCH as i32, E::ERR_INCOMPLETE_CHUNKED_ENCODING as i32], "This page isn't working", "The connection was closed before the response finished."),

    // --- Blocked ---------------------------------------------------------
    (&[E::ERR_BLOCKED_BY_CLIENT as i32], "This content is blocked", "The request was blocked (e.g. by an extension)."),
    (&[E::ERR_BLOCKED_BY_RESPONSE as i32], "This content is blocked", "The server's response headers blocked this request."),
    (&[E::ERR_BLOCKED_BY_CSP as i32], "This content is blocked", "Blocked by the page's Content Security Policy."),
    (&[E::ERR_BLOCKED_BY_ORB as i32], "This content is blocked", "Blocked by opaque-response-blocking (cross-origin protection)."),
    (&[E::ERR_BLOCKED_BY_ADMINISTRATOR as i32], "This content is blocked", "Blocked by your administrator's policy."),

    // --- Address / scheme / general request ---------------------------
    // Chromium refuses to load pages from certain ports (6000, 6665-6669,
    // ...) whatever is listening there. Permanent, so navigation.rs does not
    // auto-retry it (see `is_permanent_load_error`).
    (&[E::ERR_UNSAFE_PORT as i32], "This port is blocked", "The browser engine refuses to load pages from this port, whatever is running on it."),
    (&[E::ERR_INVALID_URL as i32], "Invalid address", "The requested address is not a valid URL."),
    (&[E::ERR_UNKNOWN_URL_SCHEME as i32, E::ERR_DISALLOWED_URL_SCHEME as i32], "Unsupported address", "This URL scheme is not supported here."),
    (&[E::ERR_FILE_NOT_FOUND as i32], "File not found", "The requested file could not be found."),

    // --- Proxy -------------------------------------------------------
    (&[E::ERR_PROXY_CONNECTION_FAILED as i32, E::ERR_TUNNEL_CONNECTION_FAILED as i32], "Can't reach this page", "Could not connect to the configured proxy server."),
    (&[E::ERR_MANDATORY_PROXY_CONFIGURATION_FAILED as i32], "Proxy configuration failed", "The required proxy configuration could not be loaded."),
    (&[E::ERR_PAC_SCRIPT_FAILED as i32], "Proxy configuration failed", "The proxy auto-config (PAC) script failed to run."),
];

/// Look up human copy for a raw `cef_errorcode_t` value (as `i32`, matching
/// how `on_load_error` already carries the code). Falls through to a generic
/// entry for anything not explicitly listed.
pub(crate) fn describe(error_code_i32: i32) -> ErrorCopy {
    CATALOG
        .iter()
        .find(|(codes, _, _)| codes.contains(&error_code_i32))
        .map(|&(_, title, detail)| copy(title, title, detail))
        // Covers every other cef_errorcode_t: still a real title (never blank,
        // never the data: URI), with CEF's own error_text folded in by the
        // caller for the detail line.
        .unwrap_or(copy("This page isn't working", "This page isn't working", "Couldn't load this page."))
}

#[cfg(test)]
mod tests {
    use super::{describe, CATALOG};
    use cef::sys::cef_errorcode_t;

    /// A blocked port gets its own words, not the generic "This page isn't
    /// working" — the generic page is what made the 2026-10-02 incident
    /// undiagnosable from the window.
    #[test]
    fn a_blocked_port_is_described_in_its_own_words() {
        let copy = describe(cef_errorcode_t::ERR_UNSAFE_PORT as i32);
        assert_eq!(copy.title, "This port is blocked");
        assert_eq!(copy.heading, "This port is blocked");
        assert!(copy.detail.contains("port"));
        assert_ne!(copy.title, describe(cef_errorcode_t::ERR_FAILED as i32).title);
    }

    /// The first row that lists a code is the one it gets, so a code listed
    /// twice would have a row nobody ever sees.
    #[test]
    fn no_code_is_in_two_rows() {
        let mut seen = std::collections::HashSet::new();
        for (codes, title, _) in CATALOG {
            assert!(!codes.is_empty(), "a row with no code: {title}");
            for code in *codes {
                assert!(seen.insert(*code), "code {code} is listed twice");
            }
        }
    }

    /// A row is found by any of its codes; the title and the heading are the
    /// row's one phrase; a code in no row gets the generic page.
    #[test]
    fn a_code_gets_its_rows_words_and_an_unlisted_one_the_generic_page() {
        let dns = describe(cef_errorcode_t::ERR_NAME_NOT_RESOLVED as i32);
        assert_eq!((dns.title, dns.heading), ("This site can't be reached", "This site can't be reached"));
        assert_eq!(dns.detail, "The server's DNS address could not be found.");

        let proxy = describe(cef_errorcode_t::ERR_PROXY_CONNECTION_FAILED as i32);
        let tunnel = describe(cef_errorcode_t::ERR_TUNNEL_CONNECTION_FAILED as i32);
        assert_eq!(proxy.title, "Can't reach this page");
        assert_eq!((proxy.title, proxy.heading, proxy.detail), (tunnel.title, tunnel.heading, tunnel.detail));

        let unlisted = describe(i32::MIN);
        assert_eq!((unlisted.title, unlisted.heading), ("This page isn't working", "This page isn't working"));
        assert_eq!(unlisted.detail, "Couldn't load this page.");
    }
}
