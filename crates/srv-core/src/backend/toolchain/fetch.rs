// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Getting the files: at start and daily, unless the person has turned update checks off. The request carries nothing
//! about the person or the computer.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use super::verify::{Kind, Signed};
use super::{Cache, Keys, BASE_URL, KEYS};
use crate::backend::widget::catalog::get;
use crate::backend::wconfig::ConfigState;

const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_BODY: usize = 1024 * 1024;
const MAX_ENVELOPE: usize = 4096;

/// Whether files are fetched without the person asking: the update check's own switch (`update:auto`) and its
/// environment override.
pub(super) fn by_itself(update_auto: Option<bool>, no_auto_update: bool) -> bool {
    update_auto.unwrap_or(true) && !no_auto_update
}

/// Starts the daily fetch. A build with no key to check a manifest with fetches nothing, ever.
pub fn spawn(config: Arc<ConfigState>) {
    if KEYS.trusts_no_manifest() || std::env::var_os("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER").is_some() {
        return;
    }
    let Some(paths) = agentmux_common::DataPaths::from_env() else { return };
    let path = paths.data_dir.join("toolchain.json");
    tokio::spawn(async move {
        loop {
            let off = std::env::var_os("AGENTMUX_NO_AUTO_UPDATE").is_some_and(|v| !v.is_empty());
            if by_itself(config.get_settings().update_auto, off) {
                let mut cache = Cache::load(&path);
                refresh(&mut cache, &KEYS, agentmux_common::time::now_ms(), |name, max| async move {
                    get(&format!("{BASE_URL}{name}"), max).await
                })
                .await;
                if let Err(e) = cache.save() {
                    tracing::warn!(error = %e, "toolchain: couldn't keep what was fetched");
                }
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// Fetches each kind and offers it to `cache`, revocations first. A file that can't be fetched or is refused changes
/// nothing.
pub(super) async fn refresh<G, F>(cache: &mut Cache, keys: &Keys<'_>, now: i64, get: G)
where
    G: Fn(String, usize) -> F,
    F: Future<Output = Result<Vec<u8>, String>>,
{
    if keys.trusts_no_manifest() {
        return;
    }
    for kind in [Kind::Revocation, Kind::Manifest, Kind::Status] {
        let signed = match fetch(kind, &get).await {
            Ok(signed) => signed,
            Err(e) => {
                tracing::debug!(kind = kind.name(), error = %e, "toolchain: not fetched");
                continue;
            }
        };
        let taken = match kind {
            Kind::Revocation => cache.take_revocation(signed, keys),
            Kind::Manifest => cache.take_manifest(signed, keys, now),
            Kind::Status => cache.take_status(signed, keys, now),
        };
        if let Err(refused) = taken {
            tracing::warn!(kind = kind.name(), ?refused, "toolchain: a fetched file was refused; keeping the last good one");
        }
    }
}

async fn fetch<G, F>(kind: Kind, get: &G) -> Result<Signed, String>
where
    G: Fn(String, usize) -> F,
    F: Future<Output = Result<Vec<u8>, String>>,
{
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).map_err(|_| "not text".to_string());
    let name = kind.name();
    Ok(Signed {
        envelope: text(get(format!("{name}.envelope.json"), MAX_ENVELOPE).await?)?,
        signatures: text(get(format!("{name}.sig"), MAX_ENVELOPE).await?)?,
        body: text(get(format!("{name}.json"), MAX_BODY).await?)?,
    })
}
