//! The mounts of a container agent's home: the per-agent volume, the bound account's
//! credentials, and the agent's Personal Memory folder.

pub mod caches;
pub mod credential_mode;
pub mod dev_exec;
pub mod host_name;
pub mod read_exec;
pub mod writable;
pub(super) use self::host_name::host_name_for_new_container;

use bollard::exec::{CreateExecOptions, StartExecOptions, StartExecResults};
use bollard::models::{Mount, MountTypeEnum};
use futures_util::StreamExt as _;

use super::{
    normalize_host_path, ContainerManager, ContainerMountSpec, CLAUDE_CREDENTIALS_FILE, CONTAINER_CLAUDE_DIR,
    CONTAINER_WORKSPACE_DIR,
};

/// Where Claude in the container reads and writes the agent's Personal Memory: the folder
/// it names for its working directory, [`CONTAINER_WORKSPACE_DIR`], under its config dir.
pub(crate) fn container_memory_dir() -> String {
    let project = crate::backend::claude_layout::project_dir_name(CONTAINER_WORKSPACE_DIR);
    format!("{CONTAINER_CLAUDE_DIR}/projects/{project}/memory")
}

/// The folder a native session of this agent keeps its Personal Memory in, for
/// [`ContainerMountSpec::memory_host_dir`]: created if it is not there yet (Docker refuses a
/// bind whose source is missing) and resolved through symlinks on Linux and macOS, so the
/// daemon is given the real directory. `None` when `working_dir` is empty.
pub(crate) fn personal_memory_host_dir(claude_config_dir: Option<&str>, working_dir: &str) -> Option<String> {
    if working_dir.is_empty() {
        return None;
    }
    // The workspace of a container agent, whether or not its pane is in the store yet: the folder is named
    // after the workspace's own path, never after anything in it.
    let workspace = crate::backend::base::expand_home_dir_safe(working_dir);
    let written = |dir: &std::path::Path| {
        dir.starts_with(&workspace) || crate::backend::fs_ops::container_folders::written_by_a_container_agent(dir)
    };
    let dir = crate::backend::memory::native_files::memory_dir_for_cwd_with(claude_config_dir.unwrap_or(""), working_dir, &written);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!(dir = %dir.display(), error = %e, "container agent: can't create the Personal Memory folder; not mounting it");
        return None;
    }
    let dir = if cfg!(windows) { dir } else { dir.canonicalize().unwrap_or(dir) };
    Some(dir.to_string_lossy().into_owned())
}

/// Whether the agent is pointed at a gateway route that is no login of its own: the key route (an API-key account), or the
/// route of a server of its own (`model_gateway::own_endpoint`). Decided from where its requests go, never from whether its
/// token is still live: a token that has ended must not make the agent look like a plan agent.
fn on_the_key_route(env_vars: &std::collections::HashMap<String, String>) -> bool {
    env_vars.get("ANTHROPIC_BASE_URL").is_some_and(|url| super::key_route::names_key_route(url) || on_own_server(url))
}

/// Whether `url` is the gateway's route of an agent's own model server.
fn on_own_server(url: &str) -> bool {
    super::key_route::route_named(url).is_some_and(crate::backend::model_gateway::own_endpoint::is_own)
}

/// What names a server in the folder an agent on its own server has: the trailing key of its private config directory
/// (`claude-endpoint/<agent>-<8 hex of its address>`, `spawn_env::endpoint::private_config_dir`). The conversations of
/// each server are kept in a volume of their own, as the host keeps them in a directory of their own.
pub(crate) fn server_key_of(config_dir: &str) -> Option<String> {
    let name = std::path::Path::new(config_dir).file_name()?.to_str()?;
    let (_, key) = name.rsplit_once('-')?;
    (key.len() == 8 && key.bytes().all(|b| b.is_ascii_hexdigit())).then(|| key.to_ascii_lowercase())
}

/// Whether the agent is pointed at any route of the model gateway (a model route or the key route): its requests are billed to
/// the route's key and carry the gateway's token, so it needs no Claude sign-in of its own.
pub fn on_a_gateway_route(env_vars: &std::collections::HashMap<String, String>) -> bool {
    env_vars.get("ANTHROPIC_BASE_URL").is_some_and(|url| super::key_route::route_named(url).is_some())
}

impl ContainerMountSpec {
    /// The host side of every folder this spec binds into the container, besides the container's own copy of the login.
    pub fn bound_host_dirs(&self) -> Vec<String> {
        [
            &self.workspace_host_dir,
            &self.memory_host_dir,
            &self.mcp_config_host_dir,
            &self.github_hooks_host_dir,
            &self.aws_config_host_dir,
            &self.aws_tools_host_dir,
        ]
        .into_iter()
        .flatten()
        .cloned()
        .collect()
    }

    /// What an agent started with `env_vars` in `working_dir` gets mounted: its bound
    /// account's credentials, its workspace, and, for an agent with a Claude config dir,
    /// its Personal Memory. A `~/...` working dir (what `agent.open` records for an agent with
    /// none of its own) is expanded here, against the AgentMux home an isolated instance
    /// overrides: Docker takes only an absolute bind source.
    pub fn for_agent(env_vars: &std::collections::HashMap<String, String>, working_dir: &str, agent: &str) -> Self {
        let working_dir = crate::backend::base::expand_home_dir_safe(working_dir).to_string_lossy().into_owned();
        let working_dir = working_dir.as_str();
        let config_dir = env_vars.get("CLAUDE_CONFIG_DIR").map(String::as_str).filter(|d| !d.is_empty());
        // An agent on an API key has no login of its own: the folder it runs in is the provider's default one, and whatever
        // sign-in that holds is the person's, never the container's. Its memory folder is still shared.
        let login_dir = config_dir.filter(|_| !on_the_key_route(env_vars));
        // An agent on a server of its own keeps that server's conversations apart from the account's and from other servers'.
        let own_server = env_vars.get("ANTHROPIC_BASE_URL").is_some_and(|url| on_own_server(url));
        let claude_volume_key = config_dir.filter(|_| own_server).and_then(server_key_of);
        Self {
            // Never the account's own file: the start of the container gives it a copy of its own (`keychain_credentials`).
            claude_config_host_dir: None,
            staged_login_config_dir: login_dir
                .filter(|dir| cfg!(target_os = "macos") || super::credentials_dir_if_file_backed(dir).is_some())
                .map(str::to_string),
            workspace_host_dir: Some(working_dir.to_string()).filter(|d| !d.is_empty()),
            memory_host_dir: config_dir.and_then(|dir| personal_memory_host_dir(Some(dir), working_dir)),
            mcp_config_host_dir: crate::backend::mcp_config_file::relocated_path(working_dir, agent)
                .filter(|path| path.is_file())
                .and_then(|path| path.parent().map(|dir| dir.to_string_lossy().into_owned())),
            github_hooks_host_dir: crate::identity::github_tokens::container_git_hooks().map(|d| d.to_string_lossy().into_owned()),
            aws_config_host_dir: crate::identity::aws_broker::container::config_dir(),
            aws_tools_host_dir: env_vars.get("AGENTMUX_AGENT_ID").and_then(|slug| crate::identity::aws_broker::tools::config_dir_for(slug)),
            claude_volume_key,
            limits: Default::default(),
        }
    }
}

impl ContainerManager {
    /// The daemon connection, for services that sit beside the container manager (the dev relay).
    pub(crate) fn docker(&self) -> &bollard::Docker {
        &self.inner.docker
    }

    /// Hands the folders above the memory mount to the user the container runs turns as.
    /// Docker creates them as root inside the per-agent volume, and Claude could not then
    /// write its session files into `projects/<workspace>/`. Best-effort: a failure, or a
    /// non-zero exit, is logged and the container carries on.
    pub(super) async fn own_memory_parents(&self, container_name: &str, spec: &ContainerMountSpec) {
        if spec.memory_host_dir.as_deref().is_none_or(str::is_empty) {
            return;
        }
        let memory = container_memory_dir();
        let Some(project) = memory.strip_suffix("/memory") else { return };
        let Some(projects) = project.rsplit_once('/').map(|(p, _)| p) else { return };
        let Some((uid, gid)) = self.exec_identity(container_name).await else {
            tracing::warn!(container = container_name, "container agent: can't tell which user runs turns; the memory folder's parents stay root-owned");
            return;
        };
        let script = format!("chown {uid}:{gid} '{projects}' '{project}'");
        let outcome = async {
            let exec = self
                .inner
                .docker
                .create_exec(
                    container_name,
                    CreateExecOptions {
                        user: Some("root"),
                        cmd: Some(vec!["sh", "-c", &script]),
                        attach_stdout: Some(true),
                        attach_stderr: Some(true),
                        ..Default::default()
                    },
                )
                .await?;
            if let StartExecResults::Attached { mut output, .. } = self
                .inner
                .docker
                .start_exec(&exec.id, Some(StartExecOptions { detach: false, ..Default::default() }))
                .await?
            {
                while output.next().await.is_some() {}
            }
            self.inspect_exec(&exec.id).await
        }
        .await;
        match outcome {
            Ok(Some(0)) => {}
            Ok(code) => tracing::warn!(container = container_name, ?code, "container agent: handing the memory folder's parents to the turn user failed"),
            Err(e) => tracing::warn!(container = container_name, error = %e, "container agent: couldn't hand the memory folder's parents to the turn user"),
        }
    }
}

/// The named volume that is a container agent's provider home (`CONTAINER_CLAUDE_DIR`).
pub fn claude_volume_name(container_name: &str) -> String {
    claude_volume_name_for(container_name, None)
}

/// [`claude_volume_name`], with the key of the server of its own an agent is on (`ContainerMountSpec::claude_volume_key`).
pub fn claude_volume_name_for(container_name: &str, server: Option<&str>) -> String {
    match server {
        Some(key) => format!("agentmux-claude-{container_name}-{key}"),
        None => format!("agentmux-claude-{container_name}"),
    }
}

/// The mounts that make up the agent's home dir inside the container.
///
/// The per-agent named volume stays mounted at [`CONTAINER_CLAUDE_DIR`] exactly
/// as before, and a bound account contributes ONE extra mount: this container's own
/// copy of its `.credentials.json`, bind-mounted as a single file on top of that volume.
///
/// Binding the account's whole config dir over `…/.claude` would be the more
/// obvious shape, and it does NOT work — both failures verified live on
/// 2026-09-02 against `ghcr.io/agentmuxai/agent-claude:latest`:
///
///  1. That dir's `projects` entry is a symlink into the shared identities tree,
///     which does not resolve in-container (`ls` → "No such file or directory").
///  2. Shadowing it with a nested volume at `…/.claude/projects` SILENTLY does
///     not mount — Docker will not mount over a path that is a symlink inside a
///     bind mount. `mount` shows only the parent 9p bind, and the CLI is left
///     writing session state through the broken link. Chowning does not help;
///     there is nothing there to chown.
///
/// Keeping the volume and binding just the credential file avoids both, and
/// preserves the existing ownership story: the volume is initialised from the
/// image, so `projects`/`sessions` stay writable by uid 1000. Verified end to
/// end — a container agent using this shape completed a real turn against the
/// bound account (`"result":"AUTH_OK"`, `is_error: false`).
///
/// Known limitation — HOST UID PARITY. A bind preserves the host file's owner
/// and mode (`.credentials.json` is typically 0600), while the image always
/// execs as `agent`, uid 1000. On a host whose AgentMux user is not uid 1000,
/// the container cannot read the token and authentication stays broken there.
///
/// That is deliberately NOT worked around here. It is the container design's
/// pre-existing, documented assumption — "`agent` non-root user (UID 1000) …
/// Host filesystem UID parity" (SPEC_CONTAINER_PANE_SUPPORT_2026_06_11.md §
/// "What claw's containers provide"; the Dockerfile renames node:22-slim's
/// uid-1000 user for exactly this) — and the `/workspace` bind below has the
/// identical problem: at uid != 1000 the agent cannot write its own workspace
/// either. Special-casing credentials would fix one symptom of that assumption
/// and leave the other, while adding a second provisioning path to maintain.
/// The real fix is to exec as the host uid/gid, which is an architectural change
/// affecting every mount, and belongs in its own PR.
///
/// Known limitation: a single-file bind follows the inode. If the CLI ever
/// replaces `.credentials.json` by atomic rename rather than writing in place, a
/// refreshed token would land on the host but not be seen by the running
/// container until it is recreated. Reads — the case that was totally broken —
/// are unaffected.
pub(super) fn agent_home_mounts(container_name: &str, spec: &ContainerMountSpec) -> Vec<Mount> {
    let mut mounts = vec![Mount {
        target: Some(CONTAINER_CLAUDE_DIR.to_string()),
        source: Some(claude_volume_name_for(container_name, spec.claude_volume_key.as_deref())),
        typ: Some(MountTypeEnum::VOLUME),
        read_only: Some(false),
        ..Default::default()
    }];

    if let Some(host_dir) = spec.claude_config_host_dir.as_deref().filter(|d| !d.is_empty()) {
        let host_dir = normalize_host_path(host_dir);
        mounts.push(Mount {
            target: Some(format!("{CONTAINER_CLAUDE_DIR}/{CLAUDE_CREDENTIALS_FILE}")),
            source: Some(format!("{}/{CLAUDE_CREDENTIALS_FILE}", host_dir.trim_end_matches('/'))),
            typ: Some(MountTypeEnum::BIND),
            // Writable: the CLI refreshes its own token. The source is this container's own copy of the account's
            // login, never the account's file, and a refresh in it is taken back by the account and the other
            // containers' copies (`keychain_credentials::write_back`).
            read_only: Some(false),
            ..Default::default()
        });
    }
    if let Some(host_dir) = spec.memory_host_dir.as_deref().filter(|d| !d.is_empty()) {
        mounts.push(Mount {
            target: Some(container_memory_dir()),
            source: Some(normalize_host_path(host_dir)),
            typ: Some(MountTypeEnum::BIND),
            read_only: Some(false),
            ..Default::default()
        });
    }
    if let Some(host_dir) = spec.mcp_config_host_dir.as_deref().filter(|d| !d.is_empty()) {
        // Read-only: the agent's MCP config is srv's, and a container must never rewrite it.
        // The folder, so a file replaced by an atomic write is seen (a single-file bind is not).
        mounts.push(Mount {
            target: Some(crate::backend::container::CONTAINER_MCP_CONFIG_DIR.to_string()),
            source: Some(normalize_host_path(host_dir)),
            typ: Some(MountTypeEnum::BIND),
            read_only: Some(true),
            ..Default::default()
        });
    }
    if let Some(host_dir) = spec.github_hooks_host_dir.as_deref().filter(|d| !d.is_empty()) {
        // Read-only: the push scan is not the agent's to edit.
        mounts.push(Mount {
            target: Some(crate::identity::github_tokens::CONTAINER_HOOKS_DIR.to_string()),
            source: Some(normalize_host_path(host_dir)),
            typ: Some(MountTypeEnum::BIND),
            read_only: Some(true),
            ..Default::default()
        });
    }
    // Read-only: the grants and the host's CLIs are the host's to change, not the agent's.
    let aws = [
        (spec.aws_config_host_dir.as_deref(), crate::identity::aws_broker::container::CONTAINER_AWS_DIR),
        (spec.aws_tools_host_dir.as_deref(), crate::identity::aws_broker::tools::CONTAINER_TOOLS_DIR),
    ];
    for (host_dir, target) in aws.into_iter().filter_map(|(d, t)| Some((d.filter(|d| !d.is_empty())?, t))) {
        mounts.push(Mount {
            target: Some(target.to_string()),
            source: Some(normalize_host_path(host_dir)),
            typ: Some(MountTypeEnum::BIND),
            read_only: Some(true),
            ..Default::default()
        });
    }
    mounts
}

/// Every mount target the container manager owns. Anything NOT in here (the caller's `agent:container_volumes`) is
/// the user's business and is never a reason to rebuild their container.
pub(super) fn owned_mount_targets() -> [String; 7] {
    [
        CONTAINER_CLAUDE_DIR.to_string(),
        format!("{CONTAINER_CLAUDE_DIR}/{CLAUDE_CREDENTIALS_FILE}"),
        CONTAINER_WORKSPACE_DIR.to_string(),
        crate::backend::container::CONTAINER_MCP_CONFIG_DIR.to_string(),
        crate::identity::github_tokens::CONTAINER_HOOKS_DIR.to_string(),
        crate::identity::aws_broker::container::CONTAINER_AWS_DIR.to_string(),
        crate::identity::aws_broker::tools::CONTAINER_TOOLS_DIR.to_string(),
    ]
}

/// Whether the drift check looks at `target`: the AWS mounts count only where the host sets them, so a host that
/// shares no AWS never has its containers rebuilt for it.
pub(super) fn is_checked(spec: &ContainerMountSpec, target: &str) -> bool {
    use crate::identity::aws_broker::{container::CONTAINER_AWS_DIR, tools::CONTAINER_TOOLS_DIR};
    match target {
        CONTAINER_AWS_DIR => spec.aws_config_host_dir.is_some(),
        CONTAINER_TOOLS_DIR => spec.aws_tools_host_dir.is_some(),
        _ => true,
    }
}

#[cfg(test)]
mod itest;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn bind_at<'a>(mounts: &'a [Mount], target: &str) -> Option<&'a Mount> {
        mounts.iter().find(|m| m.target.as_deref() == Some(target))
    }

    #[test]
    fn claude_reads_memory_from_the_folder_it_names_for_the_workspace() {
        assert_eq!(container_memory_dir(), "/home/agent/.claude/projects/-workspace/memory");
    }

    /// The relocated MCP config is mounted as its FOLDER: a single-file bind would keep the old
    /// inode across an atomic rewrite, leaving the container on a stale config (#3680).
    #[test]
    fn the_relocated_mcp_config_is_a_read_only_folder_bind() {
        let with = ContainerMountSpec { mcp_config_host_dir: Some("/host/.agentmux/mcp/abc".into()), ..Default::default() };
        let mounts = agent_home_mounts("agentmux-abc", &with);
        let mount = bind_at(&mounts, crate::backend::container::CONTAINER_MCP_CONFIG_DIR).expect("the config folder is mounted");
        assert_eq!(mount.source.as_deref(), Some("/host/.agentmux/mcp/abc"));
        assert_eq!(mount.read_only, Some(true), "the config is srv's to write");
        let without = ContainerMountSpec::default();
        assert!(bind_at(&agent_home_mounts("agentmux-abc", &without), crate::backend::container::CONTAINER_MCP_CONFIG_DIR).is_none());
    }

    /// A container of no agent is given a folder of its own, never one that holds another agent's config.
    #[test]
    fn a_container_of_no_agent_is_not_given_another_agents_config() {
        use crate::backend::mcp_config_file::{relocated_path, with_data_home};
        let (data, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        with_data_home(data.path(), || {
            let dir = project.path().to_string_lossy().into_owned();
            let own = relocated_path(&dir, "").expect("a project's config");
            let others = relocated_path(&dir, "agent-a").expect("a project's config");
            for path in [&own, &others] {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, "{}").unwrap();
            }
            let spec = ContainerMountSpec::for_agent(&HashMap::new(), &dir, "");
            let mounted = std::path::PathBuf::from(spec.mcp_config_host_dir.expect("its own config folder"));
            assert_eq!(Some(mounted.as_path()), own.parent());
            assert!(!others.starts_with(&mounted), "{mounted:?} holds {others:?}");
        });
    }

    #[test]
    fn the_git_hooks_are_a_read_only_bind_and_only_when_there_are_some() {
        let with = ContainerMountSpec { github_hooks_host_dir: Some("/host/github-hooks".into()), ..Default::default() };
        let mounts = agent_home_mounts("agentmux-abc", &with);
        let hooks = bind_at(&mounts, crate::identity::github_tokens::CONTAINER_HOOKS_DIR).expect("the hooks are mounted");
        assert_eq!(hooks.source.as_deref(), Some("/host/github-hooks"));
        assert_eq!(hooks.read_only, Some(true), "the scan is not the agent's to edit");
        for none in [None, Some(String::new())] {
            let without = ContainerMountSpec { github_hooks_host_dir: none, ..Default::default() };
            assert!(bind_at(&agent_home_mounts("agentmux-abc", &without), crate::identity::github_tokens::CONTAINER_HOOKS_DIR).is_none());
        }
    }

    #[test]
    fn an_account_with_a_login_is_given_a_copy_of_it_and_never_its_own_file() {
        let account = tempfile::tempdir().unwrap();
        let env = |dir: &std::path::Path| HashMap::from([("CLAUDE_CONFIG_DIR".to_string(), dir.to_string_lossy().into_owned())]);
        let without = ContainerMountSpec::for_agent(&env(account.path()), "", "");
        assert_eq!(without.claude_config_host_dir, None);
        assert_eq!(without.staged_login_config_dir.is_some(), cfg!(target_os = "macos"), "only macOS keeps a login outside a file");
        std::fs::write(account.path().join(CLAUDE_CREDENTIALS_FILE), "{}").unwrap();
        let with = ContainerMountSpec::for_agent(&env(account.path()), "", "");
        assert_eq!(with.claude_config_host_dir, None, "the container's own copy is made at its start, so the spec names no file");
        assert_eq!(with.staged_login_config_dir.as_deref(), Some(account.path().to_str().unwrap()), "the account whose login is copied");
        assert_eq!(ContainerMountSpec::for_agent(&HashMap::new(), "", "").staged_login_config_dir, None, "no bound account, nothing to stage");
    }

    #[test]
    fn an_agent_on_an_api_key_mounts_no_login_from_the_folder_it_runs_in_and_still_shares_its_memory() {
        use crate::backend::model_gateway::{catalog::KEY_ROUTE_ID, token, PATH_PREFIX};
        // The provider's default folder: the person's own sign-in may be in it, as a file or in the macOS Keychain.
        let default_dir = tempfile::tempdir().unwrap();
        std::fs::write(default_dir.path().join(CLAUDE_CREDENTIALS_FILE), "{}").unwrap();
        let work = tempfile::tempdir().unwrap();
        let mut env = HashMap::from([("CLAUDE_CONFIG_DIR".to_string(), default_dir.path().to_string_lossy().into_owned())]);
        let plan = ContainerMountSpec::for_agent(&env, work.path().to_str().unwrap(), "");
        assert!(plan.staged_login_config_dir.is_some(), "a plan account's login is copied for the container");
        let key_token = token::renew_for_account("km-slug", "km-def", KEY_ROUTE_ID, "km-acct", None);
        env.insert("ANTHROPIC_AUTH_TOKEN".to_string(), key_token);
        env.insert("ANTHROPIC_BASE_URL".to_string(), format!("http://127.0.0.1:1{PATH_PREFIX}{KEY_ROUTE_ID}"));
        let key = ContainerMountSpec::for_agent(&env, work.path().to_str().unwrap(), "");
        assert_eq!(key.claude_config_host_dir, None, "no credentials file is given to a key agent's container");
        assert_eq!(key.staged_login_config_dir, None, "and no login is copied for it");
        assert_eq!(key.memory_host_dir, plan.memory_host_dir, "its Personal Memory folder is shared as before");
        assert!(key.memory_host_dir.is_some());
        // A model route does not make an agent a key agent.
        let mut model = env.clone();
        model.insert("ANTHROPIC_AUTH_TOKEN".to_string(), token::token_for("km-model-slug", "km-model-def", "openrouter"));
        model.insert("ANTHROPIC_BASE_URL".to_string(), format!("http://127.0.0.1:1{PATH_PREFIX}openrouter"));
        assert!(ContainerMountSpec::for_agent(&model, work.path().to_str().unwrap(), "").staged_login_config_dir.is_some());
        token::revoke("km-model-def", "openrouter");
        token::revoke("km-def", KEY_ROUTE_ID);
    }

    #[test]
    fn an_agent_on_a_server_of_its_own_mounts_no_login_and_keeps_that_servers_conversations_in_a_volume_of_their_own() {
        use crate::backend::model_gateway::PATH_PREFIX;
        let root = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let env_for = |dir: &str| {
            HashMap::from([
                ("CLAUDE_CONFIG_DIR".to_string(), dir.to_string()),
                ("ANTHROPIC_BASE_URL".to_string(), format!("http://127.0.0.1:1{PATH_PREFIX}own")),
            ])
        };
        let (a, b) = (root.path().join("claude-endpoint").join("lolly-0a1b2c3d"), root.path().join("claude-endpoint").join("lolly-ffeeddcc"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(a.join(CLAUDE_CREDENTIALS_FILE), "{}").unwrap();
        let plan = ContainerMountSpec::for_agent(&env_for(a.to_str().unwrap()), work.path().to_str().unwrap(), "");
        assert_eq!((plan.claude_config_host_dir.as_deref(), plan.staged_login_config_dir.as_deref()), (None, None), "the person's login is not copied or mounted");
        assert_eq!(plan.claude_volume_key.as_deref(), Some("0a1b2c3d"));
        let other = ContainerMountSpec::for_agent(&env_for(b.to_str().unwrap()), work.path().to_str().unwrap(), "");
        let volume = |spec: &ContainerMountSpec| agent_home_mounts("agentmux-x", spec).into_iter().find(|m| m.target.as_deref() == Some(CONTAINER_CLAUDE_DIR)).and_then(|m| m.source);
        assert_eq!(volume(&plan).as_deref(), Some("agentmux-claude-agentmux-x-0a1b2c3d"));
        assert_ne!(volume(&plan), volume(&other), "another server, another volume: its conversations are not resumed there");
        assert_ne!(plan.memory_host_dir, other.memory_host_dir, "and its own Personal Memory folder");
        // An agent that is not on its own server keeps the container's volume.
        let mut plain = env_for(a.to_str().unwrap());
        plain.insert("ANTHROPIC_BASE_URL".to_string(), format!("http://127.0.0.1:1{PATH_PREFIX}openrouter"));
        assert_eq!(ContainerMountSpec::for_agent(&plain, work.path().to_str().unwrap(), "").claude_volume_key, None);
        assert_eq!(volume(&ContainerMountSpec::default()).as_deref(), Some("agentmux-claude-agentmux-x"));
    }

    #[test]
    fn a_server_key_is_the_eight_hex_digits_that_end_a_private_config_directory_and_nothing_else() {
        assert_eq!(server_key_of("C:/shared/claude-endpoint/lolly-0A1B2C3D").as_deref(), Some("0a1b2c3d"));
        assert_eq!(server_key_of("/x/claude-endpoint/two-part-name-0a1b2c3d").as_deref(), Some("0a1b2c3d"));
        for not in ["C:/shared/providers/claude", "/x/lolly-0a1b2c3", "/x/lolly-0a1b2c3dd", "/x/lolly-zzzzzzzz", ""] {
            assert_eq!(server_key_of(not), None, "{not}");
        }
    }

    #[test]
    fn an_agent_pointed_at_a_gateway_route_needs_no_sign_in_of_its_own() {
        use crate::backend::model_gateway::PATH_PREFIX;
        let env = |url: &str| HashMap::from([("ANTHROPIC_BASE_URL".to_string(), url.to_string())]);
        assert!(on_a_gateway_route(&env(&format!("http://127.0.0.1:1{PATH_PREFIX}bedrock"))));
        assert!(on_a_gateway_route(&env(&format!("http://127.0.0.1:1{PATH_PREFIX}openrouter/v1"))));
        assert!(!on_a_gateway_route(&env("https://api.anthropic.com")), "a plan agent talks to the provider");
        assert!(!on_a_gateway_route(&HashMap::new()));
    }

    #[test]
    fn an_agent_on_an_api_key_mounts_no_login_even_when_its_token_has_ended() {
        use crate::backend::model_gateway::{catalog::KEY_ROUTE_ID, token, PATH_PREFIX};
        let default_dir = tempfile::tempdir().unwrap();
        std::fs::write(default_dir.path().join(CLAUDE_CREDENTIALS_FILE), "{}").unwrap();
        let work = tempfile::tempdir().unwrap();
        let ended = token::renew_for_account("ke-slug", "ke-def", KEY_ROUTE_ID, "ke-acct", None);
        token::revoke("ke-def", KEY_ROUTE_ID);
        assert_eq!(token::grant_for(&ended), None);
        let base = ("ANTHROPIC_BASE_URL".to_string(), format!("http://127.0.0.1:1{PATH_PREFIX}{KEY_ROUTE_ID}"));
        let config = ("CLAUDE_CONFIG_DIR".to_string(), default_dir.path().to_string_lossy().into_owned());
        // The token has ended, and in another case there is none: either way the agent is still on the key route.
        for token in [Some(ended), None] {
            let mut env = HashMap::from([base.clone(), config.clone()]);
            if let Some(t) = token {
                env.insert("ANTHROPIC_AUTH_TOKEN".to_string(), t);
            }
            let plan = ContainerMountSpec::for_agent(&env, work.path().to_str().unwrap(), "");
            assert_eq!(plan.claude_config_host_dir, None, "the person's own sign-in is never mounted for a key agent");
            assert_eq!(plan.staged_login_config_dir, None);
        }
    }

    #[test]
    fn the_memory_folder_is_one_bind_and_only_when_there_is_one() {
        let with = ContainerMountSpec { memory_host_dir: Some("/host/mem".into()), ..Default::default() };
        let mounts = agent_home_mounts("agentmux-abc", &with);
        let memory = bind_at(&mounts, &container_memory_dir()).expect("memory is mounted");
        assert_eq!(memory.source.as_deref(), Some("/host/mem"));
        assert_eq!(memory.typ, Some(MountTypeEnum::BIND));
        assert_eq!(memory.read_only, Some(false));
        // Nothing wider than that one folder: no identity dir, no projects dir.
        assert!(bind_at(&mounts, &format!("{CONTAINER_CLAUDE_DIR}/projects")).is_none());
        assert_eq!(mounts.len(), 2, "the volume and the memory folder");

        for none in [None, Some(String::new())] {
            let without = ContainerMountSpec { memory_host_dir: none, ..Default::default() };
            assert!(bind_at(&agent_home_mounts("agentmux-abc", &without), &container_memory_dir()).is_none());
        }
    }

    #[test]
    fn the_host_folder_is_where_a_native_session_keeps_memory_and_is_created() {
        let root = std::env::temp_dir().join(format!("agentmux-p5-{}", std::process::id()));
        let config = root.join("claude");
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let got = personal_memory_host_dir(Some(&config.to_string_lossy()), &work.to_string_lossy()).expect("a folder");
        let want = crate::backend::memory::native_files::memory_dir_for_cwd(&config.to_string_lossy(), &work.to_string_lossy());
        assert!(want.is_dir(), "created, so Docker has a source to bind");
        // Windows passes the folder through as it is (a canonical path there has the verbatim prefix, which
        // Docker doesn't take); elsewhere symlinks are resolved.
        let expected = if cfg!(windows) { want.clone() } else { want.canonicalize().unwrap() };
        assert_eq!(std::path::Path::new(&got), expected);
        assert_eq!(personal_memory_host_dir(Some(&config.to_string_lossy()), ""), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The folder bound as a container agent's memory is the one of its workspace's own path, whatever the
    /// workspace holds: a workspace that is a linked worktree does not get the main checkout's.
    #[test]
    fn the_memory_folder_is_named_after_the_workspaces_path_whatever_it_holds() {
        let base = tempfile::tempdir().unwrap();
        let config = base.path().join("claude");
        let (repo, worktree) = crate::backend::claude_layout::tests::repo_with_worktree(base.path());
        let plain = crate::backend::claude_layout::real_path(base.path()).join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let name = |dir: &std::path::Path| crate::backend::claude_layout::project_dir_name(&dir.to_string_lossy());
        for workspace in [&worktree, &repo, &plain] {
            let bound = personal_memory_host_dir(Some(&config.to_string_lossy()), &workspace.to_string_lossy()).expect("a folder");
            let project = std::path::Path::new(&bound).parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
            assert_eq!(project, name(workspace), "{}", workspace.display());
        }
        assert_ne!(name(&worktree), name(&repo));
    }

    #[test]
    fn a_tilde_working_dir_is_mounted_as_the_absolute_folder_it_names() {
        let _guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let fake = tempfile::tempdir().unwrap();
        let prior = std::env::var_os("AGENTMUX_HOME_OVERRIDE");
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", fake.path());
        let isolated = ContainerMountSpec::for_agent(&HashMap::new(), "~/.agentmux/agents/aria", "");
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
        let normal = ContainerMountSpec::for_agent(&HashMap::new(), "~/.agentmux/agents/aria", "");
        if let Some(p) = prior {
            std::env::set_var("AGENTMUX_HOME_OVERRIDE", p);
        }
        assert_eq!(isolated.workspace_host_dir.as_deref().map(std::path::Path::new), Some(fake.path().join("agents").join("aria").as_path()));
        let normal = normal.workspace_host_dir.unwrap();
        assert!(std::path::Path::new(&normal).is_absolute() && !normal.contains('~'), "{normal}");
    }

    #[test]
    fn an_agent_without_a_claude_config_dir_gets_no_memory_mount() {
        let spec = ContainerMountSpec::for_agent(&HashMap::new(), "/some/work", "");
        assert_eq!(spec.memory_host_dir, None);
        assert_eq!(spec.workspace_host_dir.as_deref(), Some("/some/work"));
    }
}
