// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The peer installs this machine has paired with
//! (`docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md` sections 3.2, 4.5, 8 and 10), beside the install
//! pins. One record per paired install; an unpair deletes the record and keeps a short revoked entry (install id and
//! time, no key), so a later request from that install is answered "unpaired" rather than looking new.
//!
//! This is only the store. What a state allows is `backend::lan::gate`; which state an install is in is
//! `server::lan_gate`.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{StoreError, WanIdentityStore};

/// The `wan_meta` key that says an unpair of `install_id` is owed to it.
fn owed_key(install_id: &str) -> String {
    format!("lan_unpair_owed:{install_id}")
}

/// The `wan_meta` key of a person id this machine has had, before the id itself.
const HELD_PREFIX: &str = "lan_person_held:";

/// The `wan_meta` key of the person id another person's computer was kept under when its pairing ended, before its
/// install id.
const PAST_PREFIX: &str = "lan_past_person:";

/// The `wan_meta` key of the id this machine had before it first took one it shares with another computer of its own.
const BEFORE_KEY: &str = "lan_person_before";

/// The `wan_meta` key of an id that is this computer's own (it made it, or its account does), before the id.
const OWN_ID_PREFIX: &str = "lan_person_made:";

/// The `wan_meta` key of an id this computer took from another of this person's own, before the id.
const TAKEN_PREFIX: &str = "lan_person_taken:";

/// The `wan_meta` key of an id this computer replaced with a new one, at the person's word, before the id.
const GIVEN_UP_PREFIX: &str = "lan_person_given_up:";

/// The `wan_meta` key of the name a computer of my own last had, before its install id.
const OWN_NAME_PREFIX: &str = "lan_own_name:";

/// What one person said of the other machine, or the lower of the two answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    /// Another of my own machines.
    Own,
    /// Another person's machine.
    Other,
}

impl Relation {
    pub fn as_str(self) -> &'static str {
        match self {
            Relation::Own => "own",
            Relation::Other => "other",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "own" => Some(Relation::Own),
            "other" => Some(Relation::Other),
            _ => None,
        }
    }

    /// The lower of two answers: if either side said "another person's", it is.
    pub fn lower(self, other: Relation) -> Relation {
        if self == Relation::Other || other == Relation::Other {
            Relation::Other
        } else {
            Relation::Own
        }
    }
}

/// How a pairing was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Made {
    /// By the code of section 4.
    Code,
    /// Confirmed by hand on a pin that predates pairing (section 10): no code was used.
    Hand,
}

impl Made {
    pub fn as_str(self) -> &'static str {
        match self {
            Made::Code => "code",
            Made::Hand => "hand",
        }
    }

    fn parse(s: &str) -> Self {
        if s == "hand" {
            Made::Hand
        } else {
            Made::Code
        }
    }
}

/// A paired install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pairing {
    pub install_id: String,
    /// The install's public key, standard base64.
    pub public_key: String,
    pub host_hint: String,
    /// The person id and name the peer showed at pairing. A claim of that machine, kept as paired.
    pub person_id: String,
    pub person_name: String,
    /// The name this person gave it here; never sent.
    pub nickname: String,
    pub relation: Relation,
    pub made: Made,
    pub paired_at: i64,
    pub last_seen_at: i64,
    /// The peer's signed copy of the pairing record.
    pub seal: String,
}

/// What an announce said about a paired install's person, against what was stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Claim {
    /// The same as stored, or nothing to compare.
    Same,
    /// Different: shown to the person as a change, and applied only when they confirm it.
    Changed { stored_id: String, stored_name: String },
}

const COLUMNS: &str = "install_id, public_key, host_hint, person_id, person_name, nickname, relation, made, paired_at, last_seen_at, seal";

fn row_to_pairing(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Pairing>> {
    let Some(relation) = Relation::parse(&r.get::<_, String>(6)?) else { return Ok(None) };
    Ok(Some(Pairing {
        install_id: r.get(0)?,
        public_key: r.get(1)?,
        host_hint: r.get(2)?,
        person_id: r.get(3)?,
        person_name: r.get(4)?,
        nickname: r.get(5)?,
        relation,
        made: Made::parse(&r.get::<_, String>(7)?),
        paired_at: r.get(8)?,
        last_seen_at: r.get(9)?,
        seal: r.get(10)?,
    }))
}

impl WanIdentityStore {
    /// The pairing with `install_id`, if there is one. A row whose relation is not one this build knows is no pairing
    /// (fail closed).
    pub fn lan_pairing_get(&self, install_id: &str) -> Result<Option<Pairing>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row = conn
            .query_row(&format!("SELECT {COLUMNS} FROM lan_pairings WHERE install_id = ?1"), params![install_id], row_to_pairing)
            .optional()?;
        Ok(row.flatten())
    }

    /// Every pairing, oldest first.
    pub fn lan_pairings_list(&self) -> Result<Vec<Pairing>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM lan_pairings ORDER BY paired_at, install_id"))?;
        let rows = stmt.query_map([], row_to_pairing)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().flatten().collect())
    }

    /// Record a pairing. Pairing again after an unpair is a new pairing: the revoked entry goes. An existing pairing's
    /// person is not replaced here (see [`Self::lan_pairing_note_claim`]); everything else is.
    pub fn lan_pairing_put(&self, p: &Pairing) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM lan_pairing_revoked WHERE install_id = ?1", params![p.install_id])?;
        tx.execute("DELETE FROM wan_meta WHERE key = ?1", params![owed_key(&p.install_id)])?; // paired again: the old unpair is no longer owed
        tx.execute(
            &format!(
                "INSERT INTO lan_pairings ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
                 ON CONFLICT(install_id) DO UPDATE SET public_key = excluded.public_key, host_hint = excluded.host_hint, \
                 nickname = excluded.nickname, relation = excluded.relation, made = excluded.made, \
                 last_seen_at = excluded.last_seen_at, seal = excluded.seal"
            ),
            params![
                p.install_id,
                p.public_key,
                p.host_hint,
                p.person_id,
                p.person_name,
                p.nickname,
                p.relation.as_str(),
                p.made.as_str(),
                p.paired_at,
                p.last_seen_at,
                p.seal,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// What an announce said of the person behind a paired install, against what was stored. Nothing is written: a
    /// stored person id and name are never overwritten by an announce, only by the person's own confirmation
    /// ([`Self::lan_pairing_confirm_person`]).
    pub fn lan_pairing_note_claim(&self, install_id: &str, person_id: &str, person_name: &str) -> Result<Claim, StoreError> {
        Ok(match self.lan_pairing_get(install_id)? {
            Some(p) if p.person_id != person_id || p.person_name != person_name => Claim::Changed { stored_id: p.person_id, stored_name: p.person_name },
            _ => Claim::Same,
        })
    }

    /// Apply a person change the person confirmed.
    pub fn lan_pairing_confirm_person(&self, install_id: &str, person_id: &str, person_name: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.execute("UPDATE lan_pairings SET person_id = ?2, person_name = ?3 WHERE install_id = ?1", params![install_id, person_id, person_name])? > 0)
    }

    /// What I share with `person_id` of one `kind` (`agent`: the names of my agents). Nothing is shared until the person chooses.
    pub fn lan_shares_get(&self, person_id: &str, kind: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT item FROM lan_person_shares WHERE person_id = ?1 AND kind = ?2 ORDER BY item")?;
        let items = stmt.query_map(params![person_id, kind], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(items)
    }

    /// Whether `item` of `kind` is shared with `person_id` (case-insensitive: names are).
    pub fn lan_share_has(&self, person_id: &str, kind: &str, item: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row("SELECT 1 FROM lan_person_shares WHERE person_id = ?1 AND kind = ?2 AND item = ?3 COLLATE NOCASE", params![person_id, kind, item.trim()], |_| Ok(())).optional()?.is_some())
    }

    /// Replace what I share with `person_id` of one `kind`, whole.
    pub fn lan_shares_set(&self, person_id: &str, kind: &str, items: &[String], now: i64) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM lan_person_shares WHERE person_id = ?1 AND kind = ?2", params![person_id, kind])?;
        for item in items {
            tx.execute("INSERT OR IGNORE INTO lan_person_shares (person_id, kind, item, shared_at) VALUES (?1, ?2, ?3, ?4)", params![person_id, kind, item.trim(), now])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Note that the install was seen now.
    pub fn lan_pairing_seen(&self, install_id: &str, now: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("UPDATE lan_pairings SET last_seen_at = ?2 WHERE install_id = ?1", params![install_id, now])?;
        Ok(())
    }

    /// End a pairing (or a legacy peer's grace, section 10): the record goes and a revoked entry stays, with who ended
    /// it (`me`, or the peer's own notice). Idempotent.
    pub fn lan_pairing_end(&self, install_id: &str, now: i64, by: &str) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // Whose it was, if another person's: pairing that install again keeps the id, and no other install is given it.
        tx.execute(
            "INSERT INTO wan_meta (key, value) SELECT ?1, person_id FROM lan_pairings WHERE install_id = ?2 AND relation = ?3 \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![format!("{PAST_PREFIX}{install_id}"), install_id, Relation::Other.as_str()],
        )?;
        let was_paired = tx.execute("DELETE FROM lan_pairings WHERE install_id = ?1", params![install_id])? > 0;
        tx.execute("DELETE FROM lan_person_agents WHERE install_id = ?1", params![install_id])?;
        tx.execute("DELETE FROM lan_computer_grants WHERE install_id = ?1", params![install_id])?;
        tx.execute("DELETE FROM wan_meta WHERE key = ?1", params![format!("{OWN_NAME_PREFIX}{install_id}")])?;
        // An unpair of mine is owed to the other machine until it has been told, however late (`lan_unpair_owed`); one the peer ended already knows.
        if was_paired && by == "me" {
            tx.execute("INSERT INTO wan_meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![owed_key(install_id), now])?;
        } else {
            tx.execute("DELETE FROM wan_meta WHERE key = ?1", params![owed_key(install_id)])?;
        }
        tx.execute(
            "INSERT INTO lan_pairing_revoked (install_id, revoked_at, revoked_by) VALUES (?1, ?2, ?3) \
             ON CONFLICT(install_id) DO UPDATE SET revoked_at = excluded.revoked_at, revoked_by = excluded.revoked_by",
            params![install_id, now, by],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Keep the name the computer `install_id`, one of my own, goes by. An unpair drops it.
    pub fn lan_own_name_set(&self, install_id: &str, name: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO wan_meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value WHERE value IS NOT excluded.value",
            params![format!("{OWN_NAME_PREFIX}{install_id}"), name],
        )?;
        Ok(())
    }

    /// Every computer of my own whose name is kept, as `(install id, name)`.
    pub fn lan_own_names_list(&self) -> Result<Vec<(String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT substr(key, ?2), CAST(value AS TEXT) FROM wan_meta WHERE substr(key, 1, ?3) = ?1 ORDER BY key")?;
        let length = OWN_NAME_PREFIX.len() as i64;
        let names = stmt.query_map(params![OWN_NAME_PREFIX, length + 1, length], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok(names)
    }

    /// This machine's own person (section 3.1): the id and the display name it shows when it pairs. `None` until it first pairs.
    pub fn lan_person_get(&self) -> Result<Option<(String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let get = |key: &str| conn.query_row("SELECT value FROM wan_meta WHERE key = ?1", params![key], |r| r.get::<_, String>(0)).optional();
        Ok(get("lan_person_id")?.map(|id| (id, get("lan_person_name").ok().flatten().unwrap_or_default())))
    }

    /// The person id another person's computer `install_id` was kept under when its pairing here last ended.
    pub fn lan_past_person(&self, install_id: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row("SELECT value FROM wan_meta WHERE key = ?1", params![format!("{PAST_PREFIX}{install_id}")], |r| r.get(0)).optional()?)
    }

    /// Whether this store keeps something of someone else's under `person_id`: an ended pairing, or what is shared with them.
    pub fn lan_person_known(&self, person_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM wan_meta WHERE substr(key, 1, ?2) = ?3 AND value = ?1) \
                 OR EXISTS(SELECT 1 FROM lan_person_shares WHERE person_id = ?1)",
            params![person_id, PAST_PREFIX.len() as i64, PAST_PREFIX],
            |r| r.get(0),
        )?)
    }

    /// The id this machine had before it first took a shared one, if it has not gone back to it or taken a new one since.
    pub fn lan_person_before(&self) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row("SELECT value FROM wan_meta WHERE key = ?1", params![BEFORE_KEY], |r| r.get(0)).optional()?)
    }

    /// Remember `person_id` as that id, or keep the one remembered when it is larger: a computer only ever takes a smaller id than its
    /// own, so the largest it has been known by is its own.
    pub fn lan_person_before_keep(&self, person_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let keep = "INSERT INTO wan_meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = max(value, excluded.value)";
        conn.execute(keep, params![BEFORE_KEY, person_id])?;
        Ok(())
    }

    pub fn lan_person_before_clear(&self) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM wan_meta WHERE key = ?1", params![BEFORE_KEY])?;
        Ok(())
    }

    /// Keep `person_id` as this computer's own: it made it, or its account does. Such an id is never counted as taken.
    pub fn lan_person_own_id(&self, person_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("INSERT OR IGNORE INTO wan_meta (key, value) VALUES (?1, 1)", params![format!("{OWN_ID_PREFIX}{person_id}")])?;
        Ok(())
    }

    fn lan_person_is_own_id(&self, person_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let found = conn.query_row("SELECT 1 FROM wan_meta WHERE key = ?1", params![format!("{OWN_ID_PREFIX}{person_id}")], |_| Ok(())).optional()?;
        Ok(found.is_some())
    }

    /// Note that `person_id` is another computer's of this person's own, taken by this one; not for an id this computer made. One from
    /// before that was written down was made here when this computer has had no larger one, as it only ever takes a smaller one.
    pub fn lan_person_taken_note(&self, person_id: &str) -> Result<(), StoreError> {
        if self.lan_person_is_own_id(person_id)? {
            return Ok(());
        }
        let held = self.lan_person_held()?;
        let had = held.iter().any(|h| h == person_id);
        if had && person_id.starts_with("loc:") && !held.iter().any(|h| h.starts_with("loc:") && h.as_str() > person_id) {
            return self.lan_person_own_id(person_id);
        }
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("INSERT OR IGNORE INTO wan_meta (key, value) VALUES (?1, 1)", params![format!("{TAKEN_PREFIX}{person_id}")])?;
        Ok(())
    }

    /// The ids noted as taken from another computer, less any that is this one's own after all.
    pub fn lan_person_taken(&self) -> Result<Vec<String>, StoreError> {
        let noted = self.lan_person_ids_under(TAKEN_PREFIX)?;
        let mut taken = Vec::new();
        for id in noted {
            if !self.lan_person_is_own_id(&id)? {
                taken.push(id);
            }
        }
        Ok(taken)
    }

    /// Keep `person_id` as one this machine's person has had. An id it has had stays "me" to this machine after it has
    /// another one (a sign-in, a sign-out), so it is only ever given ids this machine itself used, never one a peer names.
    pub fn lan_person_hold(&self, person_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("INSERT OR IGNORE INTO wan_meta (key, value) VALUES (?1, 1)", params![format!("{HELD_PREFIX}{person_id}")])?;
        Ok(())
    }

    /// Note that this computer replaced `person_id` with a new id.
    pub fn lan_person_given_up_note(&self, person_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("INSERT OR IGNORE INTO wan_meta (key, value) VALUES (?1, 1)", params![format!("{GIVEN_UP_PREFIX}{person_id}")])?;
        Ok(())
    }

    /// The ids this computer has replaced with a new one.
    pub fn lan_person_given_up(&self) -> Result<Vec<String>, StoreError> {
        self.lan_person_ids_under(GIVEN_UP_PREFIX)
    }

    /// Every person id this machine's person has had.
    pub fn lan_person_held(&self) -> Result<Vec<String>, StoreError> {
        self.lan_person_ids_under(HELD_PREFIX)
    }

    /// The person ids kept in `wan_meta` keys that start with `prefix`.
    fn lan_person_ids_under(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT substr(key, ?2) FROM wan_meta WHERE substr(key, 1, ?3) = ?1 ORDER BY key")?;
        let length = prefix.len() as i64;
        let ids = stmt.query_map(params![prefix, length + 1, length], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// Set this machine's person id and display name. The id changes only when two machines paired as "my own" adopt the smaller of their two.
    pub fn lan_person_set(&self, person_id: &str, name: &str) -> Result<(), StoreError> {
        if let Some((before, _)) = self.lan_person_get()? {
            self.lan_person_hold(&before)?;
        }
        self.lan_person_hold(person_id)?;
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        for (key, value) in [("lan_person_id", person_id), ("lan_person_name", name)] {
            conn.execute("INSERT INTO wan_meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![key, value])?;
        }
        Ok(())
    }

    /// Replace, whole, the agents the paired install `install_id` shares with this machine: each name and the key it signs with (standard base64).
    pub fn lan_person_agents_set(&self, install_id: &str, agents: &[(String, String)], now: i64) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM lan_person_agents WHERE install_id = ?1", params![install_id])?;
        for (name, key) in agents {
            tx.execute("INSERT OR REPLACE INTO lan_person_agents (install_id, agent, public_key, since) VALUES (?1, ?2, ?3, ?4)", params![install_id, name.trim(), key, now])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The agents the paired install `install_id` shares with this machine, with their keys, by name.
    pub fn lan_person_agents_list(&self, install_id: &str) -> Result<Vec<(String, String)>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT agent, public_key FROM lan_person_agents WHERE install_id = ?1 ORDER BY agent")?;
        let rows = stmt.query_map(params![install_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The key the agent `agent` of the paired install `install_id` signs with, if that install shares it with this machine (case-insensitive).
    pub fn lan_person_agent_key(&self, install_id: &str, agent: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row("SELECT public_key FROM lan_person_agents WHERE install_id = ?1 AND agent = ?2", params![install_id, agent.trim()], |r| r.get(0)).optional()?)
    }

    /// When and by whom `install_id` was unpaired, if it was.
    pub fn lan_pairing_revoked_get(&self, install_id: &str) -> Result<Option<(i64, String)>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn
            .query_row("SELECT revoked_at, revoked_by FROM lan_pairing_revoked WHERE install_id = ?1", params![install_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    /// The installs this machine unpaired that have not been told of it, and when each was unpaired. The revoked entry already makes this side
    /// refuse them; this is what is still owed to the other side.
    pub fn lan_unpair_owed(&self) -> Result<Vec<(String, i64)>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT key, value FROM wan_meta WHERE key LIKE 'lan_unpair_owed:%' ORDER BY value")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        Ok(rows.filter_map(Result::ok).filter_map(|(key, at)| key.strip_prefix("lan_unpair_owed:").map(|id| (id.to_string(), at))).collect())
    }

    /// `install_id` has been told it was unpaired at `unpaired_at` (or says it has no pairing with this machine): that unpair is no longer
    /// owed. A later one of the same install stays owed.
    pub fn lan_unpair_settled(&self, install_id: &str, unpaired_at: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM wan_meta WHERE key = ?1 AND value = ?2", params![owed_key(install_id), unpaired_at])?;
        Ok(())
    }

    /// Note that the account's directory listed `install_id` live at `now`. Written at most once a minute per install.
    pub fn lan_live_seen(&self, install_id: &str, now: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        // The first time it was listed is kept once: an install listed before this was written counts as long listed (0), a new one as listed now.
        let known: bool = conn.query_row("SELECT 1 FROM wan_meta WHERE key = ?1", params![format!("lan_live:{install_id}")], |_| Ok(true)).optional()?.unwrap_or(false);
        conn.execute("INSERT OR IGNORE INTO wan_meta (key, value) VALUES (?1, ?2)", params![format!("lan_live_first:{install_id}"), if known { 0 } else { now }])?;
        conn.execute(
            "INSERT INTO wan_meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value WHERE value < excluded.value - 60",
            params![format!("lan_live:{install_id}"), now],
        )?;
        Ok(())
    }

    /// When the directory last listed `install_id` live, if it did.
    pub fn lan_live_at(&self, install_id: &str) -> Result<Option<i64>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row("SELECT value FROM wan_meta WHERE key = ?1", params![format!("lan_live:{install_id}")], |r| r.get(0)).optional()?)
    }

    /// When the directory first listed `install_id` live (0 for one listed before this was kept), if it did and has not since said it is not.
    pub fn lan_live_first_at(&self, install_id: &str) -> Result<Option<i64>, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row("SELECT value FROM wan_meta WHERE key = ?1", params![format!("lan_live_first:{install_id}")], |r| r.get(0)).optional()?)
    }

    /// The directory said, definitely, that `install_id` is not live (not listed, or revoked): what it listed before no longer counts.
    pub fn lan_live_forget(&self, install_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM wan_meta WHERE key IN (?1, ?2)", params![format!("lan_live:{install_id}"), format!("lan_live_first:{install_id}")])?;
        Ok(())
    }

    /// When the gate first ran on this machine (seconds), stamped the first time it is asked: the start of the grace of
    /// section 10. Never moves.
    pub fn lan_gate_started_at(&self, now: i64) -> Result<i64, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("INSERT OR IGNORE INTO wan_meta (key, value) VALUES ('lan_gate_started_at', ?1)", params![now])?;
        Ok(conn.query_row("SELECT value FROM wan_meta WHERE key = 'lan_gate_started_at'", [], |r| r.get(0))?)
    }

    /// The installs pinned when the gate first ran: the ones "pinned before pairing existed" (section 10) means. Taken once; a later call
    /// changes nothing, so a pin made after that never becomes `legacy`.
    pub fn lan_legacy_snapshot(&self, installs: &[String], now: i64) -> Result<(), StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let taken: Option<i64> = tx.query_row("SELECT value FROM wan_meta WHERE key = 'lan_legacy_taken'", [], |r| r.get(0)).optional()?;
        if taken.is_none() {
            for id in installs {
                tx.execute("INSERT OR IGNORE INTO wan_meta (key, value) VALUES (?1, ?2)", params![format!("lan_legacy:{id}"), now])?;
            }
            tx.execute("INSERT INTO wan_meta (key, value) VALUES ('lan_legacy_taken', ?1)", params![now])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Whether `install_id` was one of the installs pinned when the gate first ran.
    pub fn lan_legacy_has(&self, install_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row("SELECT 1 FROM wan_meta WHERE key = ?1", params![format!("lan_legacy:{install_id}")], |_| Ok(())).optional()?.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, WanIdentityStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = WanIdentityStore::open(&dir.path().join("wan.db")).unwrap();
        (dir, store)
    }

    #[test]
    fn every_person_id_this_machine_has_had_is_kept() {
        let (_dir, store) = store();
        assert!(store.lan_person_held().unwrap().is_empty());
        store.lan_person_set("loc:first", "Me").unwrap();
        store.lan_person_set("loc:second", "Me").unwrap();
        store.lan_person_hold("acct:signed-in").unwrap();
        store.lan_person_hold("acct:signed-in").unwrap();
        assert_eq!(store.lan_person_held().unwrap(), ["acct:signed-in", "loc:first", "loc:second"]);
        assert_eq!(store.lan_person_get().unwrap().unwrap().0, "loc:second", "holding an id does not make it the current one");
    }

    fn pairing(id: &str, relation: Relation) -> Pairing {
        Pairing {
            install_id: id.into(),
            public_key: "k".into(),
            host_hint: "niche".into(),
            person_id: "loc:aaaa".into(),
            person_name: "Pat".into(),
            nickname: "pat".into(),
            relation,
            made: Made::Code,
            paired_at: 10,
            last_seen_at: 10,
            seal: String::new(),
        }
    }

    #[test]
    fn a_pairing_is_stored_and_read_back() {
        let (_d, s) = store();
        assert!(s.lan_pairing_get("i1").unwrap().is_none());
        s.lan_pairing_put(&pairing("i1", Relation::Other)).unwrap();
        assert_eq!(s.lan_pairing_get("i1").unwrap().unwrap(), pairing("i1", Relation::Other));
        assert_eq!(s.lan_pairings_list().unwrap().len(), 1);
    }

    #[test]
    fn the_lower_answer_is_the_relation() {
        assert_eq!(Relation::Own.lower(Relation::Own), Relation::Own);
        assert_eq!(Relation::Own.lower(Relation::Other), Relation::Other);
        assert_eq!(Relation::Other.lower(Relation::Own), Relation::Other);
    }

    #[test]
    fn an_unpair_deletes_the_record_and_keeps_a_revoked_entry_until_a_new_pairing() {
        let (_d, s) = store();
        s.lan_pairing_put(&pairing("i1", Relation::Own)).unwrap();
        s.lan_pairing_end("i1", 20, "me").unwrap();
        assert!(s.lan_pairing_get("i1").unwrap().is_none());
        assert_eq!(s.lan_pairing_revoked_get("i1").unwrap(), Some((20, "me".to_string())));
        s.lan_pairing_end("i1", 30, "peer").unwrap();
        assert_eq!(s.lan_pairing_revoked_get("i1").unwrap().unwrap().1, "peer");
        // A new pairing needs a new code and clears the entry.
        s.lan_pairing_put(&pairing("i1", Relation::Own)).unwrap();
        assert!(s.lan_pairing_revoked_get("i1").unwrap().is_none());
        // Ending an install that was never paired still records it (a legacy peer's Unpair).
        s.lan_pairing_end("never", 5, "me").unwrap();
        assert!(s.lan_pairing_revoked_get("never").unwrap().is_some());
    }

    #[test]
    fn an_unpair_the_other_machine_has_not_been_told_of_is_owed_until_it_is_told() {
        let (_d, s) = store();
        s.lan_pairing_put(&pairing("i1", Relation::Own)).unwrap();
        s.lan_pairing_end("i1", 20, "me").unwrap();
        assert_eq!(s.lan_unpair_owed().unwrap(), vec![("i1".to_string(), 20)], "it was away when I unpaired it");
        s.lan_unpair_settled("i1", 20).unwrap();
        assert!(s.lan_unpair_owed().unwrap().is_empty(), "told once, no longer owed");
        assert!(s.lan_pairing_revoked_get("i1").unwrap().is_some(), "the revoked entry stays: this side still refuses it");
    }

    #[test]
    fn an_answer_to_an_earlier_unpair_does_not_settle_a_later_one() {
        let (_d, s) = store();
        s.lan_pairing_put(&pairing("i1", Relation::Own)).unwrap();
        s.lan_pairing_end("i1", 20, "me").unwrap();
        // The notice for that unpair is on its way; meanwhile the machines pair again and are unpaired again.
        s.lan_pairing_put(&pairing("i1", Relation::Own)).unwrap();
        s.lan_pairing_end("i1", 30, "me").unwrap();
        s.lan_unpair_settled("i1", 20).unwrap();
        assert_eq!(s.lan_unpair_owed().unwrap(), vec![("i1".to_string(), 30)], "the newer notice is still owed");
    }

    #[test]
    fn only_my_own_unpair_of_a_paired_machine_is_owed_and_a_new_pairing_clears_it() {
        let (_d, s) = store();
        // The peer ended it: it already knows.
        s.lan_pairing_put(&pairing("i2", Relation::Other)).unwrap();
        s.lan_pairing_end("i2", 20, "peer").unwrap();
        // An install that was never paired (a legacy peer's Unpair) is owed nothing.
        s.lan_pairing_end("never", 20, "me").unwrap();
        assert!(s.lan_unpair_owed().unwrap().is_empty());
        // Unpaired by me and then paired again by a new code: nothing is owed to a machine that is paired.
        s.lan_pairing_put(&pairing("i3", Relation::Own)).unwrap();
        s.lan_pairing_end("i3", 20, "me").unwrap();
        assert_eq!(s.lan_unpair_owed().unwrap().len(), 1);
        s.lan_pairing_put(&pairing("i3", Relation::Own)).unwrap();
        assert!(s.lan_unpair_owed().unwrap().is_empty());
    }

    #[test]
    fn a_stored_person_is_never_overwritten_by_an_announce() {
        let (_d, s) = store();
        s.lan_pairing_put(&pairing("i1", Relation::Other)).unwrap();
        assert_eq!(s.lan_pairing_note_claim("i1", "loc:aaaa", "Pat").unwrap(), Claim::Same);
        assert_eq!(
            s.lan_pairing_note_claim("i1", "acct:evil", "Pat").unwrap(),
            Claim::Changed { stored_id: "loc:aaaa".into(), stored_name: "Pat".into() }
        );
        assert_eq!(s.lan_pairing_get("i1").unwrap().unwrap().person_id, "loc:aaaa", "noting a claim writes nothing");
        // A put that carries another person does not replace the stored one either.
        let mut again = pairing("i1", Relation::Other);
        again.person_id = "acct:evil".into();
        s.lan_pairing_put(&again).unwrap();
        assert_eq!(s.lan_pairing_get("i1").unwrap().unwrap().person_id, "loc:aaaa");
        // Only the person's own confirmation changes it.
        assert!(s.lan_pairing_confirm_person("i1", "acct:new", "Pat B").unwrap());
        assert_eq!(s.lan_pairing_get("i1").unwrap().unwrap().person_id, "acct:new");
    }

    #[test]
    fn shares_are_per_person_and_kind_start_empty_and_are_replaced_whole() {
        let (_d, s) = store();
        assert!(s.lan_shares_get("loc:aaaa", "agent").unwrap().is_empty(), "nothing is shared until the person chooses");
        assert!(!s.lan_share_has("loc:aaaa", "agent", "lazo").unwrap());
        s.lan_shares_set("loc:aaaa", "agent", &["Lazo".to_string(), "korp".to_string()], 5).unwrap();
        assert!(s.lan_share_has("loc:aaaa", "agent", "lazo").unwrap(), "names match in any letter case");
        assert!(!s.lan_share_has("loc:bbbb", "agent", "lazo").unwrap(), "another person has none of it");
        assert!(!s.lan_share_has("loc:aaaa", "board", "lazo").unwrap(), "another kind has none of it");
        s.lan_shares_set("loc:aaaa", "agent", &["korp".to_string()], 6).unwrap();
        assert_eq!(s.lan_shares_get("loc:aaaa", "agent").unwrap(), vec!["korp".to_string()]);
        // Setting one kind leaves the others alone: the People spec adds kinds beside this one.
        s.lan_shares_set("loc:aaaa", "board", &["b1".to_string()], 7).unwrap();
        s.lan_shares_set("loc:aaaa", "agent", &[], 8).unwrap();
        assert_eq!(s.lan_shares_get("loc:aaaa", "board").unwrap(), vec!["b1".to_string()]);
    }

    #[test]
    fn a_row_with_a_relation_this_build_does_not_know_is_no_pairing() {
        let (_d, s) = store();
        s.lan_pairing_put(&pairing("i1", Relation::Own)).unwrap();
        s.conn.lock().unwrap().execute("UPDATE lan_pairings SET relation = 'friend' WHERE install_id = 'i1'", []).unwrap();
        assert!(s.lan_pairing_get("i1").unwrap().is_none());
        assert!(s.lan_pairings_list().unwrap().is_empty());
    }

    #[test]
    fn the_start_of_the_grace_is_stamped_once() {
        let (_d, s) = store();
        assert_eq!(s.lan_gate_started_at(100).unwrap(), 100);
        assert_eq!(s.lan_gate_started_at(900).unwrap(), 100);
    }

    #[test]
    fn the_pins_of_the_first_start_are_the_legacy_ones_and_no_later_pin_joins_them() {
        let (_d, s) = store();
        s.lan_legacy_snapshot(&["old-1".to_string(), "old-2".to_string()], 100).unwrap();
        s.lan_legacy_snapshot(&["new-3".to_string()], 900).unwrap();
        assert!(s.lan_legacy_has("old-1").unwrap() && s.lan_legacy_has("old-2").unwrap());
        assert!(!s.lan_legacy_has("new-3").unwrap(), "pinned after the gate first ran");
        assert!(!s.lan_legacy_has("never").unwrap());
    }
}
