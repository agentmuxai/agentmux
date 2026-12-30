// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Confirming the person before the Vault shows or copies a value
// (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md).
//
// `vault_confirm_begin` starts Reveal and Copy: the system's prompt on Windows and macOS, else it says what
// the Vault's own panel asks, and `vault_confirm_answer` takes the answer. A right answer makes one pass,
// registered with srv, which gives a value only against it (backend/vault/pass.rs). Only the Vault pane
// reaches these commands.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use agentmux_common::time::now_ms_u64;

use crate::state::AppState;

pub mod pam;
pub mod passphrase;
pub mod password;
pub mod polkit;

use passphrase::Answer;

/// One answer at a time: each costs 64 MiB of memory and about a tenth of a second, and nobody needs two at once.
static ANSWERING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Where the passphrase file and its counts are: the folder the account's installs share.
fn dir() -> Result<PathBuf, String> {
    agentmux_common::DataPaths::from_env().map(|p| p.state_dir).ok_or_else(|| "this AgentMux has no folder to keep the passphrase in".to_string())
}

/// The unencrypted export's pass is for the whole of it: it names no entry and no part.
const EXPORTED: &str = "exported";

/// What a pass is for: an entry, a part and a use; or the export.
fn pass_for(args: &Value) -> Result<(String, String, String), String> {
    let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let (id, part, action) = (text("id"), text("part"), text("action"));
    let export = action == EXPORTED && id.is_empty() && part.is_empty();
    let one = !id.is_empty() && !part.is_empty() && matches!(action.as_str(), "revealed" | "copied");
    if !(export || one) {
        return Err("a Vault entry, a part and what to do with it are needed".into());
    }
    Ok((id, part, action))
}

/// Tells srv the person has confirmed it is them for this one use.
pub(super) async fn grant(state: &Arc<AppState>, id: &str, part: &str, action: &str) -> Result<(), String> {
    let body = json!({ "op": "pass", "id": id, "part": part, "action": action });
    let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
    let auth_key = state.auth_key.lock().clone();
    let ipc_token = state.ipc_token.clone();
    tokio::task::spawn_blocking(move || crate::client::backend_vault(&web_endpoint, &auth_key, &ipc_token, &body))
        .await
        .map_err(|e| format!("vault: {e}"))??;
    Ok(())
}

/// The four `vault_confirm_*` commands, by name.
pub async fn route(state: &Arc<AppState>, cmd: &str, args: &Value) -> Result<Value, String> {
    match cmd {
        "vault_confirm_begin" => begin(state, args).await,
        "vault_confirm_answer" => answer(state, args).await,
        "vault_confirm_status" => status(state, args).await,
        "vault_confirm_passphrase" => passphrase_settings(state, args).await,
        other => Err(format!("unknown command {other}")),
    }
}

/// `vault_confirm_begin`: ask the system to confirm the person (Windows, macOS), or say what the panel asks (Linux).
pub async fn begin(state: &Arc<AppState>, args: &Value) -> Result<Value, String> {
    let (id, part, action) = pass_for(args)?;
    if super::vault::CAN_CONFIRM {
        // The export asks as it writes (`vault_files::export_plain`): there is nothing to ask before that.
        if action == EXPORTED {
            return Ok(json!({ "way": "os", "confirmed": false }));
        }
        let what = args.get("label").and_then(Value::as_str).unwrap_or(&id).chars().take(80).collect::<String>();
        let message = if action == "copied" { format!("Copy {what} from the AgentMux Vault") } else { format!("Show {what} in the AgentMux Vault") };
        super::vault::confirmed(message).await?;
        grant(state, &id, &part, &action).await?;
        tracing::info!("[vault] the system confirmed the person for an entry (value not logged)");
        return Ok(json!({ "way": "os", "confirmed": true }));
    }
    // The desktop's own prompt comes first, unless the person already chose the Vault passphrase for this press.
    if args.get("way").and_then(Value::as_str).is_none() && polkit_available().is_ok() {
        let _one = ANSWERING.lock().await;
        let prompt = if action == EXPORTED { polkit::ACTION_EXPORT } else { polkit::ACTION_CONFIRM };
        match polkit::check(prompt).await {
            polkit::Outcome::Confirmed => {
                grant(state, &id, &part, &action).await?;
                tracing::info!("[vault] the desktop's prompt confirmed the person for an entry (value not logged)");
                return Ok(json!({ "way": "polkit", "confirmed": true }));
            }
            polkit::Outcome::Dismissed => return Err("cancelled".to_string()),
            // No agent, or polkit refused the call: this way is out until AgentMux restarts, and the same press goes on to the next.
            polkit::Outcome::NoAgent => {
                tracing::info!("[vault] the desktop has no password prompt (no polkit authentication agent); asking another way");
                SYSTEM_GAVE_NO_ANSWER_POLKIT.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            polkit::Outcome::Failed(why) => {
                tracing::warn!("[vault] the desktop's prompt gave no answer: {why}");
                SYSTEM_GAVE_NO_ANSWER_POLKIT.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    let dir = dir()?;
    let now = now_ms_u64();
    match way_for(args, &dir) {
        Way::Password(_) => Ok(json!({
            "way": "password",
            "confirmed": false,
            "wait_secs": password::paused_for(&dir, now),
            "passphrase_set": passphrase::is_set(&dir),
        })),
        Way::Passphrase => Ok(json!({
            "way": "passphrase",
            "confirmed": false,
            "set": passphrase::is_set(&dir),
            "wait_secs": passphrase::paused_for(&dir, now),
        })),
    }
}

/// What asks the person on Linux: the login password through PAM when it is available, else the Vault passphrase.
/// The passphrase is asked instead of an available password only when one is already set and the person chose it:
/// choosing a first passphrase must not itself confirm them while the login password can be checked.
enum Way {
    Password(&'static str),
    Passphrase,
}

/// Set once the system gave no answer about the login password: the way counts as unavailable until AgentMux restarts.
static SYSTEM_GAVE_NO_ANSWER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set once polkit gave no answer (no authentication agent, or it refused the call): the desktop's prompt is out until AgentMux restarts.
static SYSTEM_GAVE_NO_ANSWER_POLKIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the desktop's own prompt can be used now, else why not.
fn polkit_available() -> Result<(), &'static str> {
    polkit_ready(polkit::policy_installed(), SYSTEM_GAVE_NO_ANSWER_POLKIT.load(std::sync::atomic::Ordering::Relaxed))
}

fn polkit_ready(policy_installed: bool, gave_no_answer: bool) -> Result<(), &'static str> {
    if !policy_installed {
        return Err("AgentMux's polkit policy is not installed");
    }
    if gave_no_answer {
        return Err("this desktop has no password prompt to ask");
    }
    Ok(())
}

/// The login password's service, when this way can be used now.
fn password_service() -> Option<&'static str> {
    if SYSTEM_GAVE_NO_ANSWER.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    password::availability().ok()
}

fn choose_way(wants_passphrase: bool, password_service: Option<&'static str>, passphrase_set: bool) -> Way {
    match password_service {
        Some(service) if !(wants_passphrase && passphrase_set) => Way::Password(service),
        _ => Way::Passphrase,
    }
}

fn way_for(args: &Value, dir: &std::path::Path) -> Way {
    choose_way(args.get("way").and_then(Value::as_str) == Some("passphrase"), password_service(), passphrase::is_set(dir))
}

fn said(answer: Answer) -> Value {
    match answer {
        Answer::Right => json!({ "confirmed": true }),
        Answer::Wrong { free, wait_secs } => json!({ "confirmed": false, "wrong": true, "free": free, "wait_secs": wait_secs }),
        Answer::Paused { wait_secs } => json!({ "confirmed": false, "wait_secs": wait_secs }),
        Answer::NotSet => json!({ "confirmed": false, "set": false }),
    }
}

fn text_of(args: &Value, key: &str) -> zeroize::Zeroizing<String> {
    zeroize::Zeroizing::new(args.get(key).and_then(Value::as_str).unwrap_or("").to_string())
}

/// Where the system confirms the person (Windows, macOS), the Vault has no passphrase and takes no answer: a typed one never makes a pass.
fn only_where_the_passphrase_is_the_way(system_confirms: bool) -> Result<(), String> {
    if system_confirms {
        return Err("the system confirms it is you here; there is no Vault passphrase".to_string());
    }
    Ok(())
}

/// `vault_confirm_answer`: the answer typed in the panel. With no passphrase set yet, it is the one to set (typed twice).
pub async fn answer(state: &Arc<AppState>, args: &Value) -> Result<Value, String> {
    only_where_the_passphrase_is_the_way(super::vault::CAN_CONFIRM)?;
    let (id, part, action) = pass_for(args)?;
    let dir = dir()?;
    let typed = text_of(args, "passphrase");
    let repeat = text_of(args, "repeat");
    let _one = ANSWERING.lock().await;
    if let Way::Password(service) = way_for(args, &dir) {
        return answer_with_password(state, &dir, service, &typed, (id.as_str(), part.as_str(), action.as_str())).await;
    }
    let out = tokio::task::spawn_blocking(move || -> Result<Answer, String> {
        if !passphrase::is_set(&dir) {
            if *typed != *repeat {
                return Err("The two passphrases are not the same.".to_string());
            }
            passphrase::set(&dir, &typed)?;
            return Ok(Answer::Right);
        }
        passphrase::check(&dir, &typed, now_ms_u64())
    })
    .await
    .map_err(|e| format!("vault: {e}"))??;
    if out == Answer::Right {
        grant(state, &id, &part, &action).await?;
        tracing::info!("[vault] the passphrase confirmed the person for an entry (value not logged)");
    }
    Ok(said(out))
}

/// The login password, checked by the system. Its own count: two wrong answers, then a pause.
async fn answer_with_password(state: &Arc<AppState>, dir: &std::path::Path, service: &'static str, typed: &str, pass: (&str, &str, &str)) -> Result<Value, String> {
    let paused = password::paused_for(dir, now_ms_u64());
    if paused > 0 {
        return Ok(said(Answer::Paused { wait_secs: paused }));
    }
    let user = pam::current_user().ok_or_else(|| "this AgentMux can't tell which account it runs as".to_string())?;
    let (dir_owned, typed, from) = (dir.to_path_buf(), zeroize::Zeroizing::new(typed.to_string()), state.clone());
    let out = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        // The system's own lines (a fingerprint prompt, a lockout notice) go to the Vault pane as they arrive.
        let on_line = |line: &str| crate::events::emit_event_to_top_level_windows(&from, "vault-confirm-line", &json!({ "line": line }));
        let now = now_ms_u64();
        match pam::authenticate(service, &user, &typed, &on_line) {
            pam::Verdict::Right => {
                password::right(&dir_owned)?;
                Ok(said(Answer::Right))
            }
            pam::Verdict::Wrong => password::wrong(&dir_owned, now, password::allowance_here()).map(said),
            pam::Verdict::Locked => password::locked_by_system(&dir_owned, now).map(said),
            pam::Verdict::Unavailable(why) => {
                tracing::warn!("[vault] the system gave no answer about the login password: {why}");
                SYSTEM_GAVE_NO_ANSWER.store(true, std::sync::atomic::Ordering::Relaxed);
                Ok(json!({ "confirmed": false, "unavailable": true }))
            }
        }
    })
    .await
    .map_err(|e| format!("vault: {e}"))??;
    if out.get("confirmed") == Some(&Value::Bool(true)) {
        grant(state, pass.0, pass.1, pass.2).await?;
        tracing::info!("[vault] the login password confirmed the person for an entry (value not logged)");
    }
    Ok(out)
}

/// How AgentMux is shown on a Linux desktop, for Settings and for a bug report.
fn display_of(wayland: Option<&str>, session: Option<&str>) -> &'static str {
    match (wayland.is_some_and(|w| !w.is_empty()), session) {
        (true, Some("x11")) => "x11",
        (true, _) => "wayland",
        (false, _) => "x11",
    }
}

/// `vault_confirm_status`: what confirms the person here, for Settings and the pane's note.
pub async fn status(_state: &Arc<AppState>, _args: &Value) -> Result<Value, String> {
    if super::vault::CAN_CONFIRM {
        return Ok(json!({ "way": "os" }));
    }
    let dir = dir()?;
    let now = now_ms_u64();
    let password_way = match password_service() {
        Some(service) => Ok(service),
        None => Err(password::availability().err().unwrap_or_else(|| "the system gave no answer about it".to_string())),
    };
    let polkit_way = polkit_available();
    Ok(json!({
        "way": if polkit_way.is_ok() { "polkit" } else if password_way.is_ok() { "password" } else { "passphrase" },
        "polkit_unavailable": polkit_way.as_ref().err(),
        // Where no package installed the policy, Settings offers this command to copy.
        "polkit_install_command": if polkit::policy_installed() { None } else { Some(polkit::install_command()) },
        "password_service": password_way.as_ref().ok(),
        "password_unavailable": password_way.as_ref().err(),
        "password_wait_secs": password::paused_for(&dir, now),
        "set": passphrase::is_set(&dir),
        "wait_secs": passphrase::paused_for(&dir, now),
        "forgot_left_secs": passphrase::forgot_left_secs(&dir, now),
        "display": display_of(std::env::var("WAYLAND_DISPLAY").ok().as_deref(), std::env::var("XDG_SESSION_TYPE").ok().as_deref()),
    }))
}

/// `vault_confirm_passphrase`: Settings' Change passphrase and Forgot it.
/// `op` is `change` (old, new), `forgot` (start the wait), `forgot_cancel`, or `reset` (new, once the wait is over).
pub async fn passphrase_settings(_state: &Arc<AppState>, args: &Value) -> Result<Value, String> {
    only_where_the_passphrase_is_the_way(super::vault::CAN_CONFIRM)?;
    let dir = dir()?;
    let op = args.get("op").and_then(Value::as_str).unwrap_or("").to_string();
    let old = text_of(args, "old");
    let new = text_of(args, "new");
    let repeat = text_of(args, "repeat");
    let _one = ANSWERING.lock().await;
    tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let now = now_ms_u64();
        match op.as_str() {
            "change" | "reset" => {
                if *new != *repeat {
                    return Err("The two passphrases are not the same.".to_string());
                }
                if op == "reset" {
                    passphrase::reset_after_wait(&dir, &new, now)?;
                    Ok(said(Answer::Right))
                } else {
                    passphrase::change(&dir, &old, &new, now).map(said)
                }
            }
            "forgot" => Ok(json!({ "forgot_left_secs": passphrase::forgot_start(&dir, now)? })),
            "forgot_cancel" => {
                passphrase::forgot_cancel(&dir)?;
                Ok(json!({}))
            }
            _ => Err("unknown passphrase step".to_string()),
        }
    })
    .await
    .map_err(|e| format!("vault: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_names_an_entry_a_part_and_a_use() {
        assert!(pass_for(&json!({ "id": "a", "part": "value", "action": "revealed" })).is_ok());
        assert!(pass_for(&json!({ "id": "a", "part": "value", "action": "exported" })).is_err(), "an export is of no one entry");
        assert!(pass_for(&json!({ "action": "exported" })).is_ok());
        assert!(pass_for(&json!({ "action": "revealed" })).is_err());
        assert!(pass_for(&json!({ "id": "a", "action": "copied" })).is_err());
        assert!(pass_for(&json!({ "part": "value", "action": "copied" })).is_err());
    }

    #[test]
    fn a_typed_answer_is_refused_where_the_system_confirms() {
        assert!(only_where_the_passphrase_is_the_way(true).is_err());
        assert!(only_where_the_passphrase_is_the_way(false).is_ok());
    }

    #[test]
    fn the_answer_never_carries_what_was_typed() {
        let out = said(Answer::Wrong { free: 2, wait_secs: 0 });
        assert_eq!(out, json!({ "confirmed": false, "wrong": true, "free": 2, "wait_secs": 0 }));
        assert_eq!(said(Answer::Right), json!({ "confirmed": true }));
        assert_eq!(said(Answer::Paused { wait_secs: 9 })["wait_secs"], 9);
    }

    #[test]
    fn the_password_is_asked_when_it_can_be_checked_unless_a_set_passphrase_was_chosen() {
        assert!(matches!(choose_way(false, Some("login"), true), Way::Password("login")));
        assert!(matches!(choose_way(true, Some("login"), true), Way::Passphrase));
        // Choosing a first passphrase does not stand in for the login password.
        assert!(matches!(choose_way(true, Some("login"), false), Way::Password("login")));
        // With no way to check the password, the passphrase is asked, and may be the first.
        assert!(matches!(choose_way(false, None, false), Way::Passphrase));
        assert!(matches!(choose_way(true, None, false), Way::Passphrase));
    }

    #[test]
    fn the_desktops_prompt_needs_its_policy_and_an_agent_that_answered() {
        assert!(polkit_ready(true, false).is_ok());
        assert!(polkit_ready(false, false).is_err());
        assert!(polkit_ready(true, true).is_err());
    }

    #[test]
    fn the_display_is_named_from_the_session() {
        assert_eq!(display_of(Some("wayland-0"), Some("wayland")), "wayland");
        assert_eq!(display_of(Some("wayland-0"), Some("x11")), "x11");
        assert_eq!(display_of(None, Some("x11")), "x11");
        assert_eq!(display_of(Some(""), None), "x11");
    }
}
