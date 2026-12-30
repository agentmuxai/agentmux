// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a new window a browser pane's page asks for goes
//! (docs/specs/SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md §2–§3).
//!
//! Pure, so the whole table is tested here; `on_before_popup` gathers the
//! facts and acts on the answer. The page chooses the kind by what it asked
//! for; `agentmux_common::popup_rules` decides whether it is honored.

use agentmux_common::popup_rules;

/// What the page asked for, from CEF's `WindowOpenDisposition`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// `window.open` with popup features (a size, `popup`): a bare window.
    Popup,
    /// A new window (shift-click, some `window.open` calls): a full browsing
    /// context, so a pane.
    Window,
    /// A new tab (`target=_blank`, `window.open(url)`, middle-click): a pane.
    Tab,
    /// Anything else (the current tab, save-to-disk, …): left as before.
    Other,
}

/// Where it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// A real CEF child popup window (`on_before_popup` returns false).
    NativeWindow,
    /// A browser pane opened by srv: a tab of the opener's pane, or beside it for a window.
    Pane,
    /// The person's system browser (what popups always did).
    SystemBrowser,
    /// The opener's own frame (what links always did).
    LoadInFrame,
    /// Nothing.
    Cancel,
}

pub(crate) struct Request<'a> {
    pub asked: Asked,
    pub url: &'a str,
    /// The opener page's address.
    pub opener_url: &'a str,
    pub user_gesture: bool,
    /// The browser-pane block that opened it (the root pane, for a popup's
    /// own popup), if known.
    pub opener: Option<&'a str>,
    /// Does an agent own that pane (srv's set, as the host last heard it)?
    pub opener_owned: bool,
    /// Popup windows that pane has open or being created.
    pub windows_open: usize,
    /// A known sign-in provider's authorization URL (`is_known_idp_host` and
    /// `is_oauth_authorization_url`): the native popup it always got.
    pub sign_in: bool,
    /// A known sign-in provider's host, whatever the path (`is_known_idp_host`): a page there that a person
    /// opened from a click may be waiting on its opener.
    pub idp_host: bool,
    /// The host's own replay of a stopped ask (`allowed_origins` pending replays): this very
    /// `window.open` is the replay, noted by the replay task just before it ran. Only the host's
    /// replay is ever marked, never a page's own call.
    pub replayed: bool,
    /// An http(s) URL off this machine (`is_external_http_url`).
    pub external: bool,
    /// AgentMux's own origins (its frontend, srv), never opened in-app.
    pub own_origins: &'a [String],
}

pub(crate) fn route(r: &Request) -> Route {
    let fallback = |asked: Asked| match asked {
        Asked::Tab => Route::LoadInFrame,
        _ => Route::SystemBrowser,
    };
    match r.asked {
        Asked::Other => return Route::LoadInFrame,
        // A sign-in provider's popup keeps the native window it has always
        // had, whatever else holds. Only a popup: a sign-in link opened as a
        // new window (shift-click) asked for a full browsing context.
        Asked::Popup if r.sign_in => return Route::NativeWindow,
        // The host's replay of a stopped sign-in-provider tab ask, re-asked with popup features
        // and no gesture: it keeps the native window with its opener the click would have got,
        // instead of landing as a pane with none. Marked only for the host's own replay of a
        // click's ask (`popup_replay_native` checked the gesture when it stopped the ask), and
        // held to the same known pane and popup cap as the click itself.
        Asked::Popup if r.replayed && r.idp_host && r.opener.is_some() && r.windows_open < popup_rules::MAX_POPUPS_PER_PANE => {
            return Route::NativeWindow
        }
        // A sign-in provider's page a click opened as a tab (`window.open(url)` with no features, a `_blank`
        // link) is as often a sign-in step that talks to its opener (`window.opener`, `postMessage`) as a plain
        // link: a separate pane has no opener and the step never finishes. It gets the child window too, and
        // only for a click, with the pane known and under the popup cap, like any window.
        Asked::Tab if r.idp_host && r.user_gesture && r.opener.is_some() && r.windows_open < popup_rules::MAX_POPUPS_PER_PANE => {
            return Route::NativeWindow
        }
        _ => {}
    }
    if let Some(decided) = route_without_a_site(r) {
        return decided;
    }
    let loopback_ok = popup_rules::loopback_allowed(r.url, r.opener_url, r.own_origins);
    if !r.external && !loopback_ok {
        // An internal address: a link loads in place as before; a popup is
        // dropped, so a page can't put AgentMux's own pages in a window.
        return match r.asked {
            Asked::Tab => Route::LoadInFrame,
            _ => Route::Cancel,
        };
    }
    if r.opener.is_none() {
        return fallback(r.asked);
    }
    // srv counts popup panes itself when it opens one; the host counts its
    // popup windows.
    let open = if r.asked == Asked::Popup { r.windows_open } else { 0 };
    match popup_rules::decide(r.url, r.opener_url, r.user_gesture, r.opener_owned, open) {
        Ok(()) if r.asked == Asked::Popup => Route::NativeWindow,
        Ok(()) => Route::Pane,
        Err(_) => fallback(r.asked),
    }
}

/// The addresses that name no site: `about:`, `blob:` and `data:`; None for any other. A blank or `blob:` window is
/// one the opener's own script fills (a payment, an export, a PDF), so it gets a window that keeps its opener, after a
/// click and under the cap, or nothing. The others get nothing. None of them is ever loaded in the opener's frame.
fn route_without_a_site(r: &Request) -> Option<Route> {
    let (scheme, rest) = r.url.split_once(':')?;
    let is = |s: &str| scheme.eq_ignore_ascii_case(s);
    if !(is("about") || is("blob") || is("data")) {
        return None;
    }
    let page = rest.split(['?', '#']).next().unwrap_or_default();
    let filled_by_the_opener = is("blob") || (is("about") && page.eq_ignore_ascii_case("blank"));
    let may_open = r.user_gesture && r.opener.is_some() && r.windows_open < popup_rules::MAX_POPUPS_PER_PANE;
    Some(if filled_by_the_opener && may_open { Route::NativeWindow } else { Route::Cancel })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPENER_URL: &str = "https://console.example.com/home";

    fn req(asked: Asked, url: &str) -> Request<'static> {
        Request {
            asked,
            url: Box::leak(url.to_string().into_boxed_str()),
            opener_url: OPENER_URL,
            user_gesture: true,
            opener: Some("pane-1"),
            opener_owned: false,
            windows_open: 0,
            sign_in: false,
            idp_host: false,
            replayed: false,
            external: !popup_rules::is_loopback(url),
            own_origins: &[],
        }
    }

    #[test]
    fn the_page_chooses_window_or_pane() {
        let same_site = "https://signin.example.com/x";
        assert_eq!(route(&req(Asked::Popup, same_site)), Route::NativeWindow);
        assert_eq!(route(&req(Asked::Window, same_site)), Route::Pane);
        assert_eq!(route(&req(Asked::Tab, same_site)), Route::Pane);
        assert_eq!(route(&req(Asked::Other, same_site)), Route::LoadInFrame);
    }

    #[test]
    fn not_honored_falls_back_to_what_each_did_before() {
        // Another site, from a person's pane.
        let other = "https://shop.other.org/";
        assert_eq!(route(&req(Asked::Popup, other)), Route::SystemBrowser);
        assert_eq!(route(&req(Asked::Window, other)), Route::SystemBrowser);
        assert_eq!(route(&req(Asked::Tab, other)), Route::LoadInFrame);
        // No click.
        let mut r = req(Asked::Popup, "https://signin.example.com/x");
        r.user_gesture = false;
        assert_eq!(route(&r), Route::SystemBrowser);
        // The pane that opened it isn't known.
        let mut r = req(Asked::Popup, "https://signin.example.com/x");
        r.opener = None;
        assert_eq!(route(&r), Route::SystemBrowser);
    }

    #[test]
    fn an_agent_owned_pane_keeps_other_sites_in_app() {
        let mut r = req(Asked::Popup, "https://pay.other.org/");
        r.opener_owned = true;
        assert_eq!(route(&r), Route::NativeWindow);
        r.asked = Asked::Tab;
        assert_eq!(route(&r), Route::Pane);
    }

    // `window.open('about:blank')` filled later, and `window.open(URL.createObjectURL(pdf))`: the page they were asked
    // from, and what is typed in it, stays.
    #[test]
    fn a_blank_or_blob_window_never_replaces_the_page() {
        for url in ["about:blank", "About:Blank#receipt", "blob:https://console.example.com/0f1e"] {
            for asked in [Asked::Popup, Asked::Window, Asked::Tab] {
                let mut r = req(asked, url);
                r.external = false;
                assert_eq!(route(&r), Route::NativeWindow, "{url} {asked:?}");
                // No click, past the cap, or an unknown pane: nothing.
                r.user_gesture = false;
                assert_eq!(route(&r), Route::Cancel, "{url} {asked:?}");
                r.user_gesture = true;
                r.windows_open = popup_rules::MAX_POPUPS_PER_PANE;
                assert_eq!(route(&r), Route::Cancel, "{url} {asked:?}");
                r.windows_open = 0;
                r.opener = None;
                assert_eq!(route(&r), Route::Cancel, "{url} {asked:?}");
            }
        }
    }

    // An address that is itself content, or a browser page: not loaded for the page that asked, in any form.
    #[test]
    fn a_data_or_other_about_address_is_not_opened_at_all() {
        for url in ["data:text/html,<h1>x</h1>", "DATA:text/html;base64,PGgxPg==", "about:version", "about:blankety"] {
            for asked in [Asked::Popup, Asked::Window, Asked::Tab] {
                let mut r = req(asked, url);
                r.external = false;
                assert_eq!(route(&r), Route::Cancel, "{url} {asked:?}");
            }
        }
    }

    #[test]
    fn popup_windows_are_capped_per_pane() {
        let mut r = req(Asked::Popup, "https://signin.example.com/x");
        r.windows_open = popup_rules::MAX_POPUPS_PER_PANE;
        assert_eq!(route(&r), Route::SystemBrowser);
        // Panes are counted by srv, not here.
        r.asked = Asked::Tab;
        assert_eq!(route(&r), Route::Pane);
    }

    #[test]
    fn a_sign_in_provider_always_gets_its_native_popup() {
        let mut r = req(Asked::Popup, "https://accounts.google.com/o/oauth2/v2/auth?client_id=x");
        r.sign_in = true;
        r.user_gesture = false;
        r.opener = None;
        assert_eq!(route(&r), Route::NativeWindow);
    }

    #[test]
    fn a_replayed_sign_in_popup_still_gets_its_native_window_without_a_gesture() {
        // The replay's real inputs (allowed_origins::popup_replay_native): a stopped sign-in
        // popup re-asked with popup features and no gesture, its site now on the pane's list.
        // It must still route to the native window with its opener, or the replay would lose it.
        let mut r = req(Asked::Popup, "https://accounts.google.com/o/oauth2/v2/auth?client_id=x");
        r.sign_in = true;
        r.user_gesture = false;
        assert_eq!(route(&r), Route::NativeWindow, "the replay keeps the opener a sign-in step reports back to");
    }

    #[test]
    fn a_replayed_sign_in_tab_keeps_its_native_window_without_a_gesture() {
        // A stopped IdP tab ask (a click's `window.open(url)` to `ServiceLogin`) replayed by the
        // host with popup features: no gesture reaches the replay, so without the replay mark it
        // would fall through to the system browser and lose its opener.
        let mut r = req(Asked::Popup, "https://accounts.google.com/ServiceLogin?service=youtube");
        r.idp_host = true;
        r.replayed = true;
        r.user_gesture = false;
        assert_eq!(route(&r), Route::NativeWindow, "the replay of a stopped IdP tab keeps its opener");
        // The mark is the host's, not the page's: the same ask without it (a script's own
        // gesture-less popup to a provider host) is never a native window.
        r.replayed = false;
        assert_ne!(route(&r), Route::NativeWindow, "an unmarked gesture-less popup to an IdP host gets no window");
        // And the mark alone, off a provider host, confers nothing.
        r.replayed = true;
        r.idp_host = false;
        assert_ne!(route(&r), Route::NativeWindow, "a replayed ask off a provider host follows the ordinary rules");
        // The replay is held to the click's own terms: a known pane, under the popup cap.
        r.idp_host = true;
        r.opener = None;
        assert_ne!(route(&r), Route::NativeWindow, "a replay with no known opener gets no window");
        r.opener = Some("pane-1");
        r.windows_open = popup_rules::MAX_POPUPS_PER_PANE;
        assert_ne!(route(&r), Route::NativeWindow, "a replay past the popup cap gets no window");
    }

    #[test]
    fn a_sign_in_providers_tab_from_a_click_gets_a_window_with_its_opener() {
        // The sign-in step a page opens with `window.open(url)`: not OAuth-shaped, still the provider's own host.
        let mut r = req(Asked::Tab, "https://accounts.google.com/ServiceLogin?service=youtube");
        r.idp_host = true;
        r.opener_url = "https://studio.youtube.com/";
        assert_eq!(route(&r), Route::NativeWindow);
        // Not for a script's own call, an unknown pane, or past the cap.
        r.user_gesture = false;
        assert_ne!(route(&r), Route::NativeWindow);
        r.user_gesture = true;
        r.opener = None;
        assert_ne!(route(&r), Route::NativeWindow);
        r.opener = Some("pane-1");
        r.windows_open = popup_rules::MAX_POPUPS_PER_PANE;
        assert_ne!(route(&r), Route::NativeWindow);
    }

    #[test]
    fn only_a_known_providers_host_gets_that_window_for_a_tab() {
        let mut r = req(Asked::Tab, "https://accounts.example.net/ServiceLogin");
        r.opener_url = "https://studio.example.net/";
        assert_eq!(route(&r), Route::Pane);
        r.opener_url = OPENER_URL;
        assert_eq!(route(&r), Route::LoadInFrame);
    }

    #[test]
    fn a_sign_in_link_opened_as_a_window_follows_the_window_rules() {
        // Shift-click on a sign-in link from the provider's own site: a pane.
        let mut r = req(Asked::Window, "https://accounts.google.com/o/oauth2/v2/auth?client_id=x");
        r.sign_in = true;
        r.opener_url = "https://www.google.com/";
        assert_eq!(route(&r), Route::Pane);
        // From another site, a person's pane: the system browser, as any window.
        r.opener_url = OPENER_URL;
        assert_eq!(route(&r), Route::SystemBrowser);
    }

    #[test]
    fn loopback_only_on_the_openers_own_origin_and_never_agentmuxs() {
        let own = vec!["http://localhost:5300".to_string()];
        let mut r = req(Asked::Popup, "http://localhost:3000/popup");
        r.opener_url = "http://localhost:3000/";
        r.own_origins = Box::leak(own.into_boxed_slice());
        assert_eq!(route(&r), Route::NativeWindow);
        // Another port.
        r.url = "http://localhost:3001/popup";
        assert_eq!(route(&r), Route::Cancel);
        // AgentMux's own frontend.
        r.url = "http://localhost:5300/x";
        r.opener_url = "http://localhost:5300/";
        assert_eq!(route(&r), Route::Cancel);
        // A link to an internal address still loads in place.
        r.asked = Asked::Tab;
        assert_eq!(route(&r), Route::LoadInFrame);
    }
}
