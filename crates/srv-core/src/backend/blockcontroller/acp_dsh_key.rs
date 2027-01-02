// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A DeepSeek Harness (`dsh`) turn that failed because the harness has no DeepSeek API key.
//!
//! The harness reads its key from its own credential store (`$DSH_HOME/.credentials.yaml`), not from an account, so
//! a new DeepSeek agent has nothing to sign in with until someone gives it one. The Vault's key is written there first
//! whenever the Vault has it (`backend::dsh_key`), and the harness reloads the file, so a key that lands while it runs
//! takes effect on the next turn. When the Vault holds none, the person is asked in the pane for the entry the harness
//! keeps its key under, once, not once a turn: the request is the same in-pane card an agent's own `Vault request` is.

use serde_json::Value;

use super::*;
use crate::backend::dsh_key;
use crate::backend::vault::requests::{requests, Asked, VaultRequest};

/// What DeepSeek Harness says when it has no key: `llm-deepseek: no API key for provider route "deepseek-official"`.
const NO_KEY: &str = "no API key for provider route";

impl AcpStdoutReader {
    /// Puts the Vault's DeepSeek key in the harness's store, or asks the person for one, after a turn that failed
    /// because the harness has none. Any other error, and any other harness, is left alone.
    pub(super) fn note_missing_dsh_key(&self, json: &Value, state: &LineState) {
        if !state.turn_ended_by_error {
            return;
        }
        let Some(error) = json.get("error") else { return };
        if !error.to_string().contains(NO_KEY) {
            return;
        }
        let (Some(mstore), Some(store)) = (self.mstore_clone.as_deref(), self.identity_store_clone.as_deref()) else { return };
        let Ok(Some(block)) = mstore.get::<crate::backend::obj::Block>(&self.block_id_stdout) else { return };
        if crate::backend::obj::meta_get_string(&block.meta, "agentProvider", "") != "dsh" {
            return;
        }
        let name = crate::backend::obj::meta_get_string(&block.meta, "agentName", "this agent");
        // A container agent's credential file is in its container, not at the host's DSH_HOME its block's environment still names.
        if let Some(container) = crate::backend::container::container_of_meta(&block.meta) {
            self.put_missing_key_in_container(store, container, &name);
            return;
        }
        let home = block
            .meta
            .get("cmd:env")
            .and_then(|env| env.get("DSH_HOME"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if home.is_empty() {
            return;
        }
        match dsh_key::sync(store, std::path::Path::new(&home), &name) {
            Ok(dsh_key::Synced::Written) => {
                tracing::info!(block_id = %self.block_id_stdout, "the Vault's DeepSeek key is in the harness's credential store");
            }
            Ok(dsh_key::Synced::NoKeyInVault) => self.ask_for_deepseek_key(&name),
            Err(e) => tracing::warn!(block_id = %self.block_id_stdout, error = %e, "the Vault's DeepSeek key could not be written"),
        }
    }

    /// [`note_missing_dsh_key`](Self::note_missing_dsh_key) for an agent whose harness is in `container`: the Vault's key goes into
    /// the credential file there, or the person is asked when the Vault has none.
    fn put_missing_key_in_container(&self, store: &crate::backend::storage::store::Store, container: String, name: &str) {
        let Some(key) = dsh_key::vault_key(Some(store), name) else {
            self.ask_for_deepseek_key(name);
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let (block_id, name) = (self.block_id_stdout.clone(), name.to_string());
        runtime.spawn(async move {
            let manager = match crate::backend::container::mounts::read_exec::installed_manager().await {
                Ok(manager) => manager,
                Err(e) => return tracing::warn!(%block_id, error = %e, "the Vault's DeepSeek key could not be put in the agent's container: no container runtime"),
            };
            match manager.put_dsh_key(&container, key).await {
                Ok(()) => tracing::info!(%block_id, agent = %name, "the Vault's DeepSeek key is in the container agent's credential store"),
                Err(e) => tracing::warn!(%block_id, error = %e, "the Vault's DeepSeek key could not be put in the agent's container"),
            }
        });
    }

    /// Asks the person for the DeepSeek key, in this pane, once while the request is open.
    fn ask_for_deepseek_key(&self, name: &str) {
        let req = VaultRequest {
            id: uuid::Uuid::new_v4().to_string(),
            agent: name.to_string(),
            agent_uid: String::new(),
            kind: "api-key".to_string(),
            label: crate::backend::dsh_balance::KEY_LABEL.to_string(),
            why: "This DeepSeek agent needs a DeepSeek API key for its model calls. Add it here and AgentMux puts it in the \
                  harness's own credential store, never in the agent's environment."
                .to_string(),
            requested_ms: agentmux_common::time::now_ms_u64(),
            block_id: self.block_id_stdout.clone(),
            pane: String::new(),
            vault: String::new(),
            fields: None,
        };
        if let Asked::Waiting { new: true, .. } = requests().ask(req, true) {
            self.publish_vault_request();
        }
    }

    /// Tells the windows a request was filed, so an open Vault pane or agent pane shows its card at once.
    fn publish_vault_request(&self) {
        let Some(broker) = self.broker_clone.as_deref() else { return };
        let event = crate::backend::mps_events::VaultEvent {
            requests: requests().list(),
            uses: crate::backend::vault::uses::uses().list(),
            changed_ms: agentmux_common::time::now_ms_u64(),
        };
        broker.publish_event::<crate::backend::mps_events::Vault>(&event, vec![], 0);
    }
}
