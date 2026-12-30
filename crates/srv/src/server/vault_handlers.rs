// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Vault's routes (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.4).
//!
//! - `POST /api/v1/host/vault`: everything the pane does, relayed by the
//!   host. `X-Host-Token` must be the host's IPC token, which agents never
//!   see: the instance auth key every agent holds isn't enough, so no agent
//!   can read a tail, or plant, change or delete an entry.
//! - `GET /api/v1/vault`: for agents, each entry's id, label, kind and
//!   section. No value, tail, field or grant.
//! - `POST /api/v1/vault/request`: an agent asks the person for a new entry
//!   and waits for the answer: the new entry's id, or declined.
//! - `POST /api/v1/vault/generate`: an agent creates an entry whose value the
//!   Vault makes; it gets the id back, never the value.

use std::time::Duration;

use agentmux_common::server_kind::VaultRequests;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::backend::storage::vault::PERSONAL_VAULT;
use crate::backend::vault::{self, requests, EntryChange, NewEntry};

use super::AppState;

/// How long one "a Vault pane is showing" note lasts: the pane renews it
/// every 10 seconds while shown, so a crashed window doesn't hold it.
const ON_SCREEN_MS: i64 = 30_000;

const DEFAULT_WAIT: Duration = Duration::from_secs(300);
const MAX_WAIT: Duration = Duration::from_secs(600);

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

/// The host's export to the file the person chose: the entries named (all when none is), in the format asked for.
/// The answer's `links_only` is what was written, not what was asked for: the dialog says "no value" on this word.
fn export(store: &crate::backend::storage::store::Store, body: &Value) -> Result<Value, String> {
    let out = export_to(store, body)?;
    Ok(json!({ "count": out.count, "file_name": out.file_name, "links_only": out.links_only }))
}

fn export_to(store: &crate::backend::storage::store::Store, body: &Value) -> Result<vault::transfer::ExportResult, String> {
    let path = file_path(body)?;
    let pass = body.get("passphrase").and_then(Value::as_str).unwrap_or("");
    let ids: Option<Vec<String>> = body.get("ids").and_then(|v| serde_json::from_value(v.clone()).ok());
    // The linked entries only, in a `.vault` file with no value in it: no other format carries a link.
    let links_only = body.get("links_only").and_then(Value::as_bool).unwrap_or(false);
    // `.vault` (an age file), or a KeePass database for the person to take to another manager.
    match body.get("format").and_then(Value::as_str).unwrap_or("vault") {
        "vault" if links_only => vault::transfer::export_links(store, ids.as_deref(), pass, &path),
        other if links_only => Err(format!("the linked entries are exported as a Vault file, not as {other:?}")),
        "kdbx" => vault::kdbx_export::export(store, ids.as_deref(), pass, &path),
        "vault" => vault::transfer::export(store, ids.as_deref(), pass, &path),
        // Unencrypted, for another manager. Not without a fresh pass for the export, which the host
        // makes once the person has confirmed it is them.
        plain @ ("csv" | "json") => {
            if !vault::pass::spend("", "", vault::pass::EXPORTED) {
                return Err("the person hasn't confirmed it is them for this".to_string());
            }
            vault::plain_export::export(store, ids.as_deref(), plain, &path)
        }
        other => Err(format!("unknown export format {other:?}")),
    }
}

/// The file the host chose, which must be an absolute path.
fn file_path(body: &Value) -> Result<std::path::PathBuf, String> {
    let p = std::path::PathBuf::from(body.get("path").and_then(Value::as_str).unwrap_or(""));
    if !p.is_absolute() {
        return Err("a file path is needed".into());
    }
    Ok(p)
}

/// A malformed entry or change, said without serde's own message, which can
/// quote the value it couldn't read.
fn shape_error(what: &str) -> String {
    format!("{what} for the Vault isn't in the expected shape")
}

/// Tells every UI the Vault or its requests changed. Carries no entry.
pub(crate) fn publish(state: &AppState) {
    // A moved agent that waited for a route's key takes the route now that the Vault may hold it.
    super::needs_key::settle_all(state);
    publish_change(&state.broker);
    // A sign-in page already open lists what the Vault holds now.
    super::browser_signin_fill::refresh_all(state);
}

/// [`publish`] without the sign-in pages: for a change to an entry no sign-in page lists (an account's key).
pub(crate) fn publish_change(broker: &crate::backend::mps::Broker) {
    // A shared Vault's change is written into the sync log and offered to the person's other machines now.
    super::remote_ops::sync_loop::wake();
    publish_event(broker);
}

/// Tells every UI the Vault changed, without waking the sync loop: for what the loop itself changed.
pub(crate) fn publish_event(broker: &crate::backend::mps::Broker) {
    let event = crate::backend::mps_events::VaultEvent {
        requests: requests::requests().list(),
        uses: crate::backend::vault::uses::uses().list(),
        changed_ms: agentmux_common::time::now_ms_u64(),
    };
    broker.publish_event::<crate::backend::mps_events::Vault>(&event, vec![], 0);
}

/// What AgentMux already keeps in the keychain, managed elsewhere: named,
/// never read (§5.2 "Kept by AgentMux").
fn kept(state: &AppState) -> Vec<Value> {
    let mut out = Vec::new();
    if let Ok(accounts) = state.id_store.identity_list(None) {
        for a in accounts {
            if matches!(a.secret_ref, crate::backend::storage::identities::SecretRef::Keychain { .. }) {
                let name = if a.display_name.is_empty() { a.name } else { a.display_name };
                out.push(json!({ "label": name, "what": format!("{} account key", a.provider), "managed_in": "accounts" }));
            }
        }
    }
    if let Ok(Some(email)) = state.mstore.vault_kept_muxbus_user() {
        let label = if email.is_empty() { "MuxBus sign-in".to_string() } else { format!("MuxBus sign-in ({email})") };
        out.push(json!({ "label": label, "what": "cloud messages sign-in", "managed_in": "muxbus" }));
    }
    // Sign-ins a browser pane saved in the keychain before the Vault held them, that haven't
    // moved in yet (the keychain couldn't be read at the last start).
    if let Ok(signins) = state.identity_store.browser_signins() {
        for (origin, realm, is_proxy, username) in signins {
            let site = if realm.is_empty() { origin } else { format!("{origin} ({realm})") };
            let who = if username.is_empty() { String::new() } else { format!(" for {username}") };
            let what = if is_proxy { format!("proxy sign-in{who} saved by a browser pane") } else { format!("sign-in{who} saved by a browser pane") };
            out.push(json!({ "label": site, "what": what, "managed_in": "browser" }));
        }
    }
    for p in crate::backend::tower::peers::Peers::global().list() {
        out.push(json!({ "label": p.hostname, "what": "paired Tower computer's token", "managed_in": "tower" }));
    }
    // The Vault key: where it lives on this platform, and whether it can be read (its backup and restore
    // live on this row; no agent route reaches them).
    let key_home = if crate::identity::secret_store::backend_name() == "file" { "headless file store" } else { "OS keychain" };
    let mut key_row = json!({
        "label": "Vault key",
        "what": "unlocks the Vault and this machine's sealed keys",
        "managed_in": "vault-key",
        "key_home": key_home,
    });
    // Readability is only reported from the key this process already holds: opening the Kept list must
    // not read the secret store (which could ask for consent/unlock) just to draw the row. When it is
    // not known, the backup dialog lets the person try and answers plainly if there is no readable key.
    if vault::seal::cached().is_some() {
        key_row["key_readable"] = json!(true);
    }
    out.push(key_row);
    out
}

/// `key_backup`: writes a backup of the Vault key to the file the person chose, encrypted to the passphrase.
/// The host picks the path (its native save dialog); an agent never chooses one.
fn op_key_backup(store: &Store, body: &Value) -> OpResult {
    let path = file_path(body)?;
    let passphrase = body.get("passphrase").and_then(Value::as_str).unwrap_or("");
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match vault::key_backup::backup_key(&path, passphrase) {
        Ok(info) => {
            vault::key_backup::record_activity(store, "backed up the Vault key", &info.file_name, "done");
            Ok((json!({ "file_name": info.file_name }), true))
        }
        Err(e) => {
            vault::key_backup::record_activity(store, "backed up the Vault key", &file_name, &vault::key_backup::refused_outcome(&e));
            Err(e)
        }
    }
}

/// `key_restore`: checks the backup key against every sealed row on this machine, then installs it.
/// Refuses a backup that does not match the sealed data and never replaces a key that opens it; no reset
/// is done or mentioned.
fn op_key_restore(state: &AppState, store: &Store, body: &Value) -> OpResult {
    let path = file_path(body)?;
    let passphrase = body.get("passphrase").and_then(Value::as_str).unwrap_or("");
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Only one restore at a time in this process, so two cannot race each other's check and write.
    static RESTORING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = RESTORING.lock().unwrap_or_else(|e| e.into_inner());
    let probe = |key: &vault::seal::Key| -> Result<crate::backend::storage::seal_probe::SealedProbe, String> {
        vault::key_backup::probe_live(&state.identity_store, &state.mstore, key)
    };
    match vault::key_backup::restore_key(&path, passphrase, &probe) {
        Ok(vault::key_backup::RestoreOutcome::AlreadyKey) => {
            vault::key_backup::record_activity(store, "restored the Vault key", &file_name, "already the key");
            Ok((json!({ "status": "already" }), false))
        }
        Ok(vault::key_backup::RestoreOutcome::Restored { replaced, checked }) => {
            vault::key_backup::record_activity(store, "restored the Vault key", &file_name, "done");
            // The restored key is cached and the refusal cleared; verify the sealed signing keys with it
            // and rebuild the agent-token index so running agents attribute again.
            let _ = state.mstore.verify_signing_keys();
            let _ = state.mstore.attach_token_index();
            Ok((json!({ "status": "restored", "replaced": replaced, "checked": checked }), true))
        }
        Err(e) => {
            vault::key_backup::record_activity(store, "restored the Vault key", &file_name, &vault::key_backup::refused_outcome(&e));
            Err(e)
        }
    }
}

/// `key_reset_status`: what a reset of a lost Vault key would discard, or no offer while a key can be had.
/// `key_reset`: the person's yes to discarding what that key sealed and making a new one.
fn op_key_reset(state: &AppState, store: &Store, op: &str, body: &Value) -> OpResult {
    if op == "key_reset_status" {
        return Ok((json!({ "offer": vault::key_reset::offer(store, &state.mstore)? }), false));
    }
    let confirmed = body.get("confirmed").and_then(Value::as_bool) == Some(true);
    const ACTION: &str = "reset the Vault key";
    match vault::key_reset::reset(store, &state.mstore, confirmed) {
        Ok(done) => {
            let kept = done.kept_file.clone().unwrap_or_default();
            vault::key_backup::record_activity(store, ACTION, &kept, "done");
            // Nothing sealed is left that the new key can't open: clear the signing keys' refusal and drop the
            // discarded agent tokens from the index.
            let _ = state.mstore.verify_signing_keys();
            let _ = state.mstore.attach_token_index();
            Ok((json!(done), true))
        }
        Err(e) => {
            vault::key_backup::record_activity(store, ACTION, "", &vault::key_backup::refused_outcome(&e));
            Err(e)
        }
    }
}

/// The person's notices on unusual use: the list, and "This is fine" for one kind about an agent and an entry.
fn op_notice(store: &Store, op: &str, body: &Value) -> OpResult {
    let now = agentmux_common::time::now_ms();
    if op == "notice_list" {
        return Ok((json!({ "notices": vault::notices::list(store, now)? }), false));
    }
    vault::notices::fine(store, &text_arg(body, "agent"), &text_arg(body, "entry_id"), &text_arg(body, "kind"), &text_arg(body, "detail"), now)?;
    Ok((json!({}), true))
}

/// Who may use a Vault, from a host op's body: `agents` is `all`, `none`, or `named` with `agent_ids`.
fn vault_agents(body: &Value) -> Result<vault::vaults::VaultAgents, String> {
    use vault::vaults::VaultAgents;
    match body.get("agents").and_then(Value::as_str).unwrap_or("all") {
        "all" => Ok(VaultAgents::All),
        "none" => Ok(VaultAgents::None),
        "named" => {
            let ids = body.get("agent_ids").and_then(Value::as_array).ok_or("named needs agent_ids, a list of agent ids")?;
            Ok(VaultAgents::Named(ids.iter().filter_map(Value::as_str).map(str::to_string).collect()))
        }
        other => Err(format!("agents is all, none or named, not {other:?}")),
    }
}

/// `import_commit`: writes what the person previewed. `vault` (a name or an id) is where the new entries go;
/// Personal when left out. `profile` is the browser profile a browser export's logins with a site belong to
/// (`personal` when left out): they go to its sign-in Vault, which is where the browser offers them from.
fn import_commit(store: &crate::backend::storage::store::Store, body: &Value) -> Result<(Value, bool), String> {
    let token = body.get("token").and_then(Value::as_str).unwrap_or("");
    let duplicates: vault::transfer::Duplicates = serde_json::from_value(body.get("duplicates").cloned().unwrap_or(json!("skip")))
        .map_err(|_| "duplicates is skip, replace or keep_both".to_string())?;
    let vault = match body.get("vault").and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => vault::vaults::resolve(store, v, None)?.id,
        None => crate::backend::storage::vault::PERSONAL_VAULT.to_string(),
    };
    let profile = body.get("profile").and_then(Value::as_str);
    Ok((json!({ "result": vault::transfer::commit_for(store, token, duplicates, &vault, profile)? }), true))
}

/// A share names an agent this computer has, and a Vault the agent may use: a login in a Vault closed to it would
/// not be offered, so the person is told to open the Vault first (A5).
fn check_share_target(state: &AppState, id: &str, agent: &str) -> Result<(), String> {
    if agent == vault::shares::EVERY_AGENT {
        return Ok(());
    }
    let def = state.mstore.agent_def_get(agent).ok().flatten().ok_or_else(|| format!("no agent {agent} on this computer"))?;
    let store = &state.identity_store;
    if vault::vaults::entry_usable(store, id, Some(&def.slug))? || vault::vaults::entry_usable(store, id, Some(&def.id))? {
        return Ok(());
    }
    Err(format!("the Vault this login is in isn't open to {}: open the Vault to it first (in the Vault pane, the Vault's agents), then share the login", def.name))
}

/// What the pane shows of an entry's shares: each agent it is shared with (or every agent), how often it signed in
/// with the login and when it last did, and the agents the person can still share it with. Never a value: the sign-ins
/// are read from the entry's history, and an agent is named by its permanent uid, which is its definition's id.
fn share_list(state: &AppState, id: &str) -> Result<Value, String> {
    let store = &state.identity_store;
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    let listed = vault::shares::listed(&vault::signins::fields_of(&row));
    let defs = state.mstore.agent_def_list().map_err(|e| e.to_string())?;
    let signed_in = store.vault_activity_for_entry(id, &[vault::signins::SIGNED_IN, vault::prompt_match::SIGNED_IN_AT_PROMPT], row.created_at, 1000).map_err(|e| e.to_string())?;
    let uses: Vec<(String, i64)> = signed_in
        .iter()
        .filter(|r| r.outcome == "done")
        .map(|r| (state.reactive_handler.get_agent(vault::history::agent_of(&r.actor)).and_then(|a| a.uid).unwrap_or_default(), r.at))
        .collect();
    let shares: Vec<Value> = listed
        .iter()
        .map(|who| {
            let every = who == vault::shares::EVERY_AGENT;
            let mine: Vec<i64> = uses.iter().filter(|(uid, _)| every || uid == who).map(|(_, at)| *at).collect();
            let name = if every { "Every agent".to_string() } else { defs.iter().find(|d| &d.id == who).map_or_else(|| "an agent that is gone".to_string(), |d| d.name.clone()) };
            // The person's "Always" for a sign-in the browser answers a prompt with, in this agent's own profile (A11).
            let profile = format!("profile:{}", crate::backend::browser_profiles_store::agent_profile_id(who));
            let slug = defs.iter().find(|d| &d.id == who).map_or("", |d| d.slug.as_str());
            let always = !every && vault::shares::prompt_always(store, &row, (slug, who), &profile);
            json!({ "agent": who, "name": name, "uses": mine.len(), "last_used_ms": mine.iter().copied().max().unwrap_or(0), "always": always })
        })
        .collect();
    let agents: Vec<Value> = defs.iter().filter(|d| !listed.contains(&d.id)).map(|d| json!({ "uid": d.id, "name": d.name })).collect();
    Ok(json!({ "shares": shares, "agents": agents }))
}

/// The picture file as base64 PNG, read only by a name `audit_shot` wrote.
fn audit_shot_json(file: &str) -> Result<Value, String> {
    use base64::Engine as _;
    let png = super::screenshot_redact::audit_shot::read(file)?;
    Ok(json!({ "png_base64": base64::engine::general_purpose::STANDARD.encode(png) }))
}

/// A list of ids in a host op's body.
fn ids_arg(body: &Value, key: &str) -> Vec<String> {
    body.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

/// The person turns a Vault on for their other machines on this network (`share_lan`), or stops this machine taking part in one
/// (`stop_sync`: a Vault that arrived loses its copy here), or takes another machine out of one (`sync_remove_machine`: a new key it is never
/// given, and the entries it could read), or keeps one whose removal did not go through and cannot be signed again
/// (`sync_keep_machine`), or answers which computers leave a Vault they disagree about (`sync_answer`). The person's own act,
/// never an agent's.
fn lan_op(state: &AppState, op: &str, body: &Value) -> Result<(Value, bool), String> {
    let vault_id = text_arg(body, "id");
    let vault_id = vault_id.as_str();
    if op == "share_lan" {
        super::remote_ops::vault_share::turn_on_lan(state, vault_id)?;
        return Ok((json!({}), true));
    }
    // A machine that was removed from a Vault asks to join it again; a person on a machine that is in it allows it.
    if op == "sync_rejoin" {
        super::remote_ops::vault_share::ask_rejoin(state, vault_id)?;
        return Ok((json!({}), true));
    }
    // A machine back after a long time away: its person keeps or deletes an entry only it still has.
    if op == "sync_only_here" {
        let keep = body.get("keep").and_then(Value::as_bool).ok_or("say whether to keep the entry")?;
        super::remote_ops::vault_share::answer_only_here(state, vault_id, &text_arg(body, "entry"), keep)?;
        return Ok((json!({}), true));
    }
    // The computers disagree about which of them are in the Vault: the person says which leave.
    if op == "sync_answer" {
        super::remote_ops::vault_share::answer_question(state, vault_id, &ids_arg(body, "asked"), &ids_arg(body, "out"))?;
        return Ok((json!({}), true));
    }
    if op == "sync_stop_preview" {
        let (entries, stay) = super::remote_ops::vault_share::stop_preview(state, vault_id)?;
        return Ok((json!({ "entries": entries, "stay": stay }), false));
    }
    if op == "sync_keep_machine" {
        let name = super::remote_ops::vault_share::keep_machine(state, vault_id, &text_arg(body, "machine"))?;
        return Ok((json!({ "machine": name }), true));
    }
    if op == "sync_remove_machine" {
        let done = super::remote_ops::vault_share::remove_machine(state, vault_id, &text_arg(body, "machine"))?;
        let held: Vec<Value> = done.held.iter().map(|h| json!({ "id": h.id, "label": h.label })).collect();
        return Ok((json!({ "machine": done.name, "epoch": done.epoch, "held": held }), true));
    }
    let stopped = super::remote_ops::vault_share::stop_syncing(state, vault_id)?;
    Ok((json!({ "entries_deleted": stopped.entries_deleted, "entries_kept": stopped.entries_kept }), true))
}

/// The person allows a machine that asked to join a shared Vault (`sync_join_allow`). The person's own act, never an agent's.
fn join_op(state: &AppState, vault_id: &str, machine: &str) -> Result<(Value, bool), String> {
    super::remote_ops::vault_share::allow_join(state, vault_id, machine)?;
    Ok((json!({}), true))
}

/// The host ops on Vaults and on an entry's earlier values.
fn entry_ops(state: &AppState, op: &str, body: &Value) -> Result<(Value, bool), String> {
    let store: &crate::backend::storage::store::Store = &state.identity_store;
    let s = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match op {
        // The person's Vaults: made, renamed or given other agents, deleted when empty, and
        // an entry moved between them. Only the host: a move can open a value to more agents.
        "vault_create" => Ok((json!({ "vault": vault::vaults::create(store, &s("name"), vault_agents(body)?)? }), true)),
        "vault_update" => {
            // Left out, who may use the Vault stays as stored; `vault_agents` would read that as all.
            let agents = body.get("agents").filter(|a| !a.is_null()).map(|_| vault_agents(body)).transpose()?;
            vault::vaults::update(store, &s("id"), &s("name"), agents)?;
            Ok((json!({}), true))
        }
        "vault_delete" => {
            vault::vaults::remove_by_person(store, &s("id"))?;
            Ok((json!({}), true))
        }
        "move_entry" => {
            vault::vaults::move_entry(store, &s("id"), &s("vault_id"))?;
            Ok((json!({}), true))
        }
        "share_lan" | "stop_sync" | "sync_remove_machine" | "sync_keep_machine" | "sync_answer" | "sync_rejoin" | "sync_only_here" | "sync_stop_preview" => lan_op(state, op, &body),
        "sync_join_allow" => join_op(state, &s("id"), &s("machine")),
        // The person shares a login with an agent's own browser profile, or stops (spec section 5). The agent is
        // named by its permanent uid, `*` for every agent.
        "share_add" => {
            check_share_target(state, &s("id"), &s("agent"))?;
            Ok((json!({ "changed": vault::shares::add(store, &s("id"), &s("agent"))? }), true))
        }
        // Who a login is shared with, and the agents it could still be shared with (the Share dialog and the card's list).
        "share_list" => Ok((share_list(state, &s("id"))?, false)),
        "share_remove" => {
            let changed = vault::shares::remove(store, &s("id"), &s("agent"))?;
            if changed {
                super::browser_signin::share_removed(state, &s("id"), &s("agent"));
                super::vault_prompt_share::share_removed(&s("id"), &s("agent"));
            }
            Ok((json!({ "changed": changed }), true))
        }
        // The Vault a browser profile saves its sign-ins to and offers them from.
        "signin_vault" => {
            vault::vaults::set_signin_vault(store, &s("profile"), &s("vault_id"))?;
            Ok((json!({}), true))
        }
        // The person's pick in Settings of the entry a setting reads its key from: the grant that lets srv
        // read it for that setting (a setting that only names an entry reads nothing).
        "allow_setting" => {
            vault::setting_key::allow(store, &s("entry_id"), &s("setting"), vault::PERSON)?;
            Ok((json!({}), true))
        }
        // The person's check of an entry's machine copy, read with this computer's own AWS and GitHub logins.
        "check_source" => Ok((json!({ "checked": super::vault_source::person_check(state, &s("id"))? }), true)),
        // An entry's earlier values, and putting one back (spec §4.4 of the generate spec).
        "versions" => Ok((json!({ "versions": vault::versions::list(store, &s("id"))? }), false)),
        // An entry's history, and whether the record of it still holds together (the History dialog).
        "history" => {
            let limit = body.get("limit").and_then(Value::as_i64).unwrap_or(500);
            Ok((json!({ "history": vault::history::history_for(store, &s("id"), vault::history::Asker::Person, limit)? }), false))
        }
        "history_check" => Ok((json!({ "chain": vault::history::check(store)? }), false)),
        // The picture a sign-in step left, for the person's History view only: a file name this module wrote, never a path.
        "audit_shot" => Ok((audit_shot_json(&s("file"))?, false)),
        // What agents changed that the person has not looked at, one entry's or all (spec: the strip and the History tab), and
        // what the person does about each: marks it seen, undoes it, accepts or dismisses a proposal.
        "agent_changes" => {
            let entry = Some(s("id")).filter(|id| !id.is_empty());
            let all = body.get("include_seen").and_then(Value::as_bool).unwrap_or(false);
            Ok((json!({ "changes": vault::agent_changes::list(store, entry.as_deref(), all)? }), false))
        }
        "change_seen" => {
            vault::agent_changes::seen(store, body.get("seq").and_then(Value::as_i64).ok_or("seen needs the change's seq")?)?;
            Ok((json!({}), true))
        }
        "changes_seen_all" => {
            vault::agent_changes::seen_all(store, body.get("through").and_then(Value::as_i64).ok_or("seen all needs the newest change shown")?)?;
            Ok((json!({}), true))
        }
        "change_undo" => {
            vault::agent_changes::undo(store, body.get("seq").and_then(Value::as_i64).ok_or("undo needs the change's seq")?)?;
            Ok((json!({}), true))
        }
        // The person puts an entry an agent archived back (the Recently archived list).
        "restore_archived" => {
            vault::tidy::restore(store, &s("id"))?;
            Ok((json!({}), true))
        }
        "proposal_accept" => {
            let shown = body.get("at").and_then(Value::as_i64).ok_or("accept needs the time of the proposal that was shown")?;
            vault::proposals::accept_shown(store, &s("id"), &s("field"), Some(shown))?;
            Ok((json!({}), true))
        }
        "proposal_dismiss" => {
            let shown = body.get("at").and_then(Value::as_i64).ok_or("dismiss needs the time of the proposal that was shown")?;
            Ok((json!({ "dismissed": vault::proposals::dismiss_shown(store, &s("id"), &s("field"), Some(shown))? }), true))
        }
        _ => version_op(store, op, body),
    }
}

/// `restore` puts an earlier value back, `keep_current` settles a conflict by keeping the entry as it is: both name the version by its seq.
fn version_op(store: &crate::backend::storage::store::Store, op: &str, body: &Value) -> Result<(Value, bool), String> {
    let id = body.get("id").and_then(Value::as_str).unwrap_or("");
    let seq = body.get("seq").and_then(Value::as_i64).ok_or("this needs the version's seq")?;
    if op == "keep_current" {
        vault::versions::keep_current(store, id, seq)?;
    } else {
        vault::versions::restore(store, id, seq)?;
    }
    Ok((json!({}), true))
}

/// `POST /api/v1/host/vault`: the pane's operations, from the host only.
pub(crate) async fn handle_host_vault(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if !super::ui_handlers::from_host(&state, &headers).await {
        return error(StatusCode::FORBIDDEN, "only the AgentMux host can reach the Vault");
    }
    let op = body.get("op").and_then(Value::as_str).unwrap_or("").to_string();
    let store = state.identity_store.clone();
    let st = state.clone();
    let result = tokio::task::spawn_blocking(move || host_op(&st, &store, &op, body)).await;
    match result {
        Ok(Ok((data, changed))) => {
            if changed {
                publish(&state);
            }
            Json(json!({ "ok": true, "data": data })).into_response()
        }
        Ok(Err(e)) => error(StatusCode::BAD_REQUEST, e),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

type Store = crate::backend::storage::store::Store;
/// What an operation answers: the data, and whether it changed what the panes show.
type OpResult = Result<(Value, bool), String>;

/// One part's value for Reveal and Copy, after the host's pass. The part `code` is a login's one-time code of this moment, with
/// the seconds left in its step, never the key.
fn op_reveal(store: &Store, body: &Value) -> Result<(Value, bool), String> {
    let (id, part, action) = (text_arg(body, "id"), text_arg(body, "part"), text_arg(body, "action"));
    if part == vault::CODE_PART {
        let (code, left) = vault::reveal_code(store, &id, &action)?;
        return Ok((json!({ "value": code.as_str(), "left_secs": left }), true));
    }
    let value = vault::reveal(store, &id, &part, &action)?;
    Ok((json!({ "value": value.as_str() }), true))
}

/// A string field of an operation's body, empty when it is not there.
fn text_arg(body: &Value, key: &str) -> String {
    body.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

/// The edit form's save. `opened_at` is the entry's `updated_at` as the form opened.
fn op_update(store: &Store, body: Value) -> OpResult {
    let opened_at = body.get("opened_at").and_then(Value::as_i64);
    let change: EntryChange = serde_json::from_value(body).map_err(|_| shape_error("a change"))?;
    vault::update_from_form(store, change, opened_at)?;
    Ok((json!({}), true))
}

/// One operation of the pane's route, by name.
fn host_op(state: &AppState, store: &Store, op: &str, body: Value) -> OpResult {
    match op {
        "list" => op_list(state, store),
        "create" => op_create(store, body),
        "update" => op_update(store, body),
        // One part's value, for Reveal and Copy. The host asks only after
        // the OS has confirmed the person.
        "reveal" => op_reveal(store, &body),
        // A pass: the person has just confirmed it is them, for this entry, part and use. Spent by the
        // `reveal` (or the unencrypted export) that follows, once, within 30 seconds.
        "pass" => op_pass(&body),
        // The host's report on a copy, after it tried the clipboard.
        "record_copy" => {
            vault::record_copy(store, &text_arg(&body, "id"), &text_arg(&body, "part"), body.get("done").and_then(Value::as_bool).unwrap_or(false))?;
            Ok((json!({}), true))
        }
        "delete" => {
            vault::delete(store, body.get("id").and_then(Value::as_str).unwrap_or(""))?;
            Ok((json!({}), true))
        }
        "vault_create" | "vault_update" | "vault_delete" | "move_entry" | "share_lan" | "stop_sync" | "sync_join_allow" | "sync_remove_machine" | "sync_keep_machine" | "sync_answer" | "sync_rejoin" | "sync_only_here" | "sync_stop_preview" | "share_add" | "share_remove" | "share_list" | "signin_vault" | "allow_setting" | "check_source" | "versions" | "restore" | "keep_current" | "history" | "history_check" | "audit_shot" | "agent_changes" | "change_seen" | "changes_seen_all" | "change_undo" | "proposal_accept" | "proposal_dismiss" | "restore_archived" => entry_ops(state, op, &body),
        "decline_request" => op_decline_request(store, &body),
        "requests" => {
            crate::backend::move_in::vault_store::sync_all(&crate::backend::base::get_mux_data_dir());
            let accounts = super::browser_change::asked_accounts();
            Ok((json!({ "requests": requests::requests().list(), "uses": vault::uses::uses().list(), "accounts": accounts }), false))
        }
        // The withheld value behind a Move in request, for the person's Vault form only (host route).
        "move_in_secret" => {
            let value = crate::backend::move_in::vault_store::secret_value(
                &crate::backend::base::get_mux_data_dir(),
                &text_arg(&body, "request_id"),
            )?;
            Ok((json!({ "value": value }), false))
        }
        "answer_use" => op_answer_use(&body),
        "hold_use" => hold_use(&body),
        "grants" => op_grants(store),
        "revoke_grant" => op_revoke_grant(store, &body),
        "review" => op_review(store),
        // The agents that have used the Vault lately, and the person's switch for each (the window's, never an agent's).
        "agent_use_list" => Ok((json!({ "agents": vault::agent_off::list(store, agentmux_common::time::now_ms()) }), false)),
        "agent_use_off" => {
            vault::agent_off::turn_off(store, &text_arg(&body, "agent"), &text_arg(&body, "entry_id"), agentmux_common::time::now_ms())?;
            super::vault_agent_grant::end_for_off_agent(state, &text_arg(&body, "agent"), &text_arg(&body, "entry_id"))?;
            Ok((json!({}), true))
        }
        "agent_use_on" => {
            vault::agent_off::turn_on(store, &text_arg(&body, "agent"), &text_arg(&body, "entry_id"))?;
            Ok((json!({}), true))
        }
        // Uses that stand out, and the person's "This is fine" for one (the window's, never an agent's).
        "notice_list" | "notice_fine" => op_notice(store, op, &body),
        "on_screen" => op_on_screen(store, &body),
        "activity" => {
            let limit = body.get("limit").and_then(Value::as_i64).unwrap_or(200);
            Ok((json!({ "activity": vault::activity(store, limit)? }), false))
        }
        "kept" => Ok((json!({ "kept": kept(state) }), false)),
        // Whether the keyring that holds the Vault key is locked: a property read, which asks nothing of anyone.
        "keyring_state" => Ok((json!(vault::keyring_state()), false)),
        // Export and import: the host picks the file in its native dialog and
        // passes the path, so no agent chooses one (spec section 8.1).
        "suggest_passphrase" => Ok((json!({ "passphrase": vault::transfer::suggest_passphrase()? }), false)),
        "key_backup" => op_key_backup(store, &body),
        "key_restore" => op_key_restore(state, store, &body),
        "key_reset_status" | "key_reset" => op_key_reset(state, store, op, &body),
        "export" => Ok((export(store, &body)?, true)),
        "import_inspect" => op_import_inspect(store, &body),
        "import_commit" => import_commit(store, &body),
        "import_cancel" => {
            vault::transfer::cancel(body.get("token").and_then(Value::as_str).unwrap_or(""));
            Ok((json!({}), false))
        }
        // The person adds one-time code keys from QR codes, links or a pasted key (Add one-time code): what the pane
        // read comes in, the accounts it holds go back without any key, and the person's picks attach the keys.
        "code_inspect" => {
            let texts: Vec<String> = body.get("texts").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
            // The password of a protected backup is used for this call only.
            let password = body.get("password").and_then(Value::as_str).filter(|p| !p.is_empty()).map(|p| zeroize::Zeroizing::new(p.to_string()));
            Ok((json!(vault::code_import::inspect_with(store, &texts, password.as_ref().map(|p| p.as_str()))?), false))
        }
        "code_commit" => {
            let picks: Vec<vault::code_import::Pick> = body.get("picks").and_then(|v| serde_json::from_value(v.clone()).ok()).ok_or_else(|| shape_error("code picks"))?;
            Ok((json!(vault::code_import::commit(store, &text_arg(&body, "token"), &picks)?), true))
        }
        "code_cancel" => {
            vault::code_import::cancel(&text_arg(&body, "token"));
            Ok((json!({}), false))
        }
        other => Err(format!("unknown Vault operation {other:?}")),
    }
}

fn op_pass(body: &Value) -> OpResult {
    let action = text_arg(body, "action");
    if !matches!(action.as_str(), "revealed" | "copied" | vault::pass::EXPORTED) {
        return Err(shape_error("a pass"));
    }
    vault::pass::issue(&text_arg(body, "id"), &text_arg(body, "part"), &action);
    Ok((json!({}), false))
}

fn op_list(state: &AppState, store: &Store) -> OpResult {
    crate::backend::move_in::vault_store::sync_all(&crate::backend::base::get_mux_data_dir());
    let (entries, problem) = vault::list_for_pane(store)?;
    Ok((
        json!({
            "entries": entries,
            "vaults": vault::vaults::list_for(store, super::remote_ops::vault_share::own_machine(state).as_deref())?,
            "signin_vaults": vault::vaults::signin_vaults(store)?,
            "problem": problem,
            "requests": requests::requests().list(),
            "uses": vault::uses::uses().list(),
            "accounts": super::browser_change::asked_accounts(),
            "archived": vault::tidy::list(store)?,
            "backend": crate::identity::secret_store::backend_name(),
        }),
        false,
    ))
}

/// What is worth the person's review: entries past their date, refused logins, logins with no site, duplicates, unused and never
/// used entries, agent changes and proposals waiting. Read from the rows with no key: ids and labels only, never a value.
fn op_review(store: &Store) -> OpResult {
    let review = vault::review::review(store, vault::expiry::today(), agentmux_common::time::now_ms())?;
    Ok((json!(review), false))
}

/// A new entry, which may fill an agent's request.
fn op_create(store: &Store, body: Value) -> OpResult {
    let request_id = body.get("request_id").and_then(Value::as_str).unwrap_or("").to_string();
    let vault_id = body.get("vault").and_then(Value::as_str).filter(|v| !v.is_empty()).unwrap_or(PERSONAL_VAULT).to_string();
    let entry: NewEntry = serde_json::from_value(body).map_err(|_| shape_error("an entry"))?;
    let id = vault::create_in(store, entry, &vault_id)?;
    if !request_id.is_empty() {
        if let Some(req) = requests::requests().get(&request_id) {
            vault::record(store, &id, &req.label, vault::PERSON, requests::FILLED, &req.agent, "done");
        }
        requests::requests().answer(&request_id, requests::Answer::Created(id.clone()));
        if crate::backend::move_in::vault_store::parse_request_id(&request_id).is_some() {
            let data_dir = crate::backend::base::get_mux_data_dir();
            if let Err(e) = crate::backend::move_in::vault_store::mark_request(
                &data_dir,
                &request_id,
                crate::backend::move_in::vault_store::FILLED,
                Some(&id),
                agentmux_common::time::now_ms(),
            ) {
                tracing::warn!(request_id, error = %e, "move-in: a filled Vault request could not be marked");
            }
        }
    }
    Ok((json!({ "id": id }), true))
}

fn op_decline_request(store: &Store, body: &Value) -> OpResult {
    let id = body.get("request_id").and_then(Value::as_str).unwrap_or("");
    if let Some(req) = requests::requests().get(id) {
        vault::record(store, "", &req.label, vault::PERSON, "declined a request", &req.agent, "declined");
    }
    requests::requests().answer(id, requests::Answer::Declined);
    if crate::backend::move_in::vault_store::parse_request_id(id).is_some() {
        let data_dir = crate::backend::base::get_mux_data_dir();
        if let Err(e) = crate::backend::move_in::vault_store::mark_request(
            &data_dir,
            id,
            crate::backend::move_in::vault_store::DISMISSED,
            None,
            agentmux_common::time::now_ms(),
        ) {
            tracing::warn!(request_id = id, error = %e, "move-in: a dismissed Vault request could not be marked");
        }
    }
    Ok((json!({}), true))
}

/// The person's answer to an agent's use of an entry (spec section 6.4).
fn op_answer_use(body: &Value) -> OpResult {
    let (id, word) = (text_arg(body, "id"), text_arg(body, "decision"));
    let decision = vault::uses::Decision::parse(&word).ok_or_else(|| "decision is once, always or deny".to_string())?;
    let request = vault::uses::uses().get(&id).ok_or_else(|| "that request is no longer waiting".to_string())?;
    if decision == vault::uses::Decision::Always && !request.offer_always && request.choices.as_ref().is_none_or(|c| c.is_empty()) {
        return Err("Always isn't offered here: the field doesn't look like what the entry is".into());
    }
    // A value the person typed because no entry exists: required to allow, and
    // never kept unless they ticked the box.
    let value = body.get("value").and_then(Value::as_str).map(|v| zeroize::Zeroizing::new(v.to_string())).filter(|v| !v.is_empty());
    if request.needs_value && decision != vault::uses::Decision::Deny {
        match &value {
            None => return Err("type the value to fill, or deny".into()),
            Some(v) if v.len() > 1024 * 1024 => return Err("that value is too long".into()),
            _ => {}
        }
    }
    let save = request.needs_value && body.get("save").and_then(Value::as_bool).unwrap_or(false);
    let answer = vault::uses::UseAnswer { decision, value: if request.needs_value { value } else { None }, save, by: vault::uses::By::Person, choice: chosen_card(&request, body.get("choice").and_then(Value::as_str), decision)?, share: super::vault_import::ticked_share(&request, body.get("share"), decision) };
    if !vault::uses::uses().answer(&id, answer) {
        return Err("that request is no longer waiting".into());
    }
    Ok((json!({}), true))
}

/// Who may use which entry without asking, with no value and no key: Warden's
/// view of the standing permissions, which must not make the OS ask for the key.
fn op_grants(store: &Store) -> OpResult {
    let mut grants = store.vault_grants().map_err(|e| e.to_string())?;
    let rows = store.vault_list().map_err(|e| e.to_string())?;
    let granted: Vec<Value> = rows
        .into_iter()
        .filter_map(|r| {
            let g = grants.remove(&r.id)?;
            let g: Vec<String> = g.into_iter().map(vault::setting_key::shown_grant).collect();
            Some(json!({ "id": r.id, "label": r.label, "kind": r.kind, "grants": g }))
        })
        .collect();
    Ok((json!({ "granted": granted }), false))
}

fn op_revoke_grant(store: &Store, body: &Value) -> OpResult {
    let (entry, origin) = (text_arg(body, "entry_id"), vault::setting_key::stored_grant(&text_arg(body, "origin")));
    if !store.vault_grant_revoke(&entry, &origin).map_err(|e| e.to_string())? {
        return Err("there is no such grant".into());
    }
    match vault::agent_grants::parse(&origin) {
        Some(g) if g.what == vault::agent_grants::COMMAND => vault::record(store, &entry, "", vault::PERSON, "took back an agent's standing grant", &format!("commands with {}", g.scope), "done"),
        Some(g) => vault::record(store, &entry, "", vault::PERSON, "took back an agent's standing grant", &format!("filling on {}", g.scope), "done"),
        None => vault::record(store, &entry, "", vault::PERSON, "revoked a site", &origin, "done"),
    }
    Ok((json!({}), true))
}

/// A pane says it is showing (or no longer is). Only the host can
/// say so: an agent clearing it could then capture the window. Each
/// pane has its own note, so one pane hiding can't clear another's.
fn op_on_screen(store: &Store, body: &Value) -> OpResult {
    let pane = body.get("pane").and_then(Value::as_str).unwrap_or("").trim();
    if pane.is_empty() || pane.len() > 128 {
        return Err("on_screen needs the pane's id".into());
    }
    let on = body.get("on").and_then(Value::as_bool).unwrap_or(false);
    let now = agentmux_common::time::now_ms();
    let until = if on { now + ON_SCREEN_MS } else { 0 };
    store.vault_on_screen_set(&on_screen_key(pane), until, now).map_err(|e| e.to_string())?;
    Ok((json!({}), false))
}

fn op_import_inspect(store: &Store, body: &Value) -> OpResult {
    let path = file_path(body)?;
    let pass = body.get("passphrase").and_then(Value::as_str);
    // For a CSV no reader knows: the person's choice of columns.
    let mapping: Option<vault::import::Mapping> = match body.get("mapping").filter(|m| !m.is_null()) {
        Some(m) => Some(serde_json::from_value(m.clone()).map_err(|e| format!("invalid column mapping: {e}"))?),
        None => None,
    };
    // The key file of a KeePass database: its bytes, read by the host, from the person's own pick. One that is
    // present but empty is still a key file (a refused one), never "no key file".
    let keyfile: Option<zeroize::Zeroizing<Vec<u8>>> = match body.get("keyfile").and_then(Value::as_str) {
        Some(k) if k.len() > vault::import::MAX_KEY_FILE * 2 => return Err("that key file is too large to be a KeePass key file".into()),
        Some(k) => {
            use base64::Engine as _;
            Some(zeroize::Zeroizing::new(base64::engine::general_purpose::STANDARD.decode(k).map_err(|_| "the key file wasn't passed on intact".to_string())?))
        }
        None => None,
    };
    match vault::transfer::inspect_keyed(store, &path, pass, mapping.as_ref(), keyfile.as_deref().map(|k| k.as_slice())) {
        Ok(preview) => Ok((json!({ "preview": preview }), false)),
        Err(vault::transfer::InspectError::NeedsPassphrase) => Ok((json!({ "needs_passphrase": true }), false)),
        Err(vault::transfer::InspectError::NeedsMapping(m)) => Ok((json!({ "needs_mapping": m }), false)),
        Err(vault::transfer::InspectError::Other(why)) => Err(why),
    }
}

/// A pane's key among the AgentMux instances that share the identity store:
/// this srv and the pane.
fn on_screen_key(pane: &str) -> String {
    format!("srv-{}:{pane}", std::process::id())
}

/// `GET /api/v1/vault/on_screen`: whether any AgentMux on this computer shows
/// a Vault pane now. `UI window` refuses to capture AgentMux windows while one
/// does (SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.3).
pub(crate) async fn handle_vault_on_screen(State(state): State<AppState>) -> Response {
    let store = state.identity_store.clone();
    let now = agentmux_common::time::now_ms();
    match tokio::task::spawn_blocking(move || store.vault_on_screen(now)).await {
        Ok(Ok(on)) => Json(json!({ "on_screen": on })).into_response(),
        Ok(Err(e)) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// `GET /api/v1/vault`: the entries an agent can name. Reads no value, so it
/// never touches the keychain.
pub(crate) async fn handle_vault_list(State(state): State<AppState>) -> Response {
    let store = state.identity_store.clone();
    match tokio::task::spawn_blocking(move || vault::list_for_agent(&store, None)).await {
        Ok(Ok(entries)) => Json(json!({ "entries": entries })).into_response(),
        Ok(Err(e)) => error(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListBody {
    /// The asking agent's signed identity: the Vaults it may use depend on who it is.
    #[serde(default)]
    auth: Option<agentmux_common::api_types::UiAutomationAuth>,
}

/// `POST /api/v1/vault/list`: the entries of the Vaults the proven agent may use. An agent that
/// doesn't prove who it is sees only the Vaults open to every agent, as `GET /api/v1/vault` does.
pub(crate) async fn handle_vault_list_for(State(state): State<AppState>, caller: Option<axum::Extension<super::caller::Caller>>, Json(body): Json<ListBody>) -> Response {
    let (agent, pane) = asking_agent(&state, caller.as_deref(), body.auth.as_ref());
    let proven = pane.is_some();
    let uid = proven.then(|| state.reactive_handler.get_agent(&agent).and_then(|a| a.uid)).flatten();
    let store = state.identity_store.clone();
    match tokio::task::spawn_blocking(move || vault::list_for_agent_as(&store, proven.then_some(agent.as_str()), uid.as_deref())).await {
        Ok(Ok(entries)) => Json(json!({ "entries": entries })).into_response(),
        Ok(Err(e)) => error(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct GenerateBody {
    #[serde(flatten)]
    request: vault::GenerateRequest,
    /// The asking agent's signed identity: the record names it, so it must be proven.
    #[serde(default)]
    auth: Option<agentmux_common::api_types::UiAutomationAuth>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct HistoryBody {
    id: String,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    auth: Option<agentmux_common::api_types::UiAutomationAuth>,
}

/// `POST /api/v1/vault/history`: an entry's history (who did what, when, under which version, and why), for an
/// entry in a Vault the proven agent may use. It holds no value
/// (docs/specs/SPEC_VAULT_PARITY_ENTRY_HISTORY_REASONS_AND_IMPORT_2026_11_06.md §5.3).
pub(crate) async fn handle_vault_history(State(state): State<AppState>, caller: Option<axum::Extension<super::caller::Caller>>, Json(body): Json<HistoryBody>) -> Response {
    let (agent, pane) = asking_agent(&state, caller.as_deref(), body.auth.as_ref());
    let proven = pane.is_some();
    let store = state.identity_store.clone();
    let limit = body.limit.unwrap_or(100);
    let asked = tokio::task::spawn_blocking(move || {
        let agent = proven.then_some(agent.as_str());
        vault::history::history_for(&store, &body.id, vault::history::Asker::Agent(agent), limit)
    })
    .await;
    match asked {
        Ok(Ok(rows)) => Json(json!({ "history": rows })).into_response(),
        Ok(Err(e)) => error(StatusCode::NOT_FOUND, e),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// `POST /api/v1/vault/generate`: a new entry whose value the Vault makes
/// (SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §4.1). The
/// person isn't asked: the value is no secret of theirs, nobody has seen it, and
/// using it later asks as every use does. The answer names the entry, never the
/// value.
pub(crate) async fn handle_vault_generate(State(state): State<AppState>, caller: Option<axum::Extension<super::caller::Caller>>, Json(body): Json<GenerateBody>) -> Response {
    let Some(auth) = body.auth.as_ref() else {
        return error(StatusCode::FORBIDDEN, "generate needs to know which agent asks (its token or its signed identity): the Vault records who made each entry");
    };
    let agent: String = match super::ui_handlers::verified_block_id(&state, caller.as_deref(), auth) {
        Ok(_) => auth.agent_id.chars().take(64).collect(),
        Err(e) => return error(StatusCode::FORBIDDEN, format!("generate needs to know which agent asks (its token or its signed identity): {e}")),
    };
    let store = state.identity_store.clone();
    let request = body.request;
    // A login with a site is made for the agent's own browser profile, named by its permanent uid.
    let own_profile = state.reactive_handler.get_agent(&agent).and_then(|a| a.uid).map(|uid| format!("profile:{}", crate::backend::browser_profiles_store::agent_profile_id(&uid)));
    match tokio::task::spawn_blocking(move || vault::generate_entry_in(&store, request, &agent, own_profile.as_deref())).await {
        Ok(Ok(made)) => {
            publish(&state);
            Json(json!({ "status": "created", "id": made.id, "label": made.label, "kind": made.kind, "made": made.made })).into_response()
        }
        Ok(Err(e)) => error(StatusCode::BAD_REQUEST, e),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct RequestBody {
    kind: String,
    label: String,
    #[serde(default)]
    why: String,
    /// Why the agent needs it (`why` is the same thing, as it was called): required.
    #[serde(default)]
    reason: Option<String>,
    /// The asking agent's signed identity: a name in the body proves nothing.
    #[serde(default)]
    auth: Option<agentmux_common::api_types::UiAutomationAuth>,
    #[serde(default)]
    wait_secs: Option<u64>,
    /// The Vault the entry should go in, by name or id; the form starts on it.
    #[serde(default)]
    vault: Option<String>,
    /// Plain details to start the form with (a login's site and user name), for the person to keep or change.
    #[serde(default)]
    fields: std::collections::BTreeMap<String, String>,
}

/// The card the person picked for a whole-card fill: one of the request's own choices (the preselected
/// one when they picked none), never an id the agent or the page made up. "Always" is never for an expired
/// card. `None` for any other use, and for a no.
fn chosen_card(request: &vault::uses::UseRequest, picked: Option<&str>, decision: vault::uses::Decision) -> Result<Option<String>, String> {
    let Some(choices) = request.choices.as_ref().filter(|c| !c.is_empty()) else { return Ok(None) };
    if decision == vault::uses::Decision::Deny {
        return Ok(None);
    }
    let id = picked.filter(|p| !p.is_empty()).unwrap_or(&request.entry_id);
    if id.is_empty() {
        return Err("choose a card, or deny".into());
    }
    let card = choices.iter().find(|c| c.id == id).ok_or_else(|| "that card isn't one of the choices".to_string())?;
    if decision == vault::uses::Decision::Always && (card.expired || !request.offer_always) {
        return Err("Always isn't offered for that card".into());
    }
    Ok(Some(card.id.clone()))
}

/// The person is reading or acting in a use's prompt: its countdown holds
/// (SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01.md §5, "Hold").
/// Only the host's route reaches it, like the answer itself.
fn hold_use(body: &Value) -> Result<(Value, bool), String> {
    let id = body.get("id").and_then(Value::as_str).unwrap_or("");
    if !vault::uses::uses().hold(id) {
        return Err("that request is no longer waiting".into());
    }
    Ok((json!({}), true))
}

/// Who the request says is asking, and its pane: the agent whose token or signature
/// verified (a container agent has a token and no signing key), else a plain "not a verified agent".
pub(super) fn asking_agent(
    state: &AppState,
    caller: Option<&super::caller::Caller>,
    auth: Option<&agentmux_common::api_types::UiAutomationAuth>,
) -> (String, Option<String>) {
    const UNVERIFIED: &str = "Something on this computer (not a verified agent)";
    match auth.map(|a| (a, super::ui_handlers::verified_block_id(state, caller, a))) {
        Some((a, Ok(pane))) => (a.agent_id.chars().take(64).collect(), Some(pane)),
        Some((a, Err(e))) => {
            tracing::warn!(claimed = %a.agent_id, error = %e, "a Vault request's identity didn't verify");
            (UNVERIFIED.to_string(), None)
        }
        None => (UNVERIFIED.to_string(), None),
    }
}

const NOBODY_CAN_GIVE_IT: &str =
    "this kind of entry can't be given in a web workspace yet: ask the person to use the AgentMux desktop app";

/// Whether a request could ever be answered here (`vault.requests`). Where only the page's one key can be given, an
/// agent asking for anything else is told so at once instead of waiting for nobody.
pub(super) fn someone_can_give(requests: VaultRequests, kind: &str, label: &str) -> bool {
    requests == VaultRequests::Any || super::vault_person_key::is_the_key(kind, label)
}

/// `POST /api/v1/vault/request`: ask the person for a new entry; answer when
/// they save or dismiss it, or when the wait runs out. A verified agent's request
/// then stays in the Vault, also through a restart, and the agent is told how it
/// ended (`vault::request_notes`); any other stays for an hour.
///
/// Asking again for the same kind and label is safe: a verified agent whose
/// session ended mid-wait joins the request already open, or gets the answer
/// the person gave, and no second form opens. Every answer carries `request_id`.
pub(crate) async fn handle_vault_request(State(state): State<AppState>, caller: Option<axum::Extension<super::caller::Caller>>, Json(body): Json<RequestBody>) -> Response {
    if vault::kinds::agent_kind(&body.kind).is_none() {
        let kinds: Vec<&str> = vault::kinds::KINDS.iter().filter(|k| k.name != "passkey").map(|k| k.name).collect();
        return error(StatusCode::BAD_REQUEST, format!("unknown kind {:?}; one of {}", body.kind, kinds.join(", ")));
    }
    let label = body.label.trim().chars().take(200).collect::<String>();
    if label.is_empty() {
        return error(StatusCode::BAD_REQUEST, "a request needs a label: what the entry is, e.g. \"Stripe test key\"");
    }
    // The agent says why, before anything is opened for the person.
    let reason = match vault::history::require_reason(body.reason.as_deref().filter(|r| !r.trim().is_empty()).or(Some(body.why.as_str()))) {
        Ok(r) => r,
        Err(e) => return error(StatusCode::BAD_REQUEST, e),
    };
    let fields = match requests::clean_fields(&body.kind, &body.fields) {
        Ok(f) => f,
        Err(e) => return error(StatusCode::BAD_REQUEST, e),
    };
    let (agent, pane) = asking_agent(&state, caller.as_deref(), body.auth.as_ref());
    let vault_id = match body.vault.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        None => String::new(),
        Some(which) => {
            let store = state.identity_store.clone();
            let who = pane.is_some().then(|| agent.clone());
            let which = which.to_string();
            match tokio::task::spawn_blocking(move || vault::vaults::resolve(&store, &which, Some(who.as_deref())).map(|v| v.id)).await {
                Ok(Ok(id)) => id,
                Ok(Err(e)) => return error(StatusCode::BAD_REQUEST, e),
                Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            }
        }
    };
    let uid = pane.as_deref().and_then(|p| state.reactive_handler.get_agent_by_block(p)).and_then(|a| a.uid);
    // Nothing is asked of the person when the Vault already holds what the agent asks for: it is told which entries fit.
    let found = {
        let store = state.identity_store.clone();
        let proven = pane.is_some();
        let uid = uid.clone();
        let (who, kind, label, asked, in_vault) = (agent.clone(), body.kind.clone(), label.clone(), fields.clone(), vault_id.clone());
        match tokio::task::spawn_blocking(move || vault::request_match::find(&store, proven.then_some(who.as_str()), uid.as_deref(), &in_vault, &kind, &label, &asked)).await {
            Ok(Ok(found)) => found,
            Ok(Err(e)) => return error(StatusCode::INTERNAL_SERVER_ERROR, e),
            Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    };
    if !found.is_empty() {
        return Json(json!({ "status": "found", "matches": found, "message": requests::FOUND_MESSAGE })).into_response();
    }
    if !someone_can_give(agentmux_common::server_kind::caps().vault_requests, &body.kind, &label) {
        return error(StatusCode::CONFLICT, NOBODY_CAN_GIVE_IT);
    }
    let req = requests::VaultRequest {
        vault: vault_id,
        id: uuid::Uuid::new_v4().to_string(),
        agent: agent.clone(),
        agent_uid: uid.clone().unwrap_or_default(),
        kind: body.kind.clone(),
        label: label.clone(),
        why: reason.clone(),
        requested_ms: agentmux_common::time::now_ms_u64(),
        block_id: super::vault_ask::shown_pane(&state, pane.as_deref().unwrap_or("")),
        pane: pane.clone().unwrap_or_default(),
        fields,
    };
    let asked = match file_request(req, uid, pane.is_some()).await {
        Ok(asked) => asked,
        Err((status, why)) => return error(status, why),
    };
    let (request_id, stays, mut call) = match asked {
        // The person already answered this agent's ask for this entry.
        requests::Asked::Answered { request_id, answer, call } => return answered(&request_id, Some(answer), call),
        requests::Asked::OnItsWay { request_id } => return pending(&request_id, ON_ITS_WAY),
        requests::Asked::Waiting { request_id, new, stays, call } => {
            if new {
                let store = state.identity_store.clone();
                let (label, agent, kind, reason) = (label.clone(), agent.clone(), body.kind.clone(), reason.clone());
                let line = move || vault::record_line(&store, vault::Line { entry_id: "", label: &label, actor: &agent, action: "requested an entry", target: &kind, outcome: "asked", reason: &reason });
                let _ = tokio::task::spawn_blocking(line).await;
                publish(&state);
            }
            (request_id, stays, call)
        }
    };
    let _asking = crate::backend::user_attention::Asking::start(
        &state.broker,
        &state.mstore,
        pane.as_deref().unwrap_or(""),
        "vault",
        &format!("{agent} asks for a Vault entry: {label}"),
    );
    let wait = body.wait_secs.map(Duration::from_secs).unwrap_or(DEFAULT_WAIT).min(MAX_WAIT);
    match tokio::time::timeout(wait, call.answer()).await {
        Ok(answer) => answered(&request_id, answer, call),
        Err(_) => pending(&request_id, if stays { STAYS } else { STAYS_AN_HOUR }),
    }
}

/// Asks the person for `req`. A verified agent known by its permanent id has it kept on disk, written before anybody sees it.
async fn file_request(req: requests::VaultRequest, uid: Option<String>, verified: bool) -> Result<requests::Asked<'static>, (StatusCode, String)> {
    let filed = tokio::task::spawn_blocking(move || match uid {
        Some(uid) => requests::requests().ask_kept(req, &uid),
        None => Ok(requests::requests().ask(req, verified)),
    });
    match filed.await {
        Ok(asked) => asked.map_err(|too_many| (StatusCode::CONFLICT, too_many)),
        Err(e) => Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

/// What an agent is told when its wait ends before the person answers.
const STAYS: &str = "the person hasn't answered yet. The request stays in the Vault until they do, for 7 days, also when AgentMux restarts, and you get a message when it is answered: go on with other work or end your turn, and don't poll. Asking again with the same kind and label waits for it again and opens no second form";
const STAYS_AN_HOUR: &str = "the person hasn't answered yet; the request stays open in the Vault for an hour. Ask again with the same kind and label to wait again or get the answer: it opens no second form. A saved entry also shows up in list";

/// What it is told when the person's answer is in a message that is being handed to it.
const ON_ITS_WAY: &str = "this request has ended, and a message that says how is on its way to you: go on with other work or end your turn, and don't ask again before you have it";

/// The agent has no answer yet, and `message` says when it gets one.
fn pending(request_id: &str, message: &str) -> Response {
    Json(json!({ "status": "pending", "request_id": request_id, "message": message })).into_response()
}

/// The answer to a request, with its id, as the reply to `call`. None: it ended without one.
fn answered(request_id: &str, answer: Option<requests::Answer>, call: requests::ForCall<'static>) -> Response {
    let body = match answer {
        Some(requests::Answer::Created(id)) => json!({ "status": "created", "id": id, "request_id": request_id }),
        Some(requests::Answer::Declined) | None => json!({ "status": "declined", "request_id": request_id, "message": "the person dismissed the request" }),
    };
    reply_then(&body, move || call.told())
}

/// `body` as a reply that knows whether it went out: `sent` runs (it may write to the disk) once the connection took all of it
/// and is still there. When the caller is gone before that, `sent` is dropped and never runs.
fn reply_then(body: &Value, sent: impl FnOnce() + Send + 'static) -> Response {
    let text = axum::body::Bytes::from(body.to_string());
    let reply = async_stream::stream! {
        yield Ok::<_, std::convert::Infallible>(text);
        // The server writes what it has out when there is no more yet, and looks whether the caller is still there.
        tokio::task::yield_now().await;
        // Not waited for: the caller has its answer.
        drop(tokio::task::spawn_blocking(sent));
    };
    ([(axum::http::header::CONTENT_TYPE, "application/json")], axum::body::Body::from_stream(reply)).into_response()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod reply_tests;
#[cfg(test)]
mod identity_tests;
#[cfg(test)]
mod share_tests;
#[cfg(test)]
mod share_ask_tests;
#[cfg(test)]
mod first_use_tests;
