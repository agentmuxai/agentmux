// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Crate-wide test-only helpers shared across `#[cfg(test)]` modules.
//!
//! `ISOLATED_AUTH_ENV_LOCK` guards every test that mutates the process-global
//! `AGENTMUX_INSTANCE_DIR` and related env vars. Before this
//! existed, `registry::paths`, `migrations::runner`, and
//! `migrations::m0011_shared_store_backfill` each declared their own
//! module-local `Mutex<()>` — serializing tests *within* a module but not
//! *across* them. Cargo's default test runner executes all of a crate's
//! tests in one process with many threads, so those three modules' tests
//! could still interleave: one test clears the flag while another (holding
//! only its own module's lock) is mid-assertion on it, producing
//! nondeterministic failures (reagent/codex on PR #2318). Every test that
//! touches these env vars must acquire THIS lock instead of a local one.

pub static ISOLATED_AUTH_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The switch for the tests that open a socket other computers can reach (a listener on every address or on this computer's own,
/// mDNS). Windows Firewall asks the person at the screen about every program that does, and each build of the tests is a new
/// program to it, so a plain run opens none. `AGENTMUX_TEST_NETWORK=1` runs them; CI sets it.
pub const NETWORK_SWITCH: &str = "AGENTMUX_TEST_NETWORK";

/// Whether this run may open such sockets. A test that needs one returns when it may not.
pub fn real_network() -> bool {
    let on = std::env::var(NETWORK_SWITCH).is_ok_and(|v| v == "1");
    if !on {
        eprintln!("skipping: it opens a socket other computers can reach ({NETWORK_SWITCH}=1 runs it)");
    }
    on
}

/// The values some environment variables had, put back when dropped. Take [`ISOLATED_AUTH_ENV_LOCK`] first.
#[cfg(test)]
pub(crate) struct EnvRestore(Vec<(&'static str, Option<std::ffi::OsString>)>);

#[cfg(test)]
impl EnvRestore {
    pub(crate) fn of(keys: &[&'static str]) -> Self {
        Self(keys.iter().map(|k| (*k, std::env::var_os(k))).collect())
    }
}

#[cfg(test)]
impl Drop for EnvRestore {
    fn drop(&mut self) {
        for (key, value) in &self.0 {
            match value {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
    }
}

/// Runs the calling test in a copy of the test program, for a test that changes what the whole process reads (the channel,
/// the cloud gateway) or the control group it is in, or that such a change would break: the tests of one program run side
/// by side. `true` in the shared program, where the copy has run the test and passed, so the caller returns. `false` in
/// the copy, which goes on.
pub fn ran_in_own_process() -> bool {
    const INSIDE: &str = "AGENTMUX_TEST_IN_OWN_PROCESS";
    // The test runner names each test's thread after the test.
    let name = std::thread::current().name().expect("a test's thread").to_string();
    if std::env::var(INSIDE).is_ok_and(|inside| inside == name) {
        return false;
    }
    // Not what another test has set just now.
    let ran = std::process::Command::new(std::env::current_exe().unwrap())
        .args([name.as_str(), "--exact"])
        .env(INSIDE, &name)
        .env_remove("AGENTMUX_CHANNEL")
        .env_remove(crate::muxbus::gateway::ENV_VAR)
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    assert!(ran.status.success() && said.contains("1 passed"), "{name}, in a program of its own:\n{said}");
    true
}

/// From here on no file this program writes grows past `bytes`: a write past it fails half done, as on a full disk. For a copy of
/// the test program that a test starts, never for one that runs other tests.
#[cfg(target_os = "linux")]
pub fn no_file_larger_than(bytes: u64) {
    let limit = libc::rlimit { rlim_cur: bytes, rlim_max: bytes };
    // SAFETY: both calls only change how this process's own later writes end; `limit` lives through the call.
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0, "{}", std::io::Error::last_os_error());
    }
}

static OWN_FOLDER: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
/// How the name of such a folder starts.
const OWN_FOLDER_PREFIX: &str = "agentmux-test-";

/// Gives this test program an AgentMux folder and a home of its own, so that a test that names none never gets the machine's: an
/// AgentMux that runs there holds its locks and changes its files, and a test would write into the person's settings, notes and
/// logins. Each test program calls it before its tests start (`own_folder_test_init.rs`). A folder named from outside stays. All of
/// it is removed when the program ends.
pub fn use_an_own_agentmux_folder() {
    // A test of the person's real keychain is run by hand, and macOS finds the keychain through the home.
    let own_home = !crate::identity::secret_store::stand_in::real_is_asked_for();
    if !own_home {
        name_the_home(dirs::home_dir());
    }
    // A copy of a test program that a test starts keeps its parent's, which goes with the parent: the copy may be killed.
    let parents = std::env::var_os("AGENTMUX_DATA_HOME").is_some_and(|f| std::path::Path::new(&f).file_name().is_some_and(|n| n.to_string_lossy().starts_with(OWN_FOLDER_PREFIX)));
    if parents {
        if own_home {
            name_the_home(std::env::var_os("HOME").map(std::path::PathBuf::from));
        }
        return;
    }
    let named = |var: &str| std::env::var_os(var).is_some_and(|v| !v.is_empty());
    let own_root = !named("AGENTMUX_HOME_OVERRIDE") && !named("AGENTMUX_DATA_HOME");
    // What the AgentMux this runs in tells its agents: where it answers, its logs, and the account's folder.
    for var in ["AGENTMUX_LOCAL_URL", "AGENTMUX_AUTH_KEY", "AGENTMUX_AGENT_TOKEN", "AGENTMUX_LOG_DIR", "CLAUDE_CONFIG_DIR", "CODEX_HOME"] {
        std::env::remove_var(var);
    }
    if !own_root && !own_home {
        return;
    }
    let started = agentmux_common::time::now_ms();
    let folder = OWN_FOLDER.get_or_init(|| std::env::temp_dir().join(format!("{OWN_FOLDER_PREFIX}{}-{started}", std::process::id())));
    extern "C" {
        fn atexit(at_exit: extern "C" fn()) -> std::ffi::c_int;
    }
    extern "C" fn remove() {
        if let Some(folder) = OWN_FOLDER.get() {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
    unsafe { atexit(remove) };
    if own_root {
        std::env::set_var("AGENTMUX_DATA_HOME", folder);
    }
    if own_home {
        use_an_own_home(&folder.join("home"));
    }
}

/// Where this test program's home is, for all that asks `agentmux_common::home`. Windows answers for the account, whatever a variable
/// says.
fn name_the_home(home: Option<std::path::PathBuf>) {
    if let Some(home) = home {
        agentmux_common::home::name_for_tests(&home).for_all_tests();
    }
}

fn use_an_own_home(home: &std::path::Path) {
    // Rust's own tools keep their place in the real home, for a test that builds something.
    for (var, dir) in [("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")] {
        let real = dirs::home_dir().map(|h| h.join(dir)).filter(|d| d.is_dir());
        if let (None, Some(real)) = (std::env::var_os(var), real) {
            std::env::set_var(var, real);
        }
    }
    std::fs::create_dir_all(home).expect("a home for the tests");
    // As the system names it: on macOS the temp folder is behind a link, and on Windows it may be spelled in its short form.
    let home = home.canonicalize().expect("the home just made");
    let home = std::path::PathBuf::from(crate::backend::fs_ops::platform::display_path(&home));
    std::env::set_var("HOME", &home);
    if cfg!(windows) {
        std::env::set_var("USERPROFILE", &home);
    }
    name_the_home(Some(home));
    for var in ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"] {
        std::env::remove_var(var);
    }
}

/// A `WpsClient` that records every event it's sent, for tests asserting a
/// `Broker::publish` call actually fired (and with what event name/scopes) —
/// e.g. the `agent:memory:changed:{agent_id}` events
/// SPEC_ARMORY_REACTIVE_UPDATES_2026_09_02.md added across
/// `native_memory_handlers.rs`, `memory/native_drift.rs`, and
/// `app_api::mod`. `mps.rs`'s own test module has an equivalent `TestClient`,
/// but it's private to that file — this is the shared, crate-visible
/// version for every OTHER module's tests, rather than three private copies.
#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
pub struct RecordingWpsClient {
    events: std::sync::Mutex<Vec<(String, crate::backend::mps::MuxEvent)>>,
}

#[cfg(any(test, feature = "test-support"))]
impl RecordingWpsClient {
    pub fn received_events(&self) -> Vec<(String, crate::backend::mps::MuxEvent)> {
        self.events.lock().unwrap().clone()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl crate::backend::mps::WpsClient for std::sync::Arc<RecordingWpsClient> {
    fn send_event(&self, route_id: &str, event: crate::backend::mps::MuxEvent) {
        self.events.lock().unwrap().push((route_id.to_string(), event));
    }
}

/// Build a `Broker` already subscribed (all scopes) to `event_type` under a
/// fixed `"test-route"` route id, with a fresh `RecordingWpsClient` wired in
/// as its client — the minimum setup every `agent:memory:changed:*` publish
/// test needs, so each call site's test isn't re-deriving the same six lines.
#[cfg(any(test, feature = "test-support"))]
pub fn broker_recording(event_type: &str) -> (crate::backend::mps::Broker, std::sync::Arc<RecordingWpsClient>) {
    let broker = crate::backend::mps::Broker::new();
    let client = std::sync::Arc::new(RecordingWpsClient::default());
    broker.set_client(Box::new(std::sync::Arc::clone(&client)));
    broker.subscribe(
        "test-route",
        crate::backend::mps::SubscriptionRequest {
            event: event_type.to_string(),
            scopes: vec![],
            allscopes: true,
        },
    );
    (broker, client)
}

/// The pieces of a test server that the core modules' own tests build on: a store carrying both
/// schemas with the first workspace seeded, a file store, the event bus and the broker. A core
/// test takes this and no more, so it does not name `server::AppState`, which belongs to the
/// layer above; `server::tests::test_state` is built from the same parts.
#[cfg(any(test, feature = "test-support"))]
pub struct CoreParts {
    pub mstore: std::sync::Arc<crate::backend::storage::store::Store>,
    pub filestore: std::sync::Arc<crate::backend::storage::filestore::FileStore>,
    pub event_bus: std::sync::Arc<crate::backend::eventbus::EventBus>,
    pub broker: std::sync::Arc<crate::backend::mps::Broker>,
    /// The reducer's state, empty: what `dispatch` runs commands against.
    pub srv_state: std::sync::Arc<tokio::sync::Mutex<crate::state::State>>,
}

#[cfg(any(test, feature = "test-support"))]
impl CoreParts {
    /// Run a command through the reducer and persist what it emitted to the store, as a handler does:
    /// how a core test makes a workspace, a tab or a pane the way the app does.
    pub(crate) async fn dispatch_apply(&self, cmd: agentmux_common::ipc::Command) -> Vec<agentmux_common::ipc::Event> {
        let events = {
            let mut state = self.srv_state.lock().await;
            crate::reducer::update(&mut state, cmd, &crate::reducer::Ctx::new(None))
        };
        for event in &events {
            crate::persist_subscriber::apply_event_to_mstore(event, &self.mstore).unwrap();
        }
        events
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn core_parts() -> CoreParts {
    use std::sync::Arc;
    let mstore = Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    // This one store backs mstore/id_store/identity_store below, so it has to
    // carry BOTH schemas. Without the identity schema, any handler touching a
    // table that lives only in the global identity store (`db_work_queue`)
    // failed with a bare "no such table" 500 in tests while being perfectly
    // correct in production. Additive and idempotent — every statement in that
    // schema is CREATE ... IF NOT EXISTS.
    mstore.apply_identity_schema_for_tests().unwrap();
    let filestore = Arc::new(crate::backend::storage::filestore::FileStore::open_in_memory().unwrap());
    let event_bus = Arc::new(crate::backend::eventbus::EventBus::new());
    let broker = Arc::new(crate::backend::mps::Broker::new());
    // Bootstrap initial data
    crate::backend::wcore::ensure_initial_data(&mstore).unwrap();
    let srv_state = Arc::new(tokio::sync::Mutex::new(crate::state::State::default()));
    CoreParts { mstore, filestore, event_bus, broker, srv_state }
}

/// The two packages that make up the server, as directories: this core (`crates/srv-core`) and the
/// server layer (`crates/srv`). A test that checks a rule over every source file of the server walks
/// both; a file's path is taken from its own package, as it was when one package held everything.
pub fn server_package_dirs() -> [std::path::PathBuf; 2] {
    let core = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let layer = core.join("..").join("srv");
    [core, layer]
}

/// The `src` directory of each package of the server (see [`server_package_dirs`]).
pub fn server_src_roots() -> [std::path::PathBuf; 2] {
    server_package_dirs().map(|dir| dir.join("src"))
}

/// The fake App Server test binary (`tests/fixtures/fake_app_server.rs`),
/// compiled once per source content and reused across test runs. It used to
/// be built into a fresh temp dir that was deliberately leaked every run —
/// 4.4 MB each, gigabytes of `/tmp` on a machine where many agents run the
/// srv tests.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn fake_app_server_binary() -> &'static std::path::PathBuf {
    static BINARY: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    BINARY.get_or_init(|| {
        use sha2::{Digest, Sha256};
        let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("fake_app_server.rs");
        let code = std::fs::read(&source).expect("read fake App Server source");
        let hash = hex::encode(Sha256::digest(&code));
        let dir = std::env::temp_dir().join(format!("agentmux-test-fake-app-server-{}", &hash[..16]));
        let mut binary = dir.join("fake-app-server");
        if cfg!(windows) {
            binary.set_extension("exe");
        }
        if binary.is_file() {
            return binary;
        }
        std::fs::create_dir_all(&dir).expect("create fake server build dir");
        // One process compiles at a time. Under nextest every test is its own process, and the
        // ones that need this binary start together: without the lock each compiles it, and on
        // Windows their linkers collide on the shared pdb server (LNK1201), failing a test that
        // is not about linking. The ones that waited find the binary in place.
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(".build.lock"))
            .expect("open fake server build lock");
        lock.lock().expect("lock the fake server build");
        if binary.is_file() {
            return binary;
        }
        // Build to a unique name and rename into place, so concurrent test
        // processes never run a half-written binary.
        let partial = dir.join(format!(".build-{}", uuid::Uuid::new_v4().simple()));
        let output = std::process::Command::new("rustc")
            .arg("--edition=2021")
            .arg(&source)
            .arg("-o")
            .arg(&partial)
            .output()
            .expect("run rustc for fake App Server");
        assert!(
            output.status.success(),
            "fake App Server compilation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        // A failed rename is fine only if another process put its build in
        // place first (Windows won't rename over an existing file).
        if let Err(e) = std::fs::rename(&partial, &binary) {
            let _ = std::fs::remove_file(&partial);
            assert!(binary.is_file(), "install fake App Server binary at {}: {e}", binary.display());
        }
        binary
    })
}

/// Keeps a second subscriber, one that wants nothing, registered for the rest of the process. While `tracing` knows
/// only one, it decides whether a log line is wanted from the default subscriber of the thread that reaches the line
/// first, and keeps that answer for every thread: a test on a thread with none then switches the line off for the one
/// that captures it. With two, it asks every registered subscriber.
fn ask_every_subscriber_about_a_log_line() {
    static SECOND: std::sync::OnceLock<tracing::Dispatch> = std::sync::OnceLock::new();
    SECOND.get_or_init(|| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()));
}

/// Runs `f` with every tracing event, down to trace, written to a string, and returns it: for tests that a marker
/// string never reaches the log. What tests on other threads log at the same time does not change it.
pub fn captured_log(f: impl FnOnce()) -> String {
    use std::sync::{Arc, Mutex};
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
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
    ask_every_subscriber_about_a_log_line();
    let out = Capture::default();
    let subscriber = tracing_subscriber::fmt().with_writer(out.clone()).with_ansi(false).with_max_level(tracing::Level::TRACE).finish();
    tracing::subscriber::with_default(subscriber, f);
    let bytes = out.0.lock().unwrap().clone();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::captured_log;

    #[test]
    fn a_line_first_reached_on_a_thread_that_captures_nothing_is_still_captured() {
        fn line() {
            tracing::info!("reached by both threads");
        }
        let log = captured_log(|| {
            std::thread::spawn(line).join().unwrap();
            line();
        });
        assert_eq!(log.matches("reached by both threads").count(), 1, "{log}");
    }
}
