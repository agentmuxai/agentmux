// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Split out of the single-file bootstrap module unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.3).

/// The `log` -> `tracing` bridge, with one rule of its own: the network library's (`mdns-sd`) records are taken from
/// WARN up only. Held here, ahead of the subscriber, so no `RUST_LOG` changes it.
struct LogBridge(tracing_log::LogTracer);

impl log::Log for LogBridge {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        let of_network_library = metadata.target().split("::").next() == Some("mdns_sd");
        !(of_network_library && metadata.level() > log::Level::Warn) && self.0.enabled(metadata)
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            self.0.log(record);
        }
    }

    fn flush(&self) {}
}

/// Route `log` crate records into `tracing`, at info and above (`mdns-sd`: warnings and errors, see [`LogBridge`]).
///
/// The subscriber is built by hand (`registry()...set_global_default`), which does
/// not install the `log` -> `tracing` bridge that `.init()` would. So every record
/// from a dependency that logs through the `log` crate was dropped, at every level:
/// `mdns-sd` included, whose `error!("bind a socket to {}: {}. Skipped.")` is exactly
/// what was missing when an instance could hear its peers and not be heard
/// (Atrium, 2026-10-02), and which cost several cloud round trips to find by hand.
///
/// The cap is `Info`: the `log` macros skip anything above it before formatting, so
/// the chatty `debug!`/`trace!` records of `mdns-sd`, `hyper` and friends cost
/// nothing, and the `EnvFilter` below still decides what is written. Returns whether
/// the bridge was installed (it is not if another `log` logger already is).
pub(crate) fn install_log_bridge() -> bool {
    let installed = log::set_boxed_logger(Box::new(LogBridge(tracing_log::LogTracer::new()))).is_ok();
    if installed {
        log::set_max_level(log::LevelFilter::Info);
    }
    installed
}

/// What is written when `RUST_LOG` doesn't say.
const DEFAULT_FILTER: &str = "agentmuxsrv=info,info";

/// The server's log: a JSON line in the file and a readable one on stderr, both behind `filter`.
fn server_subscriber<W>(filter: tracing_subscriber::EnvFilter, file: W) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    use tracing_subscriber::{fmt, layer::SubscriberExt};

    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().json().with_writer(file).with_target(true).with_thread_ids(true))
        .with(fmt::layer().with_writer(std::io::stderr).with_ansi(true))
}

/// Initialize tracing with dual output: JSON rolling file + human-readable stderr.
/// Returns a guard that must be held for the lifetime of the app to ensure log flushing.
pub fn init_logging() -> tracing_appender::non_blocking::WorkerGuard {
    use tracing_subscriber::EnvFilter;

    // Prefer AGENTMUX_LOG_DIR (set by the launcher, per-instance-scoped —
    // agentmux-common::DataPaths::to_env_vars) so srv's log file lands in the
    // SAME per-channel directory agentmux-cef's host log already uses, and
    // the same directory the shell-integration pointer lookups
    // (bash.sh/zsh.sh/fish.fish/pwsh.ps1's `$AGENTMUX_LOG_DIR/current-<target>-
    // v<version>.path`) already assume both host AND srv write into. Before
    // this, srv unconditionally wrote to the SHARED ~/.agentmux/logs/ root
    // regardless of channel — every instance at the same version interleaved
    // into one file, with no way to attribute a line back to its instance
    // (see docs/reports/REPORT_MUXSPECT_MUXLOG_CROSS_CHANNEL_INSPECTION_2026_08_22.md
    // §2.2-2.3). Read inline (not via DataPaths::from_env(), which requires
    // several other vars to all be present) to match this file's existing
    // lightweight-env-var-read style for a single value (see the
    // AGENTMUX_CHANNEL/AGENTMUX_HOME_OVERRIDE reads below) and to keep
    // working the same as before when AGENTMUX_LOG_DIR isn't set (a
    // standalone/no-launcher run).
    // Version is embedded in the filename for side-by-side coexistence.
    let version = env!("CARGO_PKG_VERSION");
    let log_dir = std::env::var_os("AGENTMUX_LOG_DIR")
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            // The same root as the data (`AGENTMUX_HOME_OVERRIDE` first), so a
            // run under a home override doesn't log into the real home.
            agentmux_common::data_paths::agentmux_root()
                .unwrap_or_else(|_| agentmux_common::home::dir().unwrap_or_default().join(".agentmux"))
                .join("logs")
        });
    let _ = std::fs::create_dir_all(&log_dir);

    // Delete log files older than 7 days to prevent unbounded growth.
    agentmux_common::log_retention::cleanup_old_logs(&log_dir, 7);

    // Rolling daily log file with JSON structured output
    let log_prefix = format!("agentmuxsrv-v{}.log", version);
    let file_appender = tracing_appender::rolling::daily(&log_dir, &log_prefix);
    let (non_blocking_file, guard) = tracing_appender::non_blocking(file_appender);

    // Write pointer to current log file for zero-lookup agent discovery.
    // Version-qualified name so multi-instance doesn't clobber pointers.
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let current_filename = format!("{}.{}", log_prefix, today);
    let pointer_name = format!("current-srv-v{}.path", version);
    let _ = std::fs::write(log_dir.join(&pointer_name), &current_filename);

    // Spawn a background thread to refresh the pointer on UTC date rollover.
    // tracing_appender::rolling::daily creates a new file at midnight UTC.
    {
        let log_dir = log_dir.clone();
        let log_prefix = log_prefix.clone();
        let pointer_name = pointer_name.clone();
        std::thread::Builder::new()
            .name("srv-log-pointer".into())
            .spawn(move || {
                let mut last_date = chrono::Utc::now().format("%Y-%m-%d").to_string();
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(60));
                    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
                    if last_date != today {
                        last_date = today.clone();
                        let filename = format!("{}.{}", log_prefix, today);
                        let _ = std::fs::write(log_dir.join(&pointer_name), &filename);
                    }
                }
            })
            .ok();
    }

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));
    let subscriber = server_subscriber(filter, non_blocking_file);

    install_log_bridge();
    tracing::subscriber::set_global_default(subscriber).ok();

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH, filter = %std::env::var("RUST_LOG").unwrap_or_else(|_| "default".to_string()),
        log_dir = %log_dir.display(),
        "agentmuxsrv starting"
    );

    guard
}

/// How long after boot the cached login-shell PATH is re-checked. Long enough
/// that the shell spawn (1-2 s of CPU with oh-my-zsh/conda/nvm) doesn't compete
/// with the window loading.
#[cfg(unix)]
const LOGIN_PATH_REFRESH_DELAY: std::time::Duration = std::time::Duration::from_secs(15);

/// Step 1b: PATH enrichment for a GUI launch. Every Finder/Dock launch gets
/// launchd's stripped PATH (the launcher spawns srv with it), so this runs on
/// every macOS launch, not only on dev paths, and it runs before ESTART: the
/// window can't start until it is done. An interactive login shell costs 1-2 s,
/// so the result is cached in the shared dir and reused while the shell's
/// startup files are unchanged, then re-checked in the background. See
/// SPEC_TOOLCHAIN_MANAGER_2026-06-15 §3.1.
pub fn enrich_path() {
    let inherited = std::env::var("PATH").unwrap_or_default();
    let cache_file = std::env::var_os("AGENTMUX_SHARED_DIR")
        .map(|d| std::path::PathBuf::from(d).join("cache").join("login-path.json"));
    let outcome = agentmux_common::enrich_current_process_path_cached(cache_file.as_deref());
    if outcome.source != agentmux_common::PathSource::Inherited {
        // Record the source for the Toolchain modal (the host sets this when it
        // spawns the srv; on a direct launch we set it here after enriching).
        std::env::set_var("AGENTMUX_PATH_SOURCE", outcome.source.as_str());
        tracing::info!(
            source = outcome.source.as_str(),
            cached = outcome.from_cache,
            "Enriched srv PATH on direct launch (stripped PATH detected)"
        );
    }

    // Refresh after every cache hit, including one that added nothing: a
    // cached "nothing to add" must still be able to notice a tool directory
    // the user's setup gains later through a file the fingerprint can't see.

    #[cfg(unix)]
    if let (true, Some(cache_file)) = (outcome.from_cache, cache_file) {
        std::thread::spawn(move || {
            std::thread::sleep(LOGIN_PATH_REFRESH_DELAY);
            let current = std::env::var("PATH").unwrap_or_default();
            if agentmux_common::refresh_login_path_cache(&cache_file, &inherited, &current).is_some() {
                // A file the fingerprint can't see changed (a sourced plugin,
                // nvm's default alias). The cache now holds the fresh value for
                // the next launch. It is deliberately not applied to this
                // process: other threads are running by now, and `set_var`
                // can race C code reading the environment (libc `getenv`).
                tracing::info!(
                    "login-shell PATH changed since the cached copy; the next launch uses the fresh one"
                );
            }
        });
    }
    #[cfg(not(unix))]
    let _ = inherited;
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);

    impl Write for Capture {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Capture {
        type Writer = Capture;
        fn make_writer(&'a self) -> Capture {
            self.clone()
        }
    }

    /// The bridge is one per process; every test here shares the one installed.
    fn bridge() -> bool {
        static OURS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *OURS.get_or_init(super::install_log_bridge)
    }

    /// What reaches the log file of `emit`, through the subscriber the server builds, with `filter`.
    fn written(filter: &str, emit: impl FnOnce()) -> String {
        let out = Capture::default();
        let filter = tracing_subscriber::EnvFilter::new(filter);
        tracing::subscriber::with_default(super::server_subscriber(filter, out.clone()), emit);
        let bytes = out.0.lock().unwrap().clone();
        String::from_utf8(bytes).unwrap()
    }

    /// The network library's own info lines are left out, also when `RUST_LOG` asks for more.
    #[test]
    fn the_network_librarys_info_lines_are_left_out() {
        if !bridge() {
            eprintln!("skipped: a log logger is already installed in this process");
            return;
        }
        for filter in [super::DEFAULT_FILTER, "debug", "trace", "info,mdns_sd=trace", "info,mdns_sd::service_daemon=trace"] {
            let text = written(filter, || {
                log::info!(target: "mdns_sd::service_daemon", "register service {}", "made-up-value");
                log::info!(target: "mdns_sd", "made-up line at the root");
                log::warn!(target: "mdns_sd::service_daemon", "a made-up warning");
                log::error!(target: "mdns_sd::service_info", "a made-up error");
                log::info!(target: "mdns_sdx", "another library's line");
                tracing::info!("our own line");
            });
            assert!(!text.contains("register service") && !text.contains("made-up-value"), "{filter}: {text:?}");
            assert!(!text.contains("made-up line at the root"), "{filter}: {text:?}");
            for kept in ["a made-up warning", "a made-up error", "another library's line", "our own line"] {
                assert!(text.contains(kept), "{filter}: {kept:?} must be written: {text:?}");
            }
        }
    }

    /// The failure this exists for: a `log::error!` from `mdns-sd` must reach the srv
    /// log. Before the bridge it was dropped without a trace.
    #[test]
    fn a_log_crate_error_from_mdns_sd_reaches_tracing_but_debug_noise_does_not() {
        if !bridge() {
            // Another `log` logger is already installed in this test process, so the
            // bridge cannot be exercised here; production has none before this runs.
            eprintln!("skipped: a log logger is already installed in this process");
            return;
        }
        let out = Capture::default();
        let subscriber = tracing_subscriber::fmt().with_writer(out.clone()).with_max_level(tracing::Level::INFO).finish();
        tracing::subscriber::with_default(subscriber, || {
            log::error!(target: "mdns_sd::service_daemon", "bind a socket to 198.51.100.23: socket bind to 0.0.0.0:5353 failed. Skipped.");
            log::debug!(target: "mdns_sd::service_daemon", "send outgoing query: 1 questions");
        });
        let text = String::from_utf8(out.0.lock().unwrap().clone()).unwrap();
        assert!(text.contains("bind a socket to 198.51.100.23"), "the error must be logged: {text:?}");
        assert!(text.contains("mdns_sd"), "and attributed to its crate: {text:?}");
        assert!(!text.contains("send outgoing query"), "debug stays out (the bridge caps at info): {text:?}");
    }
}
