// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use crate::data_env_tests::DataEnv;

/// The strict order: a copy on PATH is never "found" (a launch would not run
/// it), for an npm provider (claude) or any other (grok), unless the person
/// listed the provider in `cli:usepath`; then it is, as their own copy.
#[tokio::test]
async fn locate_provider_cli_uses_a_copy_on_path_only_when_the_person_asked() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // No managed installs: an empty AgentMux home.
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    // `claude` (npm-managed) and `grok` (no npm package; AgentMux's own copy is absent here) both on PATH, first.
    let bin = tempfile::tempdir().unwrap();
    for cli in ["claude", "grok"] {
        let file = if cfg!(windows) { bin.path().join(format!("{cli}.cmd")) } else { bin.path().join(cli) };
        std::fs::write(&file, if cfg!(windows) { "@echo off\r\n" } else { "#!/bin/sh\n" }).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let old_path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![bin.path().to_path_buf()];
    dirs.extend(std::env::split_paths(&old_path));
    std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());

    let claude_off = super::locate_provider_cli_with("claude", false).await;
    let grok_off = super::locate_provider_cli_with("grok", false).await;
    let claude_on = super::locate_provider_cli_with("claude", true).await;
    let grok = super::locate_provider_cli_with("grok", true).await;
    let unknown = super::locate_provider_cli_with("no-such-provider", true).await;

    std::env::set_var("PATH", old_path);
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

    assert_eq!((claude_off, grok_off), (None, None), "a copy on PATH is not the one a launch runs");
    assert_eq!(claude_on.expect("listed: claude on PATH is found").source, super::CliSource::SystemPath);
    let grok = grok.expect("listed: grok on PATH is found");
    assert_eq!(grok.source, super::CliSource::SystemPath);
    // The same folder, whichever way each side spells it. `where` returns the long form of a
    // path even when PATH holds the 8.3 short one (GitHub's Windows runners put TEMP under
    // `C:\Users\RUNNER~1`), so comparing the strings fails the nightly while both name one file.
    let found = std::fs::canonicalize(std::path::Path::new(&grok.path).parent().unwrap()).unwrap();
    assert_eq!(found, std::fs::canonicalize(bin.path()).unwrap(), "{}", grok.path);
    assert_eq!(unknown, None);
}

/// A program that answers `usage` the way agy does signed in (exit 0 with the quota) or signed out (exit 1, "Please sign in").
#[cfg(unix)]
fn fake_agy(dir: &std::path::Path, signed_in: bool) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(if signed_in { "agy-in" } else { "agy-out" });
    let body = if signed_in { "echo 'Weekly Limit Remaining 99%'" } else { "echo 'Error: Please sign in to view account usage.' >&2; exit 1" };
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

/// The environment's own answers about Google Cloud, so a runner's do not reach the test.
#[cfg(unix)]
fn clear_gcloud_env() {
    for name in ["CLOUDSDK_CORE_PROJECT", "GOOGLE_APPLICATION_CREDENTIALS", "CLOUDSDK_CONFIG"] {
        std::env::remove_var(name);
    }
}

/// A gcloud configuration folder, with a project and Application Default Credentials, or neither.
#[cfg(unix)]
fn gcloud_dir(project: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    if let Some(project) = project {
        std::fs::create_dir_all(dir.path().join("configurations")).unwrap();
        std::fs::write(dir.path().join("configurations").join("config_default"), format!("[core]\nproject = {project}\n")).unwrap();
        std::fs::write(dir.path().join("application_default_credentials.json"), "{}").unwrap();
    }
    dir
}

/// The three ways an agy agent signs in, in order: agy's own sign-in, Google Cloud's credentials with a project, and neither
/// (the panel); and a route the person chose by hand is not second-guessed.
#[cfg(unix)]
#[tokio::test]
async fn agy_is_signed_in_by_its_own_account_then_google_cloud_and_otherwise_asks() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let (signed_in, signed_out) = (fake_agy(dir.path(), true), fake_agy(dir.path(), false));
    let (with_cloud, without) = (gcloud_dir(Some("p-found")), gcloud_dir(None));
    async fn ask(cli: &str, env: &[(&str, &str)]) -> super::CheckCliAuthResult {
        let auth_env = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        super::agy_auth_result(&super::CommandCheckCliAuthData { cli_path: cli.to_string(), auth_check_args: vec![], auth_env }).await
    }
    clear_gcloud_env();
    std::env::set_var("CLOUDSDK_CONFIG", with_cloud.path());
    let own = ask(&signed_in, &[]).await;
    let cloud = ask(&signed_out, &[]).await;
    let by_hand = ask(&signed_out, &[("GOOGLE_CLOUD_PROJECT", "mine")]).await;
    std::env::set_var("CLOUDSDK_CONFIG", without.path());
    let asks = ask(&signed_out, &[]).await;
    std::env::remove_var("CLOUDSDK_CONFIG");

    assert_eq!((own.authenticated, own.auth_method.as_deref()), (true, Some("Google account")));
    assert_eq!((cloud.authenticated, cloud.auth_method.as_deref()), (true, Some("Google Cloud project p-found")));
    assert_eq!((by_hand.authenticated, by_hand.auth_method.as_deref()), (true, Some("set in the agent's environment")));
    assert_eq!((asks.authenticated, asks.auth_method), (false, None), "neither: the person is asked to sign in");
}

/// Antigravity CLI comes from Google's own installer and AgentMux installs none of it, so the copy on PATH is the one a launch
/// runs, with no `cli:usepath`; a harness AgentMux does install is still not found on PATH until the person asks.
#[tokio::test]
async fn a_harness_agentmux_installs_nothing_of_is_found_on_path_without_the_setting() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let bin = tempfile::tempdir().unwrap();
    for cli in ["agy", "claude", "grok"] {
        let file = if cfg!(windows) { bin.path().join(format!("{cli}.cmd")) } else { bin.path().join(cli) };
        std::fs::write(&file, if cfg!(windows) { "@echo off\r\n" } else { "#!/bin/sh\n" }).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let old_path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![bin.path().to_path_buf()];
    dirs.extend(std::env::split_paths(&old_path));
    std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());

    let agy = super::locate_provider_cli("agy").await;
    let claude = super::locate_provider_cli("claude").await;
    let grok = super::locate_provider_cli("grok").await;

    std::env::set_var("PATH", old_path);
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

    let agy = agy.expect("agy on PATH is found");
    assert_eq!(agy.source, super::CliSource::SystemPath);
    let found = std::fs::canonicalize(std::path::Path::new(&agy.path).parent().unwrap()).unwrap();
    assert_eq!(found, std::fs::canonicalize(bin.path()).unwrap(), "{}", agy.path);
    assert_eq!((claude, grok), (None, None), "AgentMux installs these: a copy on PATH is not theirs until asked for");
    for (id, person) in [("agy", true), ("claude", false), ("grok", false), ("hermes", false), ("muse", false), ("no-such-provider", false)] {
        assert_eq!(crate::backend::cli_download::is_person_installed(id), person, "{id}");
    }
}

/// An agent made to run the copy on this computer finds the one on PATH whatever `cli:usepath` says, and as the user's own
/// (never AgentMux's); the same lookup without that choice finds nothing, because AgentMux runs its own copy.
#[tokio::test]
async fn locate_system_cli_finds_the_copy_on_path_without_the_global_setting() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
    let bin = tempfile::tempdir().unwrap();
    let file = if cfg!(windows) { bin.path().join("claude.cmd") } else { bin.path().join("claude") };
    std::fs::write(&file, if cfg!(windows) { "@echo off\r\n" } else { "#!/bin/sh\n" }).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let old_path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![bin.path().to_path_buf()];
    dirs.extend(std::env::split_paths(&old_path));
    std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());

    let managed = super::locate_provider_cli_with("claude", false).await;
    let system = super::locate_system_cli("claude").await;
    let unknown = super::locate_system_cli("no-such-provider").await;

    std::env::set_var("PATH", old_path);
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

    assert_eq!(managed, None, "an agent that was not made for this computer's copy does not run it");
    assert_eq!(system.expect("the copy on PATH is found").source, super::CliSource::SystemPath);
    assert_eq!(unknown, None);
}

/// A `.cmd` shim first must not hide the `.exe` after it, which the prompt-argument branch then picks; the
/// extensionless script `npm` ships beside its shim is not a candidate at all.
#[cfg(windows)]
#[test]
fn every_spawnable_match_is_kept_in_path_order() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for f in ["mytool", "mytool.cmd"] {
        std::fs::write(a.path().join(f), b"x").unwrap();
    }
    std::fs::write(b.path().join("mytool.exe"), b"x").unwrap();
    let path = std::env::join_paths([a.path(), b.path()]).unwrap().to_string_lossy().into_owned();

    let found: Vec<String> = agentmux_common::find_on_path("mytool", &path).iter().map(|p| p.to_string_lossy().into_owned()).collect();

    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].ends_with("mytool.cmd") && found[1].ends_with("mytool.exe"), "{found:?}");
    let first_real = found.into_iter().find(|p| !super::is_script_wrapper(p));
    assert!(first_real.is_some_and(|p| p.ends_with("mytool.exe")));
}

#[test]
fn pi_is_signed_in_only_when_it_lists_models() {
    let none = "No models available. Use /login to log into a provider via OAuth or API key.";
    assert!(!super::pi_lists_models(true, none, ""));
    assert!(!super::pi_lists_models(true, "", none));
    assert!(!super::pi_lists_models(false, "", ""));
    assert!(super::pi_lists_models(true, "anthropic/claude-sonnet-4-6
", ""));
}

#[test]
fn hermes_is_signed_in_to_the_portal_only_when_its_status_says_logged_in() {
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(super::is_hermes_nous_status(&args(&["auth", "status", "nous"])));
    assert!(!super::is_hermes_nous_status(&args(&["auth", "status", "spotify"])));
    assert!(!super::is_hermes_nous_status(&args(&["auth", "status"])));
    // It exits 0 for both answers, so only the words tell them apart.
    assert!(super::hermes_nous_logged_in(true, "nous: logged in\n  auth_type: oauth\n"));
    assert!(!super::hermes_nous_logged_in(true, "nous: logged out\n"));
    assert!(!super::hermes_nous_logged_in(true, "nous: logged out (token expired)\n"));
    assert!(!super::hermes_nous_logged_in(false, "nous: logged in\n"));
    assert!(!super::hermes_nous_logged_in(true, ""));
}

#[tokio::test]
async fn pi_acp_without_its_pi_is_refused_not_read_as_signed_in() {
    let dir = tempfile::tempdir().unwrap();
    let acp = dir.path().join(if cfg!(windows) { "pi-acp.cmd" } else { "pi-acp" });
    std::fs::write(&acp, "").unwrap();
    let args = vec!["--list-models".to_string()];
    let err = super::run_auth_check(&acp.to_string_lossy(), &args, &Default::default()).await.unwrap_err();
    assert!(err.contains("not installed beside pi-acp"), "{err}");
}

#[tokio::test]
async fn an_empty_check_command_is_refused_not_read_as_signed_in() {
    let err = super::run_auth_check("pi-acp", &[], &Default::default()).await.unwrap_err();
    assert!(err.contains("no sign-in check"), "{err}");
}

/// A prompt passed through one of these is re-parsed by `cmd.exe`.
#[test]
fn batch_scripts_are_script_wrappers_and_executables_are_not() {
    for p in [r"C:\Users\u\bin\mytool.cmd", r"C:\x\MYTOOL.CMD", r"C:\x\run.bat"] {
        assert!(super::is_script_wrapper(p), "{p}");
    }
    for p in [r"C:\Users\u\AppData\Local\mytool\bin\mytool.exe", "/home/u/.local/bin/mytool", r"C:\x\cmd\mytool.exe"] {
        assert!(!super::is_script_wrapper(p), "{p}");
    }
}
use super::*;

fn resolve_cmd(block_id: &str, notice_block_id: Option<&str>) -> CommandResolveCliData {
    CommandResolveCliData {
        provider_id: "dsh".to_string(),
        cli_command: "dsh".to_string(),
        npm_package: "@deepseek-ai/dsh".to_string(),
        pinned_version: "0.1.0".to_string(),
        windows_install_command: String::new(),
        unix_install_command: String::new(),
        block_id: block_id.to_string(),
        notice_block_id: notice_block_id.map(str::to_string),
        agent_id: None,
    }
}

/// CLI notices go to the pane being launched: a quick fork resolves from
/// its source pane (`block_id`) but names its new pane (Codex on #4128).
#[test]
fn cli_notices_go_to_the_launch_target() {
    assert_eq!(notice_block_id(&resolve_cmd("source", Some("fork"))), "fork");
    assert_eq!(notice_block_id(&resolve_cmd("source", None)), "source");
    assert_eq!(notice_block_id(&resolve_cmd("source", Some("  "))), "source");
}

/// An unknown provider is refused before anything touches the disk.
#[tokio::test]
async fn ensure_provider_auth_dir_rejects_an_unknown_provider() {
    let state = crate::server::tests::test_state();
    let (engine, mut out) = WshRpcEngine::new();
    register_cli_handlers(&engine, &state);
    engine.handle_message(crate::backend::rpc_types::RpcMessage {
        command: COMMAND_ENSURE_PROVIDER_AUTH_DIR.to_string(),
        reqid: "r1".to_string(),
        data: Some(serde_json::json!({ "provider_id": "no-such-provider" })),
        ..Default::default()
    });
    let resp = tokio::time::timeout(std::time::Duration::from_secs(2), out.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(resp.data.is_none(), "{resp:?}");
    assert!(resp.error.contains("unknown provider"), "{resp:?}");
}

/// `resolvecli` installs the registry's package for an id; an id outside the
/// registry that names a package is refused, not installed.
#[tokio::test]
async fn resolvecli_does_not_install_a_package_for_an_unknown_provider() {
    let state = crate::server::tests::test_state();
    let (engine, mut out) = WshRpcEngine::new();
    register_cli_handlers(&engine, &state);
    let mut cmd = resolve_cmd("b1", None);
    cmd.provider_id = "no-such-agent".to_string();
    cmd.cli_command = "no-such-agent".to_string();
    cmd.npm_package = "left-pad".to_string();
    engine.handle_message(crate::backend::rpc_types::RpcMessage {
        command: COMMAND_RESOLVE_CLI.to_string(),
        reqid: "r1".to_string(),
        data: Some(serde_json::to_value(&cmd).unwrap()),
        ..Default::default()
    });
    let resp = tokio::time::timeout(std::time::Duration::from_secs(5), out.recv()).await.unwrap().unwrap();
    assert!(resp.data.is_none(), "{resp:?}");
    assert!(resp.error.contains("not a known agent CLI"), "{resp:?}");
}

/// All seven cli/toolchain/widget commands record their request and
/// response types.
///
/// The two widget commands are the interesting entries. They read their
/// payload field-by-field off a `serde_json::Value` and turn a bad port or
/// path into an `ok: false` ANSWER rather than an error, so they cannot
/// take a struct request. Earlier slices concluded such handlers had to
/// stay on `register_handler` entirely -- but `Value` deserializes from
/// anything, so registering it AS the request type is exactly as tolerant
/// while still recording the response. That is what this asserts.
#[tokio::test]
async fn register_typed_records_every_cli_command() {
    let state = crate::server::tests::test_state();
    let (engine, _rx) = WshRpcEngine::new();
    register_cli_handlers(&engine, &state);
    let schema = engine.schema_json();
    let rows = schema.as_array().unwrap();
    let find = |cmd: &str| {
        rows.iter()
            .find(|r| r["command"] == cmd)
            .unwrap_or_else(|| panic!("{cmd} missing from the schema"))
    };

    for (cmd, req, resp) in [
        (COMMAND_RESOLVE_CLI, "CommandResolveCliData", "ResolveCliResult"),
        (COMMAND_CHECK_CLI_AUTH, "CommandCheckCliAuthData", "CheckCliAuthResult"),
        ("runclilogin", "CommandRunCliLoginData", "RunCliLoginResult"),
        (COMMAND_ENSURE_PROVIDER_AUTH_DIR, "EnsureProviderAuthDirReq", "EnsureProviderAuthDirResult"),
        ("toolchain.versions", "ToolchainVersionsReq", "HashMap<alloc::string::String, core::option::Option<alloc::string::String>>"),
    ] {
        let row = find(cmd);
        assert_eq!(row["requestName"], req, "{cmd} request");
        assert!(
            row["responseName"].as_str().unwrap().contains(resp.split('<').next().unwrap()),
            "{cmd} response should mention {resp}, got {:?}",
            row["responseName"],
        );
    }

    // The widget pair: `Value` request, named response.
    for cmd in ["widget.health", "widget.api"] {
        let row = find(cmd);
        assert_eq!(
            row["requestName"], "Value",
            "{cmd} keeps a Value request so a bad port stays an answer, not an error",
        );
    }
    assert_eq!(find("widget.health")["responseName"], "WidgetHealthResult");
    assert_eq!(find("widget.api")["responseName"], "WidgetApiResult");

    // `toolchain.env` takes no argument, so `Option<_>` of an empty struct.
    let env = find("toolchain.env");
    let env_req = env["requestName"].as_str().unwrap();
    assert!(
        env_req.starts_with("core::option::Option<") && env_req.contains("ToolchainEnvReq"),
        "toolchain.env should take Option<ToolchainEnvReq>, got {env_req:?}",
    );
    assert_eq!(env["responseName"], "ToolchainEnvResult");
}

/// A `Value` request really does accept everything, which is the whole
/// reason it is safe to use here. If this ever stops holding, the two
/// widget commands silently start rejecting payloads they used to answer.
#[test]
fn a_value_request_deserializes_from_any_payload() {
    for payload in [
        serde_json::json!({ "port": 3000 }),
        serde_json::json!({ "port": "not a number" }),
        serde_json::json!({}),
        serde_json::json!([1, 2, 3]),
        serde_json::Value::Null,
    ] {
        serde_json::from_value::<serde_json::Value>(payload.clone())
            .unwrap_or_else(|e| panic!("{payload} should deserialize as Value, got {e}"));
    }
}

/// `toolchain.env`'s `pathSource` is camelCase on the wire while every
/// other field in that response is lowercase, so it needs BOTH
/// `serde(rename)` and `ts(rename)` -- ts-rs does not read the serde one.
/// Without the second the generated key is `path_source`, which nothing
/// sends and nothing reads, and every gate still passes.
#[test]
fn toolchain_env_reports_path_source_as_camel_case() {
    let v = serde_json::to_value(ToolchainEnvResult {
        path: "/usr/bin".to_string(),
        path_source: "inherited".to_string(),
        os: "linux".to_string(),
        arch: "x86_64".to_string(),
    })
    .unwrap();
    assert_eq!(v["pathSource"], "inherited");
    assert!(v.get("path_source").is_none(), "the Rust field name must not reach the wire: {v}");

    // Match the DECLARATION, not any mention: the doc comment on this
    // field names `path_source` on purpose (explaining why the rename
    // exists), and a bare substring check matched that instead of the
    // field and failed on a correct binding.
    let ts = <ToolchainEnvResult as ts_rs::TS>::inline(&ts_rs::Config::from_env());
    assert!(ts.contains("pathSource: string"), "generated TS lost the rename: {ts}");
    assert!(
        !ts.contains("path_source: string"),
        "generated TS kept the Rust name as a field: {ts}",
    );
}

// ---- Characterisation tests for the handlers behind `register_cli_handlers` ----
// They pin the answers each command gives today, through the engine, so the
// handlers can be moved out of the register function without a change.

async fn call(command: &str, data: serde_json::Value) -> crate::backend::rpc_types::RpcMessage {
    let state = crate::server::tests::test_state();
    let (engine, mut out) = WshRpcEngine::new();
    register_cli_handlers(&engine, &state);
    engine.handle_message(crate::backend::rpc_types::RpcMessage {
        command: command.to_string(),
        reqid: "r1".to_string(),
        data: Some(data),
        ..Default::default()
    });
    tokio::time::timeout(std::time::Duration::from_secs(20), out.recv())
        .await
        .expect("the command answers")
        .expect("the engine is open")
}

fn answer<T: serde::de::DeserializeOwned>(resp: &crate::backend::rpc_types::RpcMessage) -> T {
    assert!(resp.error.is_empty(), "{resp:?}");
    serde_json::from_value(resp.data.clone().expect("data")).expect("typed answer")
}

/// A one-shot HTTP server on 127.0.0.1: answers the first request with `reply`
/// and hands back the request it read.
async fn serve_once(reply: &'static str) -> (u16, tokio::sync::oneshot::Receiver<String>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let mut got = Vec::new();
        loop {
            let n = sock.read(&mut buf).await.unwrap();
            got.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&got).to_string();
            if n == 0 || text.find("\r\n\r\n").is_some_and(|h| {
                let len = text
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                    .unwrap_or(0);
                text.len() >= h + 4 + len
            }) {
                break;
            }
        }
        sock.write_all(reply.as_bytes()).await.unwrap();
        let _ = sock.shutdown().await;
        let _ = tx.send(String::from_utf8_lossy(&got).to_string());
    });
    (port, rx)
}

/// A port nothing listens on.
async fn closed_port() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    l.local_addr().unwrap().port()
}

#[tokio::test]
async fn toolchain_env_reports_the_process_path_and_platform() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let resp = call("toolchain.env", serde_json::Value::Null).await;
    let env: ToolchainEnvResult = answer(&resp);
    assert_eq!(env.path, std::env::var("PATH").unwrap_or_default());
    assert_eq!(env.os, std::env::consts::OS);
    assert_eq!(env.arch, std::env::consts::ARCH);
    assert!(!env.path_source.is_empty());
}

/// The login flow lives in the CEF host; this command answers empty and spawns nothing.
#[tokio::test]
async fn runclilogin_answers_empty_and_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    let script = dir.path().join("login.sh");
    std::fs::write(&script, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
    let resp = call(
        "runclilogin",
        serde_json::json!({ "cli_path": script.to_string_lossy(), "login_args": ["login"] }),
    )
    .await;
    let r: RunCliLoginResult = answer(&resp);
    assert_eq!((r.auth_url, r.raw_output), (None, String::new()));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!marker.exists(), "the srv side must not run the login CLI");
}

#[tokio::test]
async fn toolchain_versions_with_no_packages_answers_an_empty_map() {
    let resp = call("toolchain.versions", serde_json::json!({ "packages": [] })).await;
    let map: std::collections::HashMap<String, Option<String>> = answer(&resp);
    assert!(map.is_empty());
}

#[tokio::test]
async fn toolchain_prune_is_a_dry_run_unless_told_otherwise() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _data = DataEnv::new();
    let none = call("toolchain.prune", serde_json::Value::Null).await;
    let explicit = call("toolchain.prune", serde_json::json!({ "dry_run": true })).await;
    let real = call("toolchain.prune", serde_json::json!({ "dry_run": false })).await;
    let (none, explicit, real): (ToolchainPruneResult, ToolchainPruneResult, ToolchainPruneResult) =
        (answer(&none), answer(&explicit), answer(&real));
    assert!(none.dry_run && explicit.dry_run, "no argument is a dry run");
    assert!(!real.dry_run);
    assert!(none.candidates.is_empty() && none.removed.is_empty());
    assert_eq!(none.max_idle_days, 30);
}

#[tokio::test]
async fn widget_health_rejects_a_bad_port_without_an_error() {
    for payload in [
        serde_json::json!({}),
        serde_json::json!({ "port": 0 }),
        serde_json::json!({ "port": 70000 }),
        serde_json::json!({ "port": "3000" }),
        serde_json::json!([1, 2]),
    ] {
        let resp = call("widget.health", payload.clone()).await;
        let r: WidgetHealthResult = answer(&resp);
        assert_eq!((r.healthy, r.status_code), (false, None), "{payload}");
    }
}

#[tokio::test]
async fn widget_health_reads_the_status_and_optionally_the_body() {
    let ok = "HTTP/1.1 200 OK\r\nContent-Length: 13\r\nConnection: close\r\n\r\nhello grafana";
    let (port, req) = serve_once(ok).await;
    let r: WidgetHealthResult =
        answer(&call("widget.health", serde_json::json!({ "port": port, "health_check_path": "/api/health" })).await);
    assert_eq!((r.healthy, r.status_code), (true, Some(200)));
    assert!(req.await.unwrap().starts_with("GET /api/health HTTP/1.1"));

    let (port, _) = serve_once(ok).await;
    let r: WidgetHealthResult = answer(
        &call("widget.health", serde_json::json!({ "port": port, "health_check_body_contains": "grafana" })).await,
    );
    assert_eq!((r.healthy, r.status_code), (true, Some(200)), "the needle is in the body");

    let (port, _) = serve_once(ok).await;
    let r: WidgetHealthResult = answer(
        &call("widget.health", serde_json::json!({ "port": port, "health_check_body_contains": "flowise" })).await,
    );
    assert_eq!((r.healthy, r.status_code), (false, Some(200)), "another service on the port");

    let down = "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let (port, _) = serve_once(down).await;
    let r: WidgetHealthResult = answer(&call("widget.health", serde_json::json!({ "port": port })).await);
    assert_eq!((r.healthy, r.status_code), (false, Some(503)));

    let r: WidgetHealthResult = answer(&call("widget.health", serde_json::json!({ "port": closed_port().await })).await);
    assert_eq!((r.healthy, r.status_code), (false, None), "refused is an answer, not an error");
}

#[tokio::test]
async fn widget_api_refuses_a_bad_port_or_a_path_that_could_leave_localhost() {
    let reject = |why: &str, r: WidgetApiResult| {
        assert!(!r.ok && r.status_code.is_none() && r.body.is_none(), "{why}: {r:?}");
        r.error.unwrap_or_default()
    };
    for payload in [serde_json::json!({}), serde_json::json!({ "port": 0 }), serde_json::json!({ "port": 65536 })] {
        let r: WidgetApiResult = answer(&call("widget.api", payload.clone()).await);
        assert_eq!(reject(&payload.to_string(), r), "invalid port");
    }
    for path in ["x", "/a@evil.com", "/a\\b", "//evil.com/x"] {
        let r: WidgetApiResult = answer(&call("widget.api", serde_json::json!({ "port": 3000, "path": path })).await);
        assert_eq!(reject(path, r), "invalid path", "{path}");
    }
}

#[tokio::test]
async fn widget_api_forwards_the_request_and_returns_the_status_and_body() {
    let reply = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nboom";
    let (port, req) = serve_once(reply).await;
    let r: WidgetApiResult = answer(&call("widget.api", serde_json::json!({ "port": port, "path": "/status?x=1" })).await);
    assert_eq!((r.ok, r.status_code, r.body.as_deref(), r.error), (true, Some(500), Some("boom"), None), "a 500 is still ok: true");
    assert!(req.await.unwrap().starts_with("GET /status?x=1 HTTP/1.1"));

    let (port, req) = serve_once("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").await;
    let payload = serde_json::json!({
        "port": port, "path": "/prompt", "method": "post",
        "headers": { "X-Widget": "yes", "X-Number": 7, "bad name": "x" },
        "body": "{\"a\":1}",
    });
    let r: WidgetApiResult = answer(&call("widget.api", payload).await);
    assert_eq!((r.ok, r.status_code, r.body.as_deref()), (true, Some(200), Some("ok")));
    let sent = req.await.unwrap().to_ascii_lowercase();
    assert!(sent.starts_with("post /prompt http/1.1"), "{sent}");
    assert!(sent.contains("x-widget: yes"), "{sent}");
    assert!(!sent.contains("x-number") && !sent.contains("bad name"), "only valid string headers are sent: {sent}");
    assert!(sent.contains("content-type: application/json") && sent.ends_with("{\"a\":1}"), "{sent}");

    let r: WidgetApiResult = answer(&call("widget.api", serde_json::json!({ "port": closed_port().await })).await);
    assert!(!r.ok && r.status_code.is_none() && r.body.is_none() && r.error.is_some(), "{r:?}");
}

#[cfg(unix)]
fn script(dir: &std::path::Path, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

/// A CLI that is not Claude is asked once and the verdict is its exit status or its JSON.
#[cfg(unix)]
#[tokio::test]
async fn checkcliauth_reads_the_exit_status_or_the_json_of_a_plain_cli() {
    let dir = tempfile::tempdir().unwrap();
    let yes = script(dir.path(), "tool-yes", "echo signed in");
    let no = script(dir.path(), "tool-no", "echo nope >&2; exit 1");
    let json = script(
        dir.path(),
        "tool-json",
        r#"echo '{"loggedIn":true,"emailAddress":"someone@example.com","authMethod":"oauth"}'"#,
    );
    let check = |cli: &str| serde_json::json!({ "cli_path": cli, "auth_check_args": ["status"] });
    let r: CheckCliAuthResult = answer(&call(COMMAND_CHECK_CLI_AUTH, check(&yes)).await);
    assert_eq!((r.authenticated, r.raw_output.trim(), r.email), (true, "signed in", None));
    let r: CheckCliAuthResult = answer(&call(COMMAND_CHECK_CLI_AUTH, check(&no)).await);
    assert_eq!((r.authenticated, r.raw_output.trim()), (false, "nope"), "stderr is the output when stdout is empty");
    let r: CheckCliAuthResult = answer(&call(COMMAND_CHECK_CLI_AUTH, check(&json)).await);
    assert_eq!(
        (r.authenticated, r.email.as_deref(), r.auth_method.as_deref()),
        (true, Some("someone@example.com"), Some("oauth"))
    );
    let resp = call(COMMAND_CHECK_CLI_AUTH, serde_json::json!({ "cli_path": yes, "auth_check_args": [] })).await;
    assert!(resp.error.contains("no sign-in check"), "{resp:?}");
}

/// Claude: no credentials in the provider dir means signed out without running the CLI (not
/// on macOS, where the Keychain holds them); credentials present means the CLI decides.
#[cfg(unix)]
#[tokio::test]
async fn checkcliauth_for_claude_looks_at_the_provider_dir_before_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let ran = dir.path().join("ran");
    let claude = script(
        dir.path(),
        "claude",
        &format!("touch {}; echo '{{\"loggedIn\":true,\"emailAddress\":\"someone@example.com\"}}'", ran.display()),
    );
    let config = dir.path().join("config");
    std::fs::create_dir(&config).unwrap();
    let check = serde_json::json!({
        "cli_path": claude, "auth_check_args": ["auth", "status", "--json"],
        "auth_env": { "CLAUDE_CONFIG_DIR": config.to_string_lossy() },
    });
    #[cfg(not(target_os = "macos"))]
    {
        let r: CheckCliAuthResult = answer(&call(COMMAND_CHECK_CLI_AUTH, check.clone()).await);
        assert_eq!((r.authenticated, r.raw_output.as_str()), (false, "no credentials found"));
        assert!(!ran.exists(), "no credentials: the CLI is not run");
        std::fs::write(config.join(".credentials.json"), r#"{"claudeAiOauth":{"accessToken":"","refreshToken":""}}"#).unwrap();
        let r: CheckCliAuthResult = answer(&call(COMMAND_CHECK_CLI_AUTH, check.clone()).await);
        assert!(!r.authenticated && !ran.exists(), "empty tokens are no credentials");
    }
    std::fs::write(config.join(".credentials.json"), r#"{"claudeAiOauth":{"refreshToken":"r"}}"#).unwrap();
    let r: CheckCliAuthResult = answer(&call(COMMAND_CHECK_CLI_AUTH, check).await);
    assert_eq!((r.authenticated, r.email.as_deref()), (true, Some("someone@example.com")));
    assert!(ran.exists(), "tokens present: the CLI validates them");
}

/// `resolvecli` for a tool that is not in the provider registry and names no package:
/// its own install dir, else the PATH; neither is a refusal that says how to install it.
#[cfg(unix)]
#[tokio::test]
async fn resolvecli_finds_a_core_tool_on_the_path_or_says_how_to_install_it() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _data = DataEnv::new();
    let bin = tempfile::tempdir().unwrap();
    let tool = script(bin.path(), "coretool-xyz", "echo coretool 1.2.3");
    let old_path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![bin.path().to_path_buf()];
    dirs.extend(std::env::split_paths(&old_path));
    std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());

    let mut cmd = resolve_cmd("b1", None);
    cmd.provider_id = "coretool-xyz".to_string();
    cmd.cli_command = "coretool-xyz".to_string();
    cmd.npm_package = String::new();
    cmd.unix_install_command = "brew install coretool-xyz".to_string();
    let found = call(COMMAND_RESOLVE_CLI, serde_json::to_value(&cmd).unwrap()).await;
    cmd.provider_id = "coretool-missing".to_string();
    cmd.cli_command = "coretool-missing".to_string();
    let missing = call(COMMAND_RESOLVE_CLI, serde_json::to_value(&cmd).unwrap()).await;

    std::env::set_var("PATH", old_path);
    let found: ResolveCliResult = answer(&found);
    assert_eq!((found.cli_path.as_str(), found.source.as_str()), (tool.as_str(), "system_path"));
    assert!(found.version.contains("1.2.3"), "{found:?}");
    assert!(missing.data.is_none());
    assert!(missing.error.contains("AMX-CLI-004") && missing.error.contains("brew install coretool-xyz"), "{missing:?}");
}

/// An npm-managed provider that is not installed, asked about without its package, is a
/// look: "not installed", with nothing downloaded.
#[tokio::test]
async fn resolvecli_without_a_package_does_not_install_an_npm_provider() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _data = DataEnv::new();
    let mut cmd = resolve_cmd("b1", None);
    cmd.npm_package = String::new();
    let resp = call(COMMAND_RESOLVE_CLI, serde_json::to_value(&cmd).unwrap()).await;
    assert!(resp.data.is_none());
    assert!(resp.error.contains("AMX-CLI-001"), "{resp:?}");
}

#[tokio::test]
async fn a_sealed_codex_sign_in_reads_as_signed_in_before_its_file_is_materialized() {
    // A sealed record's marker is all that is in the account home while no run is active; the CLI's
    // own `login status` would see no auth.json and call the account signed out (spec §4.7).
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("auth.json.sealed"), "{\"sealed\":true}").unwrap();
    let mut env = std::collections::HashMap::new();
    env.insert("CODEX_HOME".to_string(), dir.path().to_string_lossy().to_string());
    let args = vec!["login".to_string(), "status".to_string()];
    let (signed_in, _email, method, _raw) = super::run_auth_check("codex", &args, &env).await.unwrap();
    assert!(signed_in, "a sealed sign-in is signed in");
    assert_eq!(method.as_deref(), Some("sealed sign-in"));
}

/// A CLI download outlasts the time limit of the `resolvecli` that started it.
#[tokio::test]
async fn work_its_caller_gives_up_on_still_finishes() {
    let (done, finished) = tokio::sync::oneshot::channel();
    let work = async move {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let _ = done.send(());
        Ok::<(), String>(())
    };
    let waited = tokio::time::timeout(std::time::Duration::from_millis(10), outliving_the_caller(work)).await;
    assert!(waited.is_err(), "the caller gives up first");
    let finished = tokio::time::timeout(std::time::Duration::from_secs(10), finished).await.unwrap();
    finished.expect("the work was cut off with its caller");
}

/// Gemini CLI has no `auth` command: words given to it are a prompt for the model. Its sign-in is read from what is there,
/// and the CLI is never run for it.
#[tokio::test]
async fn gemini_sign_in_is_read_from_what_is_there_and_never_runs_the_cli() {
    let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let ran = dir.path().join("ran");
    let cli = dir.path().join(if cfg!(windows) { "gemini.cmd" } else { "gemini" });
    let script = if cfg!(windows) {
        format!("@echo off\r\necho x> \"{}\"\r\n", ran.display())
    } else {
        format!("#!/bin/sh\n: > '{}'\n", ran.display())
    };
    std::fs::write(&cli, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    for name in ["GEMINI_API_KEY", "GOOGLE_GENAI_USE_VERTEXAI", "GOOGLE_GENAI_USE_GCA", "GEMINI_CLI_USE_COMPUTE_ADC", "CLOUD_SHELL", "GOOGLE_GEMINI_BASE_URL"] {
        std::env::remove_var(name);
    }
    let home = tempfile::tempdir().unwrap();
    let ask = |extra: Option<(&str, &str)>| {
        let mut auth_env = std::collections::HashMap::from([("GEMINI_CLI_HOME".to_string(), home.path().display().to_string())]);
        auth_env.extend(extra.map(|(k, v)| (k.to_string(), v.to_string())));
        super::check_cli_auth(super::CommandCheckCliAuthData { cli_path: cli.display().to_string(), auth_check_args: vec![], auth_env })
    };

    let nothing = ask(None).await.unwrap();
    let keyed = ask(Some(("GEMINI_API_KEY", "set"))).await.unwrap();

    assert_eq!((nothing.authenticated, nothing.auth_method), (false, None));
    assert_eq!((keyed.authenticated, keyed.auth_method.as_deref()), (true, Some("API key")));
    assert!(!ran.exists(), "the CLI was run");
}
