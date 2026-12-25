// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The server-side Chromium: found, started once with a profile of its own and a CDP pipe, shared by
//! the panes, and stopped when the last pane has been gone a while.
//! docs/specs/SPEC_STREAMED_BROWSER_PANE_DEMO_2026_11_15.md §2 and §3.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use super::cdp::Cdp;

/// At most this many panes at once: a CPU budget, not a memory one (report finding 4).
pub const MAX_PANES: usize = 4;
/// How long Chromium is kept after its last pane closed.
const IDLE_STOP: Duration = Duration::from_secs(60);
/// `1` in the environment asks `--no-sandbox` (the demo only).
pub const NO_SANDBOX_ENV: &str = "AGENTMUX_STREAMED_BROWSER_NO_SANDBOX";
/// A path to the Chromium binary, when it is not on the PATH under a usual name.
pub const BINARY_ENV: &str = "AGENTMUX_STREAMED_BROWSER_BIN";
const USUAL_NAMES: &[&str] = &["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "chrome"];

/// The Chromium arguments: headless, its own profile, its pipe, nothing it does not need, and the one way out it
/// has: the address proxy on `proxy_port` (`address_proxy`). Every connection goes through it, names are resolved
/// by it (a local lookup is made to fail), and no route around it is left: no QUIC (UDP), no WebRTC over UDP
/// that is not proxied, no DNS prefetch.
pub fn args(profile: &Path, no_sandbox: bool, proxy_port: u16) -> Vec<String> {
    let mut a = vec![
        "--headless=new".to_string(),
        "--remote-debugging-pipe".to_string(),
        format!("--user-data-dir={}", profile.display()),
        format!("--proxy-server=socks5://127.0.0.1:{proxy_port}"),
        // The loopback addresses are proxied too (the proxy decides which loopback ports a page may reach).
        "--proxy-bypass-list=<-loopback>".to_string(),
        // Every name is unresolvable inside Chromium (the proxy resolves); the proxy's own address is a literal.
        "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1".to_string(),
        "--disable-quic".to_string(),
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_string(),
        "--dns-prefetch-disable".to_string(),
        "--disable-gpu".to_string(),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--disable-extensions".to_string(),
        "--disable-background-networking".to_string(),
        "--disable-sync".to_string(),
        "--disable-default-apps".to_string(),
        "--mute-audio".to_string(),
        "--hide-scrollbars".to_string(),
        "about:blank".to_string(),
    ];
    if no_sandbox {
        a.insert(1, "--no-sandbox".to_string());
    }
    a
}

/// The environment variables Chromium gets, and nothing else: it opens pages from the web, so it gets none of
/// srv's own (the key, the local address) and none of the platform's (cloud credentials, injected secrets).
const ENV_KEEP: &[&str] = &["PATH", "HOME", "USER", "LOGNAME", "LANG", "LANGUAGE", "LC_ALL", "LC_CTYPE", "TZ", "TMPDIR", "FONTCONFIG_FILE", "FONTCONFIG_PATH"];

/// `vars` cut down to the ones Chromium may have.
pub fn allowed_env(vars: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    vars.into_iter().filter(|(k, _)| ENV_KEEP.contains(&k.as_str())).collect()
}

/// The profile folder under a data directory: nothing else is ever a profile of this browser.
pub fn profile_under(data: &Path) -> PathBuf {
    data.join("streamed-browser").join("profile")
}

/// The profile folder a browser host was given: it has no data directory, and its profile is one fresh folder.
static HOST_PROFILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn use_profile_root(dir: PathBuf) {
    let _ = HOST_PROFILE.set(profile_under(&dir));
}

/// The profile folder: under srv's data directory or its channel's, never a desktop profile.
fn profile_dir() -> Option<PathBuf> {
    if let Some(dir) = HOST_PROFILE.get() {
        return Some(dir.clone());
    }
    // The directory srv itself keeps its databases in (`--wavedata` first), so two channels never share a profile.
    let data = crate::headless::data_dir()?;
    Some(adopt_version_profile(data, &kept_profile(data), &in_use_here))
}

/// The profile folder of a server whose data directory is `data`. In `<channel>/versions/<version>/data` it is the
/// channel's, so an update keeps the sites signed in; in any other layout it is under `data`.
fn kept_profile(data: &Path) -> PathBuf {
    profile_under(versions_dir(data).and_then(Path::parent).unwrap_or(data))
}

/// The `versions` folder holding `data`, when `data` is one version's data directory.
fn versions_dir(data: &Path) -> Option<&Path> {
    let versions = data.parent()?.parent()?;
    (data.file_name()? == "data" && versions.file_name()? == "versions").then_some(versions)
}

/// `0.60.96-beta.1` as `(0, 60, 96)`.
fn version_number(name: &str) -> Option<(u64, u64, u64)> {
    let mut parts = name.split(['-', '+']).next()?.split('.').map(|p| p.parse::<u64>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

/// The profile folder this start uses, for a server whose data directory is `data` and whose kept profile is `kept`.
/// While `kept` does not exist, the newest version's own profile is moved there. `kept` is not made until that has
/// worked, so a later start tries again: after a move that fails, this run uses the earlier folder where it is; a folder
/// a browser is using (`in_use`) is neither moved nor opened a second time, and this run has a folder that is not kept.
fn adopt_version_profile(data: &Path, kept: &Path, in_use: &dyn Fn(&Path) -> bool) -> PathBuf {
    let Some(versions) = versions_dir(data) else { return kept.to_path_buf() };
    if kept.exists() {
        return kept.to_path_buf();
    }
    // Not a name a later start looks for.
    let for_now = profile_under(data).with_file_name("profile-for-now");
    let Ok(entries) = std::fs::read_dir(versions) else {
        tracing::warn!("streamed browser: the earlier profiles could not be looked for");
        return for_now;
    };
    let newest = entries
        .flatten()
        .filter_map(|e| Some((version_number(e.file_name().to_str()?)?, profile_under(&e.path().join("data")))))
        .filter(|(_, profile)| profile.is_dir())
        .max_by_key(|(version, _)| *version);
    let Some((_, old)) = newest else { return kept.to_path_buf() };
    if in_use(&old) {
        tracing::warn!("streamed browser: the earlier profile is in use by another browser and was not moved");
        return for_now;
    }
    if let Some(parent) = kept.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::rename(&old, kept) {
        Ok(()) => {
            tracing::info!("streamed browser: the profile is now kept across updates");
            kept.to_path_buf()
        }
        // Another start moved it first.
        Err(_) if kept.exists() => kept.to_path_buf(),
        Err(e) => {
            tracing::warn!(error = %e, "streamed browser: the earlier profile was not moved and is used where it is");
            old
        }
    }
}

#[cfg(unix)]
fn in_use_here(profile: &Path) -> bool {
    held_here(profile, this_host().as_deref(), &may_be_a_browser)
}

#[cfg(not(unix))]
fn in_use_here(_profile: &Path) -> bool {
    false
}

/// Whether a browser on this computer holds the lock of `profile`: the lock names this computer and a running process
/// that is a browser (`browser`).
#[cfg(unix)]
fn held_here(profile: &Path, here: Option<&str>, browser: &dyn Fn(libc::pid_t) -> bool) -> bool {
    let Ok(target) = std::fs::read_link(profile.join("SingletonLock")) else { return false };
    let Some((host, pid)) = target.to_str().and_then(|t| t.rsplit_once('-')) else { return false };
    if here.is_some_and(|here| here != host) {
        return false;
    }
    let Ok(pid) = pid.parse::<libc::pid_t>() else { return false };
    // SAFETY: signal 0 sends nothing, it only asks whether there is such a process.
    let running = pid > 0 && (unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM));
    running && browser(pid)
}

/// On Linux a browser's command line names its profile folder, so a number that an old lock holds and another program
/// has since been given is told apart. A command line that cannot be read counts as a browser's.
#[cfg(unix)]
fn may_be_a_browser(pid: libc::pid_t) -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    match std::fs::read(format!("/proc/{pid}/cmdline")) {
        Ok(line) => String::from_utf8_lossy(&line).contains("--user-data-dir="),
        Err(_) => true,
    }
}

/// Removes the lock a browser on another computer left in `profile`. The profile can be on a disk that outlives the
/// computer it was used on, as a container's does, and Chromium refuses a profile that looks in use elsewhere. The lock
/// is a link to `<host>-<pid>`; one naming this computer is left, and Chromium clears it itself if its process is gone.
#[cfg(unix)]
fn clear_foreign_lock(profile: &Path, here: &str) {
    let Ok(target) = std::fs::read_link(profile.join("SingletonLock")) else { return };
    let Some((host, _pid)) = target.to_str().and_then(|t| t.rsplit_once('-')) else { return };
    if host == here {
        return;
    }
    tracing::info!("streamed browser: removing the profile lock another computer left");
    for name in ["SingletonLock", "SingletonCookie", "SingletonSocket"] {
        let _ = std::fs::remove_file(profile.join(name));
    }
}

/// This computer's host name, as Chromium writes it into the lock.
#[cfg(unix)]
fn this_host() -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is ours and its length is given.
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return None;
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8(buf[..end].to_vec()).ok()
}

pub(super) fn find_binary() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os(BINARY_ENV).filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    USUAL_NAMES
        .iter()
        .find_map(|n| which::which(n).ok())
        .ok_or_else(|| "this server has no Chromium to run a page in".to_string())
}

/// How many panes are open, held to a limit.
#[derive(Default)]
pub struct Slots {
    open: usize,
}

impl Slots {
    pub fn take(&mut self, max: usize) -> bool {
        if self.open >= max {
            return false;
        }
        self.open += 1;
        true
    }
    /// Give one back; the count left.
    pub fn give(&mut self) -> usize {
        self.open = self.open.saturating_sub(1);
        self.open
    }
    pub fn is_empty(&self) -> bool {
        self.open == 0
    }
}

struct Pool {
    browser: Option<Arc<Cdp>>,
    slots: Slots,
    /// Counts every release, so an idle stop knows whether anything happened since it was set.
    epoch: u64,
}

fn pool() -> &'static Mutex<Pool> {
    static POOL: OnceLock<Mutex<Pool>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(Pool { browser: None, slots: Slots::default(), epoch: 0 }))
}

/// A pane's hold on the browser; letting go of it frees its place.
pub struct Lease {
    pub cdp: Arc<Cdp>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let epoch = {
            let mut p = pool().lock().unwrap();
            p.epoch += 1;
            if p.slots.give() > 0 {
                return;
            }
            p.epoch
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        runtime.spawn(async move {
            tokio::time::sleep(IDLE_STOP).await;
            // Holding the start lock, so a pane opened now waits until the old browser is gone before it starts one.
            let _starting = starting().lock().await;
            let idle = {
                let mut p = pool().lock().unwrap();
                if p.epoch == epoch && p.slots.is_empty() { p.browser.take() } else { None }
            };
            // Ask it to close; its pipe then ends and the client and the process are let go.
            if let Some(browser) = idle {
                let _ = browser.call("Browser.close", serde_json::json!({}), None).await;
                for _ in 0..50 {
                    if browser.is_dead() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        });
    }
}

/// Starting the browser is one at a time: two panes opened together must not start two Chromiums on one profile.
fn starting() -> &'static tokio::sync::Mutex<()> {
    static START: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    START.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn running() -> Option<Arc<Cdp>> {
    pool().lock().unwrap().browser.clone().filter(|c| !c.is_dead())
}

/// A place in the shared browser, starting it when it is not running.
pub async fn lease() -> Result<Lease, String> {
    if !pool().lock().unwrap().slots.take(MAX_PANES) {
        return Err(format!("the server's browser is busy ({MAX_PANES} panes are open)"));
    }
    if let Some(cdp) = running() {
        return Ok(Lease { cdp });
    }
    let _starting = starting().lock().await;
    // A pane that waited here finds the browser the one before it started.
    if let Some(cdp) = running() {
        return Ok(Lease { cdp });
    }
    match start().await {
        Ok(cdp) => {
            pool().lock().unwrap().browser = Some(cdp.clone());
            Ok(Lease { cdp })
        }
        Err(e) => {
            pool().lock().unwrap().slots.give();
            Err(e)
        }
    }
}

#[cfg(unix)]
async fn start() -> Result<Arc<Cdp>, String> {
    let binary = find_binary()?;
    let profile = profile_dir().ok_or("this server has no data folder to keep the browser's profile in")?;
    std::fs::create_dir_all(&profile).map_err(|e| format!("cannot make the browser's profile folder: {e}"))?;
    if let Some(here) = this_host() {
        clear_foreign_lock(&profile, &here);
    }
    let no_sandbox = std::env::var(NO_SANDBOX_ENV).is_ok_and(|v| v == "1");
    if no_sandbox {
        tracing::warn!("streamed browser: Chromium starts WITHOUT its sandbox ({NO_SANDBOX_ENV}=1)");
    }
    // The one way out for the browser. If it cannot start, the browser does not start: nothing runs unproxied.
    let proxy_port = super::address_proxy::start().await.map_err(|e| format!("the browser's address proxy did not start: {e}"))?;
    let (cmd_read, cmd_write) = pipe_pair()?;
    let (resp_read, resp_write) = pipe_pair()?;
    let (cmd_read_fd, resp_write_fd) = (cmd_read.as_raw_fd(), resp_write.as_raw_fd());
    let mut command = tokio::process::Command::new(&binary);
    command.args(args(&profile, no_sandbox, proxy_port)).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    // The browser opens pages from the web: it gets the few variables it needs and nothing else (not srv's key or
    // local address, not the platform's credentials).
    command.env_clear().envs(allowed_env(std::env::vars()));
    // SAFETY: only dup2 and close run between fork and exec, both async-signal-safe.
    unsafe {
        command.pre_exec(move || {
            if libc::dup2(cmd_read_fd, 3) < 0 || libc::dup2(resp_write_fd, 4) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(|e| format!("cannot start {}: {e}", binary.display()))?;
    drop((cmd_read, resp_write));
    let tail = child.stderr.take().map(keep_stderr_tail);
    let reader = tokio::fs::File::from_std(std::fs::File::from(resp_read));
    let writer = tokio::fs::File::from_std(std::fs::File::from(cmd_write));
    let cdp = Cdp::over(reader, writer);
    keep_child(child, cdp.clone());
    if let Err(e) = cdp.call("Browser.getVersion", serde_json::json!({}), None).await {
        // The process is ended within a second (`keep_child`), so a stuck start leaves nothing holding the profile.
        cdp.abandon();
        // One line that says whether the sandbox was asked for and what Chromium said, so a server that cannot give
        // the browser its sandbox says why (spec §2).
        tokio::time::sleep(Duration::from_millis(300)).await;
        let said = tail.as_ref().map(|t| t.lock().unwrap().join(" | ")).unwrap_or_default();
        tracing::warn!(
            sandbox = !no_sandbox,
            "streamed browser: Chromium did not start {} its sandbox: {e}; it said: {said}",
            if no_sandbox { "without" } else { "with" }
        );
        return Err(format!("the browser did not start: {e}"));
    }
    tracing::info!(sandbox = !no_sandbox, "streamed browser: Chromium started with its sandbox {}", if no_sandbox { "OFF" } else { "ON" });
    // Downloads are refused in the demo (spec §8); a later PR gives them a place.
    let _ = cdp.call("Browser.setDownloadBehavior", serde_json::json!({ "behavior": "deny" }), None).await;
    route_windows(&cdp).await;
    Ok(cdp)
}

/// The browser's new and ended pages are told to the pane that owns them (`popups`): a window a pane's page opens is shown by that pane.
/// A page no pane lists is closed as it appears, with an opener or without one. The page the browser started with (blank) is srv's own
/// and is kept, so it is marked before news of pages is asked for.
#[cfg(unix)]
async fn route_windows(cdp: &Arc<Cdp>) {
    let mut events = cdp.browser_events();
    if let Ok(found) = cdp.call("Target.getTargets", serde_json::json!({}), None).await {
        for info in found["targetInfos"].as_array().into_iter().flatten().filter(|i| i["type"] == "page") {
            if let Some(id) = info["targetId"].as_str() {
                super::popups::claim_for_srv(id);
            }
        }
    }
    let _ = cdp.call("Target.setDiscoverTargets", serde_json::json!({ "discover": true }), None).await;
    let cdp = cdp.clone();
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            for target in super::popups::route(&event.method, &event.params) {
                cdp.send("Target.closeTarget", serde_json::json!({ "targetId": target }), None);
            }
        }
    });
}

#[cfg(not(unix))]
async fn start() -> Result<Arc<Cdp>, String> {
    Err("the streamed browser runs on Linux and macOS servers".into())
}

#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;

/// A pipe, both ends close-on-exec and above descriptor 4, so `dup2` onto 3 and 4 never lands on one.
#[cfg(unix)]
fn pipe_pair() -> Result<(OwnedFd, OwnedFd), String> {
    let mut fds = [0i32; 2];
    // SAFETY: `fds` is two ints, as pipe(2) wants.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(format!("cannot make a pipe: {}", std::io::Error::last_os_error()));
    }
    let lift = |fd: i32| -> Result<OwnedFd, String> {
        // SAFETY: fcntl on a descriptor this function owns; the original is closed after the copy.
        let moved = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10) };
        unsafe { libc::close(fd) };
        if moved < 0 {
            return Err(format!("cannot move a pipe: {}", std::io::Error::last_os_error()));
        }
        Ok(unsafe { OwnedFd::from_raw_fd(moved) })
    };
    Ok((lift(fds[0])?, lift(fds[1])?))
}

/// How many of Chromium's last stderr lines are kept, and how long each may be.
const TAIL_LINES: usize = 20;
const TAIL_LINE_CHARS: usize = 300;

/// Drain Chromium's stderr (so the pipe never fills), keeping the last few lines for a start that fails.
#[cfg(unix)]
fn keep_stderr_tail(stderr: tokio::process::ChildStderr) -> Arc<Mutex<Vec<String>>> {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let tail = Arc::new(Mutex::new(Vec::<String>::new()));
    let kept = tail.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut t = kept.lock().unwrap();
            t.push(line.chars().take(TAIL_LINE_CHARS).collect());
            if t.len() > TAIL_LINES {
                t.remove(0);
            }
        }
    });
    tail
}

/// Hold the process until the browser's pipe closes, then reap it.
#[cfg(unix)]
fn keep_child(mut child: tokio::process::Child, cdp: Arc<Cdp>) {
    tokio::spawn(async move {
        while !cdp.is_dead() {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let _ = child.kill().await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_gets_its_own_profile_a_pipe_and_no_sandbox_flag_unless_asked() {
        let a = args(Path::new("/data/streamed-browser/profile"), false, 41000);
        assert!(a.contains(&"--remote-debugging-pipe".to_string()));
        assert!(a.contains(&"--user-data-dir=/data/streamed-browser/profile".to_string()));
        assert!(a.contains(&"--headless=new".to_string()));
        assert!(!a.iter().any(|x| x.contains("remote-debugging-port") || x.contains("no-sandbox")));
        let demo = args(Path::new("/p"), true, 41000);
        assert!(demo.contains(&"--no-sandbox".to_string()));
        assert_eq!(demo.last().map(String::as_str), Some("about:blank"));
    }

    #[test]
    fn chromium_has_no_way_around_the_address_proxy() {
        for no_sandbox in [false, true] {
            let a = args(Path::new("/p"), no_sandbox, 41234);
            // Every connection goes through the proxy, loopback included, and names are the proxy's to resolve.
            assert!(a.contains(&"--proxy-server=socks5://127.0.0.1:41234".to_string()));
            assert!(a.contains(&"--proxy-bypass-list=<-loopback>".to_string()));
            assert!(a.contains(&"--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1".to_string()));
            // No UDP out of it (QUIC, WebRTC that is not proxied) and no lookups ahead of a click.
            assert!(a.contains(&"--disable-quic".to_string()));
            assert!(a.contains(&"--force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_string()));
            assert!(a.contains(&"--dns-prefetch-disable".to_string()));
            // A debugging port on a TCP address would let anything on the machine drive it.
            assert!(!a.iter().any(|x| x.contains("remote-debugging-port") || x.contains("remote-debugging-address")));
            // Nothing in the arguments turns the proxy off.
            assert!(!a.iter().any(|x| x == "--no-proxy-server" || x.starts_with("--proxy-auto-detect") || x.starts_with("--proxy-pac-url")));
        }
    }

    #[test]
    fn the_engine_s_pop_up_blocking_is_left_on_so_a_page_opens_a_window_only_on_a_gesture() {
        // The real-Chromium test `real_chromium_a_page_can_open_a_window_only_on_a_gesture` shows the engine's behaviour with these
        // arguments; this keeps anything from switching the blocking off.
        for no_sandbox in [false, true] {
            let a = args(Path::new("/p"), no_sandbox, 41234);
            assert!(!a.iter().any(|x| x.contains("popup") || x.contains("pop-up") || x.contains("user-gesture") || x.contains("autoplay-policy")), "{a:?}");
        }
    }

    #[test]
    fn chromium_gets_a_few_variables_and_never_a_key_or_a_credential() {
        let env = [
            ("PATH", "/usr/bin"), ("HOME", "/home/agentmux"), ("LANG", "C.UTF-8"), ("TZ", "UTC"),
            ("AGENTMUX_AUTH_KEY", "k"), ("AGENTMUX_LOCAL_URL", "http://127.0.0.1:8190"),
            ("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI", "/v2/credentials/x"), ("AWS_ACCESS_KEY_ID", "a"),
            ("ECS_CONTAINER_METADATA_URI_V4", "http://169.254.170.2/v4/x"), ("ANTHROPIC_API_KEY", "s"), ("GITHUB_TOKEN", "t"),
        ];
        let kept = allowed_env(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let names: Vec<&str> = kept.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["PATH", "HOME", "LANG", "TZ"]);
    }

    #[test]
    fn panes_are_limited_and_a_place_given_back_can_be_taken() {
        let mut s = Slots::default();
        for _ in 0..MAX_PANES {
            assert!(s.take(MAX_PANES));
        }
        assert!(!s.take(MAX_PANES));
        assert_eq!(s.give(), MAX_PANES - 1);
        assert!(s.take(MAX_PANES));
        for _ in 0..MAX_PANES + 2 {
            s.give();
        }
        assert!(s.is_empty());
    }

    #[test]
    fn the_profile_is_under_the_data_folder_and_nowhere_else() {
        // The path is built from the data folder only: no home directory, no desktop profile.
        assert_eq!(profile_under(Path::new("/srv/amx/data")), PathBuf::from("/srv/amx/data/streamed-browser/profile"));
    }

    #[test]
    fn an_update_keeps_the_profile_of_the_version_before() {
        let channel = tempfile::tempdir().unwrap();
        let data = |version: &str| channel.path().join("versions").join(version).join("data");
        for version in ["0.60.9", "0.60.10"] {
            std::fs::create_dir_all(profile_under(&data(version))).unwrap();
            std::fs::write(profile_under(&data(version)).join("Cookies"), version).unwrap();
        }
        let new = data("0.61.0");
        std::fs::create_dir_all(&new).unwrap();
        let kept = kept_profile(&new);
        assert_eq!(kept, profile_under(channel.path()));
        assert_eq!(adopt_version_profile(&new, &kept, &|_| false), kept);
        assert_eq!(std::fs::read_to_string(kept.join("Cookies")).unwrap(), "0.60.10");
        // Once there is a kept profile, no version's replaces it.
        assert_eq!(adopt_version_profile(&new, &kept, &|_| false), kept);
        assert_eq!(std::fs::read_to_string(kept.join("Cookies")).unwrap(), "0.60.10");
        assert!(profile_under(&data("0.60.9")).exists());
    }

    /// A channel with one earlier version's signed-in profile, and a newer version's data folder: the channel, the
    /// earlier profile and the newer data folder.
    fn channel_to_move() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let channel = tempfile::tempdir().unwrap();
        let data = |version: &str| channel.path().join("versions").join(version).join("data");
        let (old, new) = (profile_under(&data("0.60.9")), data("0.61.0"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("Cookies"), "signed in").unwrap();
        std::fs::create_dir_all(&new).unwrap();
        (channel, old, new)
    }

    #[test]
    fn a_profile_that_could_not_be_moved_is_used_where_it_is_and_taken_over_later() {
        let (channel, old, new) = channel_to_move();
        let kept = kept_profile(&new);
        // A file where the kept profile's folder goes: the move fails.
        std::fs::write(channel.path().join("streamed-browser"), "in the way").unwrap();
        assert_eq!(adopt_version_profile(&new, &kept, &|_| false), old);
        assert!(old.join("Cookies").is_file() && !kept.exists());
        std::fs::remove_file(channel.path().join("streamed-browser")).unwrap();
        assert_eq!(adopt_version_profile(&new, &kept, &|_| false), kept);
        assert_eq!(std::fs::read_to_string(kept.join("Cookies")).unwrap(), "signed in");
    }

    #[test]
    fn a_profile_in_use_is_not_moved_and_not_opened_a_second_time() {
        let (_channel, old, new) = channel_to_move();
        let kept = kept_profile(&new);
        let used = adopt_version_profile(&new, &kept, &|profile| profile == old);
        assert!(used != old && used != kept, "{}", used.display());
        assert!(old.join("Cookies").is_file() && !kept.exists());
        // What that run made is not taken over: once the other browser has gone, the earlier profile is.
        std::fs::create_dir_all(&used).unwrap();
        assert_eq!(adopt_version_profile(&new, &kept, &|_| false), kept);
        assert_eq!(std::fs::read_to_string(kept.join("Cookies")).unwrap(), "signed in");
    }

    #[cfg(unix)]
    #[test]
    fn only_a_running_browser_of_this_computer_holds_a_profile() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("SingletonLock");
        // This test's own process is one that runs; whether it counts as a browser is given to each look.
        let (any, none) = (|_: libc::pid_t| true, |_: libc::pid_t| false);
        assert!(!held_here(dir.path(), Some("here"), &any), "no lock");
        std::os::unix::fs::symlink(format!("here-{}", std::process::id()), &lock).unwrap();
        assert!(held_here(dir.path(), Some("here"), &any));
        assert!(!held_here(dir.path(), Some("elsewhere"), &any));
        assert!(!held_here(dir.path(), Some("here"), &none), "the number is another program's now");
        std::fs::remove_file(&lock).unwrap();
        // No process has this number.
        std::os::unix::fs::symlink(format!("here-{}", libc::pid_t::MAX), &lock).unwrap();
        assert!(!held_here(dir.path(), Some("here"), &any), "that browser has gone");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_with_no_profile_folder_on_its_command_line_is_no_browser() {
        assert!(!may_be_a_browser(std::process::id() as libc::pid_t));
    }

    #[test]
    fn a_data_folder_that_is_no_versions_keeps_its_own_profile() {
        let data = Path::new("/srv/amx/data");
        assert_eq!(kept_profile(data), profile_under(data));
    }

    #[cfg(unix)]
    #[test]
    fn a_profile_lock_another_computer_left_is_removed_and_one_of_this_computer_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("SingletonLock");
        let locked = || lock.symlink_metadata().is_ok();
        clear_foreign_lock(dir.path(), "here");
        std::os::unix::fs::symlink("elsewhere-1234-55", &lock).unwrap();
        std::fs::write(dir.path().join("SingletonCookie"), "c").unwrap();
        clear_foreign_lock(dir.path(), "elsewhere-1234");
        assert!(locked(), "a host name may hold dashes; only the last part is the process");
        clear_foreign_lock(dir.path(), "here");
        assert!(!locked());
        assert!(!dir.path().join("SingletonCookie").exists());
    }
}
