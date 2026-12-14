// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A harness's sign-in run in its agent's container (task #50106, `SPEC_ACP_AGENTS_IN_CONTAINERS_2026_12_09.md` G3).
//!
//! A container agent's `HERMES_HOME` is a folder of its own volume, and no credential of the host is copied or mounted in, so a
//! sign-in made on the host never reaches it. The harness's own sign-in is run where the agent is instead: the same
//! `hermes auth add nous --type oauth --no-browser` as the host's, as one more exec in the agent's container (the channel the
//! agent's own session uses, `acp_channel`), so the credential is written by the unmodified tool into the agent's own volume
//! and stays there. Its link and code are read off its output into an `auth.*` session, which the sign-in panel polls as it
//! does for a login on the host; the browser is opened on the host by the page, as there. A Hermes that is signed in and has no
//! model is then given Hermes's own default (`hermes_default_model.rs` does the same at the launch of a native agent).
//!
//! Only the command named here runs, never an argument vector of the caller's: the request says which pane and which harness.

use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::backend::container::acp_channel::{self, AcpExecSpec, ContainerAcpProcess, DockerExec, ExecApi, ExecRequest, AGENT_USER};
use crate::backend::container::{acp_start, CONTAINER_WORKSPACE_DIR};
use crate::identity::auth_session::AuthSessionManager;

/// The sign-in of a harness that has one in its container: the arguments of its program. Hermes's Nous Portal sign-in.
const HERMES_SIGN_IN: [&str; 6] = ["auth", "add", "nous", "--type", "oauth", "--no-browser"];
/// Whether the harness says it is signed in: the arguments of its program, and the line its answer has when it is.
const HERMES_STATUS: [&str; 3] = ["auth", "status", "nous"];
const HERMES_SIGNED_IN: &str = "nous: logged in";

/// Gives a signed-in Hermes the model it uses for the Portal when none was picked. `$1` is the program. Every step that does not
/// apply ends it quietly: a model already set (`config get` prints one), no Python of the install, a name that is not a plain id.
const HERMES_SEED_SCRIPT: &str = r#"h="$1"
cur=$("$h" config get model.default 2>/dev/null) && case "$cur" in ""|None|null|"''"|'""') ;; *) exit 0 ;; esac
p=$(command -v "$h") || exit 1
py="$(dirname "$p")/python"
[ -x "$py" ] || py=$(head -n 1 "$p" | sed 's/^#![[:space:]]*//; s/[[:space:]].*$//')
[ -x "$py" ] || exit 1
m=$("$py" -I -c "from hermes_cli.models import get_default_model_for_provider as g; print(g('nous'))") || exit 1
case "$m" in ""|*[!A-Za-z0-9._:/@+-]*) exit 1 ;; esac
"$h" config set model.default "$m" && "$h" config set model.provider nous"#;

/// What a container sign-in runs: the harness, the program as the container names it, and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContainerSignIn {
    pub container: String,
    pub command: String,
    pub provider: &'static str,
}

impl ContainerSignIn {
    /// The sign-in for `provider` in the container of the pane whose settings are `meta`; why not when there is none.
    pub(crate) fn of(provider: &str, meta: &crate::backend::obj::MetaMapType) -> Result<Self, String> {
        if crate::backend::providers::resolve_provider_alias(provider) != "hermes" {
            return Err(format!("{provider} has no sign-in to run in a container. Give it a model route or a key."));
        }
        let container = crate::backend::container::container_of_meta(meta).ok_or("this pane is not a container agent's")?;
        // The program as the image names it: the pane's own word, else the provider's usual command.
        let named = crate::backend::obj::meta_get_string(meta, "agent:container_command", "");
        let command = if named.is_empty() { "hermes".to_string() } else { named };
        Ok(Self { container, command, provider: "hermes" })
    }

    pub(crate) fn sign_in_args(&self) -> Vec<String> {
        HERMES_SIGN_IN.iter().map(|a| a.to_string()).collect()
    }

    /// The sign-in's argument vector, with its input from `/dev/null`: an exec's input cannot be closed through Docker, so a
    /// question the sign-in asks (to take a Portal sign-in another profile made) would wait for ever with no tty.
    fn sign_in_argv(&self) -> Vec<String> {
        let mut args = vec!["-c".to_string(), r#"exec "$@" </dev/null"#.to_string(), "agentmux-sign-in".to_string(), self.command.clone()];
        args.extend(self.sign_in_args());
        acp_start::harness_argv("sh", &args)
    }

    fn status_args(&self) -> Vec<String> {
        HERMES_STATUS.iter().map(|a| a.to_string()).collect()
    }

    /// The harness's home in the agent's volume: where its sign-in is written, and read by the agent's own session.
    pub(crate) fn env(&self) -> Vec<(String, String)> {
        vec![("HERMES_HOME".to_string(), acp_start::provider_home(self.provider))]
    }

    fn seed_argv(&self) -> Vec<String> {
        acp_start::harness_argv("sh", &["-c".to_string(), HERMES_SEED_SCRIPT.to_string(), "agentmux-seed".to_string(), self.command.clone()])
    }
}

/// Whether the harness's `auth status` answer says signed in.
pub(crate) fn status_says_signed_in(output: &str) -> bool {
    output.lines().any(|l| l.trim() == HERMES_SIGNED_IN)
}

/// Ends the process of the sign-in when the task that holds it is dropped (a cancel aborts the task): the exec is the container's,
/// so it does not end with the task.
struct StopOnDrop(Option<ContainerAcpProcess>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if let Some(mut process) = self.0.take() {
            tokio::spawn(async move { process.kill().await });
        }
    }
}

/// Runs the sign-in in the background and records it in session `session_id`; the task is attached to the session, so cancelling
/// the session ends it and the exec with it.
pub(crate) fn spawn(mgr: Arc<AuthSessionManager>, session_id: String, sign_in: ContainerSignIn) {
    // Nothing is written to the sign-in's input: a pasted code has nowhere to go (the device flow needs none).
    let (stdin_tx, _) = tokio::sync::mpsc::channel::<String>(1);
    let handle = tokio::spawn(run(mgr.clone(), session_id.clone(), sign_in));
    mgr.attach_process(&session_id, handle, stdin_tx);
}

async fn run(mgr: Arc<AuthSessionManager>, session_id: String, sign_in: ContainerSignIn) {
    let fail = |why: String| {
        tracing::warn!(session_id = %session_id, error = %why, "container sign-in could not finish");
        mgr.finish_failure(&session_id, why);
        mgr.detach_process(&session_id);
    };
    let manager = match crate::backend::container::mounts::read_exec::installed_manager().await {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    let api: Arc<dyn ExecApi> = Arc::new(DockerExec::new(manager, sign_in.container.clone()));
    if !api.is_running().await {
        return fail("The agent's container is not running. Start the agent, then log in.".to_string());
    }
    let spec = AcpExecSpec { argv: sign_in.sign_in_argv(), env: sign_in.env(), working_dir: CONTAINER_WORKSPACE_DIR.to_string() };
    let launched = match acp_channel::launch(api.clone(), spec).await {
        Ok(l) => l,
        Err(e) => return fail(e.user_message()),
    };
    tracing::info!(session_id = %session_id, container = %sign_in.container, "container sign-in started");
    // Nothing is written to it (its input is /dev/null, `sign_in_argv`).
    drop(launched.stdin);
    let mut process = StopOnDrop(Some(launched.process));
    let readers = [feed(mgr.clone(), session_id.clone(), launched.stdout), feed(mgr.clone(), session_id.clone(), launched.stderr)];
    let exit = match process.0.as_mut() {
        Some(p) => p.wait().await,
        None => return,
    };
    for reader in readers {
        let _ = reader.await;
    }
    tracing::info!(session_id = %session_id, code = exit.code, "container sign-in ended");
    if exit.code != 0 {
        return fail(exit.reason.unwrap_or_else(|| format!("The sign-in ended with exit code {}.", exit.code)));
    }
    // Hermes has the last word on whether it is signed in.
    let status = api.run_short(exec_of(&sign_in, sign_in.status_args())).await;
    if !status.as_ref().is_ok_and(|s| status_says_signed_in(&s.output)) {
        return fail("The sign-in ended, but the agent is not signed in.".to_string());
    }
    // A model the person picked is never replaced (the script runs nothing when one is set); a failure leaves the agent as it was.
    match api.run_short(ExecRequest { argv: sign_in.seed_argv(), ..exec_of(&sign_in, Vec::new()) }).await {
        Ok(s) if s.exit == Some(0) => {}
        other => tracing::warn!(session_id = %session_id, result = ?other.map(|s| s.exit), "no default model was set for the signed-in container agent"),
    }
    if mgr.ended(&session_id) {
        return;
    }
    mgr.finish_success(&session_id, String::new(), None);
    mgr.detach_process(&session_id);
}

/// A short exec of the harness's program with `args`, as the agent.
fn exec_of(sign_in: &ContainerSignIn, args: Vec<String>) -> ExecRequest {
    ExecRequest {
        argv: acp_start::harness_argv(&sign_in.command, &args),
        env: sign_in.env(),
        working_dir: Some(CONTAINER_WORKSPACE_DIR.to_string()),
        user: AGENT_USER.to_string(),
        attach_stdin: false,
    }
}

/// Reads `output` line by line into the session.
fn feed(mgr: Arc<AuthSessionManager>, session_id: String, output: tokio::io::DuplexStream) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut lines = BufReader::new(output).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            // Not logged: the link and the code are what it prints.
            tracing::debug!(session_id = %session_id, bytes = line.len(), "container sign-in line");
            let _ = mgr.record_line(&session_id, &line);
        }
    })
}

#[cfg(test)]
#[path = "identity_auth_container_tests.rs"]
mod tests;
