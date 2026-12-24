// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Unit tests for the shell controller, moved verbatim from the pre-split
//! `shell.rs` inline `mod tests`. Public items are reached via the flat
//! re-exports in `super` (`super::*`); test-only private helpers are reached
//! through their owning submodule path.

use super::*;

// Struct fields / meta helpers / status constants used by the tests but not part
// of the crate-public flat surface.
use super::super::{
    BlockInputUnion, Controller, META_KEY_CMD_CLOSE_ON_EXIT, META_KEY_CMD_CLOSE_ON_EXIT_DELAY,
    META_KEY_CMD_RUN_ONCE, META_KEY_CMD_RUN_ON_START, META_KEY_CONNECTION,
    META_KEY_CMD_CLEAR_ON_START, BLOCK_CONTROLLER_CMD, BLOCK_CONTROLLER_SHELL, STATUS_DONE,
    STATUS_INIT,
};
use crate::backend::obj::{self, MetaMapType};
use crate::backend::shellexec::{ConnInterface, MockConn};
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;
use crate::backend::mps;

// Private / non-flat-re-exported helpers reached through their owning submodule.
use super::file_ops::handle_truncate_block_file;
use crate::backend::transcript::append::{append_output_line, mirror_append_to_global, resolve_global_output_zone};
use super::translation::{extract_agent_events, AGENT_LINE_BUFFER_CAP};

use std::sync::Arc;

    fn make_shell_meta() -> MetaMapType {
        let mut meta = MetaMapType::new();
        meta.insert(
            "controller".to_string(),
            serde_json::Value::String("shell".to_string()),
        );
        meta
    }

    fn make_cmd_meta(cmd: &str) -> MetaMapType {
        let mut meta = MetaMapType::new();
        meta.insert(
            "controller".to_string(),
            serde_json::Value::String("cmd".to_string()),
        );
        meta.insert(
            "cmd".to_string(),
            serde_json::Value::String(cmd.to_string()),
        );
        meta
    }

    // ── pty_size_from_rt_opts ────────────────────────────────────────────
    // Seeds the initial PTY geometry from the resync `rtopts` payload so the
    // agent pane is born at the right width (no post-spawn resize race).
    // See docs/analysis/AGENT_PANE_PTY_RESIZE_RACE_2026_06_16.md.

    #[test]
    fn pty_size_defaults_when_rt_opts_absent() {
        let sz = ShellController::pty_size_from_rt_opts(&None);
        assert_eq!((sz.rows, sz.cols), (25, 200));
    }

    #[test]
    fn pty_size_defaults_when_termsize_is_serde_default() {
        // rows==0 && cols==0 is the serde default → treat as absent.
        let v = serde_json::json!({ "termsize": { "rows": 0, "cols": 0 } });
        let sz = ShellController::pty_size_from_rt_opts(&Some(v));
        assert_eq!((sz.rows, sz.cols), (25, 200));
    }

    #[test]
    fn pty_size_honors_supplied_termsize() {
        let v = serde_json::json!({ "termsize": { "rows": 50, "cols": 130 } });
        let sz = ShellController::pty_size_from_rt_opts(&Some(v));
        assert_eq!((sz.rows, sz.cols), (50, 130));
    }

    #[test]
    fn pty_size_keeps_default_rows_for_cols_only_payload() {
        let v = serde_json::json!({ "termsize": { "rows": 0, "cols": 130 } });
        let sz = ShellController::pty_size_from_rt_opts(&Some(v));
        assert_eq!((sz.rows, sz.cols), (25, 130));
    }

    #[test]
    fn pty_size_clamps_oversized_values() {
        let v = serde_json::json!({ "termsize": { "rows": 99999, "cols": 99999 } });
        let sz = ShellController::pty_size_from_rt_opts(&Some(v));
        assert_eq!((sz.rows, sz.cols), (1000, 1000));
    }

    #[test]
    fn pty_size_defaults_on_unparseable_rt_opts() {
        // Unknown keys deserialize to RuntimeOpts default (termsize 0/0) → fallback.
        let v = serde_json::json!({ "totally": "unrelated" });
        let sz = ShellController::pty_size_from_rt_opts(&Some(v));
        assert_eq!((sz.rows, sz.cols), (25, 200));
    }

    #[test]
    fn pty_size_ignores_non_positive_axes() {
        // Negative axes fail the `> 0` guard and keep their default.
        let v = serde_json::json!({ "termsize": { "rows": -5, "cols": -1 } });
        let sz = ShellController::pty_size_from_rt_opts(&Some(v));
        assert_eq!((sz.rows, sz.cols), (25, 200));
    }

    #[test]
    fn test_shell_controller_new() {
        let ctrl = ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "block-1".to_string(),
            None,
            None,
            None,
            None,
            String::new(),
        );
        assert_eq!(ctrl.controller_type(), "shell");
        assert_eq!(ctrl.block_id(), "block-1");

        let status = ctrl.get_runtime_status();
        assert_eq!(status.shellprocstatus, STATUS_INIT);
        assert_eq!(status.blockid, "block-1");
        assert_eq!(status.version, 0);
    }

    /// P0 of SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md: a pane on
    /// a WSL or SSH connection gets no shell rather than a local one under a
    /// remote name, and an unsafe connection name is refused. Neither reaches
    /// the PTY, so this needs no mock.
    #[test]
    fn a_remote_connection_does_not_start_a_local_shell() {
        let ctrl = ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "block-remote".to_string(),
            None,
            None,
            None,
            None,
            String::new(),
        );
        // An SSH pane is a real terminal wherever `ssh` is (P2), which this test
        // must not spawn; `remote::ssh` tests its launch plan. On Windows a WSL
        // pane is one too (P1); elsewhere WSL is refused.
        let mut cases = vec![("-oProxyCommand=calc", "cannot start with '-'")];
        if !cfg!(windows) {
            cases.push(("wsl://Ubuntu", "not available yet"));
        }
        for (conn, expect) in cases {
            let mut meta = make_shell_meta();
            meta.insert("connection".to_string(), serde_json::json!(conn));
            let err = ctrl.start(meta, None, true).unwrap_err();
            assert!(err.contains(expect), "{conn}: {err}");
            assert_eq!(ctrl.get_runtime_status().shellprocstatus, STATUS_INIT, "{conn}: never ran");
        }
    }

    #[test]
    fn test_shell_controller_start_stop() {
        let ctrl = ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "block-1".to_string(),
            None,
            None,
            None,
            None,
            String::new(),
        );

        // Use mock factory so we don't open a real PTY in tests
        ctrl.set_conn_factory(Box::new(|_conn_name, _meta| {
            Ok(Box::new(MockConn::new(0)) as Box<dyn ConnInterface>)
        }));

        let meta = make_shell_meta();
        let result = ctrl.start(meta, None, false);
        assert!(result.is_ok());

        // After start with mock, process immediately exits → status is done
        let status = ctrl.get_runtime_status();
        assert_eq!(status.shellprocstatus, STATUS_DONE);

        // Stop should work
        let result = ctrl.stop(true, STATUS_DONE);
        assert!(result.is_ok());
    }

    #[test]
    fn test_shell_controller_run_on_start_false() {
        let ctrl = ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "block-1".to_string(),
            None,
            None,
            None,
            None,
            String::new(),
        );

        let mut meta = make_shell_meta();
        meta.insert(
            META_KEY_CMD_RUN_ON_START.to_string(),
            serde_json::Value::Bool(false),
        );

        let result = ctrl.start(meta, None, false);
        assert!(result.is_ok());

        // Should still be in init state (didn't start)
        let status = ctrl.get_runtime_status();
        assert_eq!(status.shellprocstatus, STATUS_INIT);
    }

    #[test]
    fn test_shell_controller_force_start() {
        let ctrl = ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "block-1".to_string(),
            None,
            None,
            None,
            None,
            String::new(),
        );

        ctrl.set_conn_factory(Box::new(|_conn_name, _meta| {
            Ok(Box::new(MockConn::new(0)) as Box<dyn ConnInterface>)
        }));

        let mut meta = make_shell_meta();
        meta.insert(
            META_KEY_CMD_RUN_ON_START.to_string(),
            serde_json::Value::Bool(false),
        );

        // Force should override run_on_start=false
        let result = ctrl.start(meta, None, true);
        assert!(result.is_ok());

        let status = ctrl.get_runtime_status();
        // With mock, immediately exits to done
        assert_eq!(status.shellprocstatus, STATUS_DONE);
    }

    #[test]
    fn test_shell_controller_with_conn_factory() {
        let ctrl = ShellController::new(
            "cmd".to_string(),
            "tab-1".to_string(),
            "block-1".to_string(),
            None,
            None,
            None,
            None,
            String::new(),
        );

        // Set a custom factory that returns a mock with exit code 42
        ctrl.set_conn_factory(Box::new(|_conn_name, _meta| {
            Ok(Box::new(MockConn::new(42)) as Box<dyn ConnInterface>)
        }));

        let meta = make_cmd_meta("echo hello");
        let result = ctrl.start(meta, None, true);
        assert!(result.is_ok());

        let status = ctrl.get_runtime_status();
        assert_eq!(status.shellprocstatus, STATUS_DONE);
        assert_eq!(status.shellprocexitcode, 42);
    }

    #[test]
    fn test_shell_controller_conn_factory_error() {
        let ctrl = ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "block-1".to_string(),
            None,
            None,
            None,
            None,
            String::new(),
        );

        ctrl.set_conn_factory(Box::new(|_conn_name, _meta| {
            Err("connection refused".to_string())
        }));

        let meta = make_shell_meta();
        let result = ctrl.start(meta, None, true);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("connection refused"));

        let status = ctrl.get_runtime_status();
        assert_eq!(status.shellprocstatus, STATUS_DONE);
        assert_eq!(status.shellprocexitcode, -1);
    }

    /// "running" goes out before the process exists, so a start that fails must publish that it ended, or the page
    /// goes on showing a running shell and Enter has nothing to retry.
    #[test]
    fn a_failed_start_is_published_as_ended() {
        let broker = Arc::new(mps::Broker::new());
        let ctrl = ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "block-failed-start".to_string(),
            Some(broker.clone()),
            None,
            None,
            None,
            String::new(),
        );
        assert!(ctrl.try_lock_run());

        ctrl.end_failed_start();

        let history =
            broker.read_event_history(mps::EVENT_CONTROLLER_STATUS, "block:block-failed-start", 1);
        assert_eq!(
            history.len(),
            1,
            "a failed start must publish a controllerstatus event"
        );
        let published: super::super::BlockControllerRuntimeStatus =
            serde_json::from_value(history[0].data.clone().unwrap()).unwrap();
        assert_eq!(published.shellprocstatus, STATUS_DONE);
        assert_eq!(published.shellprocexitcode, -1);
    }

    #[test]
    fn test_shell_controller_send_input_not_running() {
        let ctrl = ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "block-1".to_string(),
            None,
            None,
            None,
            None,
            String::new(),
        );

        let result = ctrl.send_input(BlockInputUnion::data(b"hello".to_vec()), None);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("not running"));
    }

    #[test]
    fn test_shell_controller_status_version_increments() {
        let ctrl = ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "block-1".to_string(),
            None,
            None,
            None,
            None,
            String::new(),
        );

        ctrl.set_conn_factory(Box::new(|_conn_name, _meta| {
            Ok(Box::new(MockConn::new(0)) as Box<dyn ConnInterface>)
        }));

        let v0 = ctrl.get_runtime_status().version;

        let meta = make_shell_meta();
        ctrl.start(meta, None, true).unwrap();

        let v_after = ctrl.get_runtime_status().version;
        // Status changed from init → running → done = at least 2 increments
        assert!(v_after > v0);
    }

    #[test]
    fn test_shell_controller_stores_filestore_for_write_through() {
        // SPEC_TERMINAL_SCROLLBACK_PERSISTENCE_2026_07_23.md §2.1 — confirms
        // the constructor wiring itself (the actual PTY read loop's use of
        // `filestore_read.as_ref()` is inside a real-PTY code path, `set_
        // conn_factory`'s mock path is a separate, simpler branch that
        // doesn't reach it — `handle_append_block_file`'s own Some-filestore
        // behavior is already covered by `test_handle_append_block_file_
        // writes_to_filestore` above).
        let fs = Arc::new(FileStore::open_in_memory().expect("filestore"));
        let ctrl = ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "block-1".to_string(),
            None,
            None,
            None,
            Some(fs.clone()),
            String::new(),
        );
        assert!(ctrl.filestore.is_some());
        assert!(Arc::ptr_eq(ctrl.filestore.as_ref().unwrap(), &fs));
    }

    #[test]
    fn test_controller_trait_as_arc() {
        let ctrl: Arc<dyn Controller> = Arc::new(ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "block-1".to_string(),
            None,
            None,
            None,
            None,
            String::new(),
        ));

        assert_eq!(ctrl.controller_type(), "shell");
        assert_eq!(ctrl.block_id(), "block-1");
        let status = ctrl.get_runtime_status();
        assert_eq!(status.shellprocstatus, STATUS_INIT);
    }

    #[test]
    fn test_meta_helpers() {
        let mut meta = MetaMapType::new();
        assert!(ShellController::should_run_on_start(&meta)); // default true
        assert!(!ShellController::should_run_once(&meta)); // default false
        assert!(!ShellController::should_clear_on_start(&meta)); // default false
        assert!(!ShellController::should_close_on_exit(&meta)); // default false

        meta.insert(
            META_KEY_CMD_RUN_ON_START.to_string(),
            serde_json::Value::Bool(false),
        );
        assert!(!ShellController::should_run_on_start(&meta));

        meta.insert(
            META_KEY_CMD_RUN_ONCE.to_string(),
            serde_json::Value::Bool(true),
        );
        assert!(ShellController::should_run_once(&meta));

        meta.insert(
            META_KEY_CMD_CLEAR_ON_START.to_string(),
            serde_json::Value::Bool(true),
        );
        assert!(ShellController::should_clear_on_start(&meta));
    }

    #[test]
    fn test_close_on_exit_delay() {
        let mut meta = MetaMapType::new();
        // Default 0 — close immediately (§13). Was 2000 while the knob had
        // no caller at all; the pause read as lag once it was actually wired up.
        assert_eq!(ShellController::close_on_exit_delay_ms(&meta), 0);

        meta.insert(
            META_KEY_CMD_CLOSE_ON_EXIT_DELAY.to_string(),
            serde_json::json!(5000),
        );
        assert_eq!(ShellController::close_on_exit_delay_ms(&meta), 5000);
    }

    #[test]
    fn test_effective_close_on_exit_default_by_controller_type() {
        // Regression test for SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md §10:
        // unset `cmd:closeonexit` must default to true for an interactive
        // shell (Terminal widget / agent composer-drawer shell) but false
        // for a one-shot "cmd" pane, which exists to show its output/exit
        // code after the command finishes.
        let meta = MetaMapType::new();
        assert!(
            ShellController::effective_close_on_exit(&meta, BLOCK_CONTROLLER_SHELL),
            "an interactive shell pane should default to closing on exit"
        );
        assert!(
            !ShellController::effective_close_on_exit(&meta, BLOCK_CONTROLLER_CMD),
            "a one-shot cmd pane should default to NOT closing on exit"
        );
    }

    #[test]
    fn test_effective_close_on_exit_explicit_meta_always_wins() {
        let mut meta_false = MetaMapType::new();
        meta_false.insert(META_KEY_CMD_CLOSE_ON_EXIT.to_string(), serde_json::json!(false));
        assert!(
            !ShellController::effective_close_on_exit(&meta_false, BLOCK_CONTROLLER_SHELL),
            "an explicit false must override the shell-controller default of true"
        );

        let mut meta_true = MetaMapType::new();
        meta_true.insert(META_KEY_CMD_CLOSE_ON_EXIT.to_string(), serde_json::json!(true));
        assert!(
            ShellController::effective_close_on_exit(&meta_true, BLOCK_CONTROLLER_CMD),
            "an explicit true must override the cmd-controller default of false"
        );
    }

    #[test]
    fn test_conn_name_from_meta() {
        let mut meta = MetaMapType::new();
        assert_eq!(ShellController::get_conn_name(&meta), "local"); // default

        meta.insert(
            META_KEY_CONNECTION.to_string(),
            serde_json::Value::String("user@host".to_string()),
        );
        assert_eq!(ShellController::get_conn_name(&meta), "user@host");
    }

    #[test]
    fn test_handle_append_block_file() {
        let broker = mps::Broker::new();

        // Subscribe to block file events
        broker.subscribe(
            "test-route",
            mps::SubscriptionRequest {
                event: mps::EVENT_BLOCK_FILE.to_string(),
                scopes: vec!["block:block-1".to_string()],
                allscopes: false,
            },
        );

        handle_append_block_file(&broker, "block-1", "term", b"hello world", None, None);

        // Check event was published
        let _history = broker.read_event_history(mps::EVENT_BLOCK_FILE, "block:block-1", 10);
        // Note: events are only persisted if persist > 0, so we verify via the publish mechanism
        // The broker successfully processed without panic, which verifies correctness
    }

    /// Helper: read all non-blank line offsets back out of a rebuilt output.idx,
    /// returning (covered_size, offsets).
    #[cfg(test)]
    fn read_idx(fs: &FileStore, block_id: &str) -> (u64, Vec<u64>) {
        let raw = fs.read_file(block_id, "output.idx").unwrap().unwrap();
        let covered = u64::from_le_bytes(raw[0..8].try_into().unwrap());
        let offsets = raw[8..]
            .chunks_exact(8)
            .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
            .collect();
        (covered, offsets)
    }

    #[test]
    fn test_rebuild_output_idx_basic() {
        use crate::backend::storage::filestore::FileStore;
        let fs = FileStore::open_in_memory().expect("filestore");
        let bid = "idx-block";
        let data = b"line0\nline1\nline2\n";
        fs.make_file(bid, "output", Default::default(), Default::default()).unwrap();
        fs.append_data(bid, "output", data).unwrap();

        let n = rebuild_output_idx(&fs, bid, data.len() as u64, crate::backend::blockcontroller::shell::output_now(&fs, bid).and_then(|(_, g)| g)).unwrap();
        assert_eq!(n, 3);
        let (covered, offsets) = read_idx(&fs, bid);
        assert_eq!(covered, data.len() as u64);
        // "line0\n"=0, "line1\n"=6, "line2\n"=12
        assert_eq!(offsets, vec![0, 6, 12]);
    }

    #[test]
    fn test_rebuild_output_idx_blank_and_crlf_and_no_trailing_nl() {
        use crate::backend::storage::filestore::FileStore;
        let fs = FileStore::open_in_memory().expect("filestore");
        let bid = "idx-block2";
        // Blank line (just spaces), a CRLF line, a blank line, and a final line
        // with no trailing newline. Non-blank lines start at: 0 ("a\n"),
        // 8 ("b\r\n" after "a\n   \n"=6 ... let's compute precisely below).
        // bytes: "a\n"   (0..2)
        //        "   \n" (2..6)   blank
        //        "b\r\n" (6..9)   non-blank -> offset 6
        //        "\n"    (9..10)  blank
        //        "tail"  (10..14) non-blank, no trailing nl -> offset 10
        let data = b"a\n   \nb\r\n\ntail";
        fs.make_file(bid, "output", Default::default(), Default::default()).unwrap();
        fs.append_data(bid, "output", data).unwrap();

        let n = rebuild_output_idx(&fs, bid, data.len() as u64, crate::backend::blockcontroller::shell::output_now(&fs, bid).and_then(|(_, g)| g)).unwrap();
        assert_eq!(n, 3, "a, b(crlf), tail are the 3 non-blank lines");
        let (_covered, offsets) = read_idx(&fs, bid);
        assert_eq!(offsets, vec![0, 6, 10]);

        // Sanity: the recorded offsets really do start the expected non-blank lines.
        let full = fs.read_file(bid, "output").unwrap().unwrap();
        assert_eq!(&full[0..1], b"a");
        assert_eq!(&full[6..7], b"b");
        assert_eq!(&full[10..14], b"tail");
    }

    #[test]
    fn test_rebuild_output_idx_empty() {
        use crate::backend::storage::filestore::FileStore;
        let fs = FileStore::open_in_memory().expect("filestore");
        let bid = "idx-empty";
        fs.make_file(bid, "output", Default::default(), Default::default()).unwrap();
        let n = rebuild_output_idx(&fs, bid, 0, crate::backend::blockcontroller::shell::output_now(&fs, bid).and_then(|(_, g)| g)).unwrap();
        assert_eq!(n, 0);
        let (covered, offsets) = read_idx(&fs, bid);
        assert_eq!(covered, 0);
        assert!(offsets.is_empty());
    }

    #[test]
    fn test_handle_truncate_block_file() {
        let broker = mps::Broker::new();
        // Should not panic
        handle_truncate_block_file(&broker, "block-1", "term");
    }

    /// reagentx finding on PR #2683: a declared-background task detaches
    /// into its own session (`setsid()` in bash_wrap.rs), which means it's
    /// no longer a member of the CLI process's own group — so `stop()`'s
    /// existing group-wide kill can no longer reach it either, on
    /// non-Windows (where `process_tracker` is a no-op stub and was never
    /// the enforcement mechanism to begin with). `stop()`'s new step
    /// queries `db_background_tasks` and kills each `Running` task's own
    /// group by its recorded pid — this proves that step actually reaches
    /// a real, isolated-process-group child, not just that the query runs.
    #[cfg(unix)]
    #[tokio::test]
    async fn stop_kills_a_declared_background_tasks_own_detached_process_group() {
        use std::os::unix::process::CommandExt as _;

        let tmp = tempfile::NamedTempFile::new().unwrap();
        let store = Arc::new(Store::open(tmp.path()).unwrap());

        // A real, disposable child, explicitly made its own process group
        // leader (`process_group(0)`) — mirrors what `setsid()` does for a
        // real declared-background bashwrap invocation (session leader
        // implies group leader too). Without this, `-(pid)` below would
        // target a nonexistent group (safe no-op) rather than actually
        // proving the kill reaches an isolated group the way it must in
        // production.
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .expect("spawn a disposable `sleep 30` child");
        let pid = child.id();

        store
            .background_task_observe("bg-task-1", "test-stop-kills-bg-block", "sleep 30", 1000, 1000)
            .unwrap();
        store.background_task_set_pid("bg-task-1", pid as i64).unwrap();

        let ctrl = ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "test-stop-kills-bg-block".to_string(),
            None,
            None,
            Some(store),
            None,
            String::new(),
        );

        Controller::stop(&ctrl, true, STATUS_DONE).unwrap();

        // Bounded wait for the SIGTERM (or the KILL_GRACE_SECS SIGKILL
        // backstop, in the unlikely event `sleep` ignored SIGTERM) to
        // actually land — this is real async process teardown, not
        // instantaneous.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Ok(Some(_)) = child.try_wait() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the declared-background task's process group should have been killed by stop(), but the child is still alive"
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    /// A job started with `&` in an interactive shell has a process group of its own, so the signals to the shell's
    /// group never reached it: closing the terminal left it running, holding its port.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stop_ends_a_background_job_of_an_interactive_shell() {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        use std::io::{Read as _, Write as _};

        let Ok(bash) = which::which("bash") else {
            eprintln!("skipped: no bash");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let pair = native_pty_system().openpty(PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut command = CommandBuilder::new(bash);
        command.args(["--noprofile", "--norc", "-i"]);
        let mut shell = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        // Read as the pane does: this end of the terminal stays open, so nothing hangs the shell up but `stop`.
        let mut reader = pair.master.try_clone_reader().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while reader.read(&mut buf).is_ok_and(|n| n > 0) {}
        });
        let mut writer = pair.master.take_writer().unwrap();
        writeln!(writer, "sleep 300 & echo $! > '{0}.new' && mv '{0}.new' '{0}'", pid_file.display()).unwrap();
        let wait = |what: &'static str, limit: u64, done: &dyn Fn() -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(limit);
            while !done() {
                assert!(std::time::Instant::now() < deadline, "{what}");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        };
        tokio::task::block_in_place(|| wait("the job never started", 15, &|| pid_file.exists()));
        let job: libc::pid_t = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
        let alive = || unsafe { libc::kill(job, 0) == 0 };
        assert!(alive());

        let ctrl = ShellController::new("shell".to_string(), "tab-1".to_string(), "test-stop-bg-job".to_string(), None, None, None, None, String::new());
        {
            let mut inner = ctrl.inner.lock().unwrap();
            inner.child_pid = shell.process_id();
            inner.runs_shell = true;
        }
        Controller::stop(&ctrl, true, STATUS_DONE).unwrap();

        let reaped = std::thread::spawn(move || shell.wait());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while alive() && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let left = alive();
        // Never leave it behind, whatever the test finds.
        unsafe { libc::kill(job, libc::SIGKILL) };
        let _ = reaped.join();
        assert!(!left, "the background job outlived its terminal");
    }

    #[test]
    fn test_register_and_get_controller() {
        let ctrl: Arc<dyn Controller> = Arc::new(ShellController::new(
            "shell".to_string(),
            "tab-1".to_string(),
            "test-register-block".to_string(),
            None,
            None,
            None,
            None,
            String::new(),
        ));

        super::super::register_controller("test-register-block", ctrl.clone());

        let retrieved = super::super::get_controller("test-register-block");
        assert!(retrieved.is_some());
        assert_eq!(retrieved.unwrap().block_id(), "test-register-block");

        // Cleanup
        super::super::delete_controller("test-register-block");
        assert!(super::super::get_controller("test-register-block").is_none());
    }

    #[test]
    fn test_resync_creates_shell_controller() {
        use crate::backend::obj::Block;

        let mut meta = MetaMapType::new();
        meta.insert(
            "controller".to_string(),
            serde_json::Value::String("shell".to_string()),
        );
        // Disable auto-start so we don't open a real PTY in tests
        meta.insert(
            META_KEY_CMD_RUN_ON_START.to_string(),
            serde_json::Value::Bool(false),
        );

        let block = Block {
            oid: "resync-test-block".to_string(),
            version: 1,
            meta,
            ..Default::default()
        };

        let result = super::super::resync_controller(&block, "tab-1", None, false, true, None, None, None, None, None, None, None, std::sync::Arc::from("test-boot"), "test-key", None);
        assert!(result.is_ok());

        let ctrl = super::super::get_controller("resync-test-block");
        assert!(ctrl.is_some());
        assert_eq!(ctrl.unwrap().controller_type(), "shell");

        // Cleanup
        super::super::delete_controller("resync-test-block");
    }

    /// Phase 1.3 integration test: write output via handle_append_block_file with a
    /// FileStore, then verify the data is readable back from the store.
    #[test]
    fn test_handle_append_block_file_writes_to_filestore() {
        use crate::backend::storage::filestore::FileStore;
        use std::sync::Arc;

        let broker = mps::Broker::new();
        let fs = Arc::new(FileStore::open_in_memory().expect("open in-memory filestore"));

        let block_id = "test-block-fs";
        let filename = "output";

        // First append — file does not exist yet; handle_append_block_file must create it lazily.
        let line1 = b"line one\n";
        handle_append_block_file(&broker, block_id, filename, line1, Some(&fs), None);

        // Second append
        let line2 = b"line two\n";
        handle_append_block_file(&broker, block_id, filename, line2, Some(&fs), None);

        // Read back from FileStore
        let data = fs.read_file(block_id, filename)
            .expect("read_file ok")
            .expect("data present");

        let text = String::from_utf8(data).expect("valid utf8");
        assert!(text.contains("line one"), "expected 'line one' in {:?}", text);
        assert!(text.contains("line two"), "expected 'line two' in {:?}", text);

        // Also verify total size matches
        let stat = fs.stat(block_id, filename).unwrap().unwrap();
        assert_eq!(stat.size, (line1.len() + line2.len()) as i64);

        // Verify MPS events were also published (broker path still works)
        broker.subscribe(
            "test-route-fs",
            mps::SubscriptionRequest {
                event: mps::EVENT_BLOCK_FILE.to_string(),
                scopes: vec![format!("block:{}", block_id)],
                allscopes: false,
            },
        );
        // Re-publish one more line to confirm broker still receives events alongside filestore
        handle_append_block_file(&broker, block_id, filename, b"line three\n", Some(&fs), None);
        let stat_after = fs.stat(block_id, filename).unwrap().unwrap();
        assert_eq!(stat_after.size, (line1.len() + line2.len() + b"line three\n".len()) as i64);
    }

    /// `append_output_line` writes each line newline-terminated to `output`.
    #[test]
    fn test_append_output_line_newline_terminates_into_output() {
        use crate::backend::storage::filestore::FileStore;
        use std::sync::Arc;

        let broker = mps::Broker::new();
        let fs = Arc::new(FileStore::open_in_memory().expect("open in-memory filestore"));
        let block_id = "test-block-output-line";

        append_output_line(&broker, block_id, r#"{"type":"a"}"#, Some(&fs), None);
        append_output_line(&broker, block_id, r#"{"type":"b"}"#, Some(&fs), None);

        let data = fs
            .read_file(block_id, crate::backend::agent_session::OUTPUT_FILE)
            .expect("read_file ok")
            .expect("data present");
        assert_eq!(String::from_utf8(data).unwrap(), "{\"type\":\"a\"}\n{\"type\":\"b\"}\n");
    }

    /// Helper: parse a zone's `output.tsidx` sidecar into (off, ms) pairs.
    #[cfg(test)]
    fn read_tsidx(fs: &FileStore, zone: &str) -> Vec<(u64, i64)> {
        let raw = fs
            .read_file(zone, crate::backend::agent_session::TSIDX_FILE)
            .unwrap()
            .unwrap();
        String::from_utf8_lossy(&raw)
            .lines()
            .map(|l| {
                let v: serde_json::Value = serde_json::from_str(l).unwrap();
                (v["off"].as_u64().unwrap(), v["ms"].as_i64().unwrap())
            })
            .collect()
    }

    /// §4.4 of SPEC_AGENT_PANE_SESSION_SCOPED_SCROLLBACK_AND_AGENT_HISTORY_VIEW
    /// _2026_08_09.md: agent transcript appends (global_output_zone = Some)
    /// stamp one `{off, ms}` tsidx record per batch, keyed at the batch's
    /// start byte offset.
    #[test]
    fn tsidx_stamped_for_agent_transcript_appends_at_most_once_a_second() {
        use crate::backend::storage::filestore::FileStore;
        use std::sync::Arc;

        let broker = mps::Broker::new();
        let fs = Arc::new(FileStore::open_in_memory().unwrap());
        let block_id = "tsidx-agent-block";
        let line1 = b"{\"a\":1}\n";
        let line2 = b"{\"b\":2}\n";

        // Zone name is irrelevant to the per-channel stamp — only its
        // presence gates it. No global store is installed in this test, so
        // the mirror side is a no-op.
        handle_append_block_file(&broker, block_id, "output", line1, Some(&fs), Some("agent:claude:current"));
        handle_append_block_file(&broker, block_id, "output", line2, Some(&fs), Some("agent:claude:current"));

        // Two batches inside a second share one record (a record costs a rewrite
        // of the sidecar's last part): the first batch's, at its start offset.
        let entries = read_tsidx(&fs, block_id);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, 0);
        assert!(entries[0].1 > 0, "stamp must be a real unix-ms time");
    }

    /// PTY `term` data and non-agent blocks (global_output_zone = None) must
    /// never grow a tsidx sidecar.
    #[test]
    fn tsidx_not_written_without_agent_zone() {
        use crate::backend::storage::filestore::FileStore;
        use std::sync::Arc;

        let broker = mps::Broker::new();
        let fs = Arc::new(FileStore::open_in_memory().unwrap());
        let block_id = "tsidx-term-block";

        handle_append_block_file(&broker, block_id, "term", b"prompt$ ", Some(&fs), None);
        handle_append_block_file(&broker, block_id, "output", b"line\n", Some(&fs), None);

        assert!(fs
            .stat(block_id, crate::backend::agent_session::TSIDX_FILE)
            .unwrap()
            .is_none());
    }

    /// The global-zone mirror stamps its own tsidx, offset-keyed against the
    /// GLOBAL zone's output (which can differ from the per-channel offsets).
    #[test]
    fn tsidx_stamped_by_global_mirror() {
        use crate::backend::storage::filestore::FileStore;
        use std::sync::Arc;

        let gfs = Arc::new(FileStore::open_in_memory().unwrap());
        let zone = "agent:tsidx-mirror:current";
        let line1 = b"{\"a\":1}\n";
        let line2 = b"{\"b\":2}\n";

        mirror_append_to_global(&gfs, zone, line1);
        mirror_append_to_global(&gfs, zone, line2);

        // Both mirrored batches fall inside one second: one record, at the first batch's offset.
        let entries = read_tsidx(&gfs, zone);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, 0);
    }

    /// codex P2 on PR #2508: the tsidx stamp must be the offset the append
    /// ACTUALLY landed at (append_data_at reads size + writes under one
    /// store lock), so interleaved appends can't mislabel a batch.
    #[test]
    fn tsidx_offsets_match_actual_append_positions() {
        use crate::backend::storage::filestore::FileStore;
        use std::sync::Arc;

        let broker = mps::Broker::new();
        let fs = Arc::new(FileStore::open_in_memory().unwrap());
        let block_id = "tsidx-offset-block";
        let lines: [&[u8]; 3] = [b"{\"n\":1}
", b"{\"nn\":22}
", b"{\"nnn\":333}
"];
        for l in lines {
            handle_append_block_file(&broker, block_id, "output", l, Some(&fs), Some("agent:claude:current"));
        }
        // Records are at most one a second, so the three quick batches share
        // the first one; every record that exists names the exact start of a batch.
        let entries = read_tsidx(&fs, block_id);
        assert!(!entries.is_empty() && entries.len() <= 3);
        let mut starts = Vec::new();
        let mut expected = 0u64;
        for l in lines.iter() {
            starts.push(expected);
            expected += l.len() as u64;
        }
        assert_eq!(entries[0].0, 0, "the first batch is stamped");
        for (i, e) in entries.iter().enumerate() {
            assert!(starts.contains(&e.0), "entry {i} offset {} is not the start of a batch", e.0);
        }
        // And the offsets agree with the output file's actual size.
        let stat = fs.stat(block_id, "output").unwrap().unwrap();
        assert_eq!(stat.size as u64, expected);
    }

    /// `persist_user_line` (user-message lines) stamps the
    /// per-channel sidecar too — those lines are transcript content.
    #[test]
    fn tsidx_stamped_by_persist_silent() {
        use crate::backend::storage::filestore::FileStore;
        use std::sync::Arc;

        let fs = Arc::new(FileStore::open_in_memory().unwrap());
        let block_id = "tsidx-silent-block";
        let line = b"{\"type\":\"user_message\"}\n";

        crate::backend::transcript::append::persist_user_line(
            None,
            block_id,
            line,
            Some(&fs),
            Some("agent:claude:current"),
            None,
        );

        let entries = read_tsidx(&fs, block_id);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, 0);
    }

    /// Minimal WpsClient that records every event delivered to it, so tests
    /// can assert on the broadcast payload (not just the FileStore side effect).
    struct RecordingClient {
        events: std::sync::Mutex<Vec<mps::MuxEvent>>,
    }

    impl RecordingClient {
        fn new() -> Self {
            Self { events: std::sync::Mutex::new(Vec::new()) }
        }
    }

    impl mps::WpsClient for Arc<RecordingClient> {
        fn send_event(&self, _route_id: &str, event: mps::MuxEvent) {
            self.events.lock().unwrap().push(event);
        }
    }

    #[test]
    fn test_handle_append_block_file_broadcasts_start_offset() {
        use crate::backend::storage::filestore::FileStore;

        let broker = mps::Broker::new();
        let client = Arc::new(RecordingClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));
        broker.subscribe(
            "test-route-offset",
            mps::SubscriptionRequest {
                event: mps::EVENT_BLOCK_FILE.to_string(),
                scopes: vec!["block:offset-block".to_string()],
                allscopes: false,
            },
        );

        let fs = Arc::new(FileStore::open_in_memory().expect("open in-memory filestore"));
        let block_id = "offset-block";
        let filename = "term";

        // First append — file doesn't exist yet, so the chunk starts at offset 0.
        handle_append_block_file(&broker, block_id, filename, b"hello ", Some(&fs), None);
        // Second append — file now has 6 bytes, so this chunk starts at offset 6.
        handle_append_block_file(&broker, block_id, filename, b"world\n", Some(&fs), None);

        let events = client.events.lock().unwrap();
        assert_eq!(events.len(), 2);
        let offsets: Vec<Option<u64>> = events
            .iter()
            .map(|e| {
                let data: mps::WSFileEventData =
                    serde_json::from_value(e.data.clone().unwrap()).unwrap();
                data.offset
            })
            .collect();
        assert_eq!(offsets, vec![Some(0), Some(6)]);
    }

    #[test]
    fn test_handle_append_block_file_omits_offset_without_filestore() {
        let broker = mps::Broker::new();
        let client = Arc::new(RecordingClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));
        broker.subscribe(
            "test-route-no-fs",
            mps::SubscriptionRequest {
                event: mps::EVENT_BLOCK_FILE.to_string(),
                scopes: vec!["block:no-fs-block".to_string()],
                allscopes: false,
            },
        );

        handle_append_block_file(&broker, "no-fs-block", "term", b"hi", None, None);

        let events = client.events.lock().unwrap();
        assert_eq!(events.len(), 1);
        let data: mps::WSFileEventData =
            serde_json::from_value(events[0].data.clone().unwrap()).unwrap();
        assert_eq!(data.offset, None);
    }

    // ────────────────────────────────────────────────────────────────
    // Cross-channel global transcript mirror
    // ────────────────────────────────────────────────────────────────

    #[test]
    fn mirror_append_to_global_creates_and_appends() {
        use crate::backend::agent_session::OUTPUT_FILE;
        let gfs = Arc::new(FileStore::open_in_memory().expect("global filestore"));
        let zone = "agent:def-mirror-1:current";

        // First append creates the file lazily.
        mirror_append_to_global(&gfs, zone, b"{\"type\":\"user\"}\n");
        // Second append extends it.
        mirror_append_to_global(&gfs, zone, b"{\"type\":\"assistant\"}\n");

        let data = gfs
            .read_file(zone, OUTPUT_FILE)
            .expect("read ok")
            .expect("present");
        let text = String::from_utf8(data).unwrap();
        assert!(text.contains("\"user\""), "got {text:?}");
        assert!(text.contains("\"assistant\""), "got {text:?}");
        // Two NDJSON lines.
        assert_eq!(text.lines().filter(|l| !l.trim().is_empty()).count(), 2);
    }

    #[test]
    fn resolve_global_output_zone_maps_agent_block() {
        let mstore = Arc::new(Store::open_in_memory().expect("mstore"));

        // Agent-anchored block → zone resolved from agentId meta.
        let oid = uuid::Uuid::new_v4().to_string();
        let mut meta = MetaMapType::new();
        meta.insert("view".to_string(), serde_json::json!("agent"));
        meta.insert("agentId".to_string(), serde_json::json!("def-zone-1"));
        let mut block = obj::Block {
            oid: oid.clone(),
            parentoref: String::new(),
            version: 1,
            runtimeopts: None,
            stickers: None,
            meta,
            subblockids: None,
        };
        mstore.insert(&mut block).expect("insert block");

        let some = Some(mstore.clone());
        assert_eq!(
            resolve_global_output_zone(&some, &oid).as_deref(),
            Some("agent:def-zone-1:current"),
        );

        // Unknown block id → None (no crash).
        assert_eq!(resolve_global_output_zone(&some, "no-such-block"), None);
        // No store → None.
        assert_eq!(resolve_global_output_zone(&None, &oid), None);
    }

    // ────────────────────────────────────────────────────────────────
    // extract_agent_events — Phase 1.5 PR 1
    // ────────────────────────────────────────────────────────────────

    use crate::agents::translator::claude::ClaudeTranslator;
    use crate::agents::types::AgentEvent;

    #[test]
    fn extract_agent_events_full_line_translates() {
        let mut t = ClaudeTranslator::new();
        let mut buf: Vec<u8> = Vec::new();
        let line =
            br#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hello"}}}
"#;
        let events = extract_agent_events(&mut buf, line, &mut t);
        assert_eq!(events.len(), 1);
        match &events[0] {
            AgentEvent::AssistantText { delta } => assert_eq!(delta, "hello"),
            other => panic!("expected AssistantText, got {other:?}"),
        }
        // Buffer drained.
        assert!(buf.is_empty());
    }

    #[test]
    fn extract_agent_events_chunked_line_accumulates() {
        // PTY can deliver a single logical line across multiple read()
        // calls. The buffer must accumulate across calls and only emit
        // once the newline arrives.
        let mut t = ClaudeTranslator::new();
        let mut buf: Vec<u8> = Vec::new();
        // First chunk: prefix of the JSON, no newline.
        let events = extract_agent_events(
            &mut buf,
            br#"{"type":"stream_event","event":{"type":"content_"#,
            &mut t,
        );
        assert!(events.is_empty());
        // Second chunk: rest of the JSON + newline.
        let events = extract_agent_events(
            &mut buf,
            br#"block_delta","delta":{"type":"text_delta","text":"hi"}}}
"#,
            &mut t,
        );
        assert_eq!(events.len(), 1);
        match &events[0] {
            AgentEvent::AssistantText { delta } => assert_eq!(delta, "hi"),
            other => panic!("expected AssistantText, got {other:?}"),
        }
    }

    #[test]
    fn extract_agent_events_drops_non_json_lines() {
        // Interactive pane output (ANSI escapes, prompts, blank lines)
        // must not produce events.
        let mut t = ClaudeTranslator::new();
        let mut buf: Vec<u8> = Vec::new();
        let pty_text = b"\x1b[2K\x1b[0;0H> some prompt\n[m\nplain text\n";
        let events = extract_agent_events(&mut buf, pty_text, &mut t);
        assert!(events.is_empty(), "got unexpected events: {events:?}");
        // Buffer drained — only the trailing line (if any) is retained.
        // Here every chunk had a newline at the end, so buf is empty.
        assert!(buf.is_empty());
    }

    #[test]
    fn extract_agent_events_drops_carriage_returns() {
        // PTYs in cooked mode often emit \r\n. Trimming should accept
        // both.
        let mut t = ClaudeTranslator::new();
        let mut buf: Vec<u8> = Vec::new();
        let line = br#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"crlf"}}}
"#;
        // Replace the \n with \r\n.
        let mut bytes: Vec<u8> = line.to_vec();
        let last = bytes.len() - 1;
        bytes.insert(last, b'\r');
        let events = extract_agent_events(&mut buf, &bytes, &mut t);
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn extract_agent_events_drops_malformed_json() {
        // A line that starts with `{` but isn't valid JSON should be
        // silently dropped.
        let mut t = ClaudeTranslator::new();
        let mut buf: Vec<u8> = Vec::new();
        let events = extract_agent_events(&mut buf, b"{not_valid_json\n", &mut t);
        assert!(events.is_empty());
    }

    #[test]
    fn extract_agent_events_resets_oversized_buffer() {
        // A producer that never emits newlines for >1 MiB triggers
        // the buffer reset so memory stays bounded.
        let mut t = ClaudeTranslator::new();
        let mut buf: Vec<u8> = Vec::new();
        let chunk = vec![b'x'; AGENT_LINE_BUFFER_CAP + 1];
        let events = extract_agent_events(&mut buf, &chunk, &mut t);
        assert!(events.is_empty());
        assert!(
            buf.is_empty(),
            "buffer should reset past cap, was {} bytes",
            buf.len()
        );
    }

    #[test]
    fn extract_agent_events_preserves_utf8_across_read_boundary() {
        // Reagent P1 / Codex P2 on PR #833: a multi-byte UTF-8
        // character split across two PTY reads must decode cleanly
        // once the complete line arrives, not lossy-decode each
        // half into U+FFFD.
        //
        // 'こんにちは' = e3 81 93 / e3 82 93 / e3 81 ab / e3 81 a1 / e3 81 af
        // Each char is 3 bytes. Split a line mid-character to verify
        // the buffered-bytes path preserves the codepoint.
        let mut t = ClaudeTranslator::new();
        let mut buf: Vec<u8> = Vec::new();
        let frame = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"こんにちは"}}}
"#;
        let frame_bytes = frame.as_bytes();
        // Split at byte 60 — somewhere inside one of the multi-byte
        // sequences of こんにちは (which starts around byte 75 in the
        // JSON). Use a position that's clearly inside the codepoint
        // run.
        let split = frame_bytes
            .iter()
            .position(|&b| b == 0xe3)
            .expect("expected to find a multi-byte codepoint")
            + 1; // split right after the leading byte (mid-codepoint)
        let (a, b) = frame_bytes.split_at(split);
        let events = extract_agent_events(&mut buf, a, &mut t);
        // First chunk had no newline.
        assert!(events.is_empty());
        let events = extract_agent_events(&mut buf, b, &mut t);
        assert_eq!(events.len(), 1);
        match &events[0] {
            AgentEvent::AssistantText { delta } => {
                assert_eq!(
                    delta, "こんにちは",
                    "UTF-8 must round-trip cleanly across read boundary; got {delta:?}"
                );
                assert!(!delta.contains('\u{FFFD}'), "no replacement chars");
            }
            other => panic!("expected AssistantText, got {other:?}"),
        }
    }

    #[test]
    fn extract_agent_events_two_lines_one_chunk() {
        // PTY can also deliver multiple complete lines in a single
        // read(). Verify they're all processed.
        let mut t = ClaudeTranslator::new();
        let mut buf: Vec<u8> = Vec::new();
        let two_lines = br#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"a"}}}
{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"b"}}}
"#;
        let events = extract_agent_events(&mut buf, two_lines, &mut t);
        assert_eq!(events.len(), 2);
    }

/// Closing a terminal ends its shell by hanging it up, never by typing into it: an interactive shell ignores SIGTERM,
/// so without the hang-up it lived until the SIGKILL backstop, and the only thing that ended it sooner was the
/// newline and end-of-file the dropped pty writer typed, which ran whatever the person had half typed.
#[cfg(unix)]
mod close_never_types {
    use super::super::controller::KILL_GRACE_SECS;
    use super::*;
    use std::os::unix::process::CommandExt as _;
    use tokio::sync::mpsc;
    use std::time::{Duration, Instant};

    /// A process group leader that ignores SIGTERM, as an interactive shell does.
    fn shell_like() -> std::process::Child {
        std::process::Command::new("/bin/sh")
            .args(["-c", "trap '' TERM; sleep 30"])
            .process_group(0)
            .spawn()
            .expect("spawn a shell that ignores SIGTERM")
    }

    /// A shell pane (no command of its own) running `pid`.
    fn controller_holding(block: &str, pid: u32) -> ShellController {
        let ctrl = ShellController::new("shell".into(), "tab-1".into(), block.into(), None, None, None, None, String::new());
        let mut inner = ctrl.inner.lock().unwrap();
        inner.child_pid = Some(pid);
        inner.runs_shell = true;
        drop(inner);
        ctrl
    }

    /// The stand-in shell is up (and has set its trap) before the stop: a child that ended on its own proves nothing.
    async fn still_running(child: &mut std::process::Child) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(matches!(child.try_wait(), Ok(None)), "the stand-in shell ended before the stop");
    }

    /// Waits up to `within` for `child` to end; true when it did.
    async fn ends_within(child: &mut std::process::Child, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        false
    }

    #[tokio::test]
    async fn stop_hangs_up_a_shell_that_ignores_sigterm_well_before_the_sigkill_backstop() {
        let mut child = shell_like();
        let ctrl = controller_holding("close-never-types-stop", child.id());
        still_running(&mut child).await;
        Controller::stop(&ctrl, true, STATUS_DONE).unwrap();
        let ended = ends_within(&mut child, Duration::from_secs(2)).await;
        let _ = child.kill();
        assert!(ended, "stop() must end the shell by hanging it up, not leave it for the {KILL_GRACE_SECS} s SIGKILL");
    }

    #[tokio::test]
    async fn stop_for_replace_hangs_up_a_shell_that_ignores_sigterm_well_before_the_sigkill_backstop() {
        let mut child = shell_like();
        let ctrl = controller_holding("close-never-types-replace", child.id());
        still_running(&mut child).await;
        Controller::stop_for_replace(&ctrl, STATUS_DONE).unwrap();
        let ended = ends_within(&mut child, Duration::from_secs(2)).await;
        let _ = child.kill();
        assert!(ended, "stop_for_replace() must end the shell by hanging it up, not leave it for the SIGKILL");
    }

    /// A pane's own command that cleans up on SIGTERM and keeps the default hang-up action.
    fn command_that_cleans_up(done: &std::path::Path) -> std::process::Child {
        std::process::Command::new("/bin/sh")
            .args(["-c", &format!("trap 'touch \"{}\"; exit 0' TERM; sleep 30 & wait", done.display())])
            .process_group(0)
            .spawn()
            .expect("spawn a command that cleans up on SIGTERM")
    }

    async fn command_pane_cleans_up(block: &str, stop: impl FnOnce(&ShellController)) {
        let dir = tempfile::tempdir().unwrap();
        let done = dir.path().join("cleaned-up");
        let mut child = command_that_cleans_up(&done);
        // A pane with a command of its own: nothing marks it as a shell.
        let ctrl = ShellController::new("cmd".into(), "tab-1".into(), block.into(), None, None, None, None, String::new());
        ctrl.inner.lock().unwrap().child_pid = Some(child.id());
        still_running(&mut child).await;
        stop(&ctrl);
        let ended = ends_within(&mut child, Duration::from_secs(2)).await;
        let _ = child.kill();
        assert!(ended, "the command must end on SIGTERM");
        assert!(done.exists(), "a command pane must get SIGTERM alone, so its cleanup runs; a hang-up killed it first");
    }

    #[tokio::test]
    async fn stop_lets_a_command_pane_clean_up_on_sigterm() {
        command_pane_cleans_up("close-never-types-cmd-stop", |c| Controller::stop(c, true, STATUS_DONE).unwrap()).await;
    }

    #[tokio::test]
    async fn stop_for_replace_lets_a_command_pane_clean_up_on_sigterm() {
        command_pane_cleans_up("close-never-types-cmd-replace", |c| Controller::stop_for_replace(c, STATUS_DONE).unwrap()).await;
    }

    /// The input task ends (the pane closes) while a command is typed but not entered: the line must never run.
    #[tokio::test]
    async fn ending_the_input_task_never_runs_a_half_typed_line() {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        use std::io::Read as _;

        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("marker");
        let pair = native_pty_system()
            .openpty(PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 })
            .unwrap();
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.env("ENV", "/dev/null");
        cmd.env("HOME", dir.path());
        cmd.cwd(dir.path());
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let pid = child.process_id().expect("the shell's pid") as libc::pid_t;
        // The reader holds its own copy of the master, as the pane's reader does, and keeps the shell's output moving.
        let mut reader = pair.master.try_clone_reader().unwrap();
        let drain = std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            while matches!(reader.read(&mut buf), Ok(n) if n > 0) {}
        });
        let writer = pair.master.take_writer().unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        super::super::pty_tasks::spawn_input_task(writer, pair.master, rx);
        tokio::time::sleep(Duration::from_millis(300)).await;
        tx.send(BlockInputUnion {
            input_data: Some(format!("touch {}", marker.display()).into_bytes()),
            sig_name: None,
            term_size: None,
        })
        .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        // The pane closes: its input channel goes, and the input task drops the writer and the master.
        drop(tx);
        tokio::time::sleep(Duration::from_millis(500)).await;
        // stop() then hangs the shell up.
        unsafe { libc::kill(pid, libc::SIGHUP) };
        let ended = tokio::task::spawn_blocking(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = child.try_wait() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            let _ = child.kill();
            false
        })
        .await
        .unwrap();
        let _ = drain.join();
        assert!(!marker.exists(), "closing the pane ran the half-typed `touch` line");
        assert!(ended, "the hang-up must end the shell");
    }
}

/// A terminal restored after quitting inside a full-screen program must not stay in it: the reset goes after the
/// stored output, and nowhere when there is none.
#[test]
fn a_new_process_in_a_pane_with_stored_output_resets_the_terminal_first() {
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    let broker = Arc::new(mps::Broker::new());
    let controller = |block_id: &str| {
        ShellController::new(
            "shell".to_string(),
            "tab-reset".to_string(),
            block_id.to_string(),
            Some(broker.clone()),
            None,
            None,
            Some(fs.clone()),
            String::new(),
        )
    };
    let left_in_vim: &[u8] = b"$ vim a\r\n\x1b[?1049h\x1b[?1002h~";
    super::file_ops::handle_append_block_file(&broker, "reset-old", "term", left_in_vim, Some(&fs), None);
    controller("reset-old").reset_restored_terminal();
    let stored = fs.read_file("reset-old", "term").unwrap().unwrap();
    assert_eq!(stored, [left_in_vim, super::start_io::NEW_PROCESS_RESET].concat());

    controller("reset-new").reset_restored_terminal();
    assert!(fs.read_file("reset-new", "term").unwrap().is_none_or(|data| data.is_empty()), "a new pane gets nothing");
}
