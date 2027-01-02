// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Claude's sign-in run in its agent's container, from the pane (`claude auth login`, as an exec there; the code the person
//! pastes is written to its input).
//!
//! The containers of an account share one login folder (`own_login`), so a sign-in never writes into it directly: it signs
//! in to a temporary folder of the container, and the new login is moved into the shared one only when it succeeded and is
//! the agent's account. A sign-in that is cancelled, fails, times out or picks another account changes nothing. The move
//! is a command run in the container: AgentMux still never reads the login.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::backend::container::acp_channel::{self, AcpExecSpec, ContainerAcpProcess, DockerExec, ExecApi, ExecRequest, AGENT_USER};
use crate::backend::container::own_login::CONTAINER_LOGIN_DIR;
use crate::backend::container::{acp_start, CONTAINER_WORKSPACE_DIR};
use crate::backend::storage::store::{IdentityAccount, SecretRef};
use crate::identity::account_email::{email_from_oauth_dir, organization_id_from_oauth_dir, organization_name_from_oauth_dir};
use crate::identity::auth_session::{AuthSessionManager, StartSessionResult};

use super::AppState;

/// How long the person has to finish in the browser and paste the code.
const SIGN_IN_LIMIT: Duration = Duration::from_secs(600);

/// `$1` is the temporary folder the sign-in wrote, `$2` the account's shared login folder. The new file replaces the old
/// one in a single rename, under the CLI's own two locks, folders shared by every container of the account: the refresh
/// lock, so a refresh of the old login (which blanks the file when refused) can't end on top of the new one, then the
/// lock the CLI writes that file under. A lock two minutes old was abandoned. The whole fits in the time a short
/// exec is given.
const COMMIT_SCRIPT: &str = r#"set -e
[ -f "$1/store/.credentials.json" ] || exit 3
[ -d "$2" ] || exit 4
umask 077
refresh="$2/.oauth_refresh.lock"
write="$2/.storage-write.lock"
new="$2/.credentials.json.agentmux-signin"
tries=0
take() {
  until mkdir "$1" 2>/dev/null; do
    if [ -n "$(find "$1" -maxdepth 0 -mmin +1 2>/dev/null)" ]; then rm -rf "$1"; continue; fi
    tries=$((tries+1))
    [ "$tries" -lt 35 ] || exit 6
    sleep 0.2
  done
}
take "$refresh"
trap 'rmdir "$refresh" 2>/dev/null || true' EXIT
take "$write"
trap 'rm -f "$new"; rmdir "$write" "$refresh" 2>/dev/null || true' EXIT
cp "$1/store/.credentials.json" "$new"
mv -f "$new" "$2/.credentials.json""#;

/// Removes what a sign-in left when AgentMux ended under it, then makes this one's folders (`$1`).
const PREPARE_SCRIPT: &str = r#"find /tmp -maxdepth 1 -name 'agentmux-signin-*' -mmin +15 -exec rm -rf {} + 2>/dev/null
umask 077
mkdir -p "$1/config" "$1/store""#;

/// The CLI ends by itself after this many seconds, should AgentMux not be there to end it.
const CLI_LIMIT_SECS: &str = "660";

/// Who a Claude login is for, as far as it says.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Who {
    pub email: Option<String>,
    /// The organisation's id, which is what is compared: its name can be changed at the provider.
    pub organization_id: Option<String>,
    pub organization: Option<String>,
}

/// `claude auth status`'s answer; `None` when it does not say signed in.
pub(crate) fn signed_in_as(output: &str) -> Option<Who> {
    let json = output.get(output.find('{')?..=output.rfind('}')?)?;
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("loggedIn")?.as_bool() != Some(true) {
        return None;
    }
    let text = |key: &str| value.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    Some(Who { email: text("email"), organization_id: text("orgId"), organization: text("orgName") })
}

/// Why a login for `got` must not replace the one of an agent whose account is `expected`; `None` when nothing says they
/// differ.
pub(crate) fn other_account(expected: &Who, got: &Who) -> Option<String> {
    let differs = |a: &Option<String>, b: &Option<String>| matches!((a, b), (Some(a), Some(b)) if !a.eq_ignore_ascii_case(b));
    let named = |who: &Who| {
        let email = who.email.clone().unwrap_or_else(|| "another account".to_string());
        match &who.organization {
            Some(organization) => format!("{email} ({organization})"),
            None => email,
        }
    };
    (differs(&expected.email, &got.email) || differs(&expected.organization_id, &got.organization_id)).then(|| {
        format!(
            "You signed in as {}, but this agent's account is {}. Nothing was changed. Sign in again and pick that account.",
            named(got),
            named(expected)
        )
    })
}

/// Who the account whose folder is `config_dir` is for: what this computer's login there says, else the address saved on
/// the account, which an earlier container sign-in may be the only one to have reported.
fn expected_for(accounts: &[IdentityAccount], config_dir: &str) -> Who {
    let saved = || {
        let account = accounts.iter().find(|a| matches!(&a.secret_ref, SecretRef::OAuthConfigDir { dir } if dir == config_dir))?;
        account.context.get("email")?.as_str().filter(|e| e.contains('@')).map(str::to_string)
    };
    Who {
        email: email_from_oauth_dir("claude", config_dir).or_else(saved),
        organization_id: organization_id_from_oauth_dir("claude", config_dir),
        organization: organization_name_from_oauth_dir("claude", config_dir),
    }
}

/// The CLI's own last words, without the prompt it wrote them after.
fn said(line: &str) -> &str {
    line.rsplit("Paste code here if prompted >").next().unwrap_or(line).trim()
}

/// Start the sign-in of the container agent in pane `block_id`, or join the one already running for its account: two panes
/// asking at once are served by one.
pub(crate) fn start(state: &AppState, block_id: &str) -> StartSessionResult {
    let mgr = state.auth_session_manager.clone();
    let config_dir = config_dir_of_pane(state, block_id);
    let key = config_dir.as_ref().ok().map(|dir| format!("container-login:{dir}"));
    let (started, joined) = mgr.join_or_start_session("claude".to_string(), key);
    match config_dir {
        _ if joined => {}
        Ok(config_dir) => {
            let deps = super::agent_handlers::AgentTurnDeps::from_state(state);
            let (stdin_tx, stdin_rx) = tokio::sync::mpsc::channel::<String>(4);
            let session_id = started.session_id.clone();
            let handle = tokio::spawn(run(mgr.clone(), session_id, deps, block_id.to_string(), config_dir, stdin_rx));
            mgr.attach_process(&started.session_id, handle, stdin_tx);
        }
        Err(why) => {
            mgr.finish_failure(&started.session_id, why);
        }
    }
    started
}

/// The config dir of the account the pane's agent is bound to, as a turn would get it.
fn config_dir_of_pane(state: &AppState, block_id: &str) -> Result<String, String> {
    let meta = super::agent_media_files::pane_meta(state, block_id).ok_or("this pane is not a container agent's")?;
    let mut env = crate::backend::blockcontroller::cmd_env_of(&meta);
    crate::identity::resolver::inject_identity_env(state.mstore.clone(), state.id_store.clone(), state.identity_store.clone(), block_id, &mut env)
        .map_err(|e| e.to_string())?;
    env.remove("CLAUDE_CONFIG_DIR")
        .filter(|dir| !dir.is_empty())
        .ok_or_else(|| "This agent has no Claude account to sign in. Pick one for it first.".to_string())
}

/// Ends the sign-in's process and removes its temporary folder when the task that holds them ends or is dropped (a cancel
/// aborts the task): both are the container's, so neither goes with the task.
struct CleanUp {
    api: Arc<dyn ExecApi>,
    folder: String,
    process: Option<ContainerAcpProcess>,
}

impl Drop for CleanUp {
    fn drop(&mut self) {
        let (api, process) = (self.api.clone(), self.process.take());
        let remove = request(vec!["rm".to_string(), "-rf".to_string(), self.folder.clone()], Vec::new());
        tokio::spawn(async move {
            if let Some(mut process) = process {
                process.kill().await;
            }
            let _ = api.run_short(remove).await;
        });
    }
}

fn request(argv: Vec<String>, env: Vec<(String, String)>) -> ExecRequest {
    ExecRequest { argv, env, working_dir: Some(CONTAINER_WORKSPACE_DIR.to_string()), user: AGENT_USER.to_string(), attach_stdin: false }
}

async fn run(
    mgr: Arc<AuthSessionManager>,
    session_id: String,
    deps: super::agent_handlers::AgentTurnDeps,
    block_id: String,
    config_dir: String,
    stdin_rx: tokio::sync::mpsc::Receiver<String>,
) {
    match sign_in(&mgr, &session_id, &deps, &block_id, &config_dir, stdin_rx).await {
        Ok(true) => {
            tracing::info!(session_id = %session_id, "container sign-in succeeded");
            mgr.finish_success(&session_id, String::new(), None);
            crate::server::account_episodes::after_container_sign_in(&block_id);
        }
        // Cancelled meanwhile: the session already says so.
        Ok(false) => {}
        Err(why) => {
            tracing::warn!(session_id = %session_id, "container sign-in could not finish");
            mgr.finish_failure(&session_id, why);
        }
    }
    mgr.detach_process(&session_id);
}

/// How long readying the container may take: as long as the pane waits.
const READY_LIMIT: Duration = Duration::from_secs(30 * 60);

/// Readies the agent's container, keeping the sign-in's session alive meanwhile.
async fn ready_container(
    mgr: &AuthSessionManager,
    session_id: &str,
    deps: &super::agent_handlers::AgentTurnDeps,
    block_id: &str,
) -> Result<super::agent_handlers::container_turn::SignInTarget, String> {
    let ready = super::agent_handlers::container_turn::ready_for_sign_in(deps, block_id);
    keeping_the_session(mgr, session_id, READY_LIMIT, ready).await
}

/// Runs `work` while restarting the session's clock: an image to get or a CLI to install must not use up the time the
/// sign-in has. It ends after `limit`, so that work which hangs can't leave a sign-in that every later one joins.
async fn keeping_the_session<T>(
    mgr: &AuthSessionManager,
    session_id: &str,
    limit: Duration,
    work: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let kept = async {
        tokio::pin!(work);
        loop {
            match tokio::time::timeout(Duration::from_secs(60), &mut work).await {
                Ok(done) => return done,
                Err(_) => mgr.restart_clock(session_id),
            }
        }
    };
    let too_long = || Err("The agent's container took more than 30 minutes to get ready, so the sign-in didn't start. Try again.".to_string());
    tokio::time::timeout(limit, kept).await.unwrap_or_else(|_| too_long())
}

/// The sign-in itself: `true` when the container is signed in, `false` when it was cancelled, else why it did not.
async fn sign_in(
    mgr: &Arc<AuthSessionManager>,
    session_id: &str,
    deps: &super::agent_handlers::AgentTurnDeps,
    block_id: &str,
    config_dir: &str,
    mut stdin_rx: tokio::sync::mpsc::Receiver<String>,
) -> Result<bool, String> {
    let target = ready_container(mgr, session_id, deps, block_id).await?;
    let api: Arc<dyn ExecApi> = Arc::new(DockerExec::new(target.cm, target.container.clone()));
    let folder = format!("/tmp/agentmux-signin-{session_id}");
    let env = vec![
        ("CLAUDE_CONFIG_DIR".to_string(), format!("{folder}/config")),
        ("CLAUDE_SECURESTORAGE_CONFIG_DIR".to_string(), format!("{folder}/store")),
    ];
    let prepare = ["sh", "-c", PREPARE_SCRIPT, "agentmux-prepare", folder.as_str()].map(String::from);
    let mut clean = CleanUp { api: api.clone(), folder: folder.clone(), process: None };
    let made = api.run_short(request(prepare.to_vec(), Vec::new())).await.map_err(|e| e.user_message())?;
    if made.exit != Some(0) {
        return Err("Couldn't start the sign-in in the agent's container.".to_string());
    }

    let claude = |args: &[&str]| acp_start::harness_argv(&target.command, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    let mut login = ["timeout", "--foreground", CLI_LIMIT_SECS].map(String::from).to_vec();
    login.extend(claude(&["auth", "login"]));
    let spec = AcpExecSpec { argv: login, env: env.clone(), working_dir: CONTAINER_WORKSPACE_DIR.to_string() };
    let launched = acp_channel::launch(api.clone(), spec).await.map_err(|e| e.user_message())?;
    clean.process = Some(launched.process);
    // The person's time starts now.
    mgr.restart_clock(session_id);
    tracing::info!(session_id = %session_id, container = %target.container, "container sign-in started");

    let last_line = Arc::new(Mutex::new(String::new()));
    let readers = [
        read(mgr.clone(), session_id.to_string(), launched.stdout, last_line.clone()),
        read(mgr.clone(), session_id.to_string(), launched.stderr, last_line.clone()),
    ];
    // The pasted code goes to the CLI's input, never into an argument or a log.
    let mut stdin = launched.stdin;
    let writer = tokio::spawn(async move {
        while let Some(code) = stdin_rx.recv().await {
            if stdin.write_all(format!("{}\n", code.trim()).as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                break;
            }
        }
    });

    let Some(process) = clean.process.as_mut() else { return Ok(false) };
    let exit = tokio::time::timeout(SIGN_IN_LIMIT, process.wait()).await;
    writer.abort();
    let exit = exit.map_err(|_| "The sign-in wasn't finished within 10 minutes. Sign in again to get a new link.".to_string())?;
    for reader in readers {
        let _ = reader.await;
    }
    if exit.code != 0 {
        let words = last_line.lock().unwrap().clone();
        return Err(match words.is_empty() {
            false => words,
            true => exit.reason.unwrap_or_else(|| format!("The sign-in ended with exit code {}.", exit.code)),
        });
    }

    let status = api.run_short(request(claude(&["auth", "status"]), env)).await.map_err(|e| e.user_message())?;
    let got = signed_in_as(&status.output).ok_or("The sign-in ended, but Claude doesn't say it is signed in.")?;
    let expected = expected_for(&deps.id_store.identity_list(None).unwrap_or_default(), config_dir);
    if let Some(why) = other_account(&expected, &got) {
        return Err(why);
    }
    if mgr.ended(session_id) {
        return Ok(false);
    }
    let commit = ["sh", "-c", COMMIT_SCRIPT, "agentmux-commit", folder.as_str(), CONTAINER_LOGIN_DIR].map(String::from);
    let moved = api.run_short(request(commit.to_vec(), Vec::new())).await.map_err(|e| e.user_message())?;
    match moved.exit {
        Some(0) => {}
        Some(6) => return Err("The login was busy being renewed, so nothing was changed. Sign in again.".to_string()),
        _ => return Err("Signed in, but the container couldn't save the login.".to_string()),
    }
    // The container's own answer, from where a turn reads the login.
    let live = api.run_short(request(claude(&["auth", "status"]), Vec::new())).await.map_err(|e| e.user_message())?;
    if live.exit != Some(0) {
        return Err("The login was saved, but the agent's container still says it is not signed in.".to_string());
    }
    if let Some(email) = got.email {
        crate::server::account_episodes::after_container_address(config_dir, &email);
        mgr.note_email(session_id, email);
    }
    Ok(true)
}

/// Reads the CLI's output: the line with the link goes to the session, and the last line is kept as what it said.
fn read(mgr: Arc<AuthSessionManager>, session_id: String, output: tokio::io::DuplexStream, last: Arc<Mutex<String>>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut lines = BufReader::new(output).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            // Only the link's line: a line that reads as success would end the session before the login is checked.
            if line.contains("https://") {
                let _ = mgr.record_line(&session_id, &line);
            } else if !said(&line).is_empty() {
                *last.lock().unwrap() = said(&line).to_string();
            }
        }
    })
}

#[cfg(test)]
#[path = "identity_auth_container_claude_tests.rs"]
mod tests;
