// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Chrome brand on a browser pane's very first request.
//!
//! CEF reports the engine only: `Sec-Ch-Ua: "Not:A-Brand";v="8", "Chromium";v="156"`, with no `"Google Chrome"`. A
//! pane gets the full list from a DevTools call made after the pane exists (`browser_pane::client_hints`), so a pane
//! opened straight at a sign-in page (AWS root sign-in) sent its first requests, where the site starts its risk
//! session, as an unknown client. This request handler rewrites the two brand headers of every request a browser pane
//! sends, before it leaves, so the first one carries the list too. The DevTools override stays for what a page reads
//! from `navigator.userAgentData`; both give the same list.

use cef::*;

const CHROME: &str = "Google Chrome";
const ENGINE: &str = "Chromium";

/// The brand headers: the short list every request carries, and the full-version list a site asks for.
const HEADERS: [&str; 2] = ["Sec-Ch-Ua", "Sec-Ch-Ua-Full-Version-List"];

/// `value` (a `Sec-Ch-Ua` or `Sec-Ch-Ua-Full-Version-List` header) with the Chrome brand added, at the engine's own
/// version. None when it already lists Chrome, or has no Chromium brand to take the version from.
pub(crate) fn with_chrome_brand(value: &str) -> Option<String> {
    let mut engine_version = None;
    for entry in value.split(',') {
        let (brand, version) = brand_and_version(entry)?;
        if brand == CHROME {
            return None;
        }
        if brand == ENGINE {
            engine_version = Some(version);
        }
    }
    let version = engine_version?;
    Some(format!("{}, \"{CHROME}\";v=\"{version}\"", value.trim_end()))
}

/// `"Chromium";v="156"` as (`Chromium`, `156`). None for anything else, so an odd header is left as it is.
fn brand_and_version<'a>(entry: &'a str) -> Option<(&'a str, &'a str)> {
    let (brand, version) = entry.trim().split_once(";v=")?;
    let unquote = |s: &'a str| s.strip_prefix('"')?.strip_suffix('"');
    Some((unquote(brand)?, unquote(version)?))
}

/// Does a request handler's resource handler apply? Only to a browser pane: an app window's own requests are the app's.
pub(crate) fn applies_to(is_browser_pane: bool) -> bool {
    is_browser_pane
}

wrap_resource_request_handler! {
    pub(crate) struct BrandHandler;

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            if let Some(request) = request {
                for name in HEADERS {
                    let key = CefString::from(name);
                    let current = CefString::from(&request.header_by_name(Some(&key))).to_string();
                    if let Some(with_chrome) = with_chrome_brand(&current) {
                        request.set_header_by_name(Some(&key), Some(&CefString::from(with_chrome.as_str())), 1);
                    }
                }
            }
            ReturnValue::CONTINUE
        }

        fn on_resource_redirect(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _response: Option<&mut Response>,
            new_url: Option<&mut CefString>,
        ) {
            // The handler is created for the first URL only. A main-frame redirect
            // (an apex host to www) is still the page, so the host that will answer
            // is noted before it can challenge.
            let (Some(browser), Some(request), Some(new_url)) = (browser, request, new_url) else {
                return;
            };
            if request.resource_type().get_raw() != ResourceType::MAIN_FRAME.get_raw() {
                return;
            }
            let url = new_url.to_string();
            crate::credential_broker::challenge_kind::note_request(browser.identifier(), &url, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_browser_pane_gets_the_handler() {
        assert!(applies_to(true));
        assert!(!applies_to(false));
    }

    #[test]
    fn the_first_request_gets_the_chrome_brand_beside_the_engines() {
        let engine = r#""Not:A-Brand";v="8", "Chromium";v="156""#;
        assert_eq!(
            with_chrome_brand(engine).as_deref(),
            Some(r#""Not:A-Brand";v="8", "Chromium";v="156", "Google Chrome";v="156""#)
        );
    }

    #[test]
    fn the_full_version_list_keeps_the_engines_full_version() {
        let engine = r#""Not:A-Brand";v="8.0.0.0", "Chromium";v="156.0.7778.97""#;
        assert_eq!(
            with_chrome_brand(engine).as_deref(),
            Some(r#""Not:A-Brand";v="8.0.0.0", "Chromium";v="156.0.7778.97", "Google Chrome";v="156.0.7778.97""#)
        );
    }

    #[test]
    fn a_list_that_already_names_chrome_is_left_alone() {
        assert_eq!(with_chrome_brand(r#""Not:A-Brand";v="8", "Chromium";v="156", "Google Chrome";v="156""#), None);
    }

    #[test]
    fn a_request_without_the_header_or_with_an_odd_one_is_left_alone() {
        assert_eq!(with_chrome_brand(""), None);
        assert_eq!(with_chrome_brand(r#""Not:A-Brand";v="8""#), None);
        assert_eq!(with_chrome_brand("Chromium 156"), None);
    }
}
