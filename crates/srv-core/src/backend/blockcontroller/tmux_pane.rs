//! The controller of a mirrored tmux pane (`controller: "tmux"`, the tmux support spec §5.2).
//!
//! A mirrored pane's output is not read here: the mirror (`tmux_control::mirror`) appends it to the
//! block's `term` file as `%output` comes. What this controller does is the other direction: the
//! keys typed in the pane become `send-keys -H` to the pane of the attached session, in order, and a
//! pane that is not attached says so. The pane's grid is tmux's, so a resize from the terminal view
//! is not passed on (the mirror sizes the tmux window from the tab).
//!
//! Meta of the block: `tmux:conn`, `tmux:session`, `tmux:pane` (`%N`).

use std::sync::Mutex;

use tokio::sync::mpsc;

use super::{
    BlockControllerRuntimeStatus, BlockInputUnion, Controller, BLOCK_CONTROLLER_TMUX, STATUS_DONE,
    STATUS_INIT, STATUS_RUNNING,
};
use crate::backend::obj::MetaMapType;
use crate::backend::tmux_control::{
    global_manager, mirror_meta as meta, send_keys_hex, PaneId, SessionKey,
};

/// Ctrl+C, what a SIGINT to the pane's terminal is for the program in it.
const CTRL_C: u8 = 0x03;

pub struct TmuxPaneController {
    block_id: String,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    status: String,
    connection: String,
    /// Where typed keys go, in order. `None` before start and after stop.
    input: Option<mpsc::UnboundedSender<Vec<u8>>>,
}

fn text(meta_map: &MetaMapType, key: &str) -> String {
    crate::backend::obj::meta_get_string(meta_map, key, "")
}

impl TmuxPaneController {
    pub fn new(block_id: String) -> Self {
        Self {
            block_id,
            state: Mutex::new(State {
                status: STATUS_INIT.to_string(),
                ..State::default()
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_done(&self) {
        let mut state = self.lock();
        state.status = STATUS_DONE.to_string();
        state.input = None;
    }
}

impl Controller for TmuxPaneController {
    fn start(
        &self,
        block_meta: MetaMapType,
        _rt_opts: Option<serde_json::Value>,
        _force: bool,
    ) -> Result<(), String> {
        let connection = text(&block_meta, meta::CONN);
        let session = text(&block_meta, meta::SESSION);
        let pane: PaneId = text(&block_meta, meta::PANE)
            .parse()
            .map_err(|_| "a tmux pane needs its pane id (tmux:pane)".to_string())?;
        let key = SessionKey::new(connection.clone(), session.clone());
        let Some(handle) = global_manager().get(&key) else {
            self.set_done();
            return Err(format!(
                "the tmux session {session} is not attached: attach it again to use this pane"
            ));
        };
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|_| "a tmux pane starts inside the app's runtime".to_string())?;
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        runtime.spawn(async move {
            while let Some(bytes) = rx.recv().await {
                for command in send_keys_hex(pane, &bytes) {
                    // The link is down: the keys are lost, as typing into a dead link is.
                    if handle.send(command).await.is_err() {
                        break;
                    }
                }
            }
        });
        let mut state = self.lock();
        state.status = STATUS_RUNNING.to_string();
        state.connection = connection;
        state.input = Some(tx);
        Ok(())
    }

    fn stop(&self, _graceful: bool, new_status: &str) -> Result<(), String> {
        let mut state = self.lock();
        state.status = new_status.to_string();
        // Closing the sender ends the task that sends the keys. The tmux pane keeps running.
        state.input = None;
        Ok(())
    }

    fn get_runtime_status(&self) -> BlockControllerRuntimeStatus {
        let state = self.lock();
        BlockControllerRuntimeStatus {
            blockid: self.block_id.clone(),
            shellprocstatus: state.status.clone(),
            shellprocconnname: state.connection.clone(),
            ..Default::default()
        }
    }

    fn send_input(&self, input: BlockInputUnion, _seq: Option<u64>) -> Result<(), String> {
        let state = self.lock();
        let Some(tx) = state.input.as_ref() else {
            return Err("this tmux pane is not attached".to_string());
        };
        if let Some(data) = input.input_data {
            tx.send(data)
                .map_err(|_| "this tmux pane is not attached".to_string())?;
        }
        // The program in the pane gets the interrupt as the key it is.
        if input.sig_name.as_deref() == Some("SIGINT") {
            let _ = tx.send(vec![CTRL_C]);
        }
        // A resize is not passed on: tmux owns the grid, and the mirror sizes the window.
        Ok(())
    }

    fn controller_type(&self) -> &str {
        BLOCK_CONTROLLER_TMUX
    }

    fn block_id(&self) -> &str {
        &self.block_id
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
