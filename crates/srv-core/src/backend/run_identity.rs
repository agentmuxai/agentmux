// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which account an agent pane's run signed in with, when that is not the agent's linked account: a Google Cloud key from
//! the Vault, this computer's Google Cloud sign-in, or a Gemini API key. Noted on the pane for the account chip. Only the
//! route, an email address and a project's name are noted: nothing else of a key or a credential file is kept.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use crate::backend::eventbus::EventBus;
use crate::backend::obj::{Block, MetaMapType};
use crate::backend::storage::store::Store;

/// The pane's block meta key.
pub const RUN_IDENTITY_META_KEY: &str = "agent:run_identity";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RunIdentity {
    /// `cloud_key`, `cloud_sign_in` or `api_key`.
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

/// What a launch with environment `env` signs in with: `key_email` is the Vault key's service account when AgentMux serves
/// its tokens, `project` the Google Cloud project the launch bills. `None` for an agent on a linked account, and for every
/// harness but `agy`. `var` reads an environment variable of this process.
pub fn of_launch(
    provider: &str,
    env: &HashMap<String, String>,
    key_email: Option<&str>,
    project: Option<&str>,
    var: &dyn Fn(&str) -> Option<String>,
) -> Option<RunIdentity> {
    if provider != "agy" {
        return None;
    }
    let (source, email) = if let Some(email) = key_email {
        ("cloud_key", address(email))
    } else if project.is_some() {
        ("cloud_sign_in", credentials_address(env, var))
    } else if env.get("GEMINI_API_KEY").is_some_and(|v| !v.trim().is_empty()) {
        ("api_key", None)
    } else {
        return None;
    };
    Some(RunIdentity { source, email, project: project.map(str::to_string) })
}

fn address(value: &str) -> Option<String> {
    let value = value.trim();
    value.contains('@').then(|| value.to_string())
}

/// The address Google Cloud's credential file on this computer names: a service account's `client_email`, or the
/// `account` of a person's sign-in when gcloud wrote one. Only those two fields are read out of the file. `None` when it
/// names neither: gcloud's own configured account may be another one, so it is not guessed from.
fn credentials_address(env: &HashMap<String, String>, var: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Named {
        client_email: Option<String>,
        account: Option<String>,
    }
    let named = env.get("GOOGLE_APPLICATION_CREDENTIALS").map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
    let file = named
        .or_else(|| var("GOOGLE_APPLICATION_CREDENTIALS"))
        .map(PathBuf::from)
        .or_else(|| crate::backend::agy_signin::config_dir(var).map(|d| d.join("application_default_credentials.json")))?;
    let named: Named = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    [named.client_email, named.account].into_iter().flatten().find_map(|v| address(&v))
}

/// Note `identity` on `block_id`, or clear the last launch's note, and tell an open pane. Writes nothing when unchanged.
pub fn note(mstore: &Option<Arc<Store>>, event_bus: &Option<Arc<EventBus>>, block_id: &str, identity: Option<&RunIdentity>) {
    let Some(store) = mstore else { return };
    let Ok(Some(block)) = store.get::<Block>(block_id) else { return };
    let new = identity.and_then(|i| serde_json::to_value(i).ok()).unwrap_or(Value::Null);
    if block.meta.get(RUN_IDENTITY_META_KEY).unwrap_or(&Value::Null) == &new {
        return;
    }
    let mut meta = MetaMapType::new();
    meta.insert(RUN_IDENTITY_META_KEY.to_string(), new);
    if let Err(error) = crate::backend::wcore::object_meta::update_object_meta(store, &format!("block:{block_id}"), &meta) {
        tracing::warn!(block_id, error = %error, "could not note what a pane's run signed in with");
    } else if let Some(event_bus) = event_bus {
        crate::backend::blockcontroller::core::broadcast_block_update(store, event_bus, block_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn none(_: &str) -> Option<String> {
        None
    }

    fn identity(source: &'static str, email: Option<&str>, project: Option<&str>) -> Option<RunIdentity> {
        Some(RunIdentity { source, email: email.map(str::to_string), project: project.map(str::to_string) })
    }

    #[test]
    fn a_vault_key_is_its_service_account_and_the_billed_project() {
        let got = of_launch("agy", &env(&[]), Some("sa@proj-a.iam.example.com"), Some("proj-a"), &none);
        assert_eq!(got, identity("cloud_key", Some("sa@proj-a.iam.example.com"), Some("proj-a")));
    }

    #[test]
    fn a_google_cloud_sign_in_is_named_only_by_what_its_credential_file_says() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("application_default_credentials.json");
        let var = |name: &str| (name == "CLOUDSDK_CONFIG").then(|| dir.path().to_string_lossy().into_owned());
        let got = || of_launch("agy", &env(&[("AGY_ADC_AUTH", "true")]), None, Some("p"), &var);
        assert_eq!(got(), identity("cloud_sign_in", None, Some("p")), "no file");
        for (text, email) in [
            (r#"{"type":"authorized_user","client_id":"c","refresh_token":"r","account":""}"#, None),
            (r#"{"type":"authorized_user","account":"sam@example.com"}"#, Some("sam@example.com")),
            (r#"{"type":"service_account","client_email":"sa@p.example.com","private_key":"k"}"#, Some("sa@p.example.com")),
            ("not json", None),
        ] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(got(), identity("cloud_sign_in", email, Some("p")), "{text}");
        }
    }

    #[test]
    fn a_credential_file_the_agent_names_comes_first() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("own.json");
        std::fs::write(&file, r#"{"client_email":"own@p.example.com"}"#).unwrap();
        let own = env(&[("GOOGLE_APPLICATION_CREDENTIALS", file.to_str().unwrap())]);
        assert_eq!(of_launch("agy", &own, None, Some("p"), &none), identity("cloud_sign_in", Some("own@p.example.com"), Some("p")));
    }

    #[test]
    fn a_gemini_key_is_not_the_linked_accounts_and_an_account_or_another_harness_notes_nothing() {
        assert_eq!(of_launch("agy", &env(&[("GEMINI_API_KEY", "k")]), None, None, &none), identity("api_key", None, None));
        assert_eq!(of_launch("agy", &env(&[]), None, None, &none), None);
        assert_eq!(of_launch("gemini", &env(&[("GEMINI_API_KEY", "k")]), None, None, &none), None);
    }

    #[test]
    fn a_pane_is_told_and_a_later_launch_on_an_account_clears_the_note() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        store.insert(&mut block).unwrap();
        let mstore = Some(store.clone());
        let noted = || store.must_get::<Block>(&block.oid).unwrap().meta.get(RUN_IDENTITY_META_KEY).cloned();
        let key = identity("cloud_key", Some("sa@p.example.com"), Some("p"));
        note(&mstore, &None, &block.oid, key.as_ref());
        assert_eq!(noted(), Some(serde_json::json!({ "source": "cloud_key", "email": "sa@p.example.com", "project": "p" })));
        note(&mstore, &None, &block.oid, None);
        assert_eq!(noted(), None);
    }
}
