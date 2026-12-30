// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether DevTools is open for a browser. CEF answers this only on its UI thread: anywhere else it says no, whatever is open.

use std::sync::Arc;
use std::time::Duration;

use cef::*;
use parking_lot::Mutex;
use tokio::sync::oneshot;

use crate::state::AppState;

const UI_WAIT: Duration = Duration::from_secs(5);

type Reply = Arc<Mutex<Option<oneshot::Sender<bool>>>>;

/// Whether DevTools is open for the browser `label`; `None` when CEF couldn't be asked.
pub(super) async fn is_open(state: &Arc<AppState>, label: &str) -> Option<bool> {
    let (tx, rx) = oneshot::channel();
    let mut task = AskTask::new(state.clone(), label.to_string(), Arc::new(Mutex::new(Some(tx))));
    if post_task(ThreadId::UI, Some(&mut task)) == 0 {
        return None;
    }
    tokio::time::timeout(UI_WAIT, rx).await.ok()?.ok()
}

wrap_task! {
    struct AskTask {
        state: Arc<AppState>,
        label: String,
        reply: Reply,
    }

    impl Task {
        fn execute(&self) {
            let host = self.state.get_browser(&self.label).and_then(|b| b.host());
            if let (Some(host), Some(tx)) = (host, self.reply.lock().take()) {
                let _ = tx.send(host.has_dev_tools() != 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// Every file under `dir` with `needle` in it, relative to `root`.
    fn files_with(root: &Path, dir: &Path, needle: &str, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files_with(root, &path, needle, found);
            } else if path.extension().is_some_and(|e| e == "rs") && std::fs::read_to_string(&path).unwrap().contains(needle) {
                found.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }

    #[test]
    fn cef_is_asked_about_devtools_on_its_ui_thread_only() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        files_with(&src, &src, concat!("has_dev", "_tools("), &mut found);
        found.sort();
        // Here, and in the task that opens and closes DevTools. Anything else asks `is_open`.
        assert_eq!(found, ["browser_api/devtools.rs", "ui_tasks/window.rs"]);
    }
}
