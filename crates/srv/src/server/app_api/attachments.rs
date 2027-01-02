// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `attachments.ingest` / `attachments.cancel` / `attachments.info` — image
//! attachments in the agent composer
//! (docs/specs/SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26.md §6). The work
//! itself lives in `backend::attachments`; these only adapt it to the RPC
//! engine. Typed registration, so `frontend/types/rpc/` gets the bindings.

use super::*;
use crate::backend::attachments;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let svc = crate::server::attachments::start(state);

    let ingest_svc = svc.clone();
    engine.register_typed(
        COMMAND_ATTACHMENTS_INGEST,
        move |req: CommandAttachmentsIngestData, _ctx| {
            let svc = ingest_svc.clone();
            async move {
                if req.batch_id.trim().is_empty() {
                    return Err("attachments.ingest: batch_id is required".to_string());
                }
                // Classification stats files and reads a few header bytes
                // each; a folder drop can touch thousands, so keep it off
                // the async workers. Processing then runs in the background.
                let handle = tokio::runtime::Handle::current();
                tokio::task::spawn_blocking(move || {
                    let _guard = handle.enter();
                    svc.ingest(req)
                })
                .await
                .map_err(|e| format!("attachments.ingest: {e}"))
            }
        },
    );

    let cancel_svc = svc.clone();
    engine.register_typed(
        COMMAND_ATTACHMENTS_CANCEL,
        move |req: CommandAttachmentsCancelData, _ctx| {
            let svc = cancel_svc.clone();
            async move {
                svc.cancel(&req.batch_id);
                Ok(serde_json::Value::Null)
            }
        },
    );

    let save_svc = svc.clone();
    engine.register_typed(
        COMMAND_ATTACHMENTS_SAVE_AS,
        move |req: CommandAttachmentsSaveAsData, _ctx| {
            let svc = save_svc.clone();
            async move {
                tokio::task::spawn_blocking(move || {
                    attachments::save_as::save_as(svc.store(), &req.id, &req.path)
                })
                .await
                .map_err(|e| format!("attachments.save-as: {e}"))??;
                Ok(serde_json::Value::Null)
            }
        },
    );

    let copy_svc = svc.clone();
    let mstore = state.mstore.clone();
    engine.register_typed(
        COMMAND_ATTACHMENTS_COPY_TO_WORKDIR,
        move |req: CommandAttachmentsCopyToWorkdirData, _ctx| {
            let svc = copy_svc.clone();
            let mstore = mstore.clone();
            async move {
                let block = mstore
                    .get::<Block>(&req.block_id)
                    .map_err(|e| format!("attachments.copy-to-workdir: {e}"))?
                    .ok_or_else(|| "attachments.copy-to-workdir: no such pane".to_string())?;
                let cwd = obj::meta_get_string(&block.meta, "cmd:cwd", "");
                if cwd.is_empty() {
                    return Err("No working folder is set for this agent.".to_string());
                }
                let path = tokio::task::spawn_blocking(move || {
                    svc.store()
                        .copy_original_to(&req.id, std::path::Path::new(&cwd), &req.name)
                })
                .await
                .map_err(|e| format!("attachments.copy-to-workdir: {e}"))?
                .map_err(|e| format!("Couldn't copy the file into the working folder: {e}"))?;
                Ok(AttachmentsCopyToWorkdirResult {
                    path: path.to_string_lossy().into_owned(),
                })
            }
        },
    );

    let info_svc = svc;
    engine.register_typed(
        COMMAND_ATTACHMENTS_INFO,
        move |req: CommandAttachmentsInfoData, _ctx| {
            let svc = info_svc.clone();
            async move {
                let all = |items: &Vec<crate::backend::rpc_types::AttachmentInfo>| req.ids.iter().all(|id| items.iter().any(|item| &item.id == id));
                let wait = req.wait_for_carried == Some(true);
                let items = once_carried(wait, || svc.info(&req.ids), all, crate::backend::old_versions_service::attachments_pending).await;
                Ok(AttachmentsInfoResult { items })
            }
        },
    );
}

/// How long a look-up waits for the older versions' attachments; the window allows it longer (`attachment-draft.ts`).
const CARRY_WAIT: std::time::Duration = std::time::Duration::from_secs(90);

/// What `look` finds. With `wait`, looked at again while some of it is missing and may still be only in an older version's
/// store, which is carried over shortly after start: without that a file in the message box right after an update reads as gone.
async fn once_carried<T, F: std::future::Future<Output = T>>(
    wait: bool,
    look: impl Fn() -> F,
    complete: impl Fn(&T) -> bool,
    pending: impl Fn() -> bool,
) -> T {
    let deadline = tokio::time::Instant::now() + CARRY_WAIT;
    let mut found = look().await;
    while wait && !complete(&found) && tokio::time::Instant::now() < deadline {
        // Asked before the look: what arrived between the two is still seen.
        let more = pending();
        if more {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        found = look().await;
        if !more {
            break;
        }
    }
    found
}

#[cfg(test)]
mod once_carried_tests {
    use super::once_carried;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test(start_paused = true)]
    async fn a_file_still_being_carried_over_is_waited_for_and_a_missing_one_is_not_for_ever() {
        let looks = AtomicUsize::new(0);
        let look = || std::future::ready(looks.fetch_add(1, Ordering::SeqCst));
        assert_eq!(once_carried(true, look, |n| *n >= 3, || true).await, 3, "there once carried");
        looks.store(0, Ordering::SeqCst);
        assert_eq!(once_carried(true, look, |_| false, || false).await, 1, "nothing to carry: one more look, no wait");
        assert!(once_carried(true, look, |_| false, || true).await > 1, "ends at the deadline");
        looks.store(0, Ordering::SeqCst);
        let began = tokio::time::Instant::now();
        assert_eq!(once_carried(false, look, |_| false, || true).await, 0, "not asked to wait: what is there now");
        assert_eq!(began.elapsed(), std::time::Duration::ZERO, "the strip and the lightbox don't wait for a file");
    }
}
