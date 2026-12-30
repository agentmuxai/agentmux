// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's time zone: what "local" means for quiet hours, for the day a daily limit counts, for a schedule that names no
//! zone, and for a time written in words.
//!
//! On a server that runs on the person's computer it is the computer's own zone. Where the server capability `time.zone` is
//! `page` (docs/specs/SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04.md) the server's clock is not the person's: the page
//! says its zone when it connects, and it is saved, so it holds while no page is open and after a restart. Until the first
//! page has said one, the computer's zone stands in.
//!
//! Two pages can be in two zones (a phone and a computer). The saved zone stays while a page that is in it is open; a page in
//! another zone takes over only when none is. So the zone never goes back and forth between pages that are open together.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock, Weak};

use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;

use super::rpc::engine::WshRpcEngine;
use super::storage::store::Store;

/// The zone a schedule is read in when nobody named one and no page has said one.
const NO_ZONE_NAMED: &str = "UTC";

/// Whose clock "local" is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// The zone of the computer this server runs on.
    Computer,
    /// The zone the person's page said.
    Named(Tz),
}

impl Zone {
    /// The wall clock at `ms`.
    pub fn wall_clock(self, ms: i64) -> Option<NaiveDateTime> {
        let at = DateTime::<Utc>::from_timestamp_millis(ms)?;
        Some(match self {
            Zone::Computer => at.with_timezone(&chrono::Local).naive_local(),
            Zone::Named(tz) => at.with_timezone(&tz).naive_local(),
        })
    }

    /// When the wall clock reads `wall`, ms epoch: the first time when a clock change makes it read so twice, `None` when one
    /// makes it skip it.
    pub fn instant_of(self, wall: NaiveDateTime) -> Option<i64> {
        match self {
            Zone::Computer => chrono::Local.from_local_datetime(&wall).earliest().map(|t| t.timestamp_millis()),
            Zone::Named(tz) => tz.from_local_datetime(&wall).earliest().map(|t| t.timestamp_millis()),
        }
    }

    /// `ms` in words, as `format` (strftime) says.
    pub fn format(self, ms: i64, format: &str) -> Option<String> {
        self.wall_clock(ms).map(|t| t.format(format).to_string())
    }
}

/// The zone the person's page said, saved or just now.
static SAID: RwLock<Option<Tz>> = RwLock::new(None);

/// The person's zone.
pub fn zone() -> Zone {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(zone) = test_zone::current() {
        return zone;
    }
    SAID.read().unwrap_or_else(|e| e.into_inner()).map_or(Zone::Computer, Zone::Named)
}

/// The zone of a schedule whose maker named none: the one the person's page said, else UTC.
pub fn schedule_zone_name() -> &'static str {
    match zone() {
        Zone::Named(tz) => tz.name(),
        Zone::Computer => NO_ZONE_NAMED,
    }
}

/// `ms` in the person's zone, in words, as `format` says.
pub fn format(ms: i64, format: &str) -> Option<String> {
    zone().format(ms, format)
}

/// Today's date for the person.
pub fn today() -> NaiveDate {
    zone().wall_clock(agentmux_common::time::now_ms()).map_or_else(|| Utc::now().date_naive(), |t| t.date())
}

/// Whether this server takes the zone from the page.
fn page_says() -> bool {
    agentmux_common::server_kind::caps().time_zone == agentmux_common::server_kind::TimeZone::Page
}

/// The open pages that said a zone, by connection. A connection that ended leaves with its engine.
#[derive(Default)]
struct Pages(HashMap<String, (Weak<WshRpcEngine>, Tz)>);

impl Pages {
    /// Notes that the page of `conn` is in `tz`, and says whether the person's zone becomes `tz`.
    fn say(&mut self, conn: &str, engine: Weak<WshRpcEngine>, tz: Tz, saved: Option<Tz>) -> bool {
        self.0.retain(|_, (engine, _)| engine.strong_count() > 0);
        self.0.insert(conn.to_string(), (engine, tz));
        saved != Some(tz) && !self.0.values().any(|(_, open)| Some(*open) == saved)
    }
}

static PAGES: Mutex<Option<Pages>> = Mutex::new(None);

/// An IANA name a page may say. Unlike a schedule's, it is never empty.
fn parse(name: &str) -> Result<Tz, String> {
    if name.trim().is_empty() {
        return Err("a page's time zone has no name".to_string());
    }
    super::cron::schedule::parse_tz(name)
}

/// Reads the zone a page said before this start. Once, at boot.
pub fn load(store: &Store) {
    if !page_says() {
        return;
    }
    match store.person_zone_get() {
        Ok(Some(name)) => match parse(&name) {
            Ok(tz) => *SAID.write().unwrap_or_else(|e| e.into_inner()) = Some(tz),
            Err(e) => tracing::warn!(error = %e, "the saved time zone of the person is not one this version knows"),
        },
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "the saved time zone of the person could not be read"),
    }
}

/// The page of the connection `conn` says the person's zone is `name`. An unknown name is refused; a server that goes by its
/// own computer's clock ignores it.
pub fn page_said(store: &Store, conn: &str, engine: &Arc<WshRpcEngine>, name: &str) -> Result<(), String> {
    let tz = parse(name)?;
    if !page_says() {
        return Ok(());
    }
    let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
    let saved = *SAID.read().unwrap_or_else(|e| e.into_inner());
    if !pages.get_or_insert_with(Pages::default).say(conn, Arc::downgrade(engine), tz, saved) {
        return Ok(());
    }
    // Used from now on even when it can't be saved: the next page to connect says it again.
    *SAID.write().unwrap_or_else(|e| e.into_inner()) = Some(tz);
    tracing::info!(zone = tz.name(), "the person's time zone, as their page says it");
    store.person_zone_set(tz.name(), agentmux_common::time::now_ms()).map_err(|e| format!("the time zone could not be saved: {e}"))
}

/// The zone of the current thread's test, in place of the process's.
#[cfg(any(test, feature = "test-support"))]
pub mod test_zone {
    use super::Zone;
    use std::cell::Cell;

    thread_local!(static ZONE: Cell<Option<Zone>> = const { Cell::new(None) });

    pub(super) fn current() -> Option<Zone> {
        ZONE.get()
    }

    /// Until the guard is dropped, the person is in the zone named `name` for this thread.
    pub fn person_in(name: &str) -> Guard {
        ZONE.set(Some(Zone::Named(name.parse().expect("an IANA zone name"))));
        Guard
    }

    pub struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            ZONE.set(None);
        }
    }
}

#[cfg(test)]
#[path = "person_zone_tests.rs"]
mod tests;
