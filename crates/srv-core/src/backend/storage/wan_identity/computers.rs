// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What each of my other computers may do on this one, and which paired device stands for which of them
//! (`docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md`). One row per install id: the id is derived
//! from the install's key, so a list never follows a name, and a reinstalled computer starts with an empty one.
//!
//! This is only the store. Who may change a list, and whether an install is one of mine now, are srv's to decide.
//!
//! A device row of a computer let in by its list exists only while Watch is ticked: unticking removes it, so a build
//! that does not know this table lets in nothing that was unticked.

use rusqlite::{params, OptionalExtension};

use super::{StoreError, WanIdentityStore};

/// The list of one computer. Nothing is ticked for a computer with no row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComputerGrant {
    pub install_id: String,
    /// It may watch my agents' panes.
    pub watch: bool,
    /// It may type to them, answer them and stop them. Never set without `watch`.
    pub drive: bool,
    pub updated_at: i64,
}

fn row_to_grant(r: &rusqlite::Row<'_>) -> rusqlite::Result<ComputerGrant> {
    Ok(ComputerGrant { install_id: r.get(0)?, watch: r.get::<_, i64>(1)? != 0, drive: r.get::<_, i64>(2)? != 0, updated_at: r.get(3)? })
}

const COLUMNS: &str = "install_id, watch, drive, updated_at";

impl WanIdentityStore {
    /// The list of `install_id`: nothing ticked when there is none.
    pub fn lan_grant_get(&self, install_id: &str) -> Result<ComputerGrant, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row = conn
            .query_row(&format!("SELECT {COLUMNS} FROM lan_computer_grants WHERE install_id = ?1"), params![install_id], row_to_grant)
            .optional()?;
        Ok(row.unwrap_or_else(|| ComputerGrant { install_id: install_id.to_string(), ..Default::default() }))
    }

    /// Every list that has been set, by install id.
    pub fn lan_grants_list(&self) -> Result<Vec<ComputerGrant>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM lan_computer_grants ORDER BY install_id"))?;
        let rows = stmt.query_map([], row_to_grant)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Replace the list of `install_id`, and answer what is stored: Drive is kept only with Watch.
    pub fn lan_grant_set(&self, install_id: &str, watch: bool, drive: bool, now: i64) -> Result<ComputerGrant, StoreError> {
        let drive = watch && drive;
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO lan_computer_grants (install_id, watch, drive, updated_at) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(install_id) DO UPDATE SET watch = excluded.watch, drive = excluded.drive, updated_at = excluded.updated_at",
            params![install_id, watch as i64, drive as i64, now],
        )?;
        Ok(ComputerGrant { install_id: install_id.to_string(), watch, drive, updated_at: now })
    }

    /// Drop the list of `install_id`: it is no longer one of my computers. Its offer numbers stay.
    pub fn lan_grant_delete(&self, install_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM lan_computer_grants WHERE install_id = ?1", params![install_id])?;
        Ok(())
    }

    /// Remember that the paired device `device_id` is the computer `install_id`.
    pub fn lan_grant_device_add(&self, device_id: &str, install_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO lan_computer_devices (device_id, install_id) VALUES (?1, ?2) \
             ON CONFLICT(device_id) DO UPDATE SET install_id = excluded.install_id",
            params![device_id, install_id],
        )?;
        Ok(())
    }

    /// The computer a paired device stands for; `None` for a phone or a computer paired by link.
    pub fn lan_grant_device_install(&self, device_id: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row("SELECT install_id FROM lan_computer_devices WHERE device_id = ?1", params![device_id], |r| r.get(0)).optional()?)
    }

    /// The paired devices of the computer `install_id`.
    pub fn lan_grant_devices(&self, install_id: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT device_id FROM lan_computer_devices WHERE install_id = ?1 ORDER BY device_id")?;
        let rows = stmt.query_map(params![install_id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(rows)
    }

    /// Note that a device under a computer's list was paired by link, before the list took it over.
    pub fn lan_grant_device_mark_link(&self, device_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("INSERT OR IGNORE INTO lan_computer_link_devices (device_id) VALUES (?1)", params![device_id])?;
        Ok(())
    }

    /// The devices of the computer `install_id` that were paired by link.
    pub fn lan_grant_link_devices(&self, install_id: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT d.device_id FROM lan_computer_devices d JOIN lan_computer_link_devices l ON l.device_id = d.device_id \
             WHERE d.install_id = ?1",
        )?;
        let rows = stmt.query_map(params![install_id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(rows)
    }

    /// Drop the mark of a device that is no longer paired.
    pub fn lan_grant_device_forget(&self, device_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM lan_computer_devices WHERE device_id = ?1", params![device_id])?;
        conn.execute("DELETE FROM lan_computer_link_devices WHERE device_id = ?1", params![device_id])?;
        Ok(())
    }

    /// The counter of the next offer to `install_id`: the time in milliseconds, or one more than the last when the
    /// clock has not moved past it. It only rises, and outlives the list, so an old offer cannot become new again.
    pub fn lan_offer_next(&self, install_id: &str, now_ms: i64) -> Result<i64, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let next = conn.query_row(
            "INSERT INTO lan_offer_counters (install_id, sent, seen) VALUES (?1, ?2, 0) \
             ON CONFLICT(install_id) DO UPDATE SET sent = MAX(excluded.sent, sent + 1) RETURNING sent",
            params![install_id, now_ms],
            |r| r.get(0),
        )?;
        Ok(next)
    }

    /// Take the offer numbered `counter` from `install_id`: false when it is not newer than the last one taken.
    pub fn lan_offer_take(&self, install_id: &str, counter: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let taken = conn.execute(
            "INSERT INTO lan_offer_counters (install_id, sent, seen) VALUES (?1, 0, ?2) \
             ON CONFLICT(install_id) DO UPDATE SET seen = excluded.seen WHERE excluded.seen > lan_offer_counters.seen",
            params![install_id, counter],
        )?;
        Ok(taken > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};

    fn store() -> (WanIdentityStore, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (WanIdentityStore::open(&dir.path().join("wan.db")).unwrap(), dir)
    }

    #[test]
    fn a_computer_with_no_list_has_nothing_ticked() {
        let (wan, _dir) = store();
        let grant = wan.lan_grant_get("a").unwrap();
        assert_eq!((grant.watch, grant.drive), (false, false));
        assert!(wan.lan_grants_list().unwrap().is_empty());
    }

    #[test]
    fn a_list_is_kept_per_computer_and_drive_never_without_watch() {
        let (wan, _dir) = store();
        let set = wan.lan_grant_set("a", true, true, 10).unwrap();
        assert_eq!((set.watch, set.drive), (true, true));
        assert_eq!(wan.lan_grant_get("a").unwrap(), set);
        assert!(!wan.lan_grant_get("b").unwrap().watch, "another computer is unaffected");
        let off = wan.lan_grant_set("a", false, true, 11).unwrap();
        assert_eq!((off.watch, off.drive), (false, false), "no drive without watch");
        assert_eq!(wan.lan_grant_get("a").unwrap(), off);
        assert_eq!(wan.lan_grants_list().unwrap(), vec![off]);
    }

    #[test]
    fn a_device_is_known_by_the_computer_it_stands_for() {
        let (wan, _dir) = store();
        assert_eq!(wan.lan_grant_device_install("d1").unwrap(), None, "a phone, or a computer paired by link");
        wan.lan_grant_device_add("d1", "a").unwrap();
        wan.lan_grant_device_add("d2", "a").unwrap();
        wan.lan_grant_device_add("d3", "b").unwrap();
        assert_eq!(wan.lan_grant_device_install("d1").unwrap().as_deref(), Some("a"));
        assert_eq!(wan.lan_grant_devices("a").unwrap(), ["d1", "d2"]);
        wan.lan_grant_device_forget("d1").unwrap();
        assert_eq!(wan.lan_grant_devices("a").unwrap(), ["d2"]);
        assert_eq!(wan.lan_grant_devices("b").unwrap(), ["d3"]);
    }

    #[test]
    fn an_unpair_takes_the_list_with_it() {
        let (wan, _dir) = store();
        let pairing = Pairing { install_id: "a".into(), public_key: String::new(), host_hint: "peer".into(), person_id: "loc:test".into(), person_name: "Test".into(), nickname: "test".into(), relation: Relation::Own, made: Made::Hand, paired_at: 1, last_seen_at: 1, seal: String::new() };
        wan.lan_pairing_put(&pairing).unwrap();
        wan.lan_grant_set("a", true, true, 2).unwrap();
        wan.lan_grant_set("b", true, false, 2).unwrap();
        wan.lan_pairing_end("a", 3, "me").unwrap();
        assert!(!wan.lan_grant_get("a").unwrap().watch);
        assert!(wan.lan_grant_get("b").unwrap().watch, "only the unpaired one");
    }

    #[test]
    fn an_offers_number_only_rises_and_an_old_one_is_not_taken() {
        let (wan, _dir) = store();
        let first = wan.lan_offer_next("a", 1_000).unwrap();
        assert_eq!(first, 1_000);
        assert_eq!(wan.lan_offer_next("a", 1_000).unwrap(), 1_001, "the clock stood still");
        assert_eq!(wan.lan_offer_next("a", 500).unwrap(), 1_002, "the clock went back");
        assert_eq!(wan.lan_offer_next("a", 9_000).unwrap(), 9_000);

        assert!(wan.lan_offer_take("b", 5).unwrap());
        assert!(!wan.lan_offer_take("b", 5).unwrap(), "the same offer again");
        assert!(!wan.lan_offer_take("b", 4).unwrap(), "an older one");
        assert!(wan.lan_offer_take("b", 6).unwrap());
        assert!(wan.lan_offer_take("a", 1).unwrap(), "what I sent does not count against what I take");
    }
}
