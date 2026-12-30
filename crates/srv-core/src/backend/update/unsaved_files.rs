// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Editor files with unsaved edits, which a quit and a restart into a new version lose: their text lives only in the
//! page of the window that shows them. Each window records how many it holds (`editor-unsaved-publish.ts`), and what asks
//! before a quit (`GET /agentmux/quit-question`) and what waits before a restart (`update::restart`) count them here.

use std::sync::{Arc, Mutex};

use super::check::WaitingOn;
use super::install::InstallKind;
use crate::backend::obj::{Client, Window};
use crate::backend::storage::store::Store;

/// What each window records of its files.
const UNSAVED_META: &str = "window:unsavedfiles";
/// The [`WaitingOn::why`] of a restart that waits for files to be saved.
pub const WHY: &str = "unsaved_files";

/// Where the windows' records are, from srv's start on. Before that, and in a test, no window is open.
static STORE: Mutex<Option<Arc<Store>>> = Mutex::new(None);
/// Whether a person has a page or window open now. Set with the store.
static PAGE_OPEN: Mutex<Option<fn() -> bool>> = Mutex::new(None);

pub fn init(store: Arc<Store>, page_open: fn() -> bool) {
    *STORE.lock().unwrap_or_else(|e| e.into_inner()) = Some(store);
    *PAGE_OPEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(page_open);
}

pub(super) fn store() -> Option<Arc<Store>> {
    STORE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Whether unsaved files can be waited for. A Headless server's page keeps its text over the restart, and a tab that
/// was closed leaves its count behind with nothing to clear it: with no page open, the wait would never end.
fn can_wait(headless: bool, page_open: bool) -> bool {
    !headless || page_open
}

/// The files with unsaved edits in the open windows, and whether every record could be read. A window that has not said
/// holds none: its page says so as soon as it runs.
pub fn count(store: &Store) -> (u64, bool) {
    let (clients, mut all_read) = store.get_all::<Client>().map_or_else(|_| (Vec::new(), false), |clients| (clients, true));
    let mut files = 0;
    for id in clients.into_iter().flat_map(|client| client.windowids) {
        match store.get::<Window>(&id) {
            Ok(window) => files += window.and_then(|w| w.meta.get(UNSAVED_META).and_then(|n| n.as_u64())).unwrap_or(0),
            Err(_) => all_read = false,
        }
    }
    (files, all_read)
}

/// What a restart waits for: the unsaved files with their number, or with none when it couldn't be read. `None`: nothing.
pub(super) fn waiting_on() -> Option<WaitingOn> {
    let store = store()?;
    let page_open = *PAGE_OPEN.lock().unwrap_or_else(|e| e.into_inner());
    let headless = matches!(super::check::install_kind(), InstallKind::HeadlessUser { .. } | InstallKind::HeadlessService { .. });
    if !can_wait(headless, page_open.is_some_and(|open| open())) {
        return None;
    }
    wait_for(count(&store))
}

fn wait_for((files, all_read): (u64, bool)) -> Option<WaitingOn> {
    let files = if all_read { Some(u32::try_from(files).unwrap_or(u32::MAX)) } else { None };
    (files != Some(0)).then(|| WaitingOn { agent: String::new(), why: WHY.into(), cancel_in_s: None, files })
}

#[cfg(test)]
/// A store with one open window for each of `said`: how many files it says it holds, or nothing said.
pub(super) fn store_with(said: &[Option<u64>]) -> Store {
    let store = Store::open_in_memory().unwrap();
    crate::backend::wcore::ensure_initial_data(&store).unwrap();
    let mut client = store.get_all::<Client>().unwrap().remove(0);
    client.windowids.clear();
    for (i, files) in said.iter().enumerate() {
        let mut window = Window { oid: format!("window-{i}"), ..Default::default() };
        if let Some(files) = files {
            window.meta.insert(UNSAVED_META.into(), serde_json::json!(files));
        }
        store.insert(&mut window).unwrap();
        client.windowids.push(window.oid);
    }
    store.update(&mut client).unwrap();
    store
}

/// The window at `i` of [`store_with`] says that it holds `files`.
#[cfg(test)]
pub(super) fn say(store: &Store, i: usize, files: u64) {
    let mut window = store.get::<Window>(&format!("window-{i}")).unwrap().unwrap();
    window.meta.insert(UNSAVED_META.into(), serde_json::json!(files));
    store.update(&mut window).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_of_every_open_window_are_counted_and_only_those() {
        assert_eq!(count(&store_with(&[Some(1), Some(2), None, Some(0)])), (3, true));
        let store = store_with(&[Some(2)]);
        let mut closed = Window { oid: "closed".into(), ..Default::default() };
        closed.meta.insert(UNSAVED_META.into(), serde_json::json!(5));
        store.insert(&mut closed).unwrap();
        assert_eq!(count(&store), (2, true), "a window that is not open has no page to lose text from");
    }

    #[test]
    fn a_headless_server_with_no_page_open_waits_for_no_files() {
        assert!(!can_wait(true, false));
        assert!(can_wait(true, true));
        assert!(can_wait(false, false), "a desktop window that doesn't answer still holds its text");
    }

    #[test]
    fn a_restart_waits_for_unsaved_files_and_for_a_count_that_cannot_be_read() {
        assert_eq!(wait_for((0, true)), None);
        assert_eq!(wait_for((2, true)).map(|w| (w.why, w.files)), Some((WHY.to_string(), Some(2))));
        assert_eq!(wait_for((0, false)).map(|w| w.files), Some(None), "not known is not none");
        assert_eq!(wait_for((2, false)).map(|w| w.files), Some(None));
    }
}
