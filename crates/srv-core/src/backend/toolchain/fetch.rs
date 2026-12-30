// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Getting the files: at start and daily, unless the person has turned update checks off. The request carries nothing
//! about the person or the computer. Everything is fetched first, then kept in one locked write.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::verify::{Kind, Signed};
use super::{Cache, Keys, BASE_URL, KEYS};
use crate::backend::widget::catalog::get;
use crate::backend::wconfig::ConfigState;
use agentmux_common::DataPaths;

const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_BODY: usize = 1024 * 1024;
const MAX_ENVELOPE: usize = 4096;

/// Whether files are fetched without the person asking: the update check's own switch (`update:auto`) and its
/// environment override.
pub(super) fn by_itself(update_auto: Option<bool>, no_auto_update: bool) -> bool {
    update_auto.unwrap_or(true) && !no_auto_update
}

/// Where the files are kept: beside the CLI installs, shared by every version and channel.
pub(super) fn cache_path(paths: &DataPaths) -> PathBuf {
    paths.shared_dir.join("toolchain.json")
}

/// Starts the daily fetch. A build with no key to check a manifest with fetches nothing, ever.
pub fn spawn(config: Arc<ConfigState>) {
    if KEYS.trusts_no_manifest() || std::env::var_os("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER").is_some() {
        return;
    }
    let Some(paths) = DataPaths::from_env() else { return };
    let path = cache_path(&paths);
    tokio::spawn(async move {
        loop {
            let off = std::env::var_os("AGENTMUX_NO_AUTO_UPDATE").is_some_and(|v| !v.is_empty());
            if by_itself(config.get_settings().update_auto, off) {
                let fetched =
                    download(&KEYS, |name, max| async move { get(&format!("{BASE_URL}{name}"), max).await }).await;
                if !fetched.is_empty() {
                    keep(path.clone(), fetched).await;
                }
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// Offers what was fetched to the file at `path`, off the async threads: another process may be holding its lock.
async fn keep(path: PathBuf, fetched: Vec<(Kind, Signed)>) {
    let now = agentmux_common::time::now_ms();
    let kept = tokio::task::spawn_blocking(move || Cache::update(&path, |cache| take(cache, &KEYS, now, fetched)));
    match kept.await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!(error = %e, "toolchain: couldn't keep what was fetched"),
        Err(e) => tracing::warn!(error = %e, "toolchain: couldn't keep what was fetched"),
    }
}

/// Fetches each kind, revocations first. One that can't be fetched is left out.
pub(super) async fn download<G, F>(keys: &Keys<'_>, get: G) -> Vec<(Kind, Signed)>
where
    G: Fn(String, usize) -> F,
    F: Future<Output = Result<Vec<u8>, String>>,
{
    let mut fetched = Vec::new();
    if keys.trusts_no_manifest() {
        return fetched;
    }
    for kind in [Kind::Revocation, Kind::Manifest, Kind::Status] {
        match fetch(kind, &get).await {
            Ok(signed) => fetched.push((kind, signed)),
            Err(e) => tracing::debug!(kind = kind.name(), error = %e, "toolchain: not fetched"),
        }
    }
    fetched
}

/// Offers each fetched file to `cache`, in the order fetched. A refused one changes nothing.
pub(super) fn take(cache: &mut Cache, keys: &Keys<'_>, now: i64, fetched: Vec<(Kind, Signed)>) {
    for (kind, signed) in fetched {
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
        more: Default::default(),
    })
}
