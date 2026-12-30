// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Split out of the single-file bootstrap module unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.3).

use super::*;

/// Step 6: Emit AGENTMUXSRV-ESTART on stderr (exact format from cmd/server/main-server.go:617)
/// pending_migrations reflects any migrations that failed during the in-process
/// run above. Non-zero causes the status-bar to show a "Migration failed —
/// restart to retry" message. Zero is the expected steady-state.
pub fn emit_estart(ws_port: u16, web_port: u16, version: &str, build_time: &str, instance_id: &str) {
    // Under the launcher srv got here only because the boot gate found
    // nothing pending (it exits for `migrate --prepare` otherwise), so don't
    // reopen every store read-write just to count to zero.
    let supervised =
        std::env::var(agentmux_common::srv_stderr::SUPERVISOR_PREPARES_ENV).as_deref() == Ok("1");
    let pending_migrations = if supervised {
        0
    } else {
        crate::boot_timing::time("estart_pending_count", || migrations::count_pending_migrations(&base::get_mux_data_dir()))
    };
    eprintln!(
        "{}",
        agentmux_common::srv_stderr::estart_line(&agentmux_common::srv_stderr::Estart {
            ws_endpoint: format!("127.0.0.1:{ws_port}"),
            web_endpoint: format!("127.0.0.1:{web_port}"),
            version: version.to_string(),
            build_time: build_time.to_string(),
            instance_id: instance_id.to_string(),
            pending_migrations,
        })
    );
}

/// Steps 8 & 9: spawn the stdin-watch thread (exit on EOF — matching Go's
/// stdinReadWatch) and the SIGINT/SIGTERM handler. Both cancel the returned
/// token, which the WAL checkpoint loop and the final server select! also
/// watch for graceful shutdown.
pub fn install_shutdown_handlers(watch_stdin: bool) -> tokio_util::sync::CancellationToken {
    // 8. Spawn stdin watch thread (exit on EOF — matching Go's stdinReadWatch).
    //    Not in headless mode: nothing owns srv's stdin there (a container's
    //    is /dev/null), so EOF would mean "shut down now".
    let stdin_token = tokio_util::sync::CancellationToken::new();
    let stdin_shutdown = stdin_token.clone();
    if watch_stdin {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut stdin = std::io::stdin().lock();
            let mut buf = [0u8; 1024];
            loop {
                match stdin.read(&mut buf) {
                    // The request first, the line after: the deadline starts at the cancel, and a stderr that
                    // nothing reads must not be able to hold it (`shutdown_deadline`).
                    Ok(0) => {
                        stdin_shutdown.cancel();
                        eprintln_lossy!("stdin closed, shutting down");
                        break;
                    }
                    Ok(_) => {}
                    Err(e) => {
                        stdin_shutdown.cancel();
                        eprintln_lossy!("stdin read error: {}, shutting down", e);
                        break;
                    }
                }
            }
        });
    }

    // 9. Spawn signal handler (SIGINT/SIGTERM → graceful shutdown)
    let signal_token = stdin_token.clone();
    tokio::spawn(async move {
        let ctrl_c = tokio::signal::ctrl_c();
        #[cfg(unix)]
        let signal = {
            let mut sigterm =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
            tokio::select! {
                _ = ctrl_c => "SIGINT",
                _ = sigterm.recv() => "SIGTERM",
            }
        };
        #[cfg(not(unix))]
        let signal = {
            ctrl_c.await.ok();
            "Ctrl+C"
        };
        // The request first, the line after (see the stdin watch above).
        signal_token.cancel();
        tracing::info!("received {signal}, shutting down");
    });

    // The deadline starts at the cancel, from a thread of its own.
    super::shutdown_deadline::watch_for_shutdown(stdin_token.clone());
    stdin_token
}

/// Who may end the server by its token, besides a signal. `agentmux stop` has no signal to send on Windows: it asks over the
/// signed channel. A Headless install that upgrades itself ends the server the same way once the helper that carries on is
/// running (`web_port` goes into its plan).
pub fn register_shutdown(token: &tokio_util::sync::CancellationToken, web_port: u16) {
    crate::server::local_session_routes::set_shutdown(token.clone());
    crate::backend::update::handover::set_context(web_port, token.clone());
    // An upgrade starts the new version with the public address this one serves under.
    crate::backend::update::handover::note_public_origin(crate::headless::public_origin());
}

/// Periodic WAL checkpoint — prevents unbounded WAL file growth during
/// long-running sessions. Runs every 30 minutes while the srv is up.
/// busy_timeout=5000 (set at DB open) handles transient reader contention;
/// partial truncate on contention is safe — the remainder is picked up on
/// the next pass. (SPEC_WINDOWS_LIFECYCLE_ROBUSTNESS_2026_06_26 §4.E)
pub fn spawn_wal_checkpoint_loop(
    token: tokio_util::sync::CancellationToken,
    wal_mstore: Arc<Store>,
    wal_filestore: Arc<FileStore>,
) {
    tokio::spawn(async move {
        const INTERVAL: std::time::Duration = std::time::Duration::from_secs(30 * 60);
        loop {
            tokio::select! {
                _ = tokio::time::sleep(INTERVAL) => {}
                _ = token.cancelled() => break,
            }
            if let Err(e) = wal_mstore.checkpoint() {
                tracing::warn!(error = %e, "wal_checkpoint(TRUNCATE) on objects.db failed");
            } else {
                tracing::debug!("wal_checkpoint(TRUNCATE): objects.db ok");
            }
            if let Err(e) = wal_filestore.checkpoint() {
                tracing::warn!(error = %e, "wal_checkpoint(TRUNCATE) on filestore.db failed");
            } else {
                tracing::debug!("wal_checkpoint(TRUNCATE): filestore.db ok");
            }
        }
    });
}

/// Looking after the shared transcript store.
///
/// - **Its WAL is cut back** by one srv on the machine, the owner of
///   `filestore.db.owner` ([`TruncateOwner`]): a first look two minutes after
///   start, then every half hour. The PASSIVE checkpoints
///   (`filestore/checkpointer.rs`) keep the WAL's content copied back; this
///   gives the disk back and starts the log afresh. The TRUNCATE runs on its
///   own connection, so this srv's appends don't wait behind it.
/// - **Its finished transcripts are compressed** (`transcript::framer`) by
///   every srv whose own `agent:transcriptframes` is on, owner or not:
///   settings are per channel, so the owner's alone can't speak for the
///   machine. Each frame is written in one transaction that checks its parts
///   first, so two srvs framing at once never conflict; the later one finds
///   the parts framed. A pass of at most [`framer::PASS_FRAMES`] frames each
///   minute, or every few seconds while there is work.
pub fn spawn_global_transcripts_truncate_loop(token: tokio_util::sync::CancellationToken, store: Option<Arc<FileStore>>) {
    use crate::backend::transcript::{framer, kinds};
    let Some(store) = store else { return };
    let Some(mut owner) = crate::backend::storage::filestore::TruncateOwner::for_store(&store) else { return };
    let Some(dir) = store.path().and_then(|p| p.parent()).map(|p| p.to_path_buf()) else { return };
    tokio::spawn(async move {
        const TRUNCATE_EVERY: std::time::Duration = std::time::Duration::from_secs(30 * 60);
        let mut wait = std::time::Duration::from_secs(2 * 60);
        let mut last_truncate: Option<std::time::Instant> = None;
        let skip = Arc::new(std::sync::Mutex::new(std::collections::HashSet::new()));
        let mut last_waiting: Option<String> = None;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                // An append put a group behind a live tail: frame it now, after a short wait so the appends that
                // follow it share the pass.
                _ = framer::woken() => {
                    tokio::select! {
                        _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {}
                        _ = token.cancelled() => break,
                    }
                }
                _ = token.cancelled() => break,
            }
            wait = std::time::Duration::from_secs(60);
            if owner.is_owner() && last_truncate.is_none_or(|t| t.elapsed() >= TRUNCATE_EVERY) {
                last_truncate = Some(std::time::Instant::now());
                let store = Arc::clone(&store);
                match tokio::task::spawn_blocking(move || store.checkpoint_truncate_apart()).await {
                    Ok(Ok(true)) => tracing::debug!("wal_checkpoint(TRUNCATE): global transcripts ok"),
                    Ok(Ok(false)) => tracing::debug!("wal_checkpoint(TRUNCATE): global transcripts busy; the next pass finishes"),
                    Ok(Err(e)) => tracing::warn!(error = %e, "wal_checkpoint(TRUNCATE) on the global transcript store failed"),
                    Err(e) => tracing::warn!(error = %e, "global transcript store truncate task failed"),
                }
            }
            // Give freed pages back in short steps, once the store is
            // `auto_vacuum=INCREMENTAL` (a reclaim made it so): the frames the
            // last pass wrote freed their parts' pages. One srv does it, the
            // owner; the file shrinks at its next TRUNCATE above.
            if owner.is_owner() {
                let store = Arc::clone(&store);
                match tokio::task::spawn_blocking(move || store.reclaim_free_pages()).await {
                    Ok(Ok(pages)) if pages > 0 => tracing::info!(pages, "history store: gave freed pages back"),
                    Ok(Err(e)) => tracing::warn!(error = %e, "history store: giving freed pages back failed"),
                    _ => {}
                }
            }
            // What the history is made of (`transcript::kinds`): the owner counts a budget of bytes
            // each pass, a file once and then only what is appended, and goes on every few seconds
            // until every file is counted.
            let mut kinds_left = false;
            if owner.is_owner() {
                let store = Arc::clone(&store);
                match tokio::task::spawn_blocking(move || kinds::step(&store, kinds::STEP_BYTES)).await {
                    Ok(report) => kinds_left = !report.done,
                    Err(e) => tracing::warn!(error = %e, "history kinds: the counting task failed"),
                }
            }
            if !framer::enabled() {
                if kinds_left {
                    wait = std::time::Duration::from_secs(5);
                }
                continue;
            }
            let (store, dir, skip) = (Arc::clone(&store), dir.clone(), Arc::clone(&skip));
            let pass = tokio::task::spawn_blocking(move || {
                let mut skip = skip.lock().unwrap_or_else(|e| e.into_inner());
                framer::pass(&store, &dir, framer::PASS_FRAMES, &mut skip, agentmux_common::time::now_ms())
            })
            .await;
            match pass {
                Ok(Ok(report)) => {
                    framer::note_pass(report.frames, report.done);
                    if report.waiting != last_waiting {
                        if let Some(who) = &report.waiting {
                            tracing::info!(who = %who, "framer: waiting");
                        }
                        last_waiting = report.waiting.clone();
                    }
                    if report.frames > 0 {
                        tracing::info!(
                            frames = report.frames,
                            codec2 = report.codec2,
                            raw_bytes = report.raw_bytes,
                            stored_bytes = report.stored_bytes,
                            skipped = report.skipped,
                            "framer: compressed"
                        );
                    }
                    if (!report.done && report.waiting.is_none()) || kinds_left {
                        wait = std::time::Duration::from_secs(5);
                    }
                }
                Ok(Err(e)) => framer::note_pass_failed(&e),
                Err(e) => tracing::warn!(error = %e, "framer: pass task failed"),
            }
        }
    });
}
