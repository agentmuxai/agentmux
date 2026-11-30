// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Paired devices: the viewer grants a device receives at pairing, and each
//! agent's "hide from paired devices" flag. See `db_viewer_devices` and
//! `db_agents.hide_from_devices` in migrations.rs (OBJECT_SCHEMA_VERSION v43)
//! and `backend::viewer`.
//!
//! A device's token is never stored, only its SHA-256 (lowercase hex), so a
//! copy of this database opens no feed. Revoking deletes the row.

use rusqlite::params;

use super::error::StoreError;
use super::store::Store;

/// One paired device, as Settings lists it. Never carries the token hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewerDevice {
    pub device_id: String,
    pub device_name: String,
    /// Standard base64 of the device's 32-byte public key, '' when it sent none.
    pub device_key: String,
    pub created_ms: i64,
    /// 0 until the device's first request after pairing.
    pub last_seen_ms: i64,
    /// The owner let it send to agents as the user.
    pub can_send: bool,
    /// What paired: a phone, or another computer that shows this one's agents in remote panes.
    pub kind: DeviceKind,
}

/// What kind of device paired (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md
/// §5.1): a computer is let in only while this computer's person allows computers (`viewer:allowcomputers`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Phone,
    Computer,
}

impl DeviceKind {
    /// As stored and as a pairing request names it.
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceKind::Phone => "phone",
            DeviceKind::Computer => "computer",
        }
    }

    /// `None` for a kind this build doesn't know.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "phone" => Some(DeviceKind::Phone),
            "computer" => Some(DeviceKind::Computer),
            _ => None,
        }
    }
}

fn device_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ViewerDevice> {
    Ok(ViewerDevice {
        device_id: row.get(0)?,
        device_name: row.get(1)?,
        device_key: row.get(2)?,
        created_ms: row.get(3)?,
        last_seen_ms: row.get(4)?,
        can_send: row.get::<_, i64>(5)? != 0,
        // A kind a newer build wrote counts as a computer: the stricter of the two.
        kind: DeviceKind::parse(&row.get::<_, String>(6)?).unwrap_or(DeviceKind::Computer),
    })
}

impl Store {
    /// Record a new paired phone. It can't send until the owner allows it.
    pub fn viewer_device_insert(
        &self,
        device_id: &str,
        token_hash: &str,
        device_name: &str,
        device_key: &str,
        created_ms: i64,
    ) -> Result<(), StoreError> {
        self.viewer_device_insert_kind(device_id, token_hash, device_name, device_key, created_ms, DeviceKind::Phone)
    }

    /// Record a new paired device of `kind`. It can't send until the owner allows it.
    pub fn viewer_device_insert_kind(
        &self,
        device_id: &str,
        token_hash: &str,
        device_name: &str,
        device_key: &str,
        created_ms: i64,
        kind: DeviceKind,
    ) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO db_viewer_devices \
             (device_id, token_hash, device_name, device_key, created_ms, last_seen_ms, device_kind) \
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)",
            params![device_id, token_hash, device_name, device_key, created_ms, kind.as_str()],
        )?;
        Ok(())
    }

    /// Every paired device, oldest first.
    pub fn viewer_device_list(&self) -> Result<Vec<ViewerDevice>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT device_id, device_name, device_key, created_ms, last_seen_ms, can_send, device_kind \
             FROM db_viewer_devices ORDER BY created_ms, device_id",
        )?;
        let rows = stmt.query_map([], device_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// One paired device, None when there is no such device (revoked).
    pub fn viewer_device_get(&self, device_id: &str) -> Result<Option<ViewerDevice>, StoreError> {
        let conn = self.conn.lock().unwrap();
        match conn.query_row(
            "SELECT device_id, device_name, device_key, created_ms, last_seen_ms, can_send, device_kind \
             FROM db_viewer_devices WHERE device_id = ?1",
            params![device_id],
            device_row,
        ) {
            Ok(d) => Ok(Some(d)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Turn a device's send grant on or off. False when there was no such
    /// device.
    pub fn viewer_device_set_can_send(&self, device_id: &str, can_send: bool) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let rows = conn.execute(
            "UPDATE db_viewer_devices SET can_send = ?2 WHERE device_id = ?1",
            params![device_id, can_send as i64],
        )?;
        Ok(rows > 0)
    }

    /// `(device_id, token_hash)` of every paired device, for the bearer check,
    /// which compares each hash in constant time rather than looking one up.
    pub fn viewer_device_token_hashes(&self) -> Result<Vec<(String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT device_id, token_hash FROM db_viewer_devices")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Stamp a device's last request. False when it was revoked meanwhile.
    pub fn viewer_device_touch(&self, device_id: &str, last_seen_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let rows = conn.execute(
            "UPDATE db_viewer_devices SET last_seen_ms = ?2 WHERE device_id = ?1",
            params![device_id, last_seen_ms],
        )?;
        Ok(rows > 0)
    }

    /// Revoke a device. False when there was no such device.
    pub fn viewer_device_delete(&self, device_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let hash: Option<String> =
            conn.query_row("SELECT token_hash FROM db_viewer_devices WHERE device_id = ?1", params![device_id], |row| row.get(0)).ok();
        let rows = conn.execute("DELETE FROM db_viewer_devices WHERE device_id = ?1", params![device_id])?;
        // The token no longer works, so it is no longer withheld.
        if let Some(hash) = hash {
            crate::backend::transcript::withhold::release(&crate::backend::viewer::pairing::withhold_owner(&hash));
        }
        Ok(rows > 0)
    }

    /// Whether agent `id` (a definition id) is hidden from paired devices.
    /// False for an unknown agent.
    pub fn agent_hide_from_devices_get(&self, id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        match conn.query_row(
            "SELECT hide_from_devices FROM db_agents WHERE id = ?1",
            params![id],
            |row| row.get::<_, i64>(0),
        ) {
            Ok(v) => Ok(v != 0),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Hide agent `id` from paired devices, or show it again. False for an
    /// unknown agent. Leaves `updated_at` alone, like `agent_last_runtime_set`:
    /// who may watch the agent is not an edit of how it runs.
    pub fn agent_hide_from_devices_set(&self, id: &str, hidden: bool) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let rows = conn.execute(
            "UPDATE db_agents SET hide_from_devices = ?2 WHERE id = ?1",
            params![id, hidden as i64],
        )?;
        Ok(rows > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_a_phone_unless_it_paired_as_a_computer() {
        let store = Store::open_in_memory().unwrap();
        store.viewer_device_insert("p", "aa", "Pixel", "", 100).unwrap();
        store.viewer_device_insert_kind("c", "bb", "studio", "a2V5", 200, DeviceKind::Computer).unwrap();
        assert_eq!(store.viewer_device_get("p").unwrap().unwrap().kind, DeviceKind::Phone);
        assert_eq!(store.viewer_device_get("c").unwrap().unwrap().kind, DeviceKind::Computer);
        let kinds: Vec<DeviceKind> = store.viewer_device_list().unwrap().iter().map(|d| d.kind).collect();
        assert_eq!(kinds, vec![DeviceKind::Phone, DeviceKind::Computer]);
        assert_eq!(DeviceKind::parse("tablet"), None, "a kind this build doesn't know");
    }

    #[test]
    fn devices_are_listed_touched_and_revoked() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.viewer_device_list().unwrap().is_empty());
        store.viewer_device_insert("d1", "aa", "Pixel", "", 100).unwrap();
        store.viewer_device_insert("d2", "bb", "Tablet", "a2V5", 200).unwrap();
        let list = store.viewer_device_list().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].device_name, "Pixel");
        assert_eq!(list[1].device_key, "a2V5");
        assert_eq!(list[0].last_seen_ms, 0);

        assert!(store.viewer_device_touch("d1", 5_000).unwrap());
        assert_eq!(store.viewer_device_list().unwrap()[0].last_seen_ms, 5_000);
        assert_eq!(
            store.viewer_device_token_hashes().unwrap().len(),
            2,
            "the bearer check sees every device"
        );

        assert!(store.viewer_device_delete("d1").unwrap());
        assert!(!store.viewer_device_delete("d1").unwrap(), "already gone");
        assert!(!store.viewer_device_touch("d1", 6_000).unwrap());
        assert_eq!(store.viewer_device_list().unwrap().len(), 1);
    }

    #[test]
    fn the_send_grant_defaults_off_and_is_kept_per_device() {
        let store = Store::open_in_memory().unwrap();
        store.viewer_device_insert("d1", "aa", "Pixel", "a2V5", 1).unwrap();
        store.viewer_device_insert("d2", "bb", "Tablet", "", 2).unwrap();
        assert!(!store.viewer_device_get("d1").unwrap().unwrap().can_send, "off until allowed");
        assert!(store.viewer_device_set_can_send("d1", true).unwrap());
        assert!(store.viewer_device_get("d1").unwrap().unwrap().can_send);
        assert!(!store.viewer_device_get("d2").unwrap().unwrap().can_send, "another device is unaffected");
        assert!(store.viewer_device_list().unwrap()[0].can_send);
        assert!(store.viewer_device_set_can_send("d1", false).unwrap());
        assert!(!store.viewer_device_get("d1").unwrap().unwrap().can_send);
        assert!(!store.viewer_device_set_can_send("nope", true).unwrap());
        assert!(store.viewer_device_get("nope").unwrap().is_none());
        store.viewer_device_delete("d1").unwrap();
        assert!(store.viewer_device_get("d1").unwrap().is_none(), "revoked");
    }

    #[test]
    fn a_token_hash_belongs_to_one_device() {
        let store = Store::open_in_memory().unwrap();
        store.viewer_device_insert("d1", "same", "A", "", 1).unwrap();
        assert!(store.viewer_device_insert("d2", "same", "B", "", 2).is_err());
    }

    #[test]
    fn the_hide_flag_defaults_off_and_is_kept_per_agent() {
        let store = Store::open_in_memory().unwrap();
        {
            let conn = store.conn.lock().unwrap();
            conn.execute_batch(
                "INSERT INTO db_agents (id, name, provider, created_at) VALUES ('a1', 'One', 'claude', 0);
                 INSERT INTO db_agents (id, name, provider, created_at) VALUES ('a2', 'Two', 'claude', 0);",
            )
            .unwrap();
        }
        assert!(!store.agent_hide_from_devices_get("a1").unwrap());
        assert!(store.agent_hide_from_devices_set("a1", true).unwrap());
        assert!(store.agent_hide_from_devices_get("a1").unwrap());
        assert!(!store.agent_hide_from_devices_get("a2").unwrap(), "another agent is unaffected");
        assert!(store.agent_hide_from_devices_set("a1", false).unwrap());
        assert!(!store.agent_hide_from_devices_get("a1").unwrap());
        assert!(!store.agent_hide_from_devices_set("nope", true).unwrap());
        assert!(!store.agent_hide_from_devices_get("nope").unwrap());
    }
}
