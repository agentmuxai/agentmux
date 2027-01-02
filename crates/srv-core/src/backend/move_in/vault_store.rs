// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The per-plan Vault list for the secrets withheld by the pre-ingest scan (§7.5, §14.1).
//!
//! `secrets.json` in a plan folder holds the found values, kept host-only (never in a report, a stored line, a
//! prompt or a route an agent can read) so the person's Vault form can start from the value when they choose
//! to fill a request. `vault-requests.json` holds the ordinary Vault requests, one per unique value, and their
//! state (`pending`, `deferred`, `dismissed`, `filled`, `undone`). The pending ones are registered into the
//! Vault's own request list ([`super::super::vault::requests`]) so they appear in the Vault pane like any
//! request; filling an entry records the answer, and dismissing or undoing removes the request, never an entry
//! the person saved.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::backend::vault::requests::{self, VaultRequest};

use super::older_copies;
use super::plan;
use super::secrets::FoundSecret;
use super::stores::Tool;

/// The file in a plan folder holding the found values (private; never returned by a status or MCP action).
pub const SECRETS_JSON: &str = "secrets.json";
/// The file in a plan folder holding the Vault requests and their state.
pub const REQUESTS_JSON: &str = "vault-requests.json";
/// The format versions.
pub const SECRETS_VERSION: u32 = 1;
pub const REQUESTS_VERSION: u32 = 1;
/// The name an agent sees on a Move in request, so it is not mistaken for one of its own.
pub const AGENT: &str = "Move in";
/// The id prefix of a Move in request: `move-in:<plan-id>:<secret-id>`.
pub const ID_PREFIX: &str = "move-in:";
/// The statuses a request can have.
pub const PENDING: &str = "pending";
pub const DEFERRED: &str = "deferred";
pub const DISMISSED: &str = "dismissed";
pub const FILLED: &str = "filled";
pub const UNDONE: &str = "undone";

static REQUEST_LOCK: Mutex<()> = Mutex::new(());

/// Serialize the read-modify-write sections of the plan's Vault request and withheld-value files.
fn lock_requests() -> MutexGuard<'static, ()> {
    REQUEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSecret {
    pub id: String,
    /// The value itself. Host-only: never serialized in any status or MCP answer.
    pub value: String,
    pub kind: String,
    pub tool: String,
    pub session_id: String,
    pub path: String,
    pub line: usize,
    pub shape: String,
    pub hint: Option<String>,
    pub found_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretsFile {
    pub version: u32,
    pub plan_id: String,
    pub secrets: Vec<StoredSecret>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultRequestRecord {
    pub id: String,
    pub secret_id: String,
    pub kind: String,
    pub label: String,
    pub why: String,
    pub tool: String,
    pub session_id: String,
    pub path: String,
    pub line: usize,
    /// `pending`, `deferred`, `dismissed`, `filled` or `undone`.
    pub status: String,
    pub requested_ms: i64,
    pub answered_ms: Option<i64>,
    pub entry_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultRequestsFile {
    pub version: u32,
    pub plan_id: String,
    pub requests: Vec<VaultRequestRecord>,
}

/// The secret id for a value: stable across re-runs so a request is not duplicated.
pub fn secret_id_for(value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"move-in/secret/1\n");
    hasher.update(value.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    format!("s{}", &hex[..16])
}

/// The request id for a plan's secret. `valid_plan_id` forbids `:`, so the id splits unambiguously.
pub fn request_id(plan_id: &str, secret_id: &str) -> String {
    format!("{ID_PREFIX}{plan_id}:{secret_id}")
}

/// The `(plan_id, secret_id)` a Move in request id names, or `None` for any other id.
pub fn parse_request_id(id: &str) -> Option<(&str, &str)> {
    let rest = id.strip_prefix(ID_PREFIX)?;
    let (plan_id, secret_id) = rest.rsplit_once(':')?;
    if plan_id.is_empty() || secret_id.is_empty() || !plan::valid_plan_id(plan_id) {
        return None;
    }
    Some((plan_id, secret_id))
}

fn json_path(data_dir: &Path, plan_id: &str, name: &str) -> PathBuf {
    plan::plan_dir(data_dir, plan_id).join(name)
}

pub fn read_secrets(data_dir: &Path, plan_id: &str) -> Result<SecretsFile, String> {
    let path = json_path(data_dir, plan_id, SECRETS_JSON);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SecretsFile { version: SECRETS_VERSION, plan_id: plan_id.to_string(), secrets: Vec::new() })
        }
        Err(e) => return Err(format!("the withheld secrets could not be read: {e}")),
    };
    let file: SecretsFile = serde_json::from_str(&text).map_err(|e| format!("the withheld secrets could not be read: {e}"))?;
    if file.version != SECRETS_VERSION {
        return Err(format!("the withheld secrets were written by another version ({})", file.version));
    }
    Ok(file)
}

pub fn read_requests(data_dir: &Path, plan_id: &str) -> Result<VaultRequestsFile, String> {
    let path = json_path(data_dir, plan_id, REQUESTS_JSON);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(VaultRequestsFile { version: REQUESTS_VERSION, plan_id: plan_id.to_string(), requests: Vec::new() })
        }
        Err(e) => return Err(format!("the Vault requests could not be read: {e}")),
    };
    let file: VaultRequestsFile = serde_json::from_str(&text).map_err(|e| format!("the Vault requests could not be read: {e}"))?;
    if file.version != REQUESTS_VERSION {
        return Err(format!("the Vault requests were written by another version ({})", file.version));
    }
    Ok(file)
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    plan::write_atomic_private(path, bytes)
}

fn write_secrets(data_dir: &Path, plan_id: &str, file: &SecretsFile) -> Result<(), String> {
    let path = json_path(data_dir, plan_id, SECRETS_JSON);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("the plan folder could not be made: {e}"))?;
    }
    let bytes = serde_json::to_vec_pretty(file).map_err(|e| format!("the withheld secrets could not be written: {e}"))?;
    write_private(&path, &bytes).map_err(|e| format!("the withheld secrets could not be written: {e}"))
}

fn write_requests(data_dir: &Path, file: &VaultRequestsFile) -> Result<(), String> {
    let path = json_path(data_dir, &file.plan_id, REQUESTS_JSON);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("the plan folder could not be made: {e}"))?;
    }
    let bytes = serde_json::to_vec_pretty(file).map_err(|e| format!("the Vault requests could not be written: {e}"))?;
    plan::write_atomic(&path, &bytes).map_err(|e| format!("the Vault requests could not be written: {e}"))
}

/// Record one found value as a Vault request, unless the plan already holds it.
pub fn record_found(
    data_dir: &Path,
    plan_id: &str,
    tool: &str,
    session_id: &str,
    path: &str,
    line: usize,
    found: &FoundSecret,
    now_ms: i64,
) -> Result<(), String> {
    if found.value.is_empty() {
        return Ok(());
    }
    let _req = lock_requests();
    let id = secret_id_for(&found.value);
    let request_id = request_id(plan_id, &id);
    let mut requests_file = read_requests(data_dir, plan_id)?;
    // A request the person already filled or dismissed stays settled on a re-run, and its value is not stored again.
    if requests_file
        .requests
        .iter()
        .any(|r| r.id == request_id && r.status != PENDING && r.status != DEFERRED)
    {
        return Ok(());
    }
    let mut secrets = read_secrets(data_dir, plan_id)?;
    if !secrets.secrets.iter().any(|s| s.id == id) {
        secrets.secrets.push(StoredSecret {
            id: id.clone(),
            value: found.value.clone(),
            kind: found.kind.clone(),
            tool: tool.to_string(),
            session_id: session_id.to_string(),
            path: path.to_string(),
            line,
            shape: found.shape.clone(),
            hint: found.hint.clone(),
            found_ms: now_ms,
        });
        write_secrets(data_dir, plan_id, &secrets)?;
    }
    if requests_file.requests.iter().any(|r| r.id == request_id) {
        return Ok(());
    }
    let label = label_for(tool, session_id, line, found);
    let why = format!(
        "Move in found a credential-shaped value in {} session {} (line {}) and withheld it from the imported copy. Add it to your Vault to keep it; it is never shown to agents.",
        tool_label(tool),
        session_id,
        line
    );
    requests_file.requests.push(VaultRequestRecord {
        id: request_id,
        secret_id: id,
        kind: found.kind.clone(),
        label,
        why,
        tool: tool.to_string(),
        session_id: session_id.to_string(),
        path: path.to_string(),
        line,
        status: PENDING.to_string(),
        requested_ms: now_ms,
        answered_ms: None,
        entry_id: None,
    });
    write_requests(data_dir, &requests_file)
}

fn tool_label(tool: &str) -> String {
    Tool::of_id(tool).map(|t| t.label().to_string()).unwrap_or_else(|| tool.to_string())
}

fn label_for(tool: &str, session_id: &str, line: usize, found: &FoundSecret) -> String {
    let hint = found.hint.as_deref().map(str::trim).filter(|h| !h.is_empty());
    let base = match hint {
        Some(h) => format!("{} from {} (session {}, line {})", h, tool_label(tool), session_id, line),
        None => format!("Credential from {} (session {}, line {})", tool_label(tool), session_id, line),
    };
    truncate_chars(&base, 200)
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

/// Re-read the request record for `id` and set its status. `None` when no such request is in the plan.
pub fn mark_status(
    data_dir: &Path,
    plan_id: &str,
    id: &str,
    status: &str,
    entry_id: Option<&str>,
    now_ms: i64,
) -> Result<Option<VaultRequestRecord>, String> {
    let _req = lock_requests();
    let mut file = read_requests(data_dir, plan_id)?;
    let Some(record) = file.requests.iter_mut().find(|r| r.id == id) else {
        return Ok(None);
    };
    // A filled, dismissed or undone request has no value left to fill a form with: it stays as it ended.
    if matches!(status, PENDING | DEFERRED) && matches!(record.status.as_str(), FILLED | DISMISSED | UNDONE) {
        return Err(format!("that request is {} and can't be opened again", record.status));
    }
    record.status = status.to_string();
    record.answered_ms = Some(now_ms);
    if let Some(entry_id) = entry_id {
        record.entry_id = Some(entry_id.to_string());
    }
    let updated = record.clone();
    write_requests(data_dir, &file)?;
    if status == FILLED || status == DISMISSED || status == UNDONE {
        // A filled, dismissed or undone request no longer needs its withheld value on disk.
        remove_stored_secrets(data_dir, plan_id, |id| id == updated.secret_id)?;
        older_copies::forget_settled(data_dir);
    }
    Ok(Some(updated))
}

/// Delete the withheld values `gone` names from the plan's host-only secrets file; deleting the file when it becomes empty.
pub(super) fn remove_stored_secrets(data_dir: &Path, plan_id: &str, gone: impl Fn(&str) -> bool) -> Result<(), String> {
    let mut secrets = read_secrets(data_dir, plan_id)?;
    let before = secrets.secrets.len();
    secrets.secrets.retain(|s| !gone(&s.id));
    if secrets.secrets.len() == before {
        return Ok(());
    }
    if secrets.secrets.is_empty() {
        delete_secrets_file(data_dir, plan_id)
    } else {
        write_secrets(data_dir, plan_id, &secrets)
    }
}

/// Settle each request of the plan that is still open for a value in `settled` (by secret id), with the status it was given
/// there: it is not offered, and an import that finds the value again does not store it. Takes no lock: the caller may
/// hold the request lock.
pub(super) fn settle_requests(data_dir: &Path, plan_id: &str, settled: &HashMap<String, VaultRequestRecord>) -> Result<(), String> {
    let mut file = read_requests(data_dir, plan_id)?;
    let mut changed = false;
    for record in file.requests.iter_mut().filter(|r| matches!(r.status.as_str(), PENDING | DEFERRED)) {
        if let Some(by) = settled.get(&record.secret_id) {
            record.status = by.status.clone();
            record.answered_ms = by.answered_ms;
            changed = true;
        }
    }
    if changed {
        write_requests(data_dir, &file)?;
    }
    Ok(())
}

fn delete_secrets_file(data_dir: &Path, plan_id: &str) -> Result<(), String> {
    let path = json_path(data_dir, plan_id, SECRETS_JSON);
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("the withheld values could not be removed: {e}")),
    }
}

/// Set a request's state from its full request id (a Vault host operation).
pub fn mark_request(
    data_dir: &Path,
    request_id: &str,
    status: &str,
    entry_id: Option<&str>,
    now_ms: i64,
) -> Result<Option<VaultRequestRecord>, String> {
    let Some((plan_id, _)) = parse_request_id(request_id) else { return Ok(None) };
    mark_status(data_dir, plan_id, request_id, status, entry_id, now_ms)
}

/// Remove the plan's host-only withheld values (undo): requests are gone and no form can fill them.
pub fn clear_secrets(data_dir: &Path, plan_id: &str) -> Result<(), String> {
    let _req = lock_requests();
    delete_secrets_file(data_dir, plan_id)?;
    older_copies::forget_settled(data_dir);
    Ok(())
}

/// Mark every pending or deferred request of a plan undone (undo), under the request-file lock.
pub fn mark_all_undone(data_dir: &Path, plan_id: &str, now_ms: i64) -> Result<usize, String> {
    let _req = lock_requests();
    let mut file = read_requests(data_dir, plan_id)?;
    let mut count = 0usize;
    for record in file.requests.iter_mut() {
        if matches!(record.status.as_str(), PENDING | DEFERRED) {
            record.status = UNDONE.to_string();
            record.answered_ms = Some(now_ms);
            count += 1;
        }
    }
    if count > 0 {
        write_requests(data_dir, &file)?;
        delete_secrets_file(data_dir, plan_id)?;
        older_copies::forget_settled(data_dir);
    }
    Ok(count)
}

/// The withheld value behind a request id, for the person's Vault form only. Refused unless the request is
/// still open (pending or deferred): a filled, dismissed or undone request has no value left to read.
pub fn secret_value(data_dir: &Path, request_id: &str) -> Result<String, String> {
    let Some((plan_id, secret_id)) = parse_request_id(request_id) else {
        return Err("that is not a Move in Vault request".to_string());
    };
    let _req = lock_requests();
    let requests = read_requests(data_dir, plan_id)?;
    let open = requests.requests.iter().any(|r| {
        r.id == request_id && (r.status == PENDING || r.status == DEFERRED)
    });
    if !open {
        return Err("the withheld value for this request is no longer stored".to_string());
    }
    let file = read_secrets(data_dir, plan_id)?;
    file.secrets
        .iter()
        .find(|s| s.id == secret_id)
        .map(|s| s.value.clone())
        .ok_or_else(|| "the withheld value for this request is no longer stored".to_string())
}

/// The ordinary Vault request a record stands for.
pub fn as_vault_request(record: &VaultRequestRecord) -> VaultRequest {
    VaultRequest {
        id: record.id.clone(),
        agent: AGENT.to_string(),
        agent_uid: String::new(),
        kind: record.kind.clone(),
        label: record.label.clone(),
        why: record.why.clone(),
        requested_ms: record.requested_ms.max(0) as u64,
        block_id: String::new(),
        pane: String::new(),
        vault: String::new(),
        fields: None,
    }
}

/// Keep the Vault's request list in step with this plan's file: pending requests are registered (ordinary,
/// persistent requests with no asking agent), and every other state is taken out of the list.
pub fn sync_plan(data_dir: &Path, plan_id: &str) -> Result<(), String> {
    let _req = lock_requests();
    let file = read_requests(data_dir, plan_id)?;
    for record in &file.requests {
        if record.status == PENDING {
            requests::requests().register(as_vault_request(record));
        } else {
            requests::requests().remove(&record.id);
        }
    }
    Ok(())
}

/// Sync every plan folder's Vault requests into the Vault pane's list (called when the pane lists them, so a
/// restart brings the pending requests back).
pub fn sync_all(data_dir: &Path) {
    let root = data_dir.join(plan::PLAN_ROOT);
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let Some(plan_id) = entry.file_name().to_str().map(str::to_string) else { continue };
        if !plan::valid_plan_id(&plan_id) {
            continue;
        }
        if !entry.path().join(REQUESTS_JSON).exists() {
            continue;
        }
        let _ = sync_plan(data_dir, &plan_id);
    }
}

/// At start: settles here the requests another version of this install has settled for the same plan since.
pub fn take_settled_elsewhere(data_dir: &Path) {
    let _req = lock_requests();
    older_copies::take_settled(data_dir);
}

/// The request records that can still be acted on, for the panel and the MCP status.
pub fn visible(records: &[VaultRequestRecord]) -> Vec<&VaultRequestRecord> {
    records.iter().filter(|r| r.status != UNDONE).collect()
}

/// The requests grouped by state, for a summary.
pub fn counts(records: &[VaultRequestRecord]) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for record in records {
        *out.entry(record.status.clone()).or_insert(0) += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::secrets::scan;

    fn found(value: &str, kind: &str, hint: Option<&str>) -> FoundSecret {
        FoundSecret { value: value.into(), kind: kind.into(), hint: hint.map(str::to_string), shape: "key-value".into() }
    }

    #[test]
    fn a_found_value_becomes_one_request_and_a_second_run_reuses_it() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let secret = found("sk-abcdefghijklmnopqrstuvwxyz012345", "api-key", Some("STRIPE_API_KEY"));
        record_found(data, "p1", "claude_code", "s1", "/h/s1.jsonl", 2, &secret, 10).unwrap();
        record_found(data, "p1", "claude_code", "s1", "/h/s1.jsonl", 5, &secret, 11).unwrap();
        let file = read_requests(data, "p1").unwrap();
        assert_eq!(file.requests.len(), 1);
        let req = &file.requests[0];
        assert_eq!(req.status, PENDING);
        let sid = secret_id_for(&secret.value);
        assert_eq!(req.id, request_id("p1", &sid));
        assert!(req.label.contains("STRIPE_API_KEY"), "{}", req.label);
        assert_eq!(request_id_of(&req.id), Some(("p1", sid.as_str())));
        assert_eq!(secret_value(data, &req.id).unwrap(), secret.value, "the host-only form lookup gets the value");
        let vault_req = as_vault_request(req);
        assert_eq!((vault_req.agent.as_str(), vault_req.kind.as_str()), (AGENT, "api-key"));
        assert!(!serde_json::to_string(req).unwrap().contains(&secret.value), "the request record never carries the value");
    }

    fn request_id_of(id: &str) -> Option<(&str, &str)> {
        parse_request_id(id)
    }

    #[test]
    fn scanning_a_key_and_recording_it_never_puts_the_value_in_the_request_file() {
        let dir = tempfile::tempdir().unwrap();
        let key = ["sk-ant", "-api03-", "MADEUPMADEUPMADEUPMADEUPMADEUP0123456789"].concat();
        let text = format!("STRIPE_API_KEY={key}");
        let found = scan(&text);
        assert_eq!(found.len(), 1);
        record_found(dir.path(), "p1", "claude_code", "s1", "/h/s1.jsonl", 1, &found[0], 10).unwrap();
        let requests_text = std::fs::read_to_string(json_path(dir.path(), "p1", REQUESTS_JSON)).unwrap();
        assert!(!requests_text.contains(&key), "the request record must not carry the value");
        assert!(std::fs::read_to_string(json_path(dir.path(), "p1", SECRETS_JSON)).unwrap().contains(&key));
    }

    #[test]
    fn a_status_change_is_kept_and_the_value_lookup_refuses_another_plan() {
        let dir = tempfile::tempdir().unwrap();
        let secret = found("hunter2hunter2", "login", Some("password"));
        record_found(dir.path(), "p1", "codex", "s2", "/h/s2.jsonl", 3, &secret, 10).unwrap();
        let id = request_id("p1", &secret_id_for(&secret.value));
        let updated = mark_request(dir.path(), &id, FILLED, Some("entry-1"), 20).unwrap().unwrap();
        assert_eq!((updated.status.as_str(), updated.entry_id.as_deref()), (FILLED, Some("entry-1")));
        assert!(secret_value(dir.path(), &id).is_err(), "a filled request's value is removed");
        record_found(dir.path(), "p1", "codex", "s2", "/h/s2.jsonl", 3, &secret, 30).unwrap();
        assert!(secret_value(dir.path(), &id).is_err(), "a re-run does not store the value again for a settled request");
        assert_eq!(secret_value(dir.path(), &request_id("p2", "sx")), Err("the withheld value for this request is no longer stored".to_string()));
        assert_eq!(parse_request_id("move-in:../x:s1"), None);
        assert_eq!(parse_request_id("other"), None);
        clear_secrets(dir.path(), "p1").unwrap();
        assert!(secret_value(dir.path(), &id).is_err(), "undo clears the host-only values");
        clear_secrets(dir.path(), "p1").unwrap();
    }

    #[test]
    fn a_settled_request_is_not_opened_again() {
        let dir = tempfile::tempdir().unwrap();
        let secret = found("hunter2hunter2", "login", Some("password"));
        record_found(dir.path(), "p-again", "codex", "s1", "/h/s1", 1, &secret, 10).unwrap();
        let id = request_id("p-again", &secret_id_for(&secret.value));
        mark_status(dir.path(), "p-again", &id, DEFERRED, None, 20).unwrap();
        mark_status(dir.path(), "p-again", &id, PENDING, None, 30).unwrap();
        mark_status(dir.path(), "p-again", &id, DISMISSED, None, 40).unwrap();
        for status in [PENDING, DEFERRED] {
            assert!(mark_status(dir.path(), "p-again", &id, status, None, 50).is_err(), "{status}");
        }
        assert_eq!(read_requests(dir.path(), "p-again").unwrap().requests[0].status, DISMISSED);
    }

    #[test]
    fn syncing_registers_pending_only_and_drops_settled_ones() {
        let dir = tempfile::tempdir().unwrap();
        let secret = found(&["ghp_", "abcdefghijklmnopqrstuvwxyz012345"].concat(), "api-key", None);
        record_found(dir.path(), "p-sync", "claude_code", "s1", "/h/s1", 1, &secret, 10).unwrap();
        let id = request_id("p-sync", &secret_id_for(&secret.value));
        sync_plan(dir.path(), "p-sync").unwrap();
        assert!(requests::requests().get(&id).is_some());
        mark_status(dir.path(), "p-sync", &id, DEFERRED, None, 20).unwrap();
        sync_plan(dir.path(), "p-sync").unwrap();
        assert!(requests::requests().get(&id).is_none());
        requests::requests().remove(&id);
    }
}
