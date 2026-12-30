// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// Suppress console windows on Windows — bashwrap communicates via pipes and
// HTTP, never via a console. Without this attribute every Bash tool call
// produces a blank transparent window (Windows auto-creates one for any
// CUI-subsystem process unless CREATE_NO_WINDOW is passed by the spawner,
// which Claude Code's hook mechanism does not do).
#![cfg_attr(windows, windows_subsystem = "windows")]

//! agentmux-bashwrap — streaming bash wrapper for AgentMux agents.
//!
//! Two subcommands:
//!
//! - `exec` — runs a user-supplied command inside an owned PTY,
//!   streams stdout/stderr line-by-line to the AgentMux sidecar's
//!   MPS broker (HTTP), and prints the aggregated output on its own
//!   stdout for Claude's native Bash tool to capture as `tool_result`.
//!
//! - `hook` — reads a PreToolUse JSON payload on stdin. When the CLI's
//!   shell prefix is this binary, it records the call for the prefix
//!   process and changes nothing. Otherwise it emits a hook response that
//!   rewrites the command so Claude's native Bash invokes
//!   `agentmux-bashwrap exec` instead, the command base64-encoded into the
//!   rewrite argv so quoting + multi-line bodies survive.
//!
//! - prefix mode (one argument: the CLI's script) — Claude Code's
//!   `CLAUDE_CODE_SHELL_PREFIX`. Runs the script the way `exec` runs a
//!   command, for the call the hook recorded. See `prefix.rs` and
//!   `docs/specs/SPEC_BASH_STREAMING_VIA_SHELL_PREFIX_2026_10_10.md`.
//!
//! - `precompact` — registered as Claude Code's `PreCompact` hook.
//!   Fires the instant compaction begins; pings the sidecar's MPS
//!   broker with a `compaction_started` event so the UI can show
//!   live status instead of a silent gap. See `precompact.rs` and
//!   `docs/specs/SPEC_COMPACTION_DETECTION_AND_HANDLING_2026_07_31.md`.
//!
//! - askpass mode (no subcommand) — `ssh`'s `SSH_ASKPASS` when AgentMux
//!   runs ssh for an agent: shows ssh's prompt to the user through srv and
//!   prints the answer. See `askpass.rs`.
//!
//! - `git-credential <op>` and `github-token -- <gh args>` — GitHub tokens for an agent's `git`
//!   and `gh`, from srv. See `github.rs`.
//!
//! - `github-container -- <gh args>` — a container's `gh pr merge` (srv does it), `gh push-workflows` (a reasoned ten-minute grant to push workflow files) and the raw `gh api` writes its token
//!   cannot make (refused, with the command that does the job). See `container_verbs.rs`.
//!
//! - `git-hook <name>`, `git-env -- <git args>` and `github-owner-tag -- <gh args>` — the guards
//!   and attribution on an agent's pushes and commits. See `git_hooks.rs`, `secret_scan.rs`.
//!
//! - `github-text-guard -- <gh args>` — the scan of the text an agent's `gh` sends (PR, issue and
//!   comment text) for credentials. See `github_text.rs`.
//!
//! - `sessionstart --part N` — registered as Claude Code's `SessionStart`
//!   hook, once per part. Delivers part N of the agent's memory as the
//!   hook's `additionalContext`. See `sessionstart.rs` and
//!   `docs/specs/SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md` §7 P2.
//!
//! See `docs/specs/SPEC_STREAMING_BASH_RUNNER_2026_05_11.md` for the
//! full design rationale (why command rewrite vs. MCP deny-redirect,
//! why a separate binary vs. extending an MCP server, channel
//! correlation by `tool_use_id`, etc).

use anyhow::Result;
use clap::{Parser, Subcommand};

mod askpass;
mod background_hint;
#[cfg(any(windows, test))]
mod child_env;
mod container_verbs;
mod bash_path;
mod bash_wrap;
#[cfg(any(unix, test))]
mod cli_watch;
mod held_lines;
mod gate;
mod hold;
mod cwd_state;
mod exec_args;
mod aws;
mod gh_shim;
mod git_hooks;
mod bash_timeout;
mod github;
mod github_text;
mod idle_gate;
mod live_text;
mod hook;
mod precompact;
mod prefix;
mod publish_scan;
mod secret_scan;
mod sessionstart;
mod shim_functions;
#[cfg(test)]
mod test_env_lock;
mod model_text;
mod mps_client;

#[derive(Parser)]
#[command(name = "agentmux-bashwrap", version)]
#[command(about = "AgentMux streaming bash wrapper + PreToolUse hook helper")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a bash command inside an owned PTY, stream its stdout/stderr
    /// to the AgentMux sidecar's MPS broker, and print the aggregated
    /// output on this process's stdout for Claude to capture.
    Exec {
        #[command(flatten)]
        args: bash_wrap::Args,
        /// How long the agent waits for the call, in milliseconds; the CLI then moves it to the background. Left out when
        /// that isn't known.
        #[arg(long)]
        waited_for_ms: Option<u64>,
    },
    /// Windows, started by this program itself: owns the terminal of one command, and keeps it open while something the
    /// command started is still running (hold.rs).
    #[cfg(windows)]
    #[command(hide = true)]
    Hold,
    /// Read a PreToolUse JSON payload on stdin (from Claude Code) and
    /// emit a hook response that rewrites the command to invoke `exec`.
    Hook,
    /// Registered as Claude Code's `PreToolUse` hook for the agent's own tools (a shell, a write, a fetch): asks srv whether this
    /// agent may make the call now, and refuses it when srv says no (or, with the gate on `enforce`, does not answer).
    Gate(gate::Args),
    /// Registered as Claude Code's `PreCompact` hook. Publishes a
    /// `compaction_started` MPS event and exits 0 with no stdout
    /// output — observe-only, never blocks compaction.
    Precompact(precompact::Args),
    /// Registered as Claude Code's `SessionStart` hook, once per part.
    /// Prints this part of the agent's memory as the hook's
    /// `additionalContext` (or nothing), then acknowledges it.
    Sessionstart(sessionstart::Args),
    /// git's credential helper (`get`, `store`, `erase`) for an agent whose person connected
    /// GitHub through AgentMux Cloud: the GitHub App's token for the repository, from srv.
    GitCredential {
        /// What git asks: get, store or erase.
        op: String,
    },
    /// Print a token for the repository a `gh` command is about, or say why there is none. The
    /// `gh` function this wrapper exports calls it.
    GithubToken {
        /// The arguments `gh` was given.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        gh_args: Vec<String>,
    },
    /// A container's `gh pr merge` (done by srv) or a raw `gh api` write its token cannot make (refused, naming the
    /// command that does the job); exit 3 for any other command. The `gh` function this wrapper exports calls it.
    GithubContainer {
        /// The arguments `gh` was given.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        gh_args: Vec<String>,
    },
    /// The arguments of a `gh pr create` or `gh pr edit` with the owner tag in its body, each
    /// followed by a NUL byte. The `gh` function this wrapper exports calls it.
    GithubOwnerTag {
        /// The arguments `gh` was given.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        gh_args: Vec<String>,
    },
    /// Scan the text a `gh` command sends (a PR, issue or comment body, release notes, an API field)
    /// for credentials: print the arguments to run, each followed by a NUL, then `ok`; or `refused`
    /// and the reason on stderr. The `gh` function this wrapper exports calls it.
    GithubTextGuard {
        /// The arguments `gh` was given.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        gh_args: Vec<String>,
    },
    /// One of the git hooks srv installs for an agent (`pre-push`, `prepare-commit-msg`): the
    /// repository's own hook, then AgentMux's part (the push scan, the commit trailers).
    GitHook {
        /// The hook's name.
        name: String,
        /// What git gave the hook.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// AWS's `credential_process` for a container agent's AWS config: print the credentials of the grant
    /// `--profile` names as JSON, or say on stderr why there are none. srv writes the config that calls it.
    AwsCredentials {
        /// The grant (a profile of the container's AWS config).
        #[arg(long)]
        profile: String,
    },
    /// Refuse a `git` command that would skip the hooks, and print the environment a commit needs.
    /// The `git` function this wrapper exports calls it.
    GitEnv {
        /// The arguments `git` was given.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        git_args: Vec<String>,
    },
}

#[cfg(test)]
mod tls_test_init;

fn main() -> Result<()> {
    // Started as `gh` (a container image's symlink): the GitHub CLI with the per-call token, before anything else
    // (gh_shim.rs).
    if let Some(code) = gh_shim::run_if_invoked_as_gh() {
        std::process::exit(code);
    }
    agentmux_common::tls_provider::install_ring_provider(); // reqwest 0.13 builds no client without it
    init_tracing();
    #[cfg(unix)]
    cli_watch::keep_roots_file();
    // Before any bash is started, by the prefix or exec path alike (shim_functions.rs).
    shim_functions::export();
    // And the no-credential-prompt values (wish#84): every command an agent runs goes through this
    // process or one it starts, so a `git` or `ssh` underneath cannot ask the person for a password,
    // whatever environment this wrapper was started with. srv sets the same values on a spawn; this
    // is the second layer, for a wrapper started by an older srv or by a CLI that sanitised its env.
    agentmux_common::credential_prompt::apply_to_process();

    // ssh's askpass for an agent's SSH command: the prompt is the only
    // argument, so this is decided before clap sees it (askpass.rs).
    if let Some(code) = askpass::run_if_asked() {
        std::process::exit(code);
    }

    // Claude Code's shell prefix: the CLI's script is the only argument, so
    // this too is decided before clap sees it (prefix.rs).
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(script) = prefix::prefix_script(&argv) {
        let rt = tokio::runtime::Runtime::new()?;
        let exit_code = rt.block_on(prefix::run(script))?;
        std::process::exit(exit_code);
    }

    let cli = Cli::parse();
    #[cfg(windows)]
    if let Command::Hold = &cli.command {
        hold::own();
    }
    // The git ones are synchronous, and git hooks run them on every ref update and index write of
    // an agent's git, so they start without an async runtime.
    match &cli.command {
        Command::GitCredential { op } => std::process::exit(github::run_git_credential(op)),
        Command::GithubToken { gh_args } => std::process::exit(github::run_github_token(gh_args)),
        Command::GithubOwnerTag { gh_args } => std::process::exit(github::run_github_owner_tag(gh_args)),
        Command::GithubContainer { gh_args } => std::process::exit(container_verbs::run_github_container(gh_args)),
        Command::GithubTextGuard { gh_args } => std::process::exit(github_text::run_github_text_guard(gh_args)),
        Command::GitHook { name, args } => std::process::exit(git_hooks::run_git_hook(name, args)),
        Command::AwsCredentials { profile } => std::process::exit(aws::run_aws_credentials(profile)),
        Command::GitEnv { git_args } => std::process::exit(git_hooks::run_git_env(git_args)),
        _ => {}
    }
    let rt = tokio::runtime::Runtime::new()?;
    match cli.command {
        Command::Exec { args, waited_for_ms } => {
            // Looks for the agent on a thread of the runtime's.
            let _in_the_runtime = rt.enter();
            hold::agent_waits_for(waited_for_ms, args.declared_background || args.agent_unknown);
            // Propagate the inner command's exit code as our own
            // process exit. Without this the wrapper always exited 0
            // and Claude's native Bash tool saw success for every
            // wrapped command regardless of the actual outcome —
            // codex P1 on PR #804.
            let exit_code = rt.block_on(bash_wrap::run(args))?;
            std::process::exit(exit_code);
        }
        Command::Hook => hook::run_pretooluse_bash(),
        Command::Gate(args) => rt.block_on(gate::run(args)),
        Command::Precompact(args) => rt.block_on(precompact::run(args)),
        Command::Sessionstart(args) => rt.block_on(sessionstart::run(args)),
        // Handled above.
        #[cfg(windows)]
        Command::Hold => Ok(()),
        Command::GitCredential { .. } | Command::AwsCredentials { .. } | Command::GithubToken { .. } | Command::GithubOwnerTag { .. } | Command::GithubContainer { .. } | Command::GithubTextGuard { .. } | Command::GitHook { .. } | Command::GitEnv { .. } => Ok(()),
    }
}

/// Names the log file, for a test that starts this program: it must not write into the person's home.
const LOG_FILE_OVERRIDE_ENV: &str = "AGENTMUX_BASHWRAP_LOG_FILE";

/// How large the log may get before the next command starts a new one.
const LOG_LIMIT: u64 = 5 * 1024 * 1024;

/// Past [`LOG_LIMIT`] the log becomes `bashwrap-debug.log.1`, in place of the one before, and the clean-up of old logs
/// (`agentmux_common::log_retention`) takes that name. A command still writing goes on in the file it has open. Of commands that
/// start at once one moves the log, under a lock it doesn't wait for, so none moves the new one over the old. Best effort: a
/// log that can't be moved never stops a command.
fn move_aside_when_large(log: &std::path::Path) {
    let is_large = || std::fs::metadata(log).is_ok_and(|m| m.len() > LOG_LIMIT);
    let beside = |ending: &str| {
        let mut name = log.as_os_str().to_owned();
        name.push(ending);
        std::path::PathBuf::from(name)
    };
    if !is_large() {
        return;
    }
    // Not named `.log.`: the clean-up of old logs would take it.
    let Ok(turn) = std::fs::File::create(log.with_extension("lock")) else { return };
    if turn.try_lock().is_ok() && is_large() {
        let _ = std::fs::rename(log, beside(".1"));
    }
}

/// Initialize tracing to write to `~/.agentmux/logs/bashwrap-debug.log`
/// at INFO by default. Writing to a file instead of stderr means:
///
/// 1. Diagnostics survive bash's stdio capture — Claude's tool_result
///    `stderr` field is empty for successful commands, so anything we
///    write to stderr is lost to us as developers.
/// 2. We don't pollute the model's tool_result with bashwrap-internal
///    noise (env snapshot, publish attempts, etc.).
/// 3. We can tail the file from outside the agentmux process tree.
///
/// Falls back to stderr at WARN level if the file can't be opened.
fn init_tracing() {
    let log_path = std::env::var_os(LOG_FILE_OVERRIDE_ENV)
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| Some(agentmux_common::home::dir()?.join(".agentmux").join("logs").join("bashwrap-debug.log")));
    if let Some(path) = log_path {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        move_aside_when_large(&path);
        if let Ok(file) = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
        {
            let writer = std::sync::Mutex::new(file);
            let _ = tracing_subscriber::fmt()
                .with_writer(writer)
                .with_ansi(false)
                .with_env_filter(
                    tracing_subscriber::EnvFilter::try_from_default_env()
                        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
                )
                .try_init();
            return;
        }
    }
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .try_init();
}

// This test binary must hold this checkout's code, not another clone's from
// a shared target directory (`agentmux_common::checkout`).
#[cfg(test)]
agentmux_common::checkout_guard!(agentmux_procstats::CHECKOUT_DIR);
