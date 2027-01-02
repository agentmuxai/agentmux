// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a shell pane runs: the command (WSL, SSH, container, a program or the login
//! shell) and the environment every one of them gets.

use portable_pty::CommandBuilder;

use super::controller::ShellController;
use super::lifecycle::cmd_env_overrides;
use crate::backend::obj::{self, MetaMapType};
use crate::backend::remote::conn::SshDest;

/// Where and what `start` decided to run, before the command is built.
pub(super) struct SpawnPlan<'a> {
    pub(super) cmd_str: &'a str,
    pub(super) cmd_args: &'a [String],
    pub(super) interactive: bool,
    pub(super) wsl_distro: Option<&'a str>,
    pub(super) ssh_plan: Option<&'a (std::path::PathBuf, SshDest)>,
    pub(super) askpass_secret: Option<&'a str>,
    pub(super) container: Option<&'a str>,
    pub(super) pane_cwd: &'a str,
}

/// The `AGENTMUX_LOG_DIR` a pane gets: the instance's log folder. An instance with no log folder
/// (srv run without its launcher) gets none: a made-up folder would send `muxlog` to a place no log is in.
fn log_dir_env(logs_dir: Option<&std::path::Path>) -> Option<(&'static str, &std::ffi::OsStr)> {
    logs_dir.map(|dir| ("AGENTMUX_LOG_DIR", dir.as_os_str()))
}

impl ShellController {
    /// The command for the pane: WSL, SSH, a container, a program, a shell-wrapped
    /// command or the login shell, in that order.
    pub(super) fn build_command(
        &self,
        block_meta: &MetaMapType,
        plan: &SpawnPlan,
    ) -> Result<CommandBuilder, String> {
        let SpawnPlan {
            cmd_str,
            cmd_args,
            interactive,
            wsl_distro,
            ssh_plan,
            askpass_secret,
            container,
            pane_cwd,
        } = *plan;
        if let Some(distro) = wsl_distro {
            return Ok(self.wsl_command(distro, plan, block_meta));
        }
        if let Some((ssh_path, dest)) = ssh_plan {
            let what = (cmd_str, cmd_args, pane_cwd);
            return Ok(super::ssh_pane::command(
                ssh_path,
                dest,
                what,
                askpass_secret,
                &self.pane_key(block_meta),
                &self.block_id,
            ));
        }
        if let Some(name) = container {
            return Ok(super::container_pane::command(
                name,
                &self.block_id,
                &super::super::cmd_env_of(block_meta),
            ));
        }
        if !cmd_str.is_empty() && (!cmd_args.is_empty() || interactive) {
            // Direct spawn: cmd:args provided or cmd:interactive set.
            // Spawn the CLI directly (no sh -c wrapper) so args are passed correctly.
            tracing::info!(block_id = %self.block_id, cmd = %cmd_str, args = ?cmd_args, "direct spawn path");
            return self.command_process(cmd_str, cmd_args, interactive, block_meta);
        }
        if !cmd_str.is_empty() {
            // "cmd" controller: run a specific command string via shell wrapper
            tracing::info!(block_id = %self.block_id, cmd = %cmd_str, "shell-wrapped spawn path");
            return self.command_process(cmd_str, cmd_args, interactive, block_meta);
        }
        Ok(self.login_shell_command(block_meta))
    }

    /// The process a `cmd` pane runs: `cmd` itself when it has `cmd:args` or
    /// `cmd:interactive`, otherwise `cmd` through the platform shell. Either
    /// way with the pane's `cmd:env`, as an interactive shell gets it: a pane
    /// running a provider CLI's login needs the account's config directory.
    ///
    /// Spawned directly, an npm `.cmd` shim on Windows is resolved to what it
    /// runs: the shim itself hangs under ConPTY (`resolve_cli_spawn_target`).
    /// One that can't be read is refused, rather than started into a pane
    /// that would never respond.
    pub(super) fn command_process(
        &self,
        cmd_str: &str,
        cmd_args: &[String],
        interactive: bool,
        block_meta: &MetaMapType,
    ) -> Result<CommandBuilder, String> {
        // A sign-in terminal of a server with no screen runs the harness's no-browser sign-in (`pane_env::NO_BROWSER_LOGINS`).
        let no_browser = crate::backend::pane_env::no_browser_login_args_for_block(cmd_str, cmd_args, block_meta);
        let cmd_args = no_browser.as_deref().unwrap_or(cmd_args);
        let mut c = if !cmd_args.is_empty() || interactive {
            // Spawned directly (no shell wrapper), so args pass through intact.
            let (program, prefix) = agentmux_common::resolve_cli_spawn_target(cmd_str).ok_or_else(|| {
                format!(
                    "can't run {cmd_str}: it's a command wrapper AgentMux can't read, and run as it is it would hang; \
                     reinstall the tool, or run its own executable"
                )
            })?;
            let mut c = CommandBuilder::new(&program);
            c.args(&prefix);
            c.args(cmd_args);
            c
        } else if cfg!(windows) {
            let mut c = CommandBuilder::new("cmd.exe");
            c.args(["/C", cmd_str]);
            c
        } else {
            let mut c = CommandBuilder::new("/bin/sh");
            c.args(["-c", cmd_str]);
            c
        };
        self.apply_cmd_env(&mut c, block_meta);
        Ok(c)
    }

    fn wsl_command(
        &self,
        distro: &str,
        plan: &SpawnPlan,
        block_meta: &MetaMapType,
    ) -> CommandBuilder {
        let SpawnPlan {
            cmd_str,
            cmd_args,
            pane_cwd,
            ..
        } = *plan;
        let plan = crate::backend::remote::wsl::launch(distro, cmd_str, cmd_args, pane_cwd);
        tracing::info!(block_id = %self.block_id, distro = %distro, args = ?plan.args, "wsl spawn path");
        let mut c = CommandBuilder::new("wsl.exe");
        c.args(plan.args.iter().map(String::as_str));
        c.env("TERM", "xterm-256color");
        c.env("COLORTERM", "truecolor");
        c.env("TERM_PROGRAM", "agentmux");
        c.env("AGENTMUX_BLOCKID", &self.block_id);
        c.env("AGENTMUX_TABID", &self.tab_id);
        c.env("AGENTMUX_VERSION", env!("CARGO_PKG_VERSION"));
        // Configured cmd:env (global, then the block's), as a local
        // interactive shell gets it, and listed in WSLENV so it crosses.
        let overrides =
            cmd_env_overrides(&self.live_settings(), &self.with_agent_identity(block_meta));
        overrides.apply_to(&mut c);
        // An agent's shell in a folder a container agent can write gets the git settings that keep that folder's own
        // configuration from running a program, read in the distro, and listed in WSLENV so they cross.
        let mut git_keys: Vec<String> = Vec::new();
        if obj::meta_get_bool(block_meta, crate::backend::git_program_settings::META_KEY_PTYSHELL_GIT_PROGRAM_SETTINGS, false) {
            for (key, value) in crate::backend::git_program_settings::wsl_entries(distro) {
                c.env(&key, value);
                git_keys.push(key);
            }
        }
        c.env(
            "WSLENV",
            crate::backend::remote::wsl::wslenv_with(
                &std::env::var("WSLENV").unwrap_or_default(),
                overrides.vars.iter().map(|(k, _)| k.as_str()).chain(git_keys.iter().map(String::as_str)),
            ),
        );
        c
    }

    /// "shell" controller: the block's or the default shell, with AgentMux integration (backend::shells).
    fn login_shell_command(&self, block_meta: &MetaMapType) -> CommandBuilder {
        let (shell_path, shell_opts) =
            crate::backend::shells::for_block(&self.block_id, block_meta, &self.live_settings());
        let shell_path = shell_path.display().to_string();

        let shell_type = crate::backend::shellintegration::detect_shell_type(&shell_path);

        // Deploy shell integration scripts under the user's home rather than
        // AGENTMUX_DATA_HOME.  MSIX packages virtualise writes to %LocalAppData%,
        // so files written by the packaged backend aren't visible to child
        // processes (pwsh, bash, etc.) spawned via ConPTY.  The home dir is never
        // virtualised, so the scripts are always reachable at their literal path.
        //
        // The path is keyed per instance: this runs on EVERY shell spawn, so an
        // unkeyed home-global dir let two concurrently-running versions rewrite
        // each other's scripts indefinitely (I6).  See `integration_base`.
        let shell_home = crate::backend::shellintegration::integration_base();
        crate::backend::shellintegration::deploy_scripts(&shell_home);

        tracing::info!(block_id = %self.block_id, shell = %shell_path, shell_type = ?shell_type, "interactive shell path");

        let mut c = CommandBuilder::new(&shell_path);

        // Apply shell-specific startup args (--rcfile, -File, etc.)
        let startup = crate::backend::shellintegration::get_deployed_shell_startup(shell_type, &shell_home);
        let integration = startup
            .as_ref()
            .map(|s| s.extra_args.as_slice())
            .unwrap_or_default();
        c.args(crate::backend::shells::with_user_opts(
            integration,
            &shell_opts,
        ));
        for (k, v) in startup.iter().flat_map(|s| &s.env_vars) {
            c.env(k, v);
        }

        // Inject terminal capability env vars into the PTY environment.
        // ConPTY on Windows fully supports VT/ANSI sequences, so set TERM
        // on all platforms. Without this, CLI tools (e.g. Claude Code) use
        // different Unicode width tables, causing ANSI color offset on Windows.
        c.env("TERM", "xterm-256color");
        c.env("COLORTERM", "truecolor");
        c.env("TERM_PROGRAM", "agentmux");
        c.env("AGENTMUX_BLOCKID", &self.block_id);
        c.env("AGENTMUX_TABID", &self.tab_id);
        c.env("AGENTMUX_VERSION", env!("CARGO_PKG_VERSION"));

        // The log folder, so agents and `muxlog` find the logs without guessing: this instance's,
        // as the launcher resolved it (per version and channel, under a home override too), the
        // same folder the host and srv write to and `app.logs.tail` reads.
        let logs_dir = agentmux_common::DataPaths::from_env().map(|p| p.logs_dir);
        if let Some((key, value)) = log_dir_env(logs_dir.as_deref()) {
            c.env(key, value);
        }

        // AGENTMUX_LOCAL_URL / AGENTMUX_AUTH_KEY are set for every kind of command
        // in `apply_pane_env`, not here.

        // Wire AgentMux-managed tool dirs into the agent's PATH.
        //
        // Two stores, two precedence rules:
        //
        //   • Bundled store (`<exe_dir>/tools/bin`) ships the app's OWN
        //     version-locked binaries — notably `agentmux-bashwrap`, the
        //     streaming hook that MUST match the running build. It is
        //     PREPENDED so it wins over any stale copy elsewhere on the
        //     system PATH. A stale system-PATH `agentmux-bashwrap` (from a
        //     leftover portable) silently shadowed the fixed one and
        //     reintroduced the exit-130 bug — see
        //     docs/retro/RETRO_BASHWRAP_STALE_BUNDLE_2026_06_13.md. The
        //     bundled jq/rg winning too is intended: agents get the app's
        //     curated, deterministic tool versions regardless of host.
        //
        //   • User-managed store (`~/.agentmux/tools/bin`) holds tools the
        //     user installed via /tools. APPENDED so the user's own system
        //     PATH still wins for those.
        wire_tool_dirs(&mut c);

        // cmd:env: global settings (lowest priority), then the block's
        // own metadata (highest), then the agent-identity strip. The
        // settings come from the live config — see `cmd_env_overrides`.
        self.apply_cmd_env(&mut c, block_meta);

        c
    }

    /// What a pane's processes hold where the instance key goes: the grant of the agent the pane is, or is a shell of; a
    /// person's terminal holds the key, as `muxsh` and `muxspect` there act as the person.
    pub(super) fn pane_key(&self, block_meta: &MetaMapType) -> String {
        self.pane_key_for(self.agent_block_of_shell().as_deref(), block_meta)
    }

    /// [`pane_key`](Self::pane_key) for a caller that already knows [`agent_block_of_shell`](Self::agent_block_of_shell).
    fn pane_key_for(&self, agent_block: Option<&str>, block_meta: &MetaMapType) -> String {
        let agent_block = agent_block.map(str::to_string).unwrap_or_else(|| self.block_id.clone());
        // A pane an agent opened names the agent, in meta only srv writes.
        let opener = obj::meta_get_string(block_meta, crate::backend::host_grant::META_KEY_OPENED_BY_AGENT, "");
        self.mstore
            .as_ref()
            .and_then(|mstore| {
                crate::backend::host_grant::key_for_agent_block(mstore, &agent_block)
                    .or_else(|| (!opener.is_empty()).then(|| crate::backend::host_grant::key_for_agent_uid(mstore, &opener)).flatten())
            })
            .inspect(|grant| crate::backend::host_grant::note_holder(grant, &self.block_id))
            .unwrap_or_else(|| {
                if agent_block != self.block_id {
                    tracing::warn!(block_id = %self.block_id, agent_block, "an agent's shell has no grant for its agent, so it keeps the instance key");
                }
                self.auth_key.clone()
            })
    }

    /// The agent block this pane is a shell of: the block it is a sub-block of, when that block lists it among its own
    /// sub-blocks. Both ends of that link are written only by srv (`createsubblock` and the shell's own create), never by a
    /// client's meta write, so a pane cannot arrange to be taken for another agent's shell.
    pub(super) fn agent_block_of_shell(&self) -> Option<String> {
        let mstore = self.mstore.as_ref()?;
        let parent = mstore.get::<obj::Block>(&self.block_id).ok().flatten()?.parentoref.strip_prefix("block:")?.to_string();
        let lists_this_shell = |b: obj::Block| b.subblockids.is_some_and(|ids| ids.contains(&self.block_id));
        mstore.get::<obj::Block>(&parent).ok().flatten().is_some_and(lists_this_shell).then_some(parent)
    }

    /// The pane's endpoint and key, the sanitiser, the PtyShell's gh and git guards, and (for an
    /// agent's shell) the no-credential-prompt values, applied to every kind of command.
    /// `askpass_granted`: this pane's ssh got AgentMux's own askpass (`ssh_pane::askpass_granted`),
    /// whose prompts reach the person's approval window and must keep their two values.
    pub(super) fn apply_pane_env(&self, cmd: &mut CommandBuilder, block_meta: &MetaMapType, askpass_granted: bool) {
        // The instance's API endpoint and key, for every kind of command: `muxsh`, `muxspect`,
        // `muxopen` and `muxlog` run by a human in any pane need both to authenticate. The URL
        // is read back from this process's env; the key was scrubbed from it at start-up, so it
        // comes from `self.auth_key`.
        if let Ok(local_url) = std::env::var("AGENTMUX_LOCAL_URL") {
            cmd.env("AGENTMUX_LOCAL_URL", &local_url);
        }
        let agent_shell = self.agent_block_of_shell();
        let key = self.pane_key_for(agent_shell.as_deref(), block_meta);
        if !key.is_empty() {
            cmd.env("AGENTMUX_AUTH_KEY", &key);
        }

        // For every kind of command, not just the interactive shell: a direct-spawn
        // command launches agent CLIs and a shell-wrapped `cmd` can launch anything,
        // and both would otherwise inherit the full instance identity.
        crate::backend::pane_env::sanitize_pty_command(cmd);
        // An agent's PtyShell carries the agent's plain-`gh` guard (set by
        // `http_pty_shell.rs`): the agent types into this shell, so `gh` here
        // must not act as the user. Every kind of command, after the sanitizer; a WSL
        // shell's WSLENV already lists GH_CONFIG_DIR as a distro path.
        let gh_guard = obj::meta_get_string(
            block_meta,
            crate::backend::gh_guard::META_KEY_PTYSHELL_GH_CONFIG_DIR,
            "",
        );
        if !gh_guard.is_empty() {
            cmd.env(crate::backend::gh_guard::GH_CONFIG_DIR, &gh_guard);
        }
        // Its publish-guard hooks too (`backend::publish_guard`). A host path,
        // so a WSL shell, whose WSLENV doesn't list these, is unaffected.
        let hooks = obj::meta_get_string(
            block_meta,
            crate::backend::publish_guard::META_KEY_PTYSHELL_GIT_HOOKS_PATH,
            "",
        );
        if !hooks.is_empty() {
            // On top of the GIT_CONFIG_* entries this shell already has (the
            // process env plus cmd:env), so none of them is overwritten.
            let entries = crate::backend::publish_guard::git_config_entries(
                |k| cmd.get_env(k).and_then(|v| v.to_str()).map(str::to_string),
                "core.hooksPath",
                &hooks,
            );
            for (key, value) in entries {
                cmd.env(key, value);
            }
        }
        // And the git settings that keep a shared folder's own configuration from running a program.
        if obj::meta_get_bool(block_meta, crate::backend::git_program_settings::META_KEY_PTYSHELL_GIT_PROGRAM_SETTINGS, false) {
            let entries = crate::backend::git_program_settings::entries_here(
                |k| cmd.get_env(k).and_then(|v| v.to_str()).map(str::to_string),
                &std::collections::HashMap::new(),
            );
            for (key, value) in entries {
                cmd.env(key, value);
            }
        }
        // An agent's shell never raises a credential window (wish#84). The person's own terminal
        // keeps its prompts, so only a shell of an agent, or a pane an agent opened, gets these; set
        // after the sanitizer, which leaves them alone (they are not `AGENTMUX_*`).
        if agent_shell.is_some()
            || !obj::meta_get_string(block_meta, crate::backend::host_grant::META_KEY_OPENED_BY_AGENT, "").is_empty()
        {
            apply_credential_prompt_values(cmd, askpass_granted);
        }
        // Identity M4a: a terminal pane never carries a token. No counter —
        // most panes are not agents — but an agent CLI that registers from
        // this block shows in the live gauge.
        crate::backend::identity_spawn::record_spawn(&self.block_id, false, None);
    }
}

/// The no-credential-prompt values ([`agentmux_common::credential_prompt`]) for an agent's shell,
/// leaving AgentMux's own ssh askpass grant alone: an agent's SSH pane comes here with
/// `SSH_ASKPASS` at `agentmux-bashwrap` and `SSH_ASKPASS_REQUIRE=force` from `ssh_pane::command`
/// (which runs before `apply_pane_env`), and that one ssh's prompts go to the person's approval
/// window, not to a terminal. Setting the failing askpass over them would leave ssh with nothing to
/// ask through, so the grant keeps its two values; the other three are set either way.
///
/// `askpass_granted` is the pane's own grant (`ssh_pane::askpass_granted`), not a guess from the
/// command's environment: portable-pty's `CommandBuilder` starts with the process's environment, so
/// `SSH_ASKPASS`/`SSH_ASKPASS_REQUIRE` there can be one srv itself inherited from the person's
/// shell — which must be replaced, not honoured.
fn apply_credential_prompt_values(cmd: &mut CommandBuilder, askpass_granted: bool) {
    for (name, value) in agentmux_common::credential_prompt::VARS {
        if askpass_granted && (*name == "SSH_ASKPASS" || *name == "SSH_ASKPASS_REQUIRE") {
            continue;
        }
        cmd.env(*name, *value);
    }
}

/// Puts the bundled and the user's tool directories on the command's PATH.
fn wire_tool_dirs(c: &mut CommandBuilder) {
    let current_path = agentmux_common::effective_path();
    let mut bundled: Option<std::path::PathBuf> = None;

    // Bundled store — prepended (app-owned, version-locked).
    if let Some(bundled_bin) = crate::backend::tool_store::bundled_tools_dir() {
        if bundled_bin.exists() {
            // Guardrail: log which agentmux-bashwrap the agent will
            // actually run. A stale system-PATH copy silently
            // shadowing the bundled one is exactly the exit-130
            // trap (RETRO_BASHWRAP_STALE_BUNDLE_2026_06_13.md); this
            // one line makes "which binary?" answerable at a glance
            // (cross-check the version with `agentmux-bashwrap
            // --version`).
            let bashwrap_exe = if cfg!(windows) {
                "agentmux-bashwrap.exe"
            } else {
                "agentmux-bashwrap"
            };
            let bw = bundled_bin.join(bashwrap_exe);
            if bw.exists() {
                tracing::info!(
                    target: "agent-tools",
                    path = %bw.display(),
                    "agent bashwrap: bundled (version-locked, prepended to PATH)"
                );
            } else {
                tracing::warn!(
                    target: "agent-tools",
                    dir = %bundled_bin.display(),
                    "agent bashwrap: bundled store present but agentmux-bashwrap MISSING — agent will resolve via system PATH (risk of a stale copy; see RETRO_BASHWRAP_STALE_BUNDLE_2026_06_13.md)"
                );
            }
            bundled = Some(bundled_bin.clone());
        } else {
            tracing::warn!(
                target: "agent-tools",
                "agent bashwrap: no bundled tools dir — agent will resolve agentmux-bashwrap via system PATH (risk of a stale copy; see RETRO_BASHWRAP_STALE_BUNDLE_2026_06_13.md)"
            );
        }
    }

    // User-managed store — after the system PATH, which still wins.
    let user = crate::backend::tool_store::user_tools_dir().filter(|d| d.exists());
    if let Some(path) = crate::backend::tool_store::compose_tools_path(
        &current_path,
        bundled.as_deref(),
        user.as_deref(),
        crate::backend::tool_store::UserToolsPrecedence::AfterExisting,
    ) {
        c.env("PATH", path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_pane_gets_the_instances_log_folder_not_the_launchers_home_folder() {
        let logs = Path::new("/tmp/am-home/channels/stable/versions/9.9.9/logs");
        assert_eq!(log_dir_env(Some(logs)), Some(("AGENTMUX_LOG_DIR", logs.as_os_str())));
    }

    #[test]
    fn an_instance_with_no_log_folder_gets_none() {
        assert_eq!(log_dir_env(None), None);
    }

    fn get(cmd: &CommandBuilder, key: &str) -> String {
        cmd.get_env(key).and_then(|v| v.to_str()).unwrap_or_default().to_string()
    }

    #[test]
    fn an_agents_plain_shell_gets_the_no_credential_prompt_values() {
        // What a host hands a shell, and the pair that would look like AgentMux's own ssh grant if
        // the values were guessed from the environment: without the pane's grant, all are replaced.
        // Never spawned: the program name is only there so the builder can hold an environment. It is
        // not a real shell name on purpose — the spawn inventories require a test that builds a `bash`
        // or `sh` to hide it with `no_window()`, and this one never runs.
        let mut cmd = CommandBuilder::new("agentmux-test-shell");
        cmd.env("SSH_ASKPASS", "C:/Program Files/Git/mingw64/bin/git-askpass.exe");
        cmd.env("SSH_ASKPASS_REQUIRE", "force");
        cmd.env("GIT_TERMINAL_PROMPT", "1");
        apply_credential_prompt_values(&mut cmd, false);
        for (name, value) in agentmux_common::credential_prompt::VARS {
            assert_eq!(get(&cmd, name), *value, "{name}");
        }
    }

    /// An agent's SSH pane: `ssh_pane::command` already set the askpass grant before
    /// `apply_pane_env` runs, and that grant must survive — ssh would have nothing to ask through.
    #[test]
    fn an_agents_ssh_pane_keeps_the_askpass_grant() {
        let mut cmd = CommandBuilder::new("agentmux-test-ssh");
        cmd.env("SSH_ASKPASS", "/opt/agentmux-bashwrap");
        cmd.env("SSH_ASKPASS_REQUIRE", "force");
        apply_credential_prompt_values(&mut cmd, true);
        assert_eq!(get(&cmd, "SSH_ASKPASS"), "/opt/agentmux-bashwrap", "the grant's program stays");
        assert_eq!(get(&cmd, "SSH_ASKPASS_REQUIRE"), "force", "and ssh still uses it");
        // The rest are set, so a `git` in that ssh's session cannot ask either.
        assert_eq!(get(&cmd, "GIT_TERMINAL_PROMPT"), "0");
        assert_eq!(get(&cmd, "GIT_ASKPASS"), "false");
        assert_eq!(get(&cmd, "GCM_INTERACTIVE"), "never");
    }
}
