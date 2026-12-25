// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which agent opened which pane, for every pane an agent opens
//! (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.4).
//!
//! An agent places, resizes, moves, floats and docks only a pane it opened. The authority is this map,
//! written by the routes agents open through after they check the caller's signed identity. It has the
//! properties `browser_owner` has for a browser pane:
//!
//! - nothing a client writes into a block's meta enters it, since only srv's routes call [`record`];
//! - a duplicated pane is a new block with a new id, which the map does not know;
//! - deleting the block drops its entry (`browser_pane_gone`), and so does the person's Take over of a
//!   browser pane (`browser_owner::forget_because`);
//! - after an srv restart the map is filled again from a file in the config folder, for the panes whose
//!   block is still there; the file alone grants nothing for a block that is gone.
//!
//! A browser pane is in both maps: `browser_owner` decides who may drive it, this decides who may place it.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::backend::obj::Block;
use crate::server::AppState;

/// The file the map is kept in, in the config folder.
const FILE_NAME: &str = "pane-openers.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    agent: String,
    /// Whether the pane is a floating window now.
    #[serde(default)]
    floating: bool,
    /// When it was opened, in Unix milliseconds (0 for a record from before this was kept).
    #[serde(default)]
    at_ms: u64,
    /// A background browser session: a floating window kept off every screen
    /// (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md).
    #[serde(default)]
    background: bool,
    /// The agent's own pane that opened a background session: where the strip that tells the person of it is shown.
    #[serde(default)]
    from_block: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Records {
    #[serde(default)]
    panes: BTreeMap<String, Entry>,
}

fn map() -> &'static Mutex<BTreeMap<String, Entry>> {
    static MAP: OnceLock<Mutex<BTreeMap<String, Entry>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

fn lock() -> std::sync::MutexGuard<'static, BTreeMap<String, Entry>> {
    map().lock().unwrap_or_else(|p| p.into_inner())
}

/// The time to put on a record: Unix milliseconds, and never the same or lower than the one before, so records made in
/// the same millisecond still have an order.
fn stamp() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = agentmux_common::time::now_ms_u64();
    let mut last = LAST.load(std::sync::atomic::Ordering::Relaxed);
    loop {
        let next = now.max(last + 1);
        match LAST.compare_exchange_weak(last, next, std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed) {
            Ok(_) => return next,
            Err(seen) => last = seen,
        }
    }
}

/// Record `agent` as the opener of `block_id`; `floating` says it opened as a floating window.
pub(crate) fn record(block_id: &str, agent: &str, floating: bool) {
    lock().insert(block_id.to_string(), Entry { agent: agent.to_string(), floating, at_ms: stamp(), background: false, from_block: None });
    crate::server::browser_owner::changed().notify_one();
}

/// Record `agent` as the opener of `block_id`, a floating window: a background session when `background`, opened from
/// the agent's pane `from` (where the person is told of it).
pub(crate) fn record_floating(block_id: &str, agent: &str, background: bool, from: Option<&str>) {
    match background {
        true => record_background(block_id, agent),
        false => record(block_id, agent, true),
    }
    if let Some(e) = lock().get_mut(block_id).filter(|e| e.background) {
        e.from_block = from.map(str::to_string);
        crate::server::browser_owner::changed().notify_one();
    }
}

/// The background sessions of each agent pane that opened one: the pane, and its sessions sorted.
pub(crate) fn background_by_block() -> BTreeMap<String, Vec<String>> {
    let mut by_block: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (pane, e) in lock().iter().filter(|(_, e)| e.background) {
        if let Some(from) = &e.from_block {
            by_block.entry(from.clone()).or_default().push(pane.clone());
        }
    }
    by_block
}

/// A background browser session: its pane, the agent that holds it and the agent's own pane it was opened from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Session {
    pub pane: String,
    pub agent: String,
    pub from_block: Option<String>,
}

/// Every background session, sorted by pane.
pub(crate) fn background_sessions() -> Vec<Session> {
    lock()
        .iter()
        .filter(|(_, e)| e.background)
        .map(|(pane, e)| Session { pane: pane.clone(), agent: e.agent.clone(), from_block: e.from_block.clone() })
        .collect()
}

/// Record `agent` as the opener of `block_id`, a background browser session.
pub(crate) fn record_background(block_id: &str, agent: &str) {
    lock().insert(block_id.to_string(), Entry { agent: agent.to_string(), floating: true, at_ms: stamp(), background: true, from_block: None });
    crate::server::browser_owner::changed().notify_one();
}

/// The background sessions `agent` has open, sorted.
pub(crate) fn background_of(agent: &str) -> Vec<String> {
    lock().iter().filter(|(_, e)| e.background && e.agent.eq_ignore_ascii_case(agent)).map(|(b, _)| b.clone()).collect()
}

/// Every pane `agent` opened, sorted: the block, whether it is a floating window, whether it is a background session.
pub(crate) fn opened_by_agent(agent: &str) -> Vec<(String, bool, bool)> {
    lock().iter().filter(|(_, e)| e.agent.eq_ignore_ascii_case(agent)).map(|(b, e)| (b.clone(), e.floating, e.background)).collect()
}

/// Every background session, whoever opened it.
pub(crate) fn all_background() -> Vec<String> {
    lock().iter().filter(|(_, e)| e.background).map(|(b, _)| b.clone()).collect()
}

/// Whether `block_id` is a background session.
pub(crate) fn is_background(block_id: &str) -> bool {
    lock().get(block_id).is_some_and(|e| e.background)
}

/// A background session shown: it is a floating pane like any other from now on.
pub(crate) fn clear_background(block_id: &str) {
    if let Some(e) = lock().get_mut(block_id) {
        e.background = false;
    }
    crate::server::browser_owner::changed().notify_one();
}

/// A pane the person sees put back in the background: it is a background session again, held by the agent pane `from`
/// (where the person is told of it), which is kept if the pane was opened as a session from another.
pub(crate) fn set_background(block_id: &str, from: &str) {
    if let Some(e) = lock().get_mut(block_id) {
        e.background = true;
        e.from_block.get_or_insert_with(|| from.to_string());
    }
    crate::server::browser_owner::changed().notify_one();
}

/// Drop `block_id`'s opener: the pane was deleted, or the person took it over.
pub(crate) fn forget(block_id: &str) {
    if lock().remove(block_id).is_some() {
        crate::server::browser_owner::changed().notify_one();
    }
}

/// The floating window of `block_id` closed: the pane is kept, and is not a floating one any more. A background
/// session ends its own way.
pub(crate) fn window_closed(block_id: &str) {
    if let Some(e) = lock().get_mut(block_id).filter(|e| !e.background) {
        e.floating = false;
        crate::server::browser_owner::changed().notify_one();
    }
}

/// A record that says floating for a pane no window shows (closed before a close cleared it, or forgotten at a cold
/// start) is of no floating pane.
fn unfloat_unshown(records: &mut Records, shown: &std::collections::HashSet<String>) {
    for (_, e) in records.panes.iter_mut().filter(|(pane, e)| !e.background && !shown.contains(*pane)) {
        e.floating = false;
    }
}

/// The agent that opened `block_id`, if one did.
pub(crate) fn opener_of(block_id: &str) -> Option<String> {
    lock().get(block_id).map(|e| e.agent.clone())
}

/// Whether `agent` opened `block_id` (agent ids compare without case).
pub(crate) fn opened_by(block_id: &str, agent: &str) -> bool {
    opener_of(block_id).is_some_and(|a| a.eq_ignore_ascii_case(agent))
}

/// A docked pane an agent made is the agent's to place later; a floating one was recorded as it was made.
pub(crate) fn note_docked(opener: Option<&str>, result: &crate::backend::rpc_types::PaneOpenResult, floating: bool) {
    if let (Some(agent), true, false) = (opener, result.created, floating) {
        record(&result.block_id, agent, false);
    }
}

/// The docked panes `agent` opened, the newest first: where its next open goes by default
/// (`app_api::agent_tab_default`).
pub(crate) fn docked_of(agent: &str) -> Vec<String> {
    let mut mine: Vec<(u64, String)> =
        lock().iter().filter(|(_, e)| !e.floating && e.agent.eq_ignore_ascii_case(agent)).map(|(b, e)| (e.at_ms, b.clone())).collect();
    mine.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    mine.into_iter().map(|(_, b)| b).collect()
}

/// The panes `agent` opened that are floating windows now, sorted.
pub(crate) fn floaters_of(agent: &str) -> Vec<String> {
    lock().iter().filter(|(_, e)| e.floating && !e.background && e.agent.eq_ignore_ascii_case(agent)).map(|(b, _)| b.clone()).collect()
}

/// Whether `block_id` is a floating window an agent opened (a pane docked later is not).
pub(crate) fn is_floating(block_id: &str) -> bool {
    lock().get(block_id).is_some_and(|e| e.floating)
}

/// Note whether `block_id` is a floating window now (a pane docked or floated later keeps its opener).
pub(crate) fn set_floating(block_id: &str, floating: bool) {
    if let Some(e) = lock().get_mut(block_id) {
        e.floating = floating;
    }
}

fn path() -> std::path::PathBuf {
    crate::backend::base::get_mux_config_dir().join(FILE_NAME)
}

/// The part of `saved` that is still true: the panes whose block is still there. `block_of` reads a block by id.
fn still_true(saved: Records, block_of: impl Fn(&str) -> Option<Block>) -> Records {
    Records { panes: saved.panes.into_iter().filter(|(pane, _)| block_of(pane).is_some()).collect() }
}

/// Read the file and put back what is still true. Called once at startup, before anything can change the map,
/// so the first save does not replace the file with an empty copy.
pub(crate) fn restore(state: &AppState) {
    restore_from(state, &std::fs::read(path()).unwrap_or_else(|_| b"{}".to_vec()));
}

/// [`restore`], given what the file holds.
pub(crate) fn restore_from(state: &AppState, file: &[u8]) {
    let saved = serde_json::from_slice::<Records>(file).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "[pane-openers] the saved records are unreadable; panes start with no opener");
        Records::default()
    });
    let mut kept = still_true(saved, |pane| state.mstore.get::<Block>(pane).ok().flatten());
    unfloat_unshown(&mut kept, &crate::server::service::session_windows::shown_block_ids(&state.mstore));
    let n = kept.panes.len();
    lock().extend(kept.panes);
    tracing::info!(panes = n, "[pane-openers] restored");
}

/// Write the map to the file, unless it is what the last write left there.
pub(crate) fn save() {
    static LAST: OnceLock<Mutex<Option<Records>>> = OnceLock::new();
    let now = Records { panes: lock().clone() };
    let mut last = LAST.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner());
    if last.as_ref() == Some(&now) {
        return;
    }
    let bytes = match serde_json::to_vec_pretty(&now) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(error = %e, "[pane-openers] couldn't encode the records");
            return;
        }
    };
    match agentmux_common::settings_file::write_atomic(&path(), &bytes) {
        Ok(()) => *last = Some(now),
        Err(e) => tracing::warn!(error = %e, "[pane-openers] couldn't save the records"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(agent: &str, floating: bool) -> Entry {
        Entry { agent: agent.to_string(), floating, at_ms: 0, background: false, from_block: None }
    }

    #[test]
    fn a_pane_is_the_openers_until_it_is_forgotten() {
        record("po-a", "Lark", true);
        assert_eq!(opener_of("po-a").as_deref(), Some("Lark"));
        assert!(opened_by("po-a", "lark"), "agent ids compare without case");
        assert!(!opened_by("po-a", "korp"), "another agent did not open it");
        assert!(!opened_by("po-never", "lark"), "a pane nobody recorded has no opener");
        forget("po-a");
        assert_eq!(opener_of("po-a"), None);
    }

    #[test]
    fn a_record_of_a_floater_no_window_shows_is_of_no_floater() {
        let panes = [("shown", entry("Lark", true)), ("unshown", entry("Lark", true))];
        let mut records = Records { panes: panes.into_iter().map(|(id, e)| (id.to_string(), e)).collect() };
        records.panes.insert("session".to_string(), Entry { background: true, ..entry("Lark", true) });
        unfloat_unshown(&mut records, &["shown".to_string()].into_iter().collect());
        assert!(records.panes["shown"].floating);
        assert!(!records.panes["unshown"].floating, "it no longer counts");
        assert!(records.panes["session"].floating, "a background session is shown by no window anyway");
    }

    #[test]
    fn floaters_are_the_agents_floating_panes_only() {
        record("po-f1", "fl-agent", true);
        record("po-f2", "FL-AGENT", true);
        record("po-d1", "fl-agent", false);
        record("po-o1", "someone-else", true);
        assert_eq!(floaters_of("fl-agent"), vec!["po-f1".to_string(), "po-f2".to_string()]);
        assert!(is_floating("po-f2") && !is_floating("po-d1") && !is_floating("po-never"));
        set_floating("po-f1", false);
        assert_eq!(floaters_of("fl-agent"), vec!["po-f2".to_string()], "a docked pane no longer counts");
        for b in ["po-f1", "po-f2", "po-d1", "po-o1"] {
            forget(b);
        }
    }

    #[test]
    fn a_record_comes_back_only_for_a_pane_still_there() {
        let saved = Records { panes: [("kept".to_string(), entry("lark", true)), ("gone".to_string(), entry("lark", false))].into() };
        let back = still_true(saved, |p| (p == "kept").then(Block::default));
        assert_eq!(back.panes.keys().collect::<Vec<_>>(), vec!["kept"]);
        assert!(back.panes["kept"].floating, "the floating flag is kept");
    }
}
