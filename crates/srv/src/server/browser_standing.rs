// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's standing grants: "this agent may do these things on this
//! site, until I say otherwise"
//! (docs/specs/SPEC_BROWSER_WEB_TERMINAL_TYPING_2026_10_23.md §3).
//!
//! A row names one agent and one site (with, for a preset, the frames of other
//! sites that belong to it) and the powers it carries. It is a
//! setting: it lives in a file in the config folder and survives restarts. A
//! row grants nothing by itself. When its agent works on a pane showing a
//! site the row names, [`activate_at`] makes a pane grant from it (the strip,
//! Stop, Pause, Take over and the idle rule are the pane grant's), so the
//! agent never has to ask again and the person's controls are the ones they
//! already know.
//!
//! Only the person writes rows: through the Settings window
//! (`app_api/browser_grants.rs`, which checks that), or by answering a
//! request banner with "Always". No agent route reaches this module.

use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::server::browser_bypass as bypass;
use crate::server::browser_powers::{self, Power};
use crate::server::browser_row_file::{self as row_file, RowFile};
use crate::server::AppState;

/// The file the rows are kept in, in the config folder.
const FILE_NAME: &str = "browser-standing-grants.json";

/// Most rows kept: a list this long is a mistake, not a use.
const MAX_ROWS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Row {
    pub id: String,
    /// The agent's id (its slug), as `request_auto_approve` sees it.
    pub agent: String,
    /// The sites, in `allowed_origins` normal form: the one the person sees
    /// first, then any whose frames belong to it (Cloud Shell's terminal runs
    /// in a frame of another site than the page that shows it).
    pub origins: Vec<String>,
    /// The wire names of the powers, committing clicks always among them.
    pub powers: Vec<String>,
    /// Milliseconds since the Unix epoch.
    pub granted_at_ms: i64,
    /// The uid of the agent the row was made for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
}

impl Row {
    /// The powers as the grant module knows them.
    pub(crate) fn powers(&self) -> Vec<Power> {
        browser_powers::parse(Some(&self.powers)).unwrap_or_else(|_| vec![Power::Clicks])
    }
}

/// `rows` as the file at `path` (None: nowhere, for tests). The error says what failed, for the person.
pub(crate) fn write_rows<T: Serialize>(path: Option<&std::path::Path>, rows: &[T]) -> Result<(), String> {
    let Some(path) = path else { return Ok(()) };
    let bytes = serde_json::to_vec_pretty(rows).map_err(|e| format!("couldn't encode the rows: {e}"))?;
    write_atomic(path, &bytes).map_err(|e| format!("couldn't save {}: {e}; nothing was changed", path.display()))
}

/// Write `bytes` to `path` so a reader never sees half a file: a temp file in
/// the same folder, flushed, then renamed over it.
pub(crate) fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no folder to write in"))?;
    std::fs::create_dir_all(parent)?;
    let mut tmp = tempfile::Builder::new().prefix(".standing-grants-").suffix(".json").tempfile_in(parent)?;
    tmp.as_file_mut().write_all(bytes)?;
    tmp.as_file_mut().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn store() -> std::sync::MutexGuard<'static, RowFile<Row>> {
    static S: OnceLock<Mutex<RowFile<Row>>> = OnceLock::new();
    // Tests that go through here keep the rows in memory, never in the real config folder.
    #[cfg(test)]
    let open = RowFile::in_memory;
    #[cfg(not(test))]
    let open = || RowFile::at(crate::backend::base::get_mux_config_dir().join(FILE_NAME));
    S.get_or_init(|| Mutex::new(open())).lock().unwrap_or_else(|p| p.into_inner())
}

/// The row of `rows` that lets `agent` work on `url`, if one does. A page with
/// no web origin (`about:blank`, `data:`) is never covered.
fn find<'a>(rows: &'a [Row], agent: &str, url: &str) -> Option<&'a Row> {
    agentmux_common::allowed_origins::target_origin(url)?;
    rows.iter()
        .find(|r| r.agent.eq_ignore_ascii_case(agent) && agentmux_common::allowed_origins::allows(&r.origins, url))
}

/// Add or replace the row for `agent` on `sites` (the first names the row).
/// A wildcard (`*.example.com`) is only for a preset or a banner the person
/// answered (`wildcard_ok`): a row the person types in names one site.
fn upsert_in(
    rows: &mut Vec<Row>,
    agent: &str,
    sites: &[String],
    powers: &[String],
    wildcard_ok: bool,
    now_ms: i64,
) -> Result<Row, String> {
    let agent = agent.trim().to_ascii_lowercase();
    if agent.is_empty() {
        return Err("name the agent".to_string());
    }
    if sites.is_empty() {
        return Err("name the site".to_string());
    }
    let origins = agentmux_common::allowed_origins::parse_list(sites)?;
    if !wildcard_ok {
        if let Some(wild) = origins.iter().find(|o| o.contains("://*.")) {
            return Err(format!("{wild:?} names every subdomain: a standing grant names one site (https://shell.example.com)"));
        }
    }
    let powers: Vec<String> = browser_powers::names(&browser_powers::parse(Some(powers))?).iter().map(|n| n.to_string()).collect();
    if let Some(row) = rows.iter_mut().find(|r| r.agent == agent && r.origins.first() == origins.first()) {
        row.origins = origins;
        row.powers = powers;
        return Ok(row.clone());
    }
    if rows.len() >= MAX_ROWS {
        return Err(format!("there are already {MAX_ROWS} standing grants: revoke some first"));
    }
    let row = Row { id: uuid::Uuid::new_v4().to_string(), agent, origins, powers, granted_at_ms: now_ms, uid: None };
    rows.push(row.clone());
    Ok(row)
}

/// A console the person can switch on for an agent with one click.
pub(crate) struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    /// The page's site first, then the sites whose frames belong to it.
    pub sites: &'static [&'static str],
    /// What the person is told beside it.
    pub note: &'static str,
}

/// The presets. The sites are the ones the console's own documentation names;
/// each is to be checked against the real console in a signed-in run (the spec's
/// Phase 0 live check), and AWS CloudShell and GitHub Codespaces wait for that
/// check, because their hostnames vary by region and by codespace.
pub(crate) const PRESETS: [Preset; 2] = [
    Preset {
        id: "google-cloud-shell",
        label: "Google Cloud Shell",
        sites: &["https://shell.cloud.google.com", "https://ssh.cloud.google.com"],
        note: "Not yet checked against a signed-in Cloud Shell: if the terminal doesn't work, tell the person who set it up.",
    },
    Preset {
        id: "azure-cloud-shell",
        label: "Azure Cloud Shell",
        sites: &["https://shell.azure.com"],
        note: "Not yet checked against a signed-in Cloud Shell: if the terminal doesn't work, tell the person who set it up.",
    },
];

/// Turn a preset on for `agent` with the terminal power (a preset is for
/// consoles).
pub(crate) fn enable_preset(state: &AppState, preset: &str, agent: &str) -> Result<Row, String> {
    let p = PRESETS.iter().find(|p| p.id == preset).ok_or_else(|| format!("unknown preset {preset:?}"))?;
    let sites: Vec<String> = p.sites.iter().map(|s| s.to_string()).collect();
    upsert(state, agent, &sites, &["terminal".to_string()], true)
}

/// Every row, oldest first.
pub(crate) fn list() -> Vec<Row> {
    store().rows()
}

/// Add a row, or change the powers of the one for this agent and site. The
/// caller has checked that the person is the one asking. A changed row ends the
/// pane grants made from it, which are made again from the new row on the
/// agent's next call.
pub(crate) fn upsert(state: &AppState, agent: &str, sites: &[String], powers: &[String], wildcard_ok: bool) -> Result<Row, String> {
    let uid = row_file::uid_of(state, agent.trim());
    let (row, existed) = store().change(|rows| {
        let had: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
        let mut row = upsert_in(rows, agent, sites, powers, wildcard_ok, chrono::Utc::now().timestamp_millis())?;
        row.uid = uid;
        if let Some(kept) = rows.iter_mut().find(|r| r.id == row.id) {
            kept.uid = row.uid.clone();
        }
        let existed = had.contains(&row.id);
        Ok((row, existed))
    })?;
    // A row that already existed may have held grants with other powers.
    if existed {
        bypass::end_standing(state, &row.id, "you changed what it may do");
    }
    tracing::info!(agent = %row.agent, sites = row.origins.len(), powers = ?row.powers, "[browser-standing] a standing grant was set");
    state.broker.publish_event::<crate::backend::mps_events::BrowserGrantsChanged>(&(), vec![], 0);
    Ok(row)
}

/// The person's "Always" on a request banner: a row for `agent` on the sites
/// the banner named, with `powers` added to whatever it already carried (a
/// banner that shows fewer powers than a row has never narrows the row).
pub(crate) fn add_powers(state: &AppState, agent: &str, sites: &[String], powers: &[String]) -> Result<Row, String> {
    let origins = agentmux_common::allowed_origins::parse_list(sites)?;
    let uid = row_file::uid_of(state, agent.trim());
    let mut all: Vec<String> = store()
        .rows()
        .into_iter()
        .find(|r| r.agent.eq_ignore_ascii_case(agent.trim()) && r.origins.first() == origins.first() && row_file::same_agent(r.uid.as_deref(), uid.as_deref()))
        .map(|r| r.powers)
        .unwrap_or_default();
    all.extend(powers.iter().cloned());
    upsert(state, agent, sites, &all, true)
}

/// Change the powers of row `id`.
pub(crate) fn set_powers(state: &AppState, id: &str, powers: &[String]) -> Result<Row, String> {
    let powers: Vec<String> = browser_powers::names(&browser_powers::parse(Some(powers))?).iter().map(|n| n.to_string()).collect();
    let row = store().change(|rows| {
        let row = rows.iter_mut().find(|r| r.id == id).ok_or_else(|| "that standing grant is gone".to_string())?;
        row.powers = powers;
        Ok(row.clone())
    })?;
    bypass::end_standing(state, &row.id, "you changed what it may do");
    state.broker.publish_event::<crate::backend::mps_events::BrowserGrantsChanged>(&(), vec![], 0);
    Ok(row)
}

/// Remove row `id` and end the pane grants made from it, at once: an
/// in-flight call ends and the strip comes down. Returns whether the row was
/// there; an error when the file could not be written, in which case the row stays (it would be back
/// after a restart anyway).
pub(crate) fn revoke(state: &AppState, id: &str) -> Result<bool, String> {
    let removed = store().change(|rows| {
        let before = rows.len();
        rows.retain(|r| r.id != id);
        Ok(rows.len() != before)
    })?;
    if removed {
        bypass::end_standing(state, id, "you revoked it");
        state.broker.publish_event::<crate::backend::mps_events::BrowserGrantsChanged>(&(), vec![], 0);
        tracing::info!(row = %id, "[browser-standing] a standing grant was revoked");
    }
    Ok(removed)
}

/// The agent `uid`, of the slug `slug`, was deleted: its rows go, and the grants made from them end.
pub(crate) fn forget_agent(state: &AppState, uid: &str, slug: &str) -> Result<usize, String> {
    let gone = store().change(|rows| {
        let its = |r: &Row| r.uid.as_deref() == Some(uid) || (!slug.is_empty() && r.agent.eq_ignore_ascii_case(slug));
        let gone: Vec<String> = rows.iter().filter(|r| its(r)).map(|r| r.id.clone()).collect();
        rows.retain(|r| !its(r));
        Ok(gone)
    })?;
    for id in &gone {
        bypass::end_standing(state, id, "the agent was deleted");
    }
    if !gone.is_empty() {
        state.broker.publish_event::<crate::backend::mps_events::BrowserGrantsChanged>(&(), vec![], 0);
    }
    Ok(gone.len())
}

/// Whether no row is as a grant made from row `id` found it.
fn row_changed(rows: &[Row], id: &str, origins: &[String], powers: &[Power]) -> bool {
    !rows.iter().any(|r| r.id == id && r.origins == origins && r.powers() == powers)
}

/// Whether a grant made from row `id` has outlived it: another running copy removed or changed the row. This
/// copy's own changes end their grants as they are made.
pub(crate) fn outlived_row(id: &str, origins: &[String], powers: &[Power]) -> bool {
    let s = store();
    s.shared() && row_changed(&s.rows(), id, origins, powers)
}

/// Panes whose standing grant the person ended with Stop. A standing row
/// would make the grant again on the agent's next call, so Stop would end
/// only the call in flight: until the person turns auto-approve on again or
/// answers the agent's request, the pane's calls ask as they did before.
fn stopped() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static S: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    S.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// The person pressed Stop on `pane`'s grant: if it is a standing one, hold
/// off making it again. Returns whether it was a standing one.
pub(crate) fn stop_by_person(state: &AppState, pane: &str) -> bool {
    let standing = bypass::is_standing(pane);
    if standing {
        stopped().insert(pane.to_string());
    }
    bypass::end(state, pane, "the user turned it off", false, crate::server::browser_actions::How::ByUser);
    standing
}

/// The agent ended its own auto-approve on `pane`: no row makes it again until the person turns it on or
/// answers the agent's next request, whether the grant it ended came from a row or the person gave it by
/// hand (a row for the agent would otherwise answer the very next click), and also when none is live. A grant
/// that is another agent's is left alone. Returns whether a grant of the agent's ended, and whether a row was
/// held off.
pub(crate) fn stop_by_agent(state: &AppState, pane: &str, agent: &str) -> (bool, bool) {
    let mine = bypass::active_for(pane, agent);
    // Held off even when no grant is live now (it went idle): the next click would make one from the row.
    let held = mine.as_ref().is_some_and(|g| g.standing.is_some()) || has_row_for(agent);
    if held {
        stopped().insert(pane.to_string());
    }
    let ended = mine.is_some() && bypass::end(state, pane, "the agent turned it off", true, crate::server::browser_actions::How::Allowed);
    (ended, held)
}

fn has_row_for(agent: &str) -> bool {
    store().rows().iter().any(|r| r.agent.eq_ignore_ascii_case(agent))
}

/// The person turned auto-approve on again, or answered the agent's request:
/// a standing row may make `pane`'s grant again.
pub(crate) fn resume(pane: &str) {
    stopped().remove(pane);
}

/// The pane grant for `agent` on `pane`, made from a standing row that names
/// the site `url` (the address the host read from the page itself). None: no
/// row says so, or the person stopped the grant on this pane and hasn't
/// turned it on again. A grant `agent` already holds there is not replaced.
pub(crate) fn activate_at(state: &AppState, pane: &str, agent: &str, url: &str) -> Option<bypass::Grant> {
    if let Some(g) = bypass::active_for(pane, agent) {
        return Some(g);
    }
    if stopped().contains(pane) {
        return None;
    }
    let uid = row_file::uid_of(state, agent);
    // The grant is made with the store locked: a revoke that lands after the
    // row was read waits here, then ends the grant it finds.
    let s = store();
    let rows: Vec<Row> = s.rows().into_iter().filter(|r| row_file::same_agent(r.uid.as_deref(), uid.as_deref())).collect();
    let row = find(&rows, agent, url)?;
    Some(bypass::grant_standing(state, pane, agent, row.origins.clone(), row.powers(), &row.id))
}

/// A row for `agent` on `site` in the in-memory store (nowhere on disk), for other modules' tests.
#[cfg(test)]
pub(crate) fn tests_row(agent: &str, site: &str) -> String {
    store().change(|rows| upsert_in(rows, agent, &[site.to_string()], &["terminal".to_string()], false, 1)).unwrap().id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sites(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn rows() -> Vec<Row> {
        let mut r = Vec::new();
        upsert_in(&mut r, "Naki-2", &sites(&["shell.cloud.google.com"]), &["terminal".to_string()], false, 1).unwrap();
        r
    }

    #[test]
    fn a_row_covers_its_agent_on_its_site_only() {
        let r = rows();
        assert_eq!(r[0].origins, vec!["https://shell.cloud.google.com"]);
        assert_eq!(r[0].agent, "naki-2");
        assert!(find(&r, "naki-2", "https://shell.cloud.google.com/?x=1").is_some());
        assert!(find(&r, "NAKI-2", "https://shell.cloud.google.com/").is_some());
        // Another agent, another site, another scheme, another port, no web origin at all.
        assert!(find(&r, "agent1", "https://shell.cloud.google.com/").is_none());
        assert!(find(&r, "naki-2", "https://evil.example.com/").is_none());
        assert!(find(&r, "naki-2", "http://shell.cloud.google.com/").is_none());
        assert!(find(&r, "naki-2", "https://shell.cloud.google.com:8443/").is_none());
        assert!(find(&r, "naki-2", "about:blank").is_none());
        assert!(find(&r, "naki-2", "data:text/html,hi").is_none());
    }

    #[test]
    fn clicks_are_always_a_power_of_a_row_and_an_unknown_power_is_refused() {
        let r = rows();
        assert_eq!(r[0].powers, vec!["clicks", "terminal"]);
        assert_eq!(r[0].powers(), vec![Power::Clicks, Power::Terminal]);
        let mut v = Vec::new();
        assert!(upsert_in(&mut v, "a", &sites(&["example.com"]), &["root".to_string()], false, 1).is_err());
    }

    #[test]
    fn a_typed_row_names_one_site_and_only_a_preset_or_a_banner_may_use_a_wildcard() {
        let mut v = Vec::new();
        assert!(upsert_in(&mut v, "a", &sites(&["*.github.dev"]), &[], false, 1).is_err());
        let row = upsert_in(&mut v, "a", &sites(&["*.github.dev"]), &[], true, 1).unwrap();
        assert_eq!(row.origins, vec!["https://*.github.dev"]);
        assert!(upsert_in(&mut v, "", &sites(&["example.com"]), &[], false, 1).is_err());
        assert!(upsert_in(&mut v, "a", &sites(&["not a site"]), &[], false, 1).is_err());
        assert!(upsert_in(&mut v, "a", &[], &[], false, 1).is_err());
    }

    #[test]
    fn a_row_with_frames_covers_the_page_and_the_frame_but_nothing_else() {
        let mut v = Vec::new();
        upsert_in(&mut v, "a", &sites(&["shell.example.com", "ssh.example.com"]), &["terminal".to_string()], false, 1).unwrap();
        assert!(find(&v, "a", "https://shell.example.com/").is_some());
        assert!(find(&v, "a", "https://ssh.example.com/proxy").is_some());
        assert!(find(&v, "a", "https://www.example.com/").is_none());
    }

    #[test]
    fn setting_a_row_again_replaces_its_powers_instead_of_adding_one() {
        let mut v = rows();
        let first = v[0].id.clone();
        let again = upsert_in(&mut v, "naki-2", &sites(&["https://shell.cloud.google.com"]), &[], false, 9).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(again.id, first);
        assert_eq!(again.powers, vec!["clicks"]);
        assert_eq!(again.granted_at_ms, 1, "the day it was first granted is kept");
    }

    #[test]
    fn every_preset_is_a_set_of_sites_a_row_accepts() {
        let mut v = Vec::new();
        for p in PRESETS {
            let sites: Vec<String> = p.sites.iter().map(|s| s.to_string()).collect();
            let row = upsert_in(&mut v, "naki-2", &sites, &["terminal".to_string()], true, 1).unwrap();
            assert_eq!(row.origins.len(), p.sites.len(), "{}", p.id);
            assert!(!p.note.is_empty() && !p.label.is_empty());
        }
    }

    #[test]
    fn the_list_is_capped() {
        let mut v = Vec::new();
        for i in 0..MAX_ROWS {
            upsert_in(&mut v, "a", &sites(&[&format!("site{i}.example.com")]), &[], false, 1).unwrap();
        }
        assert!(upsert_in(&mut v, "a", &sites(&["one-more.example.com"]), &[], false, 1).is_err());
    }

    #[test]
    fn a_change_the_file_could_not_record_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        // A folder that cannot be made: its parent is a file.
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, b"x").unwrap();
        let mut s: RowFile<Row> = RowFile::at(blocker.join(FILE_NAME));
        let err = s.change(|r| { r.extend(rows()); Ok(()) }).unwrap_err();
        assert!(err.contains("couldn't save") && err.contains("nothing was changed"), "{err}");
        assert!(s.rows().is_empty());
    }

    #[test]
    fn rows_survive_a_restart_and_an_unreadable_file_grants_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut s: RowFile<Row> = RowFile::at(path.clone());
        s.change(|r| { r.extend(rows()); Ok(()) }).unwrap();
        assert_eq!(RowFile::<Row>::at(path.clone()).rows(), s.rows());
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(s.rows().is_empty());
    }

    #[test]
    fn a_revoked_row_stays_revoked_when_two_copies_share_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut first: RowFile<Row> = RowFile::at(path.clone());
        let mut second: RowFile<Row> = RowFile::at(path.clone());
        let add = |agent: &'static str| move |r: &mut Vec<Row>| upsert_in(r, agent, &sites(&["a.example.com"]), &[], false, 1);
        let revoked = first.change(add("naki-2")).unwrap();
        assert_eq!(second.rows().len(), 1);
        first.change(|r| { r.retain(|row| row.id != revoked.id); Ok(()) }).unwrap();
        assert!(second.rows().is_empty(), "the other copy stops using it");
        second.change(add("posa")).unwrap();
        let agents: Vec<String> = RowFile::<Row>::at(path).rows().into_iter().map(|r| r.agent).collect();
        assert_eq!(agents, ["posa"], "and does not write it back");
    }

    #[test]
    fn a_grant_has_outlived_a_row_that_was_removed_or_changed() {
        let r = rows();
        let (id, origins, powers) = (r[0].id.clone(), r[0].origins.clone(), r[0].powers());
        assert!(!row_changed(&r, &id, &origins, &powers));
        assert!(row_changed(&[], &id, &origins, &powers));
        assert!(row_changed(&r, &id, &origins, &[Power::Clicks]), "its powers are not the grant's");
    }

    /// The process-wide store, with no file behind it, holding one row for `agent` on `site`.
    fn row_in_store(agent: &str, site: &str) -> String {
        store().change(|r| upsert_in(r, agent, &sites(&[site]), &["terminal".to_string()], false, 1)).unwrap().id
    }

    #[tokio::test]
    async fn a_row_that_asks_for_each_line_makes_a_grant_that_asks() {
        let state = crate::server::tests::test_state();
        let (agent, url, pane) = ("ask-row-agent", "https://ask-row.example.com/x", "ask-row-pane");
        let id = store()
            .change(|r| upsert_in(r, agent, &sites(&["ask-row.example.com"]), &["terminal_ask".to_string()], false, 1))
            .unwrap()
            .id;
        let g = activate_at(&state, pane, agent, url).unwrap();
        assert!(g.asks_each_line() && g.allows_terminal());
        revoke(&state, &id);
    }

    #[tokio::test]
    async fn stop_holds_off_the_standing_grant_until_the_person_turns_it_on_again() {
        let state = crate::server::tests::test_state();
        let (agent, url, pane) = ("stop-test-agent", "https://stop-test.example.com/x", "stop-test-pane");
        let id = row_in_store(agent, "stop-test.example.com");
        assert!(activate_at(&state, pane, agent, url).is_some());
        assert!(bypass::is_standing(pane));
        // Stop ends it, and the agent's next call doesn't make it again.
        assert!(stop_by_person(&state, pane));
        assert!(bypass::active_for(pane, agent).is_none());
        assert!(activate_at(&state, pane, agent, url).is_none());
        // The person turns it on again (or answers the agent's request).
        resume(pane);
        assert!(activate_at(&state, pane, agent, url).is_some());
        // Revoke ends the grant, and nothing makes it again.
        assert!(revoke(&state, &id).unwrap());
        assert!(bypass::active_for(pane, agent).is_none());
        assert!(activate_at(&state, pane, agent, url).is_none());
    }

    #[tokio::test]
    async fn the_agents_own_stop_holds_off_the_standing_grant_until_the_person_turns_it_on_again() {
        let state = crate::server::tests::test_state();
        let (agent, url, pane) = ("agent-stop-agent", "https://agent-stop.example.com/x", "agent-stop-pane");
        let id = row_in_store(agent, "agent-stop.example.com");
        assert!(activate_at(&state, pane, agent, url).is_some());
        assert_eq!(stop_by_agent(&state, pane, agent), (true, true));
        assert!(bypass::active_for(pane, agent).is_none());
        assert!(activate_at(&state, pane, agent, url).is_none(), "the next click does not make the grant again");
        // The person turns it on again (or answers the agent's request).
        resume(pane);
        assert!(activate_at(&state, pane, agent, url).is_some());
        revoke(&state, &id);
    }

    #[tokio::test]
    async fn the_agents_stop_holds_off_a_row_even_when_its_grant_had_ended() {
        let state = crate::server::tests::test_state();
        let (agent, url, pane) = ("agent-idle-agent", "https://agent-idle.example.com/x", "agent-idle-pane");
        let id = row_in_store(agent, "agent-idle.example.com");
        // No grant is live (it went idle): the stop ends nothing, and still holds the row off.
        assert_eq!(stop_by_agent(&state, pane, agent), (false, true));
        assert!(activate_at(&state, pane, agent, url).is_none());
        revoke(&state, &id);
    }

    #[tokio::test]
    async fn the_agents_stop_with_no_row_for_it_holds_nothing_and_leaves_another_agents_grant() {
        let state = crate::server::tests::test_state();
        let (pane, other) = ("agent-none-pane", "agent-none-other");
        bypass::grant(&state, pane, other, vec!["https://agent-none.example.com".to_string()], vec![Power::Clicks], 15, crate::server::browser_actions::How::ByUser);
        assert_eq!(stop_by_agent(&state, pane, "agent-none-agent"), (false, false));
        assert!(bypass::active_for(pane, other).is_some(), "another agent's grant is not the stopper's to end");
        bypass::end(&state, pane, "test", false, crate::server::browser_actions::How::ByUser);
    }

    #[tokio::test]
    async fn stop_on_a_grant_the_person_made_by_hand_holds_nothing_off() {
        let state = crate::server::tests::test_state();
        let (agent, pane) = ("stop-hand-agent", "stop-hand-pane");
        let id = row_in_store(agent, "stop-hand.example.com");
        bypass::grant(&state, pane, agent, vec!["https://stop-hand.example.com".to_string()], vec![Power::Clicks], 15, crate::server::browser_actions::How::ByUser);
        assert!(!stop_by_person(&state, pane));
        assert!(activate_at(&state, pane, agent, "https://stop-hand.example.com/").is_some());
        revoke(&state, &id);
    }
}
