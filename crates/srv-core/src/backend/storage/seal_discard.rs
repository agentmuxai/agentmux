// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a person-initiated Vault key reset discards (`SPEC_VAULT_KEY_RESET_2026_12_22.md`): every row sealed with
//! the Vault key, in the places [`super::seal_probe`] checks, **except the Vault's entries and their earlier
//! versions**, which stay. [`find`] lists them with their sealed text, so the caller can write that text to a file
//! before [`discard`] removes anything. Nothing here opens a value or needs a key.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use rusqlite::{params, params_from_iter, Connection, OpenFlags};
use serde::Serialize;
use serde_json::Value;

use super::seal_probe::{column_exists, sealed_places, table_exists, ProbePaths};
use super::signing_key_seal::{OBJECT_TABLES, WAN_TABLES};
use crate::backend::agent_env;

/// The kind of thing a row holds, as the person is told it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Connector,
    SigningKey,
    AgentToken,
    AgentEnvironment,
    PaneEnvironment,
    SignIn,
    /// An invitation the person made.
    Invitation,
    StoredSecret,
}

/// One sealed row, cell or file.
#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub what: What,
    /// The database, definition record or secret-store file that holds it.
    pub file: PathBuf,
    /// The table, when it is a database row or cell.
    pub table: Option<&'static str>,
    /// Which row: column names and values.
    pub row: Vec<(&'static str, String)>,
    /// The sealed text as it was: base64 of the bytes, or an environment cell's own text.
    pub sealed: String,
}

/// How many of each kind `items` holds.
pub fn counts(items: &[Item]) -> BTreeMap<What, usize> {
    let mut counts = BTreeMap::new();
    for item in items {
        *counts.entry(item.what).or_insert(0) += 1;
    }
    counts
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn open_db(file: &Path, flags: OpenFlags) -> Result<Connection, String> {
    let conn = Connection::open_with_flags(file, flags).map_err(|e| format!("could not open the sealed data ({e})"))?;
    let _ = conn.busy_timeout(Duration::from_secs(5));
    Ok(conn)
}

/// The rows of `table` with a sealed value, named by `keys`. A store without the table, or whose table predates
/// the `sealed` column, has none.
fn sealed_rows(
    conn: &Connection,
    file: &Path,
    what: What,
    table: &'static str,
    keys: &[&'static str],
    out: &mut Vec<Item>,
) -> Result<(), String> {
    let fail = |e: rusqlite::Error| format!("could not read the sealed data ({e})");
    if !table_exists(conn, table).map_err(|e| e.to_string())?
        || !column_exists(conn, table, "sealed").map_err(|e| e.to_string())?
    {
        return Ok(());
    }
    let columns: Vec<String> = keys.iter().map(|k| format!("CAST({k} AS TEXT)")).collect();
    let sql = format!("SELECT {}, sealed FROM {table} WHERE length(sealed) > 0", columns.join(", "));
    let mut stmt = conn.prepare(&sql).map_err(fail)?;
    let mut rows = stmt.query([]).map_err(fail)?;
    while let Some(row) = rows.next().map_err(fail)? {
        let mut at = Vec::with_capacity(keys.len());
        for (i, key) in keys.iter().enumerate() {
            at.push((*key, row.get::<_, String>(i).map_err(fail)?));
        }
        let sealed: Vec<u8> = row.get(keys.len()).map_err(fail)?;
        out.push(Item { what, file: file.to_path_buf(), table: Some(table), row: at, sealed: b64(&sealed) });
    }
    Ok(())
}

/// The agents' sealed environments in one database.
fn environment_rows(conn: &Connection, file: &Path, out: &mut Vec<Item>) -> Result<(), String> {
    let fail = |e: rusqlite::Error| format!("could not read the sealed data ({e})");
    if !table_exists(conn, "db_agent_content").map_err(|e| e.to_string())? {
        return Ok(());
    }
    let mut stmt = conn.prepare("SELECT agent_id, content FROM db_agent_content WHERE content_type = ?1").map_err(fail)?;
    let rows = stmt
        .query_map(params![agent_env::CONTENT_TYPE], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(fail)?;
    for row in rows {
        let (agent_id, content) = row.map_err(fail)?;
        if super::env_seal::is_sealed(&content) {
            out.push(Item {
                what: What::AgentEnvironment,
                file: file.to_path_buf(),
                table: Some("db_agent_content"),
                row: vec![("agent_id", agent_id), ("content_type", agent_env::CONTENT_TYPE.to_string())],
                sealed: content,
            });
        }
    }
    Ok(())
}

/// A pane's environment map, whether the block holds it as an object or as JSON text.
fn pane_env(block: &Value) -> Option<serde_json::Map<String, Value>> {
    match block.get("meta")?.get(super::block_env_seal::ENV_KEY)? {
        Value::Object(map) => Some(map.clone()),
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(map)) => Some(map),
            _ => None,
        },
        _ => None,
    }
}

/// The sealed variables of the panes' environments in one database.
fn pane_rows(conn: &Connection, file: &Path, out: &mut Vec<Item>) -> Result<(), String> {
    let fail = |e: rusqlite::Error| format!("could not read the sealed data ({e})");
    if !table_exists(conn, "db_block").map_err(|e| e.to_string())? {
        return Ok(());
    }
    let mut stmt = conn.prepare("SELECT oid, data FROM db_block WHERE instr(CAST(data AS TEXT), ?1) > 0").map_err(fail)?;
    let rows = stmt
        .query_map(params![super::block_env_seal::PREFIX], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))
        .map_err(fail)?;
    for row in rows {
        let (oid, data) = row.map_err(fail)?;
        let Ok(block) = serde_json::from_slice::<Value>(&data) else { continue };
        let Some(env) = pane_env(&block) else { continue };
        for (name, value) in env {
            let Value::String(text) = value else { continue };
            if super::block_env_seal::is_sealed(&text) {
                out.push(Item {
                    what: What::PaneEnvironment,
                    file: file.to_path_buf(),
                    table: Some("db_block"),
                    row: vec![("oid", oid.clone()), ("name", name)],
                    sealed: text,
                });
            }
        }
    }
    Ok(())
}

fn database_items(file: &Path, out: &mut Vec<Item>) -> Result<(), String> {
    let conn = open_db(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    sealed_rows(&conn, file, What::Connector, "db_connector_tokens", &["account_id"], out)?;
    for spec in OBJECT_TABLES.iter().chain(WAN_TABLES.iter()) {
        sealed_rows(&conn, file, What::SigningKey, spec.table, &[spec.id_column], out)?;
    }
    sealed_rows(&conn, file, What::SigningKey, "db_host_lan_keys", &["kind", "subject"], out)?;
    sealed_rows(&conn, file, What::AgentToken, "db_agent_tokens", &["agent_id"], out)?;
    sealed_rows(&conn, file, What::SignIn, "db_sealed_signins", &["provider", "account_id", "role"], out)?;
    sealed_rows(&conn, file, What::Invitation, "db_contact_invitation", &["id"], out)?;
    environment_rows(&conn, file, out)?;
    pane_rows(&conn, file, out)
}

/// Whether one entry of a definition record's `content` is a sealed environment.
fn is_sealed_environment(entry: &Value) -> bool {
    entry.get("content_type").and_then(Value::as_str) == Some(agent_env::CONTENT_TYPE)
        && entry.get("content").and_then(Value::as_str).is_some_and(super::env_seal::is_sealed)
}

fn definition_items(dir: &Path, out: &mut Vec<Item>) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("could not read the shared definitions ({e})");
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(fail(e)),
    };
    for entry in entries {
        let path = entry.map_err(fail)?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") || path.is_dir() {
            continue;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let unreadable = |e: String| format!("could not read the shared definition {name} ({e})");
        let bytes = std::fs::read(&path).map_err(|e| unreadable(e.to_string()))?;
        let record: Value = serde_json::from_slice(&bytes).map_err(|e| unreadable(e.to_string()))?;
        let Some(data) = record.get("data") else { continue };
        let Some(content) = data.get("content").and_then(Value::as_array) else { continue };
        let id = data.get("id").and_then(Value::as_str).unwrap_or(&name);
        for c in content.iter().filter(|c| is_sealed_environment(c)) {
            out.push(Item {
                what: What::AgentEnvironment,
                file: path.clone(),
                table: None,
                row: vec![("definition", id.to_string())],
                sealed: c.get("content").and_then(Value::as_str).unwrap_or_default().to_string(),
            });
        }
    }
    Ok(())
}

/// The file store's entries sealed with the Vault key.
fn stored_secret_items(dir: &Path, out: &mut Vec<Item>) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("secret store read failed: {e}");
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(fail(e)),
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if name.len() != 64 || !name.bytes().all(|b| b.is_ascii_hexdigit()) || !path.is_file() {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(fail)?;
        if bytes.starts_with(crate::identity::secret_sealing::VAULT_MARKER) {
            out.push(Item { what: What::StoredSecret, file: path, table: None, row: Vec::new(), sealed: b64(&bytes) });
        }
    }
    Ok(())
}

/// Everything a reset would discard under `paths`, and in `secrets`, the secret files' folder when the process keeps
/// its secrets in files. A file that exists and cannot be read is an error, never
/// skipped: a reset that left some of it behind would report more than it did.
pub fn find(paths: &ProbePaths, secrets: Option<&Path>) -> Result<Vec<Item>, String> {
    let (databases, definition_dirs) = sealed_places(paths);
    let mut items = Vec::new();
    for dir in &definition_dirs {
        definition_items(dir, &mut items)?;
    }
    for file in &databases {
        database_items(file, &mut items)?;
    }
    if let Some(dir) = secrets {
        stored_secret_items(dir, &mut items)?;
    }
    Ok(items)
}

/// Takes one variable out of a pane's stored environment.
fn drop_pane_variable(conn: &Connection, oid: &str, name: &str) -> Result<(), String> {
    let fail = |e: rusqlite::Error| format!("could not discard a pane environment ({e})");
    let data: Vec<u8> =
        conn.query_row("SELECT data FROM db_block WHERE oid = ?1", [oid], |r| r.get(0)).map_err(fail)?;
    let Ok(mut block) = serde_json::from_slice::<Value>(&data) else { return Ok(()) };
    let Some(mut env) = pane_env(&block) else { return Ok(()) };
    env.remove(name);
    let Some(slot) = block.get_mut("meta").and_then(|m| m.get_mut(super::block_env_seal::ENV_KEY)) else {
        return Ok(());
    };
    *slot = if slot.is_string() { Value::String(Value::Object(env).to_string()) } else { Value::Object(env) };
    let data = serde_json::to_vec(&block).map_err(|e| format!("could not discard a pane environment ({e})"))?;
    conn.execute("UPDATE db_block SET data = ?1 WHERE oid = ?2", params![data, oid]).map_err(fail)?;
    Ok(())
}

fn delete_row(conn: &Connection, table: &str, row: &[(&str, String)]) -> Result<(), String> {
    let condition: Vec<String> =
        row.iter().enumerate().map(|(i, (column, _))| format!("CAST({column} AS TEXT) = ?{}", i + 1)).collect();
    conn.execute(
        &format!("DELETE FROM {table} WHERE {}", condition.join(" AND ")),
        params_from_iter(row.iter().map(|(_, value)| value)),
    )
    .map_err(|e| format!("could not discard sealed data ({e})"))?;
    Ok(())
}

/// One database's rows, in one transaction.
fn discard_from_database(file: &Path, items: &[&Item]) -> Result<(), String> {
    let fail = |e: rusqlite::Error| format!("could not discard sealed data ({e})");
    let conn = open_db(file, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = conn.unchecked_transaction().map_err(fail)?;
    for item in items {
        match (item.what, item.table, item.row.as_slice()) {
            (What::PaneEnvironment, _, [(_, oid), (_, name)]) => drop_pane_variable(&tx, oid, name)?,
            (_, Some(table), row) if !row.is_empty() => delete_row(&tx, table, row)?,
            _ => return Err("a sealed row could not be named".to_string()),
        }
    }
    tx.commit().map_err(fail)
}

/// Takes the sealed environment out of one definition record, keeping everything else, and writes it back whole.
fn discard_from_definition(file: &Path) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("could not discard from a shared definition ({e})");
    let bytes = std::fs::read(file).map_err(fail)?;
    let mut record: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("could not discard from a shared definition ({e})"))?;
    let Some(content) = record.get_mut("data").and_then(|d| d.get_mut("content")).and_then(Value::as_array_mut) else {
        return Ok(());
    };
    content.retain(|c| !is_sealed_environment(c));
    let out = serde_json::to_vec_pretty(&record).map_err(|e| format!("could not discard from a shared definition ({e})"))?;
    let tmp = file.with_extension("reset.tmp");
    std::fs::write(&tmp, out).map_err(fail)?;
    if let Ok(meta) = std::fs::metadata(file) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    std::fs::rename(&tmp, file).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(e)
    })
}

/// Removes `items` (from [`find`]). If one file fails the rest are not touched, and running again finds what is left.
pub fn discard(items: &[Item]) -> Result<(), String> {
    let mut databases: BTreeMap<&Path, Vec<&Item>> = BTreeMap::new();
    let mut definitions: Vec<&Path> = Vec::new();
    let mut secrets: Vec<&Path> = Vec::new();
    for item in items {
        match (item.what, item.table) {
            (What::StoredSecret, _) => secrets.push(&item.file),
            (_, None) => definitions.push(&item.file),
            (_, Some(_)) => databases.entry(&item.file).or_default().push(item),
        }
    }
    for (file, rows) in databases {
        discard_from_database(file, &rows)?;
    }
    definitions.sort();
    definitions.dedup();
    for file in definitions {
        discard_from_definition(file)?;
    }
    for file in secrets {
        match std::fs::remove_file(file) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("could not discard a stored secret ({e})")),
        }
    }
    Ok(())
}

/// Records the Vault values in every store under `paths` as left behind (see [`super::vault::leave_behind`]).
pub fn leave_vault_behind(paths: &ProbePaths) -> Result<(), String> {
    for file in sealed_places(paths).0 {
        let conn = open_db(&file, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        super::vault::leave_behind(&conn).map_err(|e| format!("could not record the Vault entries kept ({e})"))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "seal_discard_tests.rs"]
pub(crate) mod tests;
