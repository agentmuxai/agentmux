// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which browser panes an agent signed in on, so that Browser `close` can say when it would end the
//! only session a profile has for a site.
//!
//! A pane is recorded when Browser `signin` typed a saved login into it (the fill is the closest
//! thing srv sees to a sign-in: the page finishes it). The record is in memory and ends with the
//! pane. A profile's panes share their cookies, so a pane only matters when no other pane of the
//! same jar is recorded for the site (an Incognito jar is its identity: panes that share it share the session).

use std::collections::HashMap;
use std::sync::LazyLock;

use parking_lot::Mutex;

/// Block id to the `(jar, site)` pairs the agent signed in on there.
static SIGNED_IN: LazyLock<Mutex<HashMap<String, Vec<(String, String)>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The cookie jar a pane's page uses: its profile, or its Incognito identity. Panes that share an Incognito
/// identity (a popup inherits its opener's) share one jar, so they are keyed by the identity, not by the pane.
pub(crate) fn jar_of(profile: &str, incognito_identity: Option<&str>) -> String {
    incognito_identity.map_or_else(|| profile.to_string(), str::to_string)
}

/// Note that `block_id` was signed in to `site` in `jar`.
pub(crate) fn record(block_id: &str, jar: &str, site: &str) {
    let mut all = SIGNED_IN.lock();
    let pairs = all.entry(block_id.to_string()).or_default();
    let pair = (jar.to_string(), site.to_string());
    if !pairs.contains(&pair) {
        pairs.push(pair);
    }
}

/// The pane is gone.
pub(crate) fn forget(block_id: &str) {
    SIGNED_IN.lock().remove(block_id);
}

/// The sites for which closing `block_id` would leave its profile with no signed-in pane.
pub(crate) fn only_session_sites(block_id: &str) -> Vec<String> {
    let all = SIGNED_IN.lock();
    let Some(pairs) = all.get(block_id) else { return Vec::new() };
    let mut sites: Vec<String> = pairs
        .iter()
        .filter(|(jar, site)| !all.iter().any(|(other, others)| other != block_id && others.iter().any(|(j, s)| j == jar && s == site)))
        .map(|(_, site)| site.clone())
        .collect();
    sites.sort();
    sites.dedup();
    sites
}

/// What Browser `close` answers when it stopped short of closing: what the close would lose, and how to go on.
pub(crate) fn warning(sites: &[String]) -> String {
    let what = if let [one] = sites { format!("the only signed-in session for {one}") } else { format!("the only signed-in sessions for {}", sites.join(", ")) };
    format!("this pane holds {what}; closing it signs you out of the page (a persistent profile keeps its cookies). Pass force: true to close it anyway")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lone_signed_in_pane_is_the_only_session_and_a_second_one_in_the_profile_is_not() {
        let (a, b) = ("si-a", "si-b");
        record(a, "profile:lone-test", "https://site.example");
        assert_eq!(only_session_sites(a), vec!["https://site.example".to_string()]);
        // Another pane of the same profile, signed in to the same site, keeps the session.
        record(b, "profile:lone-test", "https://site.example");
        assert!(only_session_sites(a).is_empty());
        assert!(only_session_sites(b).is_empty());
        // When that pane goes, the first is the only one again.
        forget(b);
        assert_eq!(only_session_sites(a).len(), 1);
        forget(a);
        assert!(only_session_sites(a).is_empty(), "a pane never signed in has nothing to lose");
    }

    #[test]
    fn another_profile_or_another_site_or_an_incognito_jar_does_not_cover_the_pane() {
        let (a, b, c) = ("si2-a", "si2-b", "si2-c");
        record(a, "profile:cover-test", "https://site.example");
        record(b, "profile:cover-test-other", "https://site.example");
        record(c, "profile:cover-test", "https://other.example");
        assert_eq!(only_session_sites(a), vec!["https://site.example".to_string()]);
        let (i, j) = ("si2-i", "si2-j");
        let (ji, jj) = (jar_of("personal", Some("incognito:aaaaaaaa-1111")), jar_of("personal", Some("incognito:bbbbbbbb-2222")));
        record(i, &ji, "https://site.example");
        record(j, &jj, "https://site.example");
        assert_eq!(only_session_sites(i).len(), 1);
        // Two panes of one Incognito identity share its jar: each covers the other.
        let k = "si2-k";
        record(k, &ji, "https://site.example");
        assert!(only_session_sites(i).is_empty() && only_session_sites(k).is_empty());
        for pane in [a, b, c, i, j, k] {
            forget(pane);
        }
    }

    #[test]
    fn the_warning_names_the_site_and_the_way_on() {
        let w = warning(&["https://site.example".to_string()]);
        assert!(w.contains("only signed-in session for https://site.example") && w.contains("force: true"), "{w}");
        assert!(w.contains("signs you out of the page (a persistent profile keeps its cookies)"), "{w}");
        assert!(warning(&["https://a.example".into(), "https://b.example".into()]).contains("sessions for https://a.example, https://b.example"));
    }
}
