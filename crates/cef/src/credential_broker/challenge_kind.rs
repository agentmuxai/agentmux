// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether an HTTP auth challenge is the page itself or a subresource.
//!
//! CEF's auth callback names the server, not the request. A main-frame
//! navigation to that server, noted when the request starts, means the
//! page asked. A redirect of that navigation is noted for the new host
//! too: the challenge names the server that answered, which may not be
//! the host the navigation started at, and the main frame still shows
//! the previous page until the load commits. Other requests to a server
//! do not erase its navigation note for a short while, so a page load
//! and the images it starts share one question. After that, a request
//! that is not a navigation is a subresource. A page still waiting for
//! its document asks as the page however long that takes: a person can
//! take a while to answer, and so can the site.

use parking_lot::Mutex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// How long a main-frame navigation still counts as the page asking once its document is there, or its load is over.
const NOTE_TTL: Duration = Duration::from_secs(30);
const NOTE_CAP: usize = 64;

struct Note {
    browser: i32,
    host: String,
    main_navigation: bool,
    /// A navigation whose document hasn't started loading: what asks for a sign-in now is that page itself.
    document_pending: bool,
    /// The browser hasn't said that this load is over.
    loading: bool,
    at: Instant,
}

impl Note {
    fn stands(&self, now: Instant) -> bool {
        (self.document_pending && self.loading) || now.duration_since(self.at) < NOTE_TTL
    }
}

fn notes() -> &'static Mutex<Vec<Note>> {
    static CELL: OnceLock<Mutex<Vec<Note>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(Vec::new()))
}

pub(crate) fn host_of(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    Some(bare(url.host_str()?))
}

fn bare(host: &str) -> String {
    host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase()
}

fn same_host(a: &str, b: &str) -> bool {
    bare(a) == bare(b)
}

fn prune(list: &mut Vec<Note>, now: Instant) {
    list.retain(|n| n.stands(now));
    if list.len() > NOTE_CAP {
        let drop_n = list.len() - NOTE_CAP;
        list.drain(0..drop_n);
    }
}

/// A main-frame navigation, or any other request, to the host in `url`.
/// A navigation stays for [`NOTE_TTL`] even when later requests to that
/// host are not navigations: those belong to the page that just loaded.
/// A new navigation takes the place of one still waiting for its document.
pub(crate) fn note_request(browser: i32, url: &str, main_navigation: bool) {
    let Some(host) = host_of(url) else { return };
    let mut list = notes().lock();
    let now = Instant::now();
    prune(&mut list, now);
    let navigation_stands = list.iter().any(|n| {
        n.browser == browser && n.main_navigation && same_host(&n.host, &host) && n.stands(now)
    });
    if !main_navigation && navigation_stands {
        return;
    }
    list.retain(|n| !(n.browser == browser && same_host(&n.host, &host)));
    if main_navigation {
        end_loads(&mut list, browser);
    }
    list.push(Note { browser, host, main_navigation, document_pending: main_navigation, loading: main_navigation, at: now });
}

fn end_loads(list: &mut [Note], browser: i32) {
    for note in list.iter_mut().filter(|n| n.browser == browser) {
        note.loading = false;
    }
}

/// `browser` stopped loading, or closed: a navigation that got no document (a download, an empty answer, a stop, an error)
/// no longer waits for one.
pub(crate) fn load_ended(browser: i32) {
    end_loads(&mut notes().lock(), browser);
}

/// The main frame of `browser` started loading a document: from here, what asks is something the page asked for.
pub(crate) fn document_started(browser: i32) {
    for note in notes().lock().iter_mut().filter(|n| n.browser == browser) {
        note.document_pending = false;
    }
}

fn page_challenges() -> &'static Mutex<Vec<String>> {
    static CELL: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(Vec::new()))
}

/// The parked request `request_id` is the main page's own sign-in box.
pub(crate) fn note_page_challenge(request_id: &str) {
    let mut list = page_challenges().lock();
    if list.len() >= NOTE_CAP {
        list.remove(0);
    }
    list.push(request_id.to_string());
}

/// Whether `request_id` was noted by [`note_page_challenge`].
pub(crate) fn is_page_challenge(request_id: &str) -> bool {
    page_challenges().lock().iter().any(|r| r == request_id)
}

fn seen(list: &[Note], browser: i32, host: &str, main: bool, now: Instant) -> bool {
    list.iter().any(|n| {
        n.browser == browser && n.main_navigation == main && same_host(&n.host, host) && n.stands(now)
    })
}

/// What the page was doing when the challenge arrived. Read on the CEF
/// thread, where the browser is still valid.
#[derive(Clone, Debug)]
pub(crate) struct Page {
    pub main_host: Option<String>,
    pub recent_navigation: bool,
    pub recent_other: bool,
    /// The challenge is for the main page's own document.
    pub own_document: bool,
}

pub(crate) fn page_for(browser_id: i32, challenge_host: &str, main_frame_url: Option<&str>) -> Page {
    let now = Instant::now();
    let list = notes().lock();
    Page {
        main_host: main_frame_url.and_then(host_of),
        recent_navigation: seen(&list, browser_id, challenge_host, true, now),
        recent_other: seen(&list, browser_id, challenge_host, false, now),
        own_document: list.iter().any(|n| {
            n.browser == browser_id && n.document_pending && same_host(&n.host, challenge_host) && n.stands(now)
        }),
    }
}

/// A challenge that is not the page's own load. A proxy always asks, and
/// so does a challenge with no host: there is nothing to call a subresource.
pub(crate) fn is_subresource(is_proxy: bool, challenge_host: &str, page: &Page) -> bool {
    if is_proxy || challenge_host.is_empty() {
        return false;
    }
    if page.recent_navigation {
        return false;
    }
    if page.recent_other {
        return true;
    }
    !page.main_host.as_deref().is_some_and(|host| same_host(host, challenge_host))
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

    fn begin() -> parking_lot::MutexGuard<'static, ()> {
        let guard = TEST_LOCK.lock();
        notes().lock().clear();
        guard
    }

    fn page(browser: i32, host: &str, main_url: Option<&str>) -> Page {
        page_for(browser, host, main_url)
    }

    #[test]
    fn a_main_frame_navigation_is_the_page_even_after_an_image_on_the_same_host() {
        let _guard = begin();
        note_request(7, "https://pulse.example/", true);
        note_request(7, "https://pulse.example/icon.png", false);
        let p = page(7, "pulse.example", Some("https://pulse.example/"));
        assert!(!is_subresource(false, "pulse.example", &p));
    }

    #[test]
    fn only_the_document_being_loaded_is_the_pages_own_challenge() {
        let _guard = begin();
        note_request(7, "https://pulse.example/", true);
        assert!(page(7, "pulse.example", None).own_document);
        document_started(7);
        // A script or image the page then asks for, on the same host: still the page's host, not its document.
        note_request(7, "https://pulse.example/data.json", false);
        let p = page(7, "pulse.example", Some("https://pulse.example/"));
        assert!(!p.own_document);
        assert!(!is_subresource(false, "pulse.example", &p), "who is asked doesn't change");
        note_request(7, "https://qa.example/data.json", false);
        assert!(!page(7, "qa.example", Some("https://pulse.example/")).own_document);
    }

    /// The notes as they are once [`NOTE_TTL`] has passed.
    fn wait() {
        for n in notes().lock().iter_mut() {
            n.at = n.at.checked_sub(NOTE_TTL).expect("the computer has been on for longer than that");
        }
    }

    /// Whether a challenge now is the page's own document, and whether it is a subresource's.
    fn asked(host: &str, main_url: Option<&str>) -> (bool, bool) {
        let p = page(7, host, main_url);
        (p.own_document, is_subresource(false, host, &p))
    }

    #[test]
    fn a_page_waiting_for_its_document_asks_as_the_page_however_long_it_takes() {
        let _guard = begin();
        let before = Some("https://dashboard.example/");
        note_request(7, "https://slow.example/", true);
        wait();
        assert_eq!(asked("slow.example", before), (true, false));
        // Another request of the browser neither ends the wait nor takes the page's place.
        note_request(7, "https://slow.example/favicon.ico", false);
        wait();
        assert_eq!(asked("slow.example", before), (true, false));
        // The document is there: from here the short while counts.
        document_started(7);
        assert_eq!(asked("slow.example", before), (false, true));
    }

    #[test]
    fn a_navigation_that_got_no_document_stops_waiting_for_one() {
        let _guard = begin();
        let shown = Some("https://dashboard.example/");
        note_request(7, "https://files.example/report.zip", true);
        load_ended(7);
        assert_eq!(asked("files.example", shown), (true, false), "for the short while it still counts");
        wait();
        assert_eq!(asked("files.example", shown), (false, true));
        // One that another navigation took the place of, neither.
        note_request(7, "https://first.example/", true);
        note_request(7, "https://second.example/", true);
        wait();
        assert_eq!(asked("first.example", shown), (false, true));
        assert_eq!(asked("second.example", shown), (true, false));
        // Another browser's load ending changes nothing here.
        load_ended(8);
        assert_eq!(asked("second.example", shown), (true, false));
    }

    #[test]
    fn an_image_with_no_navigation_is_a_subresource_even_on_the_page_host() {
        let _guard = begin();
        note_request(7, "https://qa.example/icons/weather/01n.png", false);
        let p = page(7, "qa.example", Some("https://qa.example/"));
        assert!(is_subresource(false, "qa.example", &p));
    }

    #[test]
    fn a_different_host_with_no_navigation_is_a_subresource() {
        let _guard = begin();
        let p = page(7, "qa.example", Some("https://dashboard.example/"));
        assert!(is_subresource(false, "qa.example", &p));
    }

    #[test]
    fn the_page_host_with_no_note_still_asks() {
        let _guard = begin();
        let p = page(7, "pulse.example", Some("https://pulse.example/"));
        assert!(!is_subresource(false, "pulse.example", &p));
    }

    #[test]
    fn a_proxy_and_an_empty_host_always_ask() {
        let _guard = begin();
        note_request(7, "https://qa.example/icon.png", false);
        let p = page(7, "qa.example", Some("https://dashboard.example/"));
        assert!(!is_subresource(true, "qa.example", &p));
        assert!(!is_subresource(false, "", &p));
    }

    #[test]
    fn a_redirect_onto_another_host_is_still_the_page_while_the_old_page_shows() {
        let _guard = begin();
        note_request(7, "https://apex.example/", true);
        note_request(7, "https://www.example/", true);
        let p = page(7, "www.example", Some("https://dashboard.example/"));
        assert!(!is_subresource(false, "www.example", &p));
    }

    #[test]
    fn another_browsers_navigation_does_not_count() {
        let _guard = begin();
        note_request(7, "https://pulse.example/", true);
        let p = page(8, "pulse.example", Some("https://other.example/"));
        assert!(is_subresource(false, "pulse.example", &p));
    }
}
