// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `watch` and `eval` against the real browser engine (docs/specs/SPEC_BROWSER_PANE_SCRIPTS_TO_DEBUG_A_PAGE_2026_12_26.md
//! §10). What they promise rests on the engine: that a reading script is stopped at the first thing that would change or send
//! something, and that a script's place can be named without pausing the page. So this runs the host's own code in the CEF runtime
//! AgentMux ships, on made-up pages served here, and fails when one line of `cases` doesn't hold. CI runs it on every change of
//! the runtime or of this code (`examples/look_check.rs`, `scripts/browser-look-check.sh`).
//!
//! One browser with no window; its pages are drawn off screen.

mod cases;
mod site;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use cef::*;

use crate::reducer::HostCommand;
use crate::state::{AppState, BrowserKind};

const PANE: &str = "look-check";
const SIZE: (i32, i32) = (1000, 700);
/// How long the cases may take, and when the program ends whatever happens. They take about 70 seconds, and 90 on a CI runner.
const CASES: Duration = Duration::from_secs(200);
const AT_LATEST: Duration = Duration::from_secs(215);

wrap_app! {
    struct CheckApp;

    impl App {
        fn on_before_command_line_processing(&self, _process_type: Option<&CefString>, command_line: Option<&mut CommandLine>) {
            let Some(line) = command_line else { return };
            for switch in ["use-mock-keychain", "disable-gpu", "disable-gpu-compositing", "no-first-run", "disable-component-update"] {
                line.append_switch(Some(&CefString::from(switch)));
            }
            line.append_switch_with_value(Some(&CefString::from("password-store")), Some(&CefString::from("basic")));
            // No window is opened, so no display is needed: a CI runner has none.
            #[cfg(target_os = "linux")]
            line.append_switch_with_value(Some(&CefString::from("ozone-platform")), Some(&CefString::from("headless")));
        }
    }
}

wrap_client! {
    struct CheckClient;

    impl Client {
        fn render_handler(&self) -> Option<RenderHandler> {
            Some(CheckRender::new())
        }
    }
}

wrap_render_handler! {
    struct CheckRender;

    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
            if let Some(r) = rect {
                *r = Rect { x: 0, y: 0, width: SIZE.0, height: SIZE.1 };
            }
        }
    }
}

wrap_task! {
    struct Open {
        state: Arc<AppState>,
        opened: Arc<OnceLock<bool>>,
    }

    impl Task {
        fn execute(&self) {
            let _ = self.opened.set(open(&self.state));
        }
    }
}

/// Open the one browser and register it as a pane, as a real one is. On the UI thread.
fn open(state: &AppState) -> bool {
    let info = WindowInfo { bounds: Rect { x: 0, y: 0, width: SIZE.0, height: SIZE.1 }, ..Default::default() }.set_as_windowless(Default::default());
    let settings = BrowserSettings { windowless_frame_rate: 60, ..Default::default() };
    let url = CefString::from("about:blank");
    let Some(browser) = browser_host_create_browser_sync(Some(&info), Some(&mut CheckClient::new()), Some(&url), Some(&settings), None, None) else {
        return false;
    };
    state.host_dispatch(HostCommand::TryRegisterBrowserPaneLive { block_id: PANE.to_string(), pending: None });
    let Some(label) = state.live_browser_pane_label(PANE) else { return false };
    let kind = BrowserKind::Pane { block_id: PANE.to_string() };
    state.host_dispatch(HostCommand::RegisterBrowser { label, browser, kind, registered_at: std::time::Instant::now() });
    true
}

wrap_task! {
    struct Quit;

    impl Task {
        fn execute(&self) {
            quit_message_loop();
        }
    }
}

/// The dirs CEF's own files are in: `AGENTMUX_LOOK_CHECK_CEF`, the runtime under test.
fn runtime_dir() -> String {
    std::env::var("AGENTMUX_LOOK_CHECK_CEF").expect("AGENTMUX_LOOK_CHECK_CEF names the CEF runtime's folder (scripts/browser-look-check.sh sets it)")
}

/// End now. The browser's threads still run, so nothing of the engine's own is taken down under them.
fn end(code: i32) -> ! {
    #[cfg(unix)]
    unsafe { libc::_exit(code) }
    #[cfg(not(unix))]
    std::process::exit(code)
}

/// Run every case; the process's exit code.
pub fn run() -> i32 {
    #[cfg(target_os = "macos")]
    let _library = {
        let loader = library_loader::LibraryLoader::new(&std::env::current_exe().unwrap(), false);
        assert!(loader.load(), "the CEF framework isn't at ../Frameworks");
        loader
    };
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = args::Args::new();
    if std::env::args().any(|a| a.starts_with("--type=")) {
        return execute_process(Some(args.as_main_args()), Some(&mut CheckApp::new()), std::ptr::null_mut());
    }
    // As the host does: AppKit has no answer to some of what CEF asks the application object.
    #[cfg(target_os = "macos")]
    unsafe { crate::macos_compat::patch_nsapp_unrecognized_selector() };
    std::thread::spawn(|| {
        std::thread::sleep(AT_LATEST);
        eprintln!("look check: not done after {} seconds", AT_LATEST.as_secs());
        end(3);
    });
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let home = std::env::temp_dir().join(format!("agentmux-look-check-{}", std::process::id()));
    let path = |p: &std::path::Path| CefString::from(p.to_string_lossy().as_ref());
    let cef_dir = std::path::PathBuf::from(runtime_dir());
    let settings = Settings {
        no_sandbox: 1,
        windowless_rendering_enabled: 1,
        root_cache_path: path(&home),
        #[cfg(not(target_os = "macos"))]
        resources_dir_path: path(&cef_dir),
        #[cfg(not(target_os = "macos"))]
        locales_dir_path: path(&cef_dir.join("locales")),
        #[cfg(target_os = "macos")]
        framework_dir_path: path(&cef_dir.join("Chromium Embedded Framework.framework")),
        browser_subprocess_path: path(&std::env::current_exe().unwrap()),
        log_severity: LogSeverity::ERROR,
        ..Default::default()
    };
    if initialize(Some(args.as_main_args()), Some(&settings), Some(&mut CheckApp::new()), std::ptr::null_mut()) != 1 {
        eprintln!("look check: CEF didn't start (exit code {})", get_exit_code());
        return 2;
    }
    let state = Arc::new(AppState::default());
    let opened = Arc::new(OnceLock::new());
    post_task(ThreadId::UI, Some(&mut Open::new(state.clone(), opened.clone())));
    let failed = Arc::new(Mutex::new(None));
    let out = failed.clone();
    runtime.spawn(async move {
        // A check that hangs must fail, not hold the job.
        let all = async {
            while opened.get().is_none() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            match opened.get() {
                Some(true) => tokio::spawn(cases::all(state)).await.unwrap_or_else(|e| vec![format!("the check itself broke: {e}")]),
                _ => vec!["no browser could be opened".to_string()],
            }
        };
        let failures = tokio::time::timeout(CASES, all).await.unwrap_or_else(|_| vec![format!("the cases were not done after {} seconds", CASES.as_secs())]);
        *out.lock().unwrap() = Some(failures);
        post_task(ThreadId::UI, Some(&mut Quit::new()));
    });
    run_message_loop();
    let failures = failed.lock().unwrap().take().unwrap_or_else(|| vec!["the browser ended before the check did".to_string()]);
    for f in &failures {
        eprintln!("FAILED  {f}");
    }
    eprintln!("look check: {}", if failures.is_empty() { "all passed".to_string() } else { format!("{} failed", failures.len()) });
    let _ = std::fs::remove_dir_all(&home);
    // The browser is still open: CEF's own shutdown would wait for it.
    end(i32::from(!failures.is_empty()))
}
