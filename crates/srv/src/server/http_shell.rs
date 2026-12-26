// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Shell drawer HTTP handlers and the agent shell lock.
//! Split out of server/mod.rs unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.1).

use super::*;
use super::app_api::connections::{self, AgentTarget};

/// What a command's Vault entries come to once checked and asked for: the values it is given, and what its
/// output is stored as (with the labels of the entries nobody answered for).
type Prepared = (Option<super::shell_secrets::Injected>, (Option<crate::backend::vault::capture::Job>, Vec<String>));

/// Asks for the Vault secrets a command is given and checks the values its output goes into the Vault as, together,
/// so the whole asking fits the Terminal tool's wait. The agent says why first (a rotation's own commands carry the
/// rotation's): a missing reason is refused before anything is asked or run.
async fn prepare_secrets(
    state: &AppState,
    caller: Option<&super::caller::Caller>,
    req: &ShellCreateRequest,
    remote: bool,
    preapproved: Option<&super::shell_secrets::Preapproved>,
) -> Result<Prepared, Response> {
    let gives = req.secrets.as_ref().is_some_and(|m| !m.is_empty())
        || req.stdin_secret.as_deref().is_some_and(|s| !s.trim().is_empty())
        || req.secret_files.as_ref().is_some_and(|m| !m.is_empty())
        || req.capture.as_ref().is_some_and(|c| !c.is_empty());
    let reason = if gives && preapproved.is_none() {
        crate::backend::vault::history::require_reason(req.reason.as_deref()).map_err(|e| (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response())?
    } else {
        req.reason.clone().unwrap_or_default()
    };
    let wanted = super::shell_secrets::Wanted { env: req.secrets.as_ref(), stdin: req.stdin_secret.as_deref(), files: req.secret_files.as_ref(), reason: &reason, caller };
    let cwd = req.cwd.as_deref().unwrap_or("");
    let injecting = super::shell_secrets::inject(state, &req.agent_block_id, req.auth.as_ref(), wanted, remote, &req.cmd, cwd, preapproved);
    let capturing = super::shell_secrets::plan_capture(state, caller, &req.agent_block_id, req.auth.as_ref(), req.capture.as_deref(), &req.cmd, cwd, &reason);
    tokio::try_join!(injecting, capturing).map_err(|(code, why)| (code, Json(json!({ "error": why }))).into_response())
}

/// The pane a shell call acts for: the caller's own, from its token or, without one, its signed identity, never a
/// field of the request. `Err` is the refusal to send.
pub(super) fn calling_pane(
    state: &AppState,
    caller: Option<&super::caller::Caller>,
    auth: Option<&agentmux_common::api_types::UiAutomationAuth>,
) -> Result<String, String> {
    if let Some(uid) = caller.and_then(super::caller::Caller::uid) {
        return crate::backend::reactive::handler::get_global_handler()
            .block_for_uid(uid)
            .ok_or_else(|| "this agent has no pane registered".to_string());
    }
    match auth {
        Some(auth) => crate::server::ui_handlers::verified_block_id(state, caller, auth)
            .map_err(|e| format!("could not verify which agent is asking: {e}")),
        None => Err("a shell call needs the calling agent's token or signed identity, which this call did not carry".to_string()),
    }
}

/// [`calling_pane`] for a request that also names a pane: the proven pane, or the response that refuses the call
/// (the caller could not be proven, or the request names another pane).
pub(super) fn own_pane(
    state: &AppState,
    caller: Option<&super::caller::Caller>,
    named: &str,
    auth: Option<&agentmux_common::api_types::UiAutomationAuth>,
) -> Result<String, Response> {
    let refuse = |why: &str| (StatusCode::FORBIDDEN, Json(json!({ "error": why }))).into_response();
    let pane = calling_pane(state, caller, auth).map_err(|e| refuse(&e))?;
    if !named.is_empty() && named != pane {
        return Err(refuse("this request names another agent's pane: a shell call acts on your own pane, so use your own pane's shell, or message that agent"));
    }
    Ok(pane)
}

/// The refusal when `shell_id` is a shell another pane started; `None` for the caller's own shell, and for an id no
/// shell holds (there is nothing there to act on).
fn refuse_foreign_shell(state: &AppState, caller: Option<&super::caller::Caller>, shell_id: &str) -> Option<Response> {
    let pane = match own_pane(state, caller, "", None) {
        Ok(pane) => pane,
        Err(refusal) => return Some(refusal),
    };
    let owner = state.shell_sessions.get_status(shell_id).block_id;
    (!owner.is_empty() && owner != pane)
        .then(|| (StatusCode::FORBIDDEN, Json(json!({ "error": "this shell belongs to another agent's pane: use your own pane's shell, or message that agent" }))).into_response())
}

/// `POST /api/v1/shell/create` — start a persistent background shell.
///
/// Called by `agentmux-mcp`'s `Shell` tool. Returns immediately with a
/// `shell_id`; the `ShellNodeRunner` streams stdout/stderr to the frontend
/// as `shell_chunk` MPS events without blocking the agent.
pub(super) async fn handle_shell_create(
    State(state): State<AppState>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(mut req): Json<ShellCreateRequest>,
) -> Response {
    match own_pane(&state, caller.as_deref(), &req.agent_block_id, req.auth.as_ref()) {
        Ok(pane) => req.agent_block_id = pane,
        Err(refusal) => return refusal,
    }
    create_shell(state, caller.as_deref(), req, None).await
}

/// A JSON `{ "error": .. }` reply with `status`.
fn refuse(status: StatusCode, error: impl serde::Serialize) -> Response {
    (status, Json(json!({ "error": error }))).into_response()
}

/// Where the command runs, and for an SSH host the agent that asked. Checked before anything is
/// published, so a refused connection (no ssh, a distro that isn't installed, a bad name) fails the
/// call with its reason instead of running the command here.
async fn resolve_target(state: &AppState, req: &ShellCreateRequest) -> Result<(AgentTarget, String), Response> {
    let target = connections::for_agent(&state.broker, req.connection.as_deref()).await.map_err(|e| refuse(StatusCode::BAD_REQUEST, e))?;
    // An SSH host runs with the user's identity: their consent first (asked
    // once, or remembered as "always"), then every ssh prompt goes to them
    // through the askpass bridge, never to the agent.
    let mut ssh_agent = String::new();
    if let AgentTarget::Ssh(dest) = &target {
        // Before anything is asked: with no askpass helper this cannot run, and
        // consent (or an "always") given for it would be given for nothing.
        if crate::backend::remote::askpass::program().is_none() {
            let e = "this AgentMux has no askpass helper (agentmux-bashwrap) to run an agent's SSH command with";
            return Err(refuse(StatusCode::BAD_REQUEST, e));
        }
        ssh_agent = connections::verified_agent(state, &req.agent_block_id, req.auth.as_ref()).map_err(|e| refuse(StatusCode::FORBIDDEN, e))?;
        let connection = dest.name();
        connections::consent_for_ssh(state, &req.agent_block_id, &ssh_agent, &connection, &req.cmd).await.map_err(|e| refuse(StatusCode::FORBIDDEN, e))?;
    }
    Ok((target, ssh_agent))
}

/// Where the command starts. If cwd wasn't supplied by the caller, fall back to the agent block's
/// cmd:cwd — the working directory the agent pane was launched with. Without this, ShellNodeRunner
/// would inherit agentmux-srv's cwd (typically the portable runtime/ dir) instead of the project dir.
///
/// In WSL or over SSH the cwd is a path on the other side, given as is, and the agent's own
/// directory is no fallback for it: the remote home is. A local one is normalized before it reaches
/// the spawner: agents on Windows run inside a bash shell and emit MSYS paths like
/// `/c/Users/user/project`, which `Command::current_dir` rejects with os error 267
/// (ERROR_DIRECTORY); this converts them to native form and expands `~`.
fn effective_cwd(req: &ShellCreateRequest, agent_block: Option<&crate::backend::obj::Block>, remote: bool) -> Option<String> {
    if remote {
        return req.cwd.clone();
    }
    let block_cwd = || {
        agent_block.and_then(|block| {
            let cwd = crate::backend::obj::meta_get_string(&block.meta, "cmd:cwd", "");
            if cwd.is_empty() { None } else { Some(cwd.to_string()) }
        })
    };
    req.cwd.clone().or_else(block_cwd).and_then(|c| crate::backend::base::normalize_working_dir(&c))
}

/// Env parity with the agent CLI: start from the agent block's stored cmd:env (the per-agent env
/// the agent process is launched with — same shape app_api/agent_io.rs / agent_handlers/input.rs
/// read), then let the caller-supplied req.env override on top (explicit Shell env wins).
///
/// NOT forwarded here: the dynamic identity bindings (identity/resolver/inject.rs) and the bundled
/// tools/bin PATH prefix that `build_persistent_spawn_env` (agent_handlers/input.rs) and
/// blockcontroller/shell/lifecycle.rs inject at agent-CLI spawn time — those are resolved live per
/// spawn, not stored in cmd:env. The MCP server (agentmux-mcp) is itself launched by the agent CLI
/// through the bundled tools/bin, so tools it spawns inherit that PATH; shells created here run
/// from agentmux-srv's env plus cmd:env + req.env.
fn base_env(req: &ShellCreateRequest, agent_block: Option<&crate::backend::obj::Block>) -> std::collections::HashMap<String, String> {
    let mut env = agent_block.map(|block| crate::backend::blockcontroller::cmd_env_of(&block.meta)).unwrap_or_default();
    env.extend(req.env.iter().flatten().map(|(k, v)| (k.clone(), v.clone())));
    env
}

/// What the Vault secrets given to the command leave for its runner to hold.
struct SecretRuntime {
    scrubber: Option<Arc<crate::backend::vault::scrub::Scrubber>>,
    stdin_once: Option<zeroize::Zeroizing<String>>,
    secret_dir: Option<crate::backend::vault::files::SecretDir>,
}

/// Puts the injected Vault values into `env` (after the caller's, so the agent can't name a value
/// of its own over one) and their private files in a folder of their own, removed when the runner
/// ends (or at the next start).
fn apply_injected(
    injected: Option<super::shell_secrets::Injected>,
    env: &mut std::collections::HashMap<String, String>,
    went_ahead: &mut Vec<String>,
) -> Result<SecretRuntime, Response> {
    let Some(i) = injected else {
        return Ok(SecretRuntime { scrubber: None, stdin_once: None, secret_dir: None });
    };
    went_ahead.extend(i.went_ahead);
    env.extend(i.env);
    let mut secret_dir = None;
    if !i.files.is_empty() {
        let dir = crate::backend::vault::files::SecretDir::create().map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e))?;
        for (name, value) in &i.files {
            let path = dir.write(name, value).map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e))?;
            env.insert(name.clone(), path.to_string_lossy().into_owned());
        }
        secret_dir = Some(dir);
    }
    Ok(SecretRuntime { scrubber: Some(Arc::new(i.scrubber)), stdin_once: i.stdin, secret_dir })
}

/// The program and arguments that run the command on the other side of a WSL or SSH `target`
/// (`None` runs it here), and for SSH the askpass secret its prompts are answered through.
fn launch_for(
    state: &AppState,
    req: &ShellCreateRequest,
    target: &AgentTarget,
    ssh_agent: &str,
    env: &mut std::collections::HashMap<String, String>,
    cwd_there: &str,
    git_settings: bool,
) -> Result<(Option<(String, Vec<String>)>, Option<String>), Response> {
    match target {
        AgentTarget::Local => Ok((None, None)),
        // WSL passes on only what WSLENV names: the caller's own variables and the gh guard, never
        // the rest of the agent's env.
        AgentTarget::Wsl(distro) => {
            // Whether the distro has an identity of its own (a gh-agent there) is not known from
            // here, and the guard above looked at this machine: keep the person's gh login from
            // a shell in the distro, as every spawn did before the guard became conditional.
            crate::backend::gh_guard::apply_gh_guard_in(env, &crate::backend::gh_guard::guard_config_home());
            let caller_keys: Vec<String> = req.env.iter().flat_map(|e| e.keys().cloned()).collect();
            let wslenv = shell_wslenv(&std::env::var("WSLENV").unwrap_or_default(), &caller_keys, env, git_settings);
            env.insert("WSLENV".to_string(), wslenv);
            let args = crate::backend::remote::wsl::launch(distro, &req.cmd, &[], cwd_there).args;
            Ok((Some(("wsl.exe".to_string(), args)), None))
        }
        AgentTarget::Ssh(dest) => {
            use crate::backend::remote::{askpass, ssh};
            let (Some(ssh_path), Some(askpass_program)) = (ssh::binary(), askpass::program()) else {
                let e = "this AgentMux has no ssh or no askpass helper (agentmux-bashwrap) to run an agent's SSH command with";
                return Err(refuse(StatusCode::BAD_REQUEST, e));
            };
            // Named from AgentMux's own record of the agent and host, never
            // from the request, whose env the agent controls.
            let secret = askpass::grant(askpass::AskpassGrant {
                agent_block_id: req.agent_block_id.clone(),
                agent: ssh_agent.to_string(),
                connection: dest.name(),
                user_pane: false,
            });
            let local_url = std::env::var("AGENTMUX_LOCAL_URL").unwrap_or_default();
            let key = crate::backend::host_grant::key_for_agent_block(&state.mstore, &req.agent_block_id).unwrap_or_else(|| {
                tracing::warn!(block_id = %req.agent_block_id, "an agent's ssh askpass has no grant for its agent, so it keeps the instance key");
                state.auth_key.clone()
            });
            env.extend(askpass::ssh_env(&secret, &askpass_program, &local_url, &key));
            let args = ssh::launch_exec(dest, &req.cmd, cwd_there, ssh::shared_control_dir().as_deref());
            Ok((Some((ssh_path.to_string_lossy().into_owned(), args)), Some(secret)))
        }
    }
}

/// Starts a shell for `req`. `preapproved`: the person approved its secrets with a
/// rotation (`Vault` `rotate`), which runs its commands through here.
pub(super) async fn create_shell(
    state: AppState, caller: Option<&super::caller::Caller>,
    req: ShellCreateRequest,
    preapproved: Option<&super::shell_secrets::Preapproved>,
) -> Response {
    let (target, ssh_agent) = match resolve_target(&state, &req).await {
        Ok(resolved) => resolved,
        Err(refused) => return refused,
    };
    let remote = !matches!(target, AgentTarget::Local);

    // stdin is closed once a Vault value is written to it, so nothing can type there after.
    if req.capture_stdin == Some(true) && req.stdin_secret.as_deref().is_some_and(|s| !s.trim().is_empty()) {
        let e = "stdin_secret and capture_stdin can't be used together: stdin is closed once the value is written";
        return refuse(StatusCode::BAD_REQUEST, e);
    }
    // Vault secrets for this command: the person is asked first, and the values go into this one process (its
    // environment, stdin or private files, further down) and out of its output.
    let (injected, (capture, mut went_ahead)) = match prepare_secrets(&state, caller, &req, remote, preapproved).await {
        Ok(both) => both,
        Err(refused) => return refused,
    };
    let shell_id = uuid::Uuid::new_v4().to_string();
    let title = req.title.as_deref().unwrap_or(&req.cmd).to_string();

    // Read the agent block once for both the cwd and env fallbacks.
    let agent_block = state.mstore.get::<crate::backend::obj::Block>(&req.agent_block_id).ok().flatten();
    let effective_cwd = effective_cwd(&req, agent_block.as_ref(), remote);
    let mut effective_env = base_env(&req, agent_block.as_ref());
    let secrets = match apply_injected(injected, &mut effective_env, &mut went_ahead) {
        Ok(secrets) => secrets,
        Err(refused) => return refused,
    };
    let distro = if let AgentTarget::Wsl(distro) = &target { Some(distro.as_str()) } else { None };
    let git_settings = match reserve_env_for(&state, &req.agent_block_id, distro, &mut effective_env).await {
        Ok(given) => given,
        Err(refused) => return refused,
    };
    let (launch, askpass_secret) = match launch_for(&state, &req, &target, &ssh_agent, &mut effective_env, effective_cwd.as_deref().unwrap_or_default(), git_settings) {
        Ok(launched) => launched,
        Err(refused) => return refused,
    };

    tracing::info!(
        block_id = %req.agent_block_id,
        shell_id = %shell_id,
        cmd = %req.cmd,
        cwd = ?effective_cwd,
        wsl = ?(if let AgentTarget::Wsl(distro) = &target { Some(distro) } else { None }),
        ssh = matches!(target, AgentTarget::Ssh(_)),
        "shell.create"
    );

    // Publish shell_node_create so the frontend inserts the row
    // before the first chunk arrives (avoids a flash of orphaned chunks).
    // persist: 64 — retain up to 64 shell_node_create events per block scope
    // so multiple shells in a pane all replay on WS reconnect / pane remount.
    // (persist: 1 meant only the last shell's create event was kept; earlier
    // shells lost their create event while their shell_chunk events at
    // persist: 1024 still replayed, causing the reducer to silently drop
    // orphaned chunks.)
    let created = crate::backend::shell_node::ShellNodeCreateEvent {
        shell_id: shell_id.clone(),
        cmd: req.cmd.clone(),
        cwd: effective_cwd.clone(),
        title: title.clone(),
        timestamp: agentmux_common::time::now_ms_u64(),
    };
    state.broker.publish_event::<crate::backend::mps_events::ShellNodeCreate>(&created, vec![format!("block:{}", req.agent_block_id)], 64);

    // Spawn the runner — fire-and-forget; events flow independently.
    let runner = crate::backend::shell_node::ShellNodeRunner {
        shell_id: shell_id.clone(),
        block_id: req.agent_block_id,
        cmd: req.cmd,
        title,
        cwd: if launch.is_some() { None } else { effective_cwd },
        launch,
        askpass_secret,
        extra_env: effective_env,
        broker: Arc::clone(&state.broker),
        registry: Arc::clone(&state.shell_sessions),
        capture_stdin: req.capture_stdin.unwrap_or(false),
        scrubber: secrets.scrubber,
        stdin_once: secrets.stdin_once,
        secret_dir: secrets.secret_dir,
        capture,
    };
    // Before the answer: the caller may ask for its status before the runner has run.
    state.shell_sessions.reserve(&runner.shell_id, &runner.block_id, &runner.cmd, &runner.title);
    tokio::spawn(runner.run());

    (StatusCode::OK, Json(ShellCreateResponse { shell_id, approval: super::vault_ask::approval(&went_ahead) })).into_response()
}

/// `POST /api/v1/shell/stop` — stop a running persistent shell.
///
/// Called by `agentmux-mcp`'s `ShellStop` tool. Tree-kills the shell's
/// process group (so `task dev` → `task.exe`/`node` grandchildren die too),
/// which makes the runner publish a `stopped` exit event. Returns `{ stopped }`
/// — false if the id is unknown (never started or already exited).
pub(super) async fn handle_shell_stop(
    State(state): State<AppState>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(req): Json<ShellStopRequest>,
) -> Response {
    if let Some(refusal) = refuse_foreign_shell(&state, caller.as_deref(), &req.shell_id) {
        return refusal;
    }
    let stopped = state.shell_sessions.stop(&req.shell_id);
    tracing::info!(shell_id = %req.shell_id, stopped, "shell.stop");
    (StatusCode::OK, Json(json!({ "stopped": stopped }))).into_response()
}

/// `POST /api/v1/shell/input` — write text to a running shell's stdin (Phase 3b).
///
/// Appends a newline so single answers like "y" work without the caller
/// needing to know the line discipline. Returns `{ written: false }` if the
/// shell is not running or the write fails (e.g. the process closed its stdin).
pub(super) async fn handle_shell_input(
    State(state): State<AppState>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(req): Json<ShellInputRequest>,
) -> Response {
    if let Some(refusal) = refuse_foreign_shell(&state, caller.as_deref(), &req.shell_id) {
        return refusal;
    }
    // Non-blocking send to the stdin relay task — no mutex, no risk of
    // blocking if the child's pipe buffer is full (the relay owns that concern).
    // resolve_stdin distinguishes "not running" from "running but no captured
    // stdin" so the caller gets an actionable reason instead of a bare false.
    let (written, reason) = match state.shell_sessions.resolve_stdin(&req.shell_id) {
        Ok(tx) => {
            let mut text = req.text.clone();
            if !text.ends_with('\n') {
                text.push('\n');
            }
            if tx.send(text).is_ok() {
                tracing::debug!(shell_id = %req.shell_id, "shell.input: written");
                (true, None)
            } else {
                // Relay task gone / channel closed — process closed its stdin.
                tracing::debug!(shell_id = %req.shell_id, "shell.input: write failed");
                (false, Some(ShellInputFailure::WriteFailed))
            }
        }
        Err(failure) => {
            tracing::debug!(shell_id = %req.shell_id, ?failure, "shell.input: no target");
            (false, Some(failure))
        }
    };
    (StatusCode::OK, Json(ShellInputResponse { written, reason })).into_response()
}

/// `POST /api/v1/shell/status` — query a shell's running state (Phase 3b).
///
/// Returns `{ running, exit_code, line_count }`. If the shell_id is unknown
/// (never started or never seen by this sidecar), `running` is false and
/// `exit_code` is absent.
pub(super) async fn handle_shell_status(
    State(state): State<AppState>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(req): Json<ShellStatusRequest>,
) -> Response {
    if let Some(refusal) = refuse_foreign_shell(&state, caller.as_deref(), &req.shell_id) {
        return refusal;
    }
    let s = state.shell_sessions.get_status(&req.shell_id);
    (StatusCode::OK, Json(ShellStatusResponse {
        running: s.running,
        exit_code: s.exit_code,
        line_count: s.line_count,
    }))
    .into_response()
}

/// `POST /api/v1/shell/output` - the cleaned output of a job that was given Vault
/// secrets, to the agent whose pane started it (spec section 7.1). Any other job has
/// no kept output, and another agent's pane is refused.
pub(super) async fn handle_shell_output(
    State(state): State<AppState>,
    caller: Option<axum::Extension<super::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::ShellOutputRequest>,
) -> impl IntoResponse {
    // The pane is the caller's own, from its signed identity: the instance key every agent
    // holds proves nothing about which agent is asking.
    let pane = match crate::server::ui_handlers::verified_block_id(&state, caller.as_deref(), &req.auth) {
        Ok(p) => p,
        Err(e) => return (StatusCode::FORBIDDEN, Json(json!({ "error": format!("could not verify which agent is asking: {e}") }))).into_response(),
    };
    let s = state.shell_sessions.get_status(&req.shell_id);
    let (Some(tail), true) = (s.tail.as_ref(), s.block_id == pane) else {
        let why = "no cleaned output is kept for this job: only a job given Vault secrets keeps it, and only for the pane that started it";
        return (StatusCode::NOT_FOUND, Json(json!({ "error": why }))).into_response();
    };
    let lines: Vec<String> = tail.lock().iter().cloned().collect();
    let truncated = s.line_count as usize > lines.len() || s.tail_clipped;
    (
        StatusCode::OK,
        Json(agentmux_common::api_types::ShellOutputResponse {
            running: s.running,
            exit_code: s.exit_code,
            output: lines.join("\n"),
            truncated,
            captured: s.captured.clone(),
            withheld: s.withheld.clone(),
        }),
    )
        .into_response()
}

// Meta key persisting which sub-block is "this pane's one shell" — the same
// key the human-facing shell drawer uses: `agent-view.tsx` reads it into
// `AgentShellDrawer`'s `shellSubBlockId` prop, and `AgentShellDrawer.tsx`'s
// `onSubBlockCreated` handler writes it. `PtyShell` reuses this instead of
// minting an independent, invisible shell: reusing it means the agent
// drives the SAME shell a human sees in the drawer, and a drawer opened
// later attaches to whatever the agent already started, live output and
// scrollback included.
pub(super) use crate::backend::blockcontroller::META_KEY_SHELL_SUBBLOCK_ID;

// How long an agent's write (input/resize) locks the shell out from human
// keyboard input, refreshed on every subsequent write. Deliberately a lease,
// not an explicit lock/unlock pair: an explicit "release" call is one the
// agent could simply never make (error, crash, forgetting), which would
// leave a human locked out indefinitely — the opposite of "unlock as soon
// as the agent stops." A short, self-expiring window means the frontend
// needs no server push to release it either — it just compares the
// timestamp against its own clock.
pub(super) const AGENT_LOCK_WINDOW_MS: i64 = 4000;

// Meta key holding the lock's absolute expiry (epoch ms). The frontend
// gates human keyboard input purely on `Date.now() < this`, reactively —
// no server-side timer to leak or get stuck; a quiet agent just lets the
// timestamp lapse and control returns on its own.
// pub(crate): `server::websocket`'s `controllerinput` handler also reads
// this — see that handler's own doc comment for why.
pub(crate) use crate::backend::blockcontroller::agent_lock::META_KEY_AGENT_LOCK_UNTIL;

/// Whether `shell_id` is a real `view:"term"` sub-block PARENTED TO
/// `agent_block_id` — the actual safety property Codex asked for (PR
/// #3177): `shell_id` lives in the same block-id namespace as every other
/// pane, and `Layout` exposes block ids for ordinary panes, so without this
/// check an agent could point `PtyShellInput`/`PtyShellStop`/etc. at any
/// controller-backed block (another agent's own CLI pane, a human's
/// terminal pane) and inject input into it or tear it down. Framed as
/// parentage rather than "did `PtyShell` create it" (the original,
/// narrower check) specifically so it also covers the reuse case above: a
/// shell the HUMAN created via the drawer is just as legitimate a target as
/// one `PtyShell` created itself, as long as it's this agent's own pane.
pub(super) fn is_owned_by_agent(
    mstore: &crate::backend::storage::store::Store,
    shell_id: &str,
    agent_block_id: &str,
) -> bool {
    mstore
        .get::<crate::backend::obj::Block>(shell_id)
        .ok()
        .flatten()
        .map(|b| {
            b.parentoref == format!("block:{agent_block_id}")
                && b.meta.get("view").and_then(|v| v.as_str()) == Some("term")
        })
        .unwrap_or(false)
}

/// Merge `meta_update` into `block_id`'s meta and broadcast a
/// `waveobj:update` WS event so every subscribed frontend (the drawer, if
/// open) picks it up immediately — the same two steps the `setmeta` WS
/// handler performs (`websocket.rs`'s `COMMAND_SET_META` handler), factored
/// out since `ptyshell/*` needs the identical pattern from a plain HTTP
/// handler with no `WshRpcEngine` in scope.
pub(super) fn broadcast_meta_update(
    state: &AppState,
    block_id: &str,
    meta_update: &crate::backend::obj::MetaMapType,
) -> Result<(), String> {
    let oref_str = format!("block:{block_id}");
    crate::server::service::object_helpers::update_object_meta(&state.mstore, &oref_str, meta_update)?;
    let block = state
        .mstore
        .must_get::<crate::backend::obj::Block>(block_id)
        .map_err(|e| e.to_string())?;
    let update = crate::backend::obj::MuxObjUpdate {
        updatetype: "update".into(),
        otype: "block".into(),
        oid: block_id.to_string(),
        obj: Some(crate::backend::obj::mux_obj_to_value(&block)),
    };
    state.event_bus.broadcast_event(&crate::backend::eventbus::EventBus::typed_ws_event::<crate::backend::mps_events::MuxObjUpdated>(&update, oref_str));
    Ok(())
}

// ---------------------------------------------------------------------------
// PTY shell handlers (docs/specs/SPEC_AGENT_INTERACTIVE_PTY_SHELL_API_2026_09_10.md)
//
// A REAL PTY, unlike the piped `/api/v1/shell/*` family above — for driving
// genuinely interactive programs (Sharprompt-style wizards, `sudo`, `ssh`,
// REPLs) that check for a real terminal and refuse or misbehave on a pipe.
// Reuses `blockcontroller::shell` verbatim (the same controller backing the
// `term` widget and `AgentShellSubblock.tsx`'s composer-drawer shell) —
// this is a new agent-facing entry point onto existing PTY plumbing, not a
// new PTY implementation.
//
// Every handler here is a plain HTTP call with no WS/tab dependency, same as
// `handle_shell_create` above — deliberately NOT wired through the
// `WshRpcEngine` that `createsubblock`/`controllerresync`/`controllerinput`
// use (those are instantiated per-WebSocket-connection, so they exist only
// while a frontend tab is connected). An agent calling these tools gets a
// live, fully functional PTY regardless of whether any window is open,
// focused, or rendering the shell's `term` sub-block at all.
// ---------------------------------------------------------------------------

/// Shared by both the top-level reuse check and the "lost the atomic
/// claim" fallback in `handle_pty_shell_create`: resync `id`'s controller
/// and reply, or return `None` if `id` doesn't resolve to a real block
/// (stale pointer), OR if its shell has already exited, so the caller
/// falls through to creating a fresh one. A pane has one agent shell: asking
/// for it, while it runs, on another connection than its own is refused (409),
/// not answered with the shell on the wrong machine. An exited one is replaced
/// whatever its connection was.
pub(super) async fn try_attach_to_existing_shell(
    state: &AppState,
    agent_block_id: &str,
    id: &str,
    connection: &str,
) -> Option<axum::response::Response> {
    let block = state.mstore.get::<crate::backend::obj::Block>(id).ok().flatten()?;

    if let Some(conflict) = connection_conflict(&block, connection) {
        if let std::ops::ControlFlow::Break(answer) = settle_connection_conflict(state, agent_block_id, id, &block, conflict) {
            return answer;
        }
    }

    // Baseline BEFORE resync — see `answer_conpty_handshake_if_seen`'s doc
    // comment (Codex P1 on PR #3194) for why this matters: the `term` file
    // is append-only for the block's whole lifetime, so an already-running
    // reused shell's history almost certainly still contains its own old,
    // long-since-answered `ESC[6n` from whenever it first started.
    let baseline_len = state
        .filestore
        .stat(id, "term")
        .ok()
        .flatten()
        .map(|info| info.size as usize)
        .unwrap_or(0);

    if let Err(e) = resync_existing_shell(state, &block) {
        if e == blockcontroller::RESYNC_ERR_ALREADY_EXITED {
            drop_exited_shell(state, agent_block_id, id);
            return None;
        }
        return Some(
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("ptyshell.create: resync existing shell: {e}") })),
            )
                .into_response(),
        );
    }
    // A shell that started or changed connection between the check above and
    // the resync (a concurrent caller) is still not handed out on the wrong one.
    if let Some(conflict) = connection_conflict(&block, connection) {
        return Some(conflict);
    }
    answer_conpty_handshake_if_seen(state, id, baseline_len).await;
    tracing::info!(block_id = %id, parent_id = %agent_block_id, "ptyshell.create: reused");
    Some((StatusCode::OK, Json(PtyShellCreateResponse { shell_id: id.to_string() })).into_response())
}

/// Settled before the resync, which would otherwise start a shell on the
/// block's own connection: a running shell on another connection is refused
/// and left as it is, and so is one this srv run created and is still
/// starting (a concurrent create won the claim). One with no controller from
/// an earlier run (before a srv restart) is replaced, like an exited one,
/// rather than revived on the old connection. An exited one is replaced
/// whatever its connection was.
///
/// `Break(Some(conflict))` refuses, `Break(None)` falls through to a fresh shell, `Continue` goes on to the resync.
fn settle_connection_conflict(
    state: &AppState,
    agent_block_id: &str,
    id: &str,
    block: &crate::backend::obj::Block,
    conflict: axum::response::Response,
) -> std::ops::ControlFlow<Option<axum::response::Response>> {
    use std::ops::ControlFlow;
    let created_this_run = crate::backend::obj::meta_get_string(&block.meta, META_KEY_PTYSHELL_BOOT_ID, "") == *state.boot_id;
    match blockcontroller::get_block_controller_status(id) {
        Some(s) if s.shellprocstatus == blockcontroller::STATUS_RUNNING => ControlFlow::Break(Some(conflict)),
        None if created_this_run => ControlFlow::Break(Some(conflict)),
        None => {
            clear_shell_pointer_if(state, agent_block_id, id);
            tracing::info!(
                block_id = %id,
                parent_id = %agent_block_id,
                "ptyshell.create: pane's shell is not running and was on another connection — falling through to a fresh shell"
            );
            ControlFlow::Break(None)
        }
        Some(_) => ControlFlow::Continue(()),
    }
}

fn resync_existing_shell(state: &AppState, block: &crate::backend::obj::Block) -> Result<(), String> {
    let registry = state.mstore.shared_agent_registry();
    blockcontroller::resync_controller(
        block,
        "ptyshell",
        None,
        false,
        // respawn_if_done=false: don't resurrect a shell that already
        // exited (e.g. the human typed `exit`). The unconditional-respawn
        // default is correct for crash/backend-restart recovery
        // (`TermResyncHandler` on the WS path) but wrong here: every
        // subsequent `PtyShellCreate` against this same pane-shell pointer
        // would otherwise silently respawn it again, each respawn
        // appending a fresh shell-startup banner to the pane's
        // append-only `term` scrollback — indistinguishable from the
        // exited shell's output looping forever. Checked inside
        // `resync_controller` itself (one status read, not a separate
        // check-then-call here) so a shell that exits in the gap between
        // an earlier check and this call can't slip through and get
        // respawned anyway (Codex P2 on PR #3225) — see that parameter's
        // own doc comment.
        false,
        Some(Arc::clone(&state.broker)),
        Some(Arc::clone(&state.event_bus)),
        Some(Arc::clone(&state.mstore)),
        Some(Arc::clone(&state.filestore)),
        Some(Arc::clone(&state.id_store)),
        Some(Arc::clone(&state.identity_store)),
        registry,
        state.boot_id.clone(),
        &state.auth_key,
        Some(Arc::clone(&state.config_watcher)),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Treating an exited shell like a stale pointer (the caller returns
/// `None`) reuses the existing "create a fresh one" fallback in
/// both callers instead of inventing a new response shape.
///
/// Also clear the now-stale pointer on the agent's own block:
/// without this, two concurrent `PtyShellCreate` calls against
/// the same exited pane would both fall through to
/// `handle_pty_shell_create`'s atomic-claim transaction, both
/// read the SAME still-set dead pointer, both take the "lost
/// the race, reuse THEIRS" branch pointing at that same dead
/// id, both find it exited too, and both independently execute
/// the non-transactional "vanished, create for real" fallback —
/// leaving one orphaned live controller and two callers holding
/// different shell_ids for what's supposed to be one pane's one
/// shell (Codex P2 on PR #3225). Clearing the pointer first
/// makes the already-correct atomic claim transaction see
/// "unclaimed" instead of "claimed by a dead id," so its
/// existing single-writer serialization (documented on that
/// transaction) resolves concurrent callers to one winner the
/// normal way.
///
/// GUARDED, not unconditional (ReAgent P1 on this PR, round 2):
/// `resync_controller`'s STATUS_DONE read happens outside
/// any lock — a concurrent resync with `respawn_if_done=true`
/// (e.g. the WS `ControllerResyncCommand`/`TermResyncHandler`
/// path, which always revives a `STATUS_DONE` controller in
/// place) can respawn THIS SAME shell in the gap between that
/// read and this clear. Nulling the pointer unconditionally
/// would then wipe a pointer that's valid again, orphaning a
/// live, correctly-pointed shell — exactly the one-shell-per-
/// pane invariant this PR exists to protect. Re-read the parent
/// fresh and only clear if its pointer still names `id`, the
/// same compare-before-clear pattern this file already uses a
/// few hundred lines down for the identical class of race (see
/// the `parent.meta.get(META_KEY_SHELL_SUBBLOCK_ID) ==
/// Some(child_id.as_str())` guard in the spawn-failure rollback
/// path). Not fully transactional (same as that existing
/// pattern) — a failed/skipped clear just costs one more round
/// trip through the fallback chain, not correctness.
fn drop_exited_shell(state: &AppState, agent_block_id: &str, id: &str) {
    clear_shell_pointer_if(state, agent_block_id, id);
    tracing::info!(
        block_id = %id,
        parent_id = %agent_block_id,
        "ptyshell.create: pane's shell already exited, not respawning — falling through to a fresh shell"
    );
}

/// Block meta on a `PtyShell` block: the srv boot id of the run that created it.
pub(super) const META_KEY_PTYSHELL_BOOT_ID: &str = "ptyshell:bootid";

/// Clear the agent block's shell pointer, if it still names `id` (see the
/// exited-shell branch of `try_attach_to_existing_shell` for why it is
/// compare-before-clear), so the next create claims a fresh shell.
fn clear_shell_pointer_if(state: &AppState, agent_block_id: &str, id: &str) {
    if let Ok(mut parent) = state.mstore.must_get::<crate::backend::obj::Block>(agent_block_id) {
        if parent.meta.get(META_KEY_SHELL_SUBBLOCK_ID).and_then(|v| v.as_str()) == Some(id) {
            parent.meta.insert(META_KEY_SHELL_SUBBLOCK_ID.to_string(), serde_json::Value::Null);
            if state.mstore.update(&mut parent).is_ok() {
                let update = crate::backend::obj::MuxObjUpdate {
                    updatetype: "update".into(),
                    otype: "block".into(),
                    oid: agent_block_id.to_string(),
                    obj: Some(crate::backend::obj::mux_obj_to_value(&parent)),
                };
                state.event_bus.broadcast_event(&crate::backend::eventbus::EventBus::typed_ws_event::<crate::backend::mps_events::MuxObjUpdated>(&update, format!("block:{agent_block_id}")));
            }
        }
    }
}

/// 409 when the pane's running shell is on another connection than `wanted`.
/// PtyShellStop releases the keyboard lock and leaves the shell running, so
/// ending the shell is the way to switch.
pub(super) fn connection_conflict(
    shell_block: &crate::backend::obj::Block,
    wanted: &str,
) -> Option<axum::response::Response> {
    let running_on = crate::backend::obj::meta_get_string(
        &shell_block.meta,
        blockcontroller::META_KEY_CONNECTION,
        "local",
    );
    if crate::backend::remote::conn::same_connection(&running_on, wanted) {
        // An SSH shell the user opened (not started for an agent) has an ssh
        // that asks for passwords and host keys in its own terminal, which an
        // agent reads and types into: it is never shared with an agent.
        let ssh = matches!(
            crate::backend::remote::ConnTarget::parse(&running_on),
            Ok(crate::backend::remote::ConnTarget::Ssh(_))
        );
        let for_an_agent = !crate::backend::obj::meta_get_string(
            &shell_block.meta,
            crate::backend::remote::askpass::META_KEY_AGENT_BLOCK,
            "",
        )
        .is_empty();
        if ssh && !for_an_agent {
            let error = format!(
                "this pane's shell on '{running_on}' was opened by the user, and its ssh may ask for a \
                 password in it, so an agent cannot share it. Use Terminal with action \"run\" and background: true instead, or ask the user to close it."
            );
            return Some((StatusCode::CONFLICT, Json(json!({ "error": error }))).into_response());
        }
        return None;
    }
    let error = format!(
        "this pane's shell is running on '{running_on}', not '{wanted}'. \
         End it with Terminal action \"type\" (text \"exit\", submit: true) and open it again, \
         or open it with connection '{running_on}' to use it"
    );
    Some((StatusCode::CONFLICT, Json(json!({ "error": error }))).into_response())
}

/// The values a Shell command's env takes from the server, applied after
/// the request's `env` and the injected secrets so neither can set them: the
/// agent's current identity over a persisted or requested one, as its own
/// spawn has it (`identity_env`), the plain-`gh` guard the agent itself gets,
/// and no account cloud login.
fn reserve_agent_env(
    mstore: &crate::backend::storage::store::Store,
    agent_block_id: &str,
    distro: Option<&str>,
    env: &mut std::collections::HashMap<String, String>,
) -> bool {
    let mut git_settings = false;
    crate::server::agent_handlers::identity_env::carry_block_slug_identity_env(mstore, agent_block_id, env);
    crate::backend::gh_guard::apply_gh_guard(env);
    if let Some(block) = mstore.get::<crate::backend::obj::Block>(agent_block_id).ok().flatten() {
        git_settings = crate::backend::git_program_settings::apply_for_spawn_in(env, &block.meta, distro);
    }
    crate::backend::account_login_guard::strip_account_login(env);
    git_settings
}

/// [`reserve_agent_env`], and for a WSL command off the async threads (reading a distro's own git configuration waits on
/// `wsl.exe`). Whether the git settings were given, or why the command is refused.
async fn reserve_env_for(state: &AppState, block_id: &str, distro: Option<&str>, env: &mut std::collections::HashMap<String, String>) -> Result<bool, Response> {
    let Some(distro) = distro else { return Ok(reserve_agent_env(&state.mstore, block_id, None, env)) };
    let (mstore, block_id, distro, mut owned) = (state.mstore.clone(), block_id.to_string(), distro.to_string(), std::mem::take(env));
    let (owned, given) = tokio::task::spawn_blocking(move || {
        let given = reserve_agent_env(&mstore, &block_id, Some(&distro), &mut owned);
        (owned, given)
    })
    .await
    .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("the command's environment could not be prepared: {e}")))?;
    *env = owned;
    Ok(given)
}

/// `WSLENV` for a Shell command in a distro: the caller's own variables and
/// the reserved identity [`reserve_agent_env`] set, so the command names the
/// agent there as it would on Windows (`wsl::AGENT_IDENTITY_ENV`).
/// With `git_settings` (the folder is one the rule holds for) the variables of the git settings cross too.
fn shell_wslenv(existing: &str, caller_keys: &[String], env: &std::collections::HashMap<String, String>, git_settings: bool) -> String {
    let identity = crate::backend::remote::wsl::AGENT_IDENTITY_ENV.into_iter().filter(|k| env.contains_key(*k)).map(str::to_string);
    let git = if git_settings { crate::backend::git_program_settings::wsl_keys(env) } else { Vec::new() };
    let keys: Vec<String> = caller_keys.iter().cloned().chain(identity).chain(git).collect();
    let listed = crate::backend::remote::wsl::wslenv_with(existing, keys.iter().map(String::as_str));
    listed
}

#[cfg(test)]
mod reserved_env_tests {
    /// The Windows side's `GIT_CONFIG_*` entries (the publish guard's hooks path) cross into a distro only with the git
    /// settings, which are given for a folder the rule holds for; elsewhere what crosses is as it was.
    #[test]
    fn the_git_variables_cross_into_wsl_only_with_the_git_settings() {
        let env: std::collections::HashMap<String, String> = [("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "core.hooksPath"), ("GIT_CONFIG_VALUE_0", "C:/hooks")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let without = super::shell_wslenv("", &[], &env, false);
        assert!(!without.contains("GIT_CONFIG"), "{without}");
        let with = super::shell_wslenv("", &[], &env, true);
        for key in ["GIT_CONFIG_COUNT", "GIT_CONFIG_KEY_0", "GIT_CONFIG_VALUE_0"] {
            assert!(with.split(':').any(|p| p == key), "{key} in {with}");
        }
    }

    /// The reserved identity crosses into a distro beside the caller's own
    /// variables; `GH_CONFIG_DIR` as a translated path; a key the env lacks
    /// isn't listed.
    #[test]
    fn the_reserved_identity_crosses_into_wsl() {
        let env: std::collections::HashMap<String, String> =
            ["AGENTMUX_AGENT_ID", "AGENTMUX_AGENT_SLUG", "MUXBUS_AGENT_ID", "GIT_AUTHOR_EMAIL"]
                .into_iter()
                .map(|k| (k.to_string(), "loap-3".to_string()))
                .collect();
        let wslenv = super::shell_wslenv("", &["MY_VAR".to_string()], &env, false);
        let names: Vec<&str> = wslenv.split(':').collect();
        for key in ["MY_VAR", "AGENTMUX_AGENT_ID", "AGENTMUX_AGENT_SLUG", "MUXBUS_AGENT_ID", "GIT_AUTHOR_EMAIL", "GH_CONFIG_DIR/p"] {
            assert!(names.contains(&key), "{key} in {wslenv}");
        }
        assert!(!names.contains(&"GIT_COMMITTER_NAME"), "{wslenv}");
        assert!(!wslenv.contains("AGENTMUX_AUTH_KEY"), "{wslenv}");
    }

    /// A request carrying the agent's old id (and its slug, MuxBus id, git
    /// email) ends with the definition's: the reserved values are applied
    /// last.
    #[test]
    fn a_request_env_cannot_put_back_an_old_identity() {
        use crate::backend::storage::store::Store;
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def("uid-shell", "Loap #3", "claude", "host", 1, "");
        def.slug = "loap-3".to_string();
        store.agent_def_insert(&mut def).unwrap();
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert("view".to_string(), serde_json::json!("agent"));
        meta.insert("agentId".to_string(), serde_json::json!("uid-shell"));
        let mut block = crate::backend::obj::Block { oid: "block-shell".to_string(), meta, ..Default::default() };
        store.insert(&mut block).unwrap();

        let old = "loap-loap-2-loap-3";
        let mut env: std::collections::HashMap<String, String> = [
            ("AGENTMUX_AGENT_ID", old),
            ("AGENTMUX_AGENT_SLUG", old),
            ("MUXBUS_AGENT_ID", old),
            ("GIT_AUTHOR_EMAIL", "loap-loap-2-loap-3@agents.local"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        super::reserve_agent_env(&store, "block-shell", None, &mut env);
        for key in ["AGENTMUX_AGENT_ID", "AGENTMUX_AGENT_SLUG", "MUXBUS_AGENT_ID"] {
            assert_eq!(env[key], "loap-3", "{key}");
        }
        assert_eq!(env["GIT_AUTHOR_EMAIL"], "loap-3@agents.local");
        assert!(env["GH_CONFIG_DIR"].ends_with("gh-loap-3"));
    }

    /// A command an agent runs in a folder a container agent can write has git settings that run nothing of the
    /// folder's own configuration; a command of an agent in any other folder has none added.
    #[test]
    fn a_shell_command_in_a_shared_folder_has_git_that_runs_nothing_the_folder_names() {
        use crate::backend::storage::store::Store;
        let (data, shared, plain) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        crate::backend::mcp_config_file::with_data_home(data.path(), || {
            crate::backend::mcp_folder_rule::mark(&shared.path().to_string_lossy());
            let store = Store::open_in_memory().unwrap();
            for (id, folder) in [("block-shared", shared.path()), ("block-plain", plain.path())] {
                let mut meta = crate::backend::obj::MetaMapType::new();
                meta.insert("view".to_string(), serde_json::json!("agent"));
                meta.insert("agentMode".to_string(), serde_json::json!("host"));
                meta.insert("cmd:cwd".to_string(), serde_json::json!(folder.to_string_lossy()));
                let mut block = crate::backend::obj::Block { oid: id.to_string(), meta, ..Default::default() };
                store.insert(&mut block).unwrap();
            }
            let given = |block: &str| {
                let mut env = std::collections::HashMap::new();
                super::reserve_agent_env(&store, block, None, &mut env);
                env
            };
            let shared_env = given("block-shared");
            assert!(shared_env.values().any(|v| v == "core.fsmonitor"), "{shared_env:?}");
            assert_eq!(shared_env.get("GIT_PROXY_COMMAND").map(String::as_str), Some(""));
            let plain_env = given("block-plain");
            assert!(!plain_env.values().any(|v| v == "core.fsmonitor") && !plain_env.contains_key("GIT_PROXY_COMMAND"), "{plain_env:?}");
        });
    }
}

#[cfg(test)]
mod shared_shell_tests {
    use super::connection_conflict;

    fn shell(conn: &str, for_agent: bool) -> crate::backend::obj::Block {
        let mut b = crate::backend::obj::Block::default();
        b.meta.insert("connection".into(), serde_json::json!(conn));
        if for_agent {
            b.meta.insert(
                crate::backend::remote::askpass::META_KEY_AGENT_BLOCK.into(),
                serde_json::json!("agent-pane"),
            );
        }
        b
    }

    /// The user's own SSH shell (its ssh prompts in its terminal) is never
    /// handed to an agent; one started for an agent, or a local one, is.
    #[test]
    fn an_agent_never_shares_the_users_own_ssh_shell() {
        assert!(connection_conflict(&shell("atrium", false), "atrium").is_some());
        assert!(connection_conflict(&shell("atrium", true), "atrium").is_none());
        assert!(connection_conflict(&shell("local", false), "local").is_none());
        assert!(connection_conflict(&shell("wsl://Ubuntu", false), "wsl://Ubuntu").is_none());
        assert!(connection_conflict(&shell("atrium", true), "local").is_some(), "another connection");
    }
}

#[cfg(test)]
#[path = "http_shell_create_tests.rs"]
mod create_tests;
