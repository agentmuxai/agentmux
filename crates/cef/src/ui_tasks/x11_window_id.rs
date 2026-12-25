// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The X11 id of one of the app's windows, for a dialog that has to stay in front of it.

use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Arc;
use std::time::Duration;

use cef::*;

use super::{get_window_on_ui, linux_activate};
use crate::state::AppState;

/// How long to wait for the UI thread. Without its answer the dialog opens with no owner.
const WAIT: Duration = Duration::from_millis(500);

wrap_task! {
    pub struct X11WindowIdTask {
        state: Arc<AppState>,
        label: String,
        tx: SyncSender<Option<u32>>,
    }

    impl Task {
        fn execute(&self) {
            // Under ozone-x11 `window_handle()` is the X11 window's id.
            let xid = get_window_on_ui(&self.state, &self.label).map(|w| w.window_handle() as u32);
            // Room for the one answer, so this never blocks the UI thread.
            let _ = self.tx.try_send(xid.filter(|xid| *xid != 0));
        }
    }
}

/// The X11 id of the window `label`. None on native Wayland, for a window that is gone, and when the UI thread does
/// not answer in time. Blocking, so never on the UI thread.
pub(crate) fn x11_window_id_blocking(state: &Arc<AppState>, label: &str) -> Option<u32> {
    if !linux_activate::uses_x11() {
        return None;
    }
    let (tx, rx) = sync_channel(1);
    let mut task = X11WindowIdTask::new(state.clone(), label.to_string(), tx);
    post_task(ThreadId::UI, Some(&mut task));
    rx.recv_timeout(WAIT).ok().flatten()
}
