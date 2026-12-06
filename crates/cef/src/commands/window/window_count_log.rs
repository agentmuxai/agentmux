// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One log line at each launch and each quit with the number of windows, and a warning when a launch
//! restores more windows than anyone has open, so a window count that grows between runs names
//! itself in the log (the windows a restore recreates are the ones srv still has rows for).

/// A launch that restores more windows than this logs a warning.
const RESTORE_WARN_ABOVE: usize = 8;

/// Whether restoring `count` windows at launch is worth a warning.
fn warns(count: usize) -> bool {
    count > RESTORE_WARN_ABOVE
}

/// A launch is about to recreate `to_restore` windows besides the main one; `source` says where the
/// list came from (`srv rows`, or `launcher snapshot` after a crash).
pub(crate) fn note_launch(source: &str, to_restore: usize) {
    tracing::info!(target: "reproject", to_restore, source, "[window-count] launch: windows to restore besides main");
    if warns(to_restore) {
        tracing::warn!(
            target: "reproject",
            to_restore,
            source,
            limit = RESTORE_WARN_ABOVE,
            "[window-count] launch restores many windows: more than were likely open when the last run ended"
        );
    }
}

/// The main window registered: log how many windows srv has rows for, whichever way the launch
/// restores them (off the calling thread: a blocking call to srv).
pub(crate) fn note_launch_rows(state: &std::sync::Arc<crate::state::AppState>) {
    let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
    let auth_key = state.auth_key.lock().clone();
    std::thread::spawn(move || {
        if let Some(rows) = crate::client::backend_get_client_window_ids(&web_endpoint, &auth_key) {
            note_launch("srv rows", rows.len().saturating_sub(1));
        }
    });
}

/// A quit is saving the session: `rows` windows are in srv's list, `live` are open.
pub(crate) fn note_quit(rows: usize, live: usize) {
    tracing::info!(target: "reproject", rows, live, "[window-count] quit: windows in srv and windows open");
}

#[cfg(test)]
mod tests {
    use super::warns;

    #[test]
    fn only_a_launch_restoring_more_than_eight_warns() {
        assert!(!warns(0));
        assert!(!warns(8));
        assert!(warns(9));
        assert!(warns(15));
    }
}
