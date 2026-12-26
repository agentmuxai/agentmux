// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! GitHub tokens for agents.
//!
//! An agent that pushes or opens a pull request does it as the AgentMux GitHub App's bot, with
//! an installation token AgentMux Cloud's broker mints (`github_broker::installation_token`),
//! never with the person's own token and never with a token pasted in. This module is srv's
//! side of that:
//!
//! - which installation a repository's owner is (the installations the account has linked);
//! - a token narrowed to the one repository and the permissions an agent needs;
//! - a cache per (agent, owner, repository, workflows), so an agent that runs many `git`/`gh`
//!   commands an hour asks the broker about once, refreshed when less than five minutes remain;
//! - what the person is told when there is no token: the reason, in words, and never a fall-back
//!   to another credential.
//!
//! The broker is behind [`Backend`], so the cache and the choices are tested without a network.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, OnceLock};

use zeroize::Zeroizing;

use crate::backend::storage::store::Store;
use crate::muxbus::github_broker::{self, AppBot, BrokerError, InstallationRequest, LinkedInstallation};

/// A cached token is renewed when it has less than this long to live.
pub const REFRESH_MARGIN_SECS: i64 = 300;
/// How long the list of linked installations is trusted. A fresh install shows up within this.
const INSTALLATIONS_TTL_SECS: i64 = 60;
/// A refusal is remembered this long, so a command that asks many times doesn't ask the broker
/// each time (its mint limit is per hour).
const REFUSAL_TTL_SECS: i64 = 20;
/// If the broker's expiry can't be read, the token is trusted this long.
const FALLBACK_LIFETIME_SECS: i64 = 600;

/// What an agent's token may do: push and open pull requests and issues, read repository
/// metadata. `workflows: write` only for an agent the person allowed to change CI.
pub fn permissions_for(workflows: bool) -> BTreeMap<String, String> {
    let mut p: BTreeMap<String, String> = [("contents", "write"), ("pull_requests", "write"), ("issues", "write"), ("metadata", "read")]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    if workflows {
        p.insert("workflows".to_string(), "write".to_string());
    }
    p
}

/// A token wanted: for `agent`, on `owner/repo` (names as GitHub spells them; compared without case).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Want {
    pub agent: String,
    pub owner: String,
    pub repo: String,
    pub workflows: bool,
}

impl Want {
    fn normalized(&self) -> Self {
        Self { agent: self.agent.clone(), owner: self.owner.to_ascii_lowercase(), repo: self.repo.to_ascii_lowercase(), workflows: self.workflows }
    }

    /// Who holds this token in the transcript withhold registry: each token is held until its own expiry.
    fn withhold_owner(&self) -> String {
        format!("github-token:{}:{}/{}:{}", self.agent, self.owner, self.repo, self.workflows)
    }
}

/// GitHub's own rule for an owner or a repository name, narrowed: letters, digits, `-`, `_`, `.`.
fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 100 && name != "." && name != ".." && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// A minted token and what to do with it.
#[derive(Clone)]
pub struct Minted {
    pub token: Zeroizing<String>,
    /// Epoch seconds.
    pub expires_at: i64,
    pub bot: AppBot,
}

impl std::fmt::Debug for Minted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Minted").field("expires_at", &self.expires_at).field("bot", &self.bot).finish_non_exhaustive()
    }
}

/// Why there is no token. [`Display`](std::fmt::Display) is what the person (or the agent) reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenError {
    /// The repository's owner isn't an installation this account has linked.
    NoInstallation { owner: String },
    /// `owner` or `repo` isn't a GitHub name.
    BadTarget(String),
    /// The broker or GitHub said no, or couldn't be reached.
    Broker(BrokerError),
    /// This AgentMux account has no GitHub connection to check a stale link with.
    NoGithubAccount,
}

impl std::fmt::Display for TokenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoInstallation { owner } => write!(
                f,
                "AgentMux can't act on {owner}'s repositories: the AgentMux GitHub App isn't installed there, or isn't linked to this AgentMux account. Install it in Connectors → Accounts"
            ),
            Self::BadTarget(what) => write!(f, "{what} isn't a GitHub owner or repository name"),
            Self::Broker(e) => write!(f, "{e}"),
            Self::NoGithubAccount => write!(f, "GitHub isn't connected on this AgentMux account: connect it in Connectors → Accounts"),
        }
    }
}

impl From<BrokerError> for TokenError {
    fn from(e: BrokerError) -> Self {
        Self::Broker(e)
    }
}

/// What a mint asks for, owned so it can be asked twice.
#[derive(Debug, Clone)]
pub struct MintRequest {
    pub installation_id: u64,
    pub repositories: Vec<String>,
    pub permissions: BTreeMap<String, String>,
    pub agent: String,
}

/// The broker, as this module needs it.
pub trait Backend {
    fn installations(&self) -> impl Future<Output = Result<Vec<LinkedInstallation>, BrokerError>> + Send;
    fn mint(&self, request: MintRequest) -> impl Future<Output = Result<github_broker::InstallationToken, BrokerError>> + Send;
    /// Present the person's own fresh GitHub token so the broker re-reads what they can see.
    fn revalidate(&self) -> impl Future<Output = Result<(), TokenError>> + Send;
    /// Who the tokens are minted for: the person's brokered GitHub account, while AgentMux Cloud is
    /// signed in. Another answer than the last one (or none) means what was cached is not theirs.
    fn connection(&self) -> impl Future<Output = Result<String, TokenError>> + Send;
}

#[derive(Default)]
struct State {
    /// The connection every entry below was obtained under.
    connection: Option<String>,
    cache: HashMap<Want, Minted>,
    installations: Option<(i64, Vec<LinkedInstallation>)>,
    refused: HashMap<Want, (i64, TokenError)>,
    /// Counts [`Tokens::forget`]: what was asked for before the last one is not kept.
    forgotten: u64,
    /// One lock per token wanted, so a slow broker call for one repository doesn't hold up another's.
    locks: HashMap<Want, Arc<tokio::sync::Mutex<()>>>,
}

/// What a cached token is bound to: the account, and the GitHub user connected to it.
fn connection_key(account_id: &str, context: &serde_json::Value) -> String {
    format!("{account_id}/{}", context.get("github_user_id").map(|v| v.to_string()).unwrap_or_default())
}

/// The tokens srv has minted for agents.
#[derive(Default)]
pub struct Tokens {
    state: std::sync::Mutex<State>,
}

impl Tokens {
    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A token for `want`: the cached one while it has time left, else a new one.
    pub async fn token_for<B: Backend>(&self, backend: &B, want: &Want, now: i64) -> Result<Minted, TokenError> {
        for (what, name) in [("the owner", &want.owner), ("the repository", &want.repo)] {
            if !valid_name(name) {
                return Err(TokenError::BadTarget(format!("{what} {:?}", name.chars().take(40).collect::<String>())));
            }
        }
        let want = want.normalized();
        // A disconnect, a sign-out or another account takes back what was minted before it.
        let connection = backend.connection().await;
        self.bind(connection.as_ref().ok());
        let connection = connection?;
        // One at a time for this token: an agent's many commands at once must not each mint.
        let lock = self.st().locks.entry(want.clone()).or_default().clone();
        let _one = lock.lock().await;
        if let Some(found) = self.remembered(&want, now) {
            return found;
        }
        let forgotten = self.st().forgotten;
        let result = self.mint(backend, &want, now).await;
        // A token an agent's git or `gh` holds is never written into a transcript, until it runs out: a renewed
        // token does not end the one it replaced, which works for its last minutes, and a disconnect only
        // makes srv forget it, so the token still works until its expiry.
        if let Ok(minted) = &result {
            crate::backend::transcript::withhold::hold_until(&want.withhold_owner(), &minted.token, minted.expires_at.saturating_mul(1000));
        }
        let mut st = self.st();
        // Not kept if the connection changed, or a link was ended, while the broker was answering.
        if st.connection.as_ref() != Some(&connection) || st.forgotten != forgotten {
            return result;
        }
        match &result {
            Ok(minted) => {
                st.refused.remove(&want);
                st.cache.insert(want.clone(), minted.clone());
            }
            // A bad moment at the broker doesn't take back a token that still works.
            Err(TokenError::Broker(BrokerError::Unavailable(_))) if st.cache.get(&want).is_some_and(|m| m.expires_at > now) => {
                let kept = st.cache[&want].clone();
                return Ok(kept);
            }
            Err(error) => {
                st.cache.remove(&want);
                st.refused.insert(want.clone(), (now + REFUSAL_TTL_SECS, error.clone()));
            }
        }
        // What has run out is dropped, so the maps hold only what is in use.
        st.cache.retain(|_, m| m.expires_at > now);
        st.refused.retain(|_, (until, _)| *until > now);
        let keep: Vec<Want> = st.cache.keys().chain(st.refused.keys()).cloned().collect();
        st.locks.retain(|k, l| Arc::strong_count(l) > 1 || keep.contains(k) || *k == want);
        result
    }

    /// Drop everything held, after the person ends a link: the next command asks the broker again.
    pub fn forget(&self) {
        let mut st = self.st();
        st.cache.clear();
        st.refused.clear();
        st.installations = None;
        st.forgotten += 1;
    }

    /// Forget everything held when `connection` is not the one it was obtained under.
    fn bind(&self, connection: Option<&String>) {
        let mut st = self.st();
        if st.connection.as_ref() != connection {
            st.cache.clear();
            st.refused.clear();
            st.installations = None;
            st.connection = connection.cloned();
        }
    }

    /// The answer already known for `want`: a token with time left, or a refusal not yet expired.
    fn remembered(&self, want: &Want, now: i64) -> Option<Result<Minted, TokenError>> {
        let st = self.st();
        if let Some(minted) = st.cache.get(want) {
            if minted.expires_at - now > REFRESH_MARGIN_SECS {
                return Some(Ok(minted.clone()));
            }
        }
        match st.refused.get(want) {
            Some((until, error)) if now < *until => Some(Err(error.clone())),
            _ => None,
        }
    }

    async fn mint<B: Backend>(&self, backend: &B, want: &Want, now: i64) -> Result<Minted, TokenError> {
        let installation = self.installation_for(backend, &want.owner, now).await?;
        let request = MintRequest {
            installation_id: installation.installation_id,
            repositories: vec![want.repo.clone()],
            permissions: permissions_for(want.workflows),
            agent: want.agent.clone(),
        };
        let answer = match backend.mint(request.clone()).await {
            // The link wasn't verified lately: the person's own token proves it again, once.
            Err(BrokerError::LinkStale) => {
                backend.revalidate().await?;
                self.st().installations = None;
                backend.mint(request).await
            }
            Err(BrokerError::NotLinked) => {
                self.st().installations = None;
                Err(BrokerError::NotLinked)
            }
            other => other,
        }?;
        let expires_at = answer.expires_at_epoch().unwrap_or(now + FALLBACK_LIFETIME_SECS);
        tracing::info!(target: "identity", agent = %want.agent, owner = %want.owner, repo = %want.repo, installation = installation.installation_id, "identity.github: minted an agent token");
        Ok(Minted { token: Zeroizing::new(answer.token), expires_at, bot: answer.app })
    }

    async fn installation_for<B: Backend>(&self, backend: &B, owner: &str, now: i64) -> Result<LinkedInstallation, TokenError> {
        let known = self.st().installations.clone();
        let fresh = matches!(&known, Some((at, _)) if now - *at < INSTALLATIONS_TTL_SECS);
        let list = match known {
            Some((_, list)) if fresh => list,
            _ => {
                let list = backend.installations().await?;
                self.st().installations = Some((now, list.clone()));
                list
            }
        };
        let found = |list: &[LinkedInstallation]| list.iter().find(|i| i.is_usable() && i.github_account.login.eq_ignore_ascii_case(owner)).cloned();
        if let Some(i) = found(&list) {
            return Ok(i);
        }
        // Not in a list this old: an install made in the last minute is worth one look.
        if fresh {
            let list = backend.installations().await?;
            self.st().installations = Some((now, list.clone()));
            if let Some(i) = found(&list) {
                return Ok(i);
            }
        }
        Err(TokenError::NoInstallation { owner: owner.to_string() })
    }

    /// The tokens held, for tests.
    #[cfg(any(test, feature = "test-support"))]
    fn cached(&self) -> usize {
        self.st().cache.len()
    }

    /// The per-token locks kept, for tests.
    #[cfg(any(test, feature = "test-support"))]
    fn locks(&self) -> usize {
        self.st().locks.len()
    }
}

/// Set in the environment of an agent whose `git` and `gh` use the broker's tokens; the `gh`
/// function `agentmux-bashwrap` exports reads it.
pub const BROKER_ENV: &str = "AGENTMUX_GITHUB_BROKER";
use agentmux_common::github_broker_shim::{GH_FUNCTION_BODY, GH_FUNCTION_NAME, GIT_FUNCTION_BODY, GIT_FUNCTION_NAME};
/// The machine's name for a commit trailer, set with the git setup (read by `agentmux-bashwrap`).
const GIT_HOST_ENV: &str = "AGENTMUX_GIT_HOST";

/// This machine's name as the fleet writes it (`niche`): lower case, without a domain.
pub(crate) fn host_label() -> Option<String> {
    let name = whoami::fallible::hostname().ok()?;
    short_host(&name)
}

fn short_host(name: &str) -> Option<String> {
    let short = name.trim().split('.').next().unwrap_or("").to_ascii_lowercase();
    (!short.is_empty()).then_some(short)
}

const HELPER_KEY: &str = "credential.https://github.com.helper";
const HELPER: &str = "!agentmux-bashwrap git-credential";
const HTTP_PATH_KEY: &str = "credential.https://github.com.useHttpPath";
const REWRITE_KEY: &str = "url.https://github.com/.insteadOf";

/// Point an agent's `git` at the broker's tokens, or take that out again.
///
/// With `enabled`, GitHub over https asks `agentmux-bashwrap git-credential` and nothing else:
/// an empty helper before it clears every other (the person's stored login, a token cache), and
/// the repository's path goes with the request so the token can be narrowed to it. `ssh` remotes
/// to GitHub are rewritten to https, because an ssh key is the person's own credential. Prompts
/// are off, so a refusal ends the command with the reason instead of waiting at a prompt no one
/// sees. Without `enabled`, any of this left in the environment from an earlier start is removed.
pub fn apply_agent_git_in(
    env: &mut HashMap<String, String>,
    process: impl Fn(&str) -> Option<String> + Copy,
    enabled: bool,
    hooks_dir: Option<&std::path::Path>,
) {
    use crate::backend::publish_guard::{set_git_config_list, HOOKS_PATH_KEY};
    if enabled {
        // AgentMux's own hooks: the push scan and the commit trailers.
        if let Some(dir) = hooks_dir {
            let dir = dir.to_string_lossy().into_owned();
            set_git_config_list(env, process, HOOKS_PATH_KEY, &[dir.as_str()]);
        }
        set_git_config_list(env, process, HELPER_KEY, &["", HELPER]);
        set_git_config_list(env, process, HTTP_PATH_KEY, &["true"]);
        set_git_config_list(env, process, REWRITE_KEY, &["git@github.com:", "ssh://git@github.com/"]);
        env.insert("GIT_TERMINAL_PROMPT".to_string(), "0".to_string());
        env.insert(BROKER_ENV.to_string(), "1".to_string());
        // The commit trailer names the agent as `agent@host`, and the host is this machine's name.
        if let Some(host) = host_label() {
            env.insert(GIT_HOST_ENV.to_string(), host);
        }
        // `gh` goes through the broker too, in every bash the agent runs, whichever CLI started it.
        env.insert(GH_FUNCTION_NAME.to_string(), GH_FUNCTION_BODY.to_string());
        // `git` too: a push can't skip the hooks, and a commit is the bot's.
        env.insert(GIT_FUNCTION_NAME.to_string(), GIT_FUNCTION_BODY.to_string());
    } else if env.contains_key(BROKER_ENV) {
        for key in [HELPER_KEY, HTTP_PATH_KEY, REWRITE_KEY, HOOKS_PATH_KEY] {
            set_git_config_list(env, process, key, &[]);
        }
        env.remove(BROKER_ENV);
        env.remove(GIT_HOST_ENV);
        env.remove(GH_FUNCTION_NAME);
        env.remove(GIT_FUNCTION_NAME);
        // `GIT_TERMINAL_PROMPT` stays: prompts are off for every agent's shell whether or not this
        // machine has the broker (`common::credential_prompt`), so disconnecting does not turn them
        // back on.
    }
}

/// `env` without what [`apply_agent_git_in`] sets: for a container, which gets its own setup
/// ([`apply_container_git`]) or none.
pub fn without_agent_git(env: &HashMap<String, String>) -> HashMap<String, String> {
    use crate::backend::publish_guard::{without_git_config_key, HOOKS_PATH_KEY};
    if !env.contains_key(BROKER_ENV) {
        return env.clone();
    }
    let mut out = [HELPER_KEY, HTTP_PATH_KEY, REWRITE_KEY, HOOKS_PATH_KEY].iter().fold(env.clone(), |e, key| without_git_config_key(&e, key));
    out.remove(BROKER_ENV);
    out.remove(GIT_HOST_ENV);
    out.remove(GH_FUNCTION_NAME);
    out.remove(GIT_FUNCTION_NAME);
    out
}

static STORE: OnceLock<Arc<Store>> = OnceLock::new();

/// The account store, whose GitHub accounts decide whether agents use the broker.
pub fn attach_store(store: Arc<Store>) {
    let _ = STORE.set(store);
}

/// Whether agents on this machine get the broker's GitHub tokens: the person connected GitHub
/// through AgentMux Cloud (a brokered account that still works), and this isn't a fleet host,
/// where `gh-agent` already gives agents their GitHub identity.
pub(crate) fn agents_use_broker(env: &HashMap<String, String>) -> bool {
    if crate::backend::publish_guard::hooks_dir_for(env, |k| std::env::var(k).ok()).is_some() {
        return false;
    }
    broker_account_connected()
}

/// Whether the person connected GitHub through AgentMux Cloud and the account still works.
fn broker_account_connected() -> bool {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, answer)) = *cache {
        if at.elapsed() < Duration::from_secs(5) {
            return answer;
        }
    }
    let answer = STORE.get().is_some_and(|store| {
        store
            .identity_list(Some(crate::identity::github_connect::PROVIDER))
            .unwrap_or_default()
            .iter()
            .any(|a| crate::identity::github_connect::is_brokered(a) && a.status != crate::identity::oauth_tokens::STATUS_NEEDS_REAUTH)
    });
    *cache = Some((Instant::now(), answer));
    answer
}

/// Where AgentMux's git hooks are mounted, read-only, in a container agent's image. Ends in the
/// directory's own name, which `agentmux-bashwrap` knows its hooks by.
pub const CONTAINER_HOOKS_DIR: &str = "/opt/agentmux/github-hooks";

/// The host's hooks directory when container agents get git and `gh` through AgentMux: a token
/// source exists (the host's `gh-agent`, or the person's connected GitHub account) and the hooks
/// can be written. Without the hooks there is no setup at all, so a container never gets a token
/// whose pushes aren't scanned.
pub fn container_git_hooks() -> Option<std::path::PathBuf> {
    // The machine running the tests has its own answer; the tests give theirs.
    if cfg!(any(test, feature = "test-support")) {
        return None;
    }
    if crate::identity::gh_agent_token::installed().is_none() && !broker_account_connected() {
        return None;
    }
    crate::identity::github_hooks::hooks_dir()
}

/// A container agent's exec environment with its git and `gh` set up like a host agent's: the
/// credential helper, the `git` and `gh` functions and the hooks, which `agentmux-bashwrap` in the
/// image runs from [`CONTAINER_HOOKS_DIR`].
pub fn apply_container_git(env: &mut HashMap<String, String>) {
    apply_agent_git_in(env, |_| None, true, Some(std::path::Path::new(CONTAINER_HOOKS_DIR)));
    // The workspace and the clones in it are bind mounts owned by the host's user: without this git
    // stops at "dubious ownership" (`/workspace` alone doesn't cover `/workspace/<clone>`). Everything
    // in the container is the agent's own, and the setting is read from here only, never from a repository.
    crate::backend::publish_guard::set_git_config_list(env, |_| None, "safe.directory", &["*"]);
}

/// [`apply_agent_git_in`] for a spawn: every path that starts an agent process or runs a command for
/// one comes through `gh_guard::apply_gh_guard`, which calls this.
#[cfg_attr(test, allow(dead_code))]
pub fn apply_agent_git(env: &mut HashMap<String, String>) {
    let enabled = agents_use_broker(env);
    let hooks = enabled.then(crate::identity::github_hooks::hooks_dir).flatten();
    apply_agent_git_in(env, |k| std::env::var(k).ok(), enabled, hooks.as_deref());
}

/// [`Tokens::token_for`] as a task of its own, waited for: it runs to the end even when whoever asked stops waiting
/// (a `git` that is stopped closes its request). A stale link is checked with the person's GitHub grant, whose refresh
/// token works once, so a refresh that has started has to be saved.
pub async fn token_for_to_the_end<B>(tokens: &'static Tokens, backend: B, want: Want, now: i64) -> Result<Minted, TokenError>
where
    B: Backend + Send + Sync + 'static,
{
    let lookup = tokio::spawn(async move { tokens.token_for(&backend, &want, now).await });
    lookup.await.unwrap_or_else(|e| Err(TokenError::Broker(BrokerError::Unavailable(format!("the token lookup stopped: {e}")))))
}

/// srv's tokens: one cache for the process.
pub fn global() -> &'static Tokens {
    static TOKENS: OnceLock<Tokens> = OnceLock::new();
    TOKENS.get_or_init(Tokens::default)
}

/// The broker as this install reaches it: the cloud sign-in and the instance key, and the person's
/// brokered GitHub account for a revalidation.
pub struct Live {
    pub mstore: Arc<Store>,
    pub identity_store: Arc<Store>,
}

impl Backend for Live {
    async fn installations(&self) -> Result<Vec<LinkedInstallation>, BrokerError> {
        let who = github_broker::caller(&self.mstore).await?;
        github_broker::installations(crate::identity::oauth_client::http(), &who).await
    }

    async fn mint(&self, request: MintRequest) -> Result<github_broker::InstallationToken, BrokerError> {
        let who = github_broker::caller(&self.mstore).await?;
        github_broker::installation_token(
            crate::identity::oauth_client::http(),
            &who,
            &InstallationRequest {
                installation_id: request.installation_id,
                repositories: &request.repositories,
                permissions: &request.permissions,
                agent_id: &request.agent,
            },
        )
        .await
    }

    async fn connection(&self) -> Result<String, TokenError> {
        let account = self
            .mstore
            .identity_list(Some(crate::identity::github_connect::PROVIDER))
            .unwrap_or_default()
            .into_iter()
            .find(crate::identity::github_connect::is_brokered)
            .ok_or(TokenError::NoGithubAccount)?;
        github_broker::caller(&self.mstore).await?;
        Ok(connection_key(&account.id, &account.context))
    }

    async fn revalidate(&self) -> Result<(), TokenError> {
        let account = self
            .mstore
            .identity_list(Some(crate::identity::github_connect::PROVIDER))
            .unwrap_or_default()
            .into_iter()
            .find(crate::identity::github_connect::is_brokered)
            .ok_or(TokenError::NoGithubAccount)?;
        let token = crate::identity::oauth_tokens::access_token_for(
            &crate::identity::oauth_tokens::LiveHttp,
            &crate::identity::oauth_tokens::ConnectorTokens,
            &self.mstore,
            &self.identity_store,
            &account,
            Some(&self.mstore),
        )
        .await
        .map_err(|e| TokenError::Broker(BrokerError::NotSignedIn(e)))?;
        let who = github_broker::caller(&self.mstore).await?;
        github_broker::revalidate(crate::identity::oauth_client::http(), &who, &token).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::muxbus::github_broker::{InstallationAccount, InstallationToken};
    use std::sync::Mutex;

    fn link(id: u64, login: &str, installation: &str, link: &str) -> LinkedInstallation {
        LinkedInstallation {
            installation_id: id,
            github_account: InstallationAccount { id: id * 10, login: login.to_string() },
            repository_selection: "selected".to_string(),
            installation_status: installation.to_string(),
            link_status: link.to_string(),
            verified_at_ms: 0,
            visible_count: 0,
            linked_at_ms: 0,
        }
    }

    fn token(expires_at: &str) -> InstallationToken {
        InstallationToken {
            token: "ghs_TOKEN".to_string(),
            expires_at: expires_at.to_string(),
            permissions: BTreeMap::new(),
            repository_ids: vec![1],
            app: AppBot { slug: "muxagent".to_string(), bot_user_id: 77 },
        }
    }

    /// A broker that answers from lists, and counts what it was asked.
    struct Fake {
        installs: Mutex<Vec<Vec<LinkedInstallation>>>,
        mints: Mutex<Vec<Result<InstallationToken, BrokerError>>>,
        asked: Mutex<Vec<MintRequest>>,
        listed: Mutex<u32>,
        revalidated: Mutex<u32>,
        revalidate_ok: bool,
        connection: Mutex<Result<String, TokenError>>,
    }

    impl Fake {
        fn new(installs: Vec<Vec<LinkedInstallation>>, mints: Vec<Result<InstallationToken, BrokerError>>) -> Self {
            Self { installs: Mutex::new(installs), mints: Mutex::new(mints), asked: Mutex::default(), listed: Mutex::new(0), revalidated: Mutex::new(0), revalidate_ok: true, connection: Mutex::new(Ok("acct-1".to_string())) }
        }
    }

    impl Backend for Fake {
        async fn installations(&self) -> Result<Vec<LinkedInstallation>, BrokerError> {
            *self.listed.lock().unwrap() += 1;
            let mut l = self.installs.lock().unwrap();
            Ok(if l.len() > 1 { l.remove(0) } else { l[0].clone() })
        }
        async fn mint(&self, request: MintRequest) -> Result<InstallationToken, BrokerError> {
            self.asked.lock().unwrap().push(request);
            let mut m = self.mints.lock().unwrap();
            if m.len() > 1 { m.remove(0) } else { m[0].clone().map_err(|e| e) }
        }
        async fn connection(&self) -> Result<String, TokenError> {
            self.connection.lock().unwrap().clone()
        }
        async fn revalidate(&self) -> Result<(), TokenError> {
            *self.revalidated.lock().unwrap() += 1;
            if self.revalidate_ok { Ok(()) } else { Err(TokenError::NoGithubAccount) }
        }
    }

    fn want(owner: &str, repo: &str) -> Want {
        Want { agent: "korp".to_string(), owner: owner.to_string(), repo: repo.to_string(), workflows: false }
    }

    const NOW: i64 = 1_793_178_000;

    fn ok_for(secs: i64) -> InstallationToken {
        let at = chrono::DateTime::from_timestamp(NOW + secs, 0).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        token(&at)
    }

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn entries(e: &HashMap<String, String>) -> Vec<(String, String)> {
        let n: usize = e.get("GIT_CONFIG_COUNT").and_then(|c| c.parse().ok()).unwrap_or(0);
        (0..n).map(|i| (e[&format!("GIT_CONFIG_KEY_{i}")].clone(), e[&format!("GIT_CONFIG_VALUE_{i}")].clone())).collect()
    }

    #[test]
    fn an_agent_with_the_broker_gets_only_its_credential_helper_for_github() {
        let mut e = env(&[("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "user.name"), ("GIT_CONFIG_VALUE_0", "x")]);
        apply_agent_git_in(&mut e, |_| None, true, None);
        let got = entries(&e);
        // The reset comes right before ours: whatever helper was configured before is not asked.
        let at = got.iter().position(|(k, v)| k == HELPER_KEY && v.is_empty()).expect("the reset");
        assert_eq!(got[at + 1], (HELPER_KEY.to_string(), HELPER.to_string()));
        assert!(got.contains(&(HTTP_PATH_KEY.to_string(), "true".to_string())));
        assert!(got.contains(&(REWRITE_KEY.to_string(), "git@github.com:".to_string())), "ssh remotes use the token too");
        assert!(got.contains(&("user.name".to_string(), "x".to_string())), "other settings stay");
        assert_eq!((e["GIT_TERMINAL_PROMPT"].as_str(), e[BROKER_ENV].as_str()), ("0", "1"));
        assert_eq!(e[GH_FUNCTION_NAME], GH_FUNCTION_BODY, "gh reaches the broker in every provider's shell");
        // Applied again (a persisted cmd:env): the same, not twice.
        let before = e.clone();
        apply_agent_git_in(&mut e, |_| None, true, None);
        assert_eq!(e, before);
    }

    #[test]
    fn an_agent_with_the_broker_gets_the_agentmux_hooks_and_git_function_and_loses_them_when_disconnected() {
        let hooks = std::path::Path::new("/agentmux/github-hooks");
        let mut e = env(&[("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "user.name"), ("GIT_CONFIG_VALUE_0", "x")]);
        apply_agent_git_in(&mut e, |_| None, true, Some(hooks));
        assert!(entries(&e).contains(&("core.hooksPath".to_string(), hooks.to_string_lossy().into_owned())));
        assert_eq!(e[GIT_FUNCTION_NAME], GIT_FUNCTION_BODY);
        // Applied again: the same, not twice.
        let before = e.clone();
        apply_agent_git_in(&mut e, |_| None, true, Some(hooks));
        assert_eq!(e, before);
        // Disconnected since: the hooks, the function and the rest are taken out; other settings stay.
        apply_agent_git_in(&mut e, |_| None, false, None);
        assert_eq!(entries(&e), vec![("user.name".to_string(), "x".to_string())]);
        assert!(!e.contains_key(GIT_FUNCTION_NAME));
        // A container gets neither.
        let mut c = env(&[]);
        apply_agent_git_in(&mut c, |_| None, true, Some(hooks));
        let out = without_agent_git(&c);
        assert!(!out.contains_key(GIT_FUNCTION_NAME) && !out.contains_key(GH_FUNCTION_NAME));
    }

    #[test]
    fn an_agent_without_the_broker_keeps_its_own_git_and_loses_a_stale_setup() {
        let mut plain = env(&[("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "user.name"), ("GIT_CONFIG_VALUE_0", "x")]);
        let before = plain.clone();
        apply_agent_git_in(&mut plain, |_| None, false, None);
        assert_eq!(plain, before, "nothing added when GitHub isn't connected");
        // Disconnected since the last start: what was set is taken out, the rest stays.
        let mut e = before.clone();
        apply_agent_git_in(&mut e, |_| None, true, None);
        apply_agent_git_in(&mut e, |_| None, false, None);
        assert_eq!(entries(&e), vec![("user.name".to_string(), "x".to_string())]);
        assert!(!e.contains_key(BROKER_ENV) && !e.contains_key(GH_FUNCTION_NAME), "plain gh is back too");
        assert_eq!(e.get("GIT_TERMINAL_PROMPT").map(String::as_str), Some("0"), "prompts stay off without the broker");
    }

    #[tokio::test]
    async fn a_token_is_narrowed_to_the_repository_and_the_default_permissions() {
        let fake = Fake::new(vec![vec![link(5, "Octo-Org", "active", "active")]], vec![Ok(ok_for(3600))]);
        let tokens = Tokens::default();
        let minted = tokens.token_for(&fake, &want("octo-org", "Hello"), NOW).await.unwrap();
        assert_eq!((minted.token.as_str(), minted.bot.slug.as_str(), minted.expires_at), ("ghs_TOKEN", "muxagent", NOW + 3600));
        let asked = fake.asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert_eq!((asked[0].installation_id, asked[0].repositories.clone(), asked[0].agent.as_str()), (5, vec!["hello".to_string()], "korp"));
        assert_eq!(asked[0].permissions, permissions_for(false));
        assert!(!asked[0].permissions.contains_key("workflows"), "no CI changes unless the person allowed them");
        assert!(!format!("{minted:?}").contains("ghs_TOKEN"));
    }

    #[tokio::test]
    async fn a_minted_token_is_withheld_from_transcripts_until_it_runs_out() {
        use crate::backend::transcript::withhold;
        let now = chrono::Utc::now().timestamp();
        let answer = |value: &str, secs: i64| {
            let at = chrono::DateTime::from_timestamp(now + secs, 0).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            InstallationToken { token: value.to_string(), ..token(&at) }
        };
        let shown = |value: &str| withhold::text(&format!("GH_TOKEN={value}")).into_owned();
        let w = Want { agent: "withhold-gh-agent".into(), ..want("o", "r") };
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Ok(answer("ghs_canary_withhold_0001", 3600)), Ok(answer("ghs_canary_withhold_0002", 7200))]);
        let tokens = Tokens::default();

        tokens.token_for(&fake, &w, now).await.unwrap();
        assert_eq!(shown("ghs_canary_withhold_0001"), format!("GH_TOKEN={}", withhold::MARK), "withheld from the moment it is minted");

        // Within five minutes of running out it is renewed: both tokens work, so both are withheld.
        tokens.token_for(&fake, &w, now + 3600 - 100).await.unwrap();
        assert_eq!(shown("ghs_canary_withhold_0002"), format!("GH_TOKEN={}", withhold::MARK));
        assert_eq!(shown("ghs_canary_withhold_0001"), format!("GH_TOKEN={}", withhold::MARK), "the token that was replaced still works");

        // A disconnect makes srv forget its cached tokens; they still work until they expire, so they stay withheld.
        *fake.connection.lock().unwrap() = Err(TokenError::NoGithubAccount);
        tokens.token_for(&fake, &w, now + 3600).await.unwrap_err();
        assert_eq!(shown("ghs_canary_withhold_0002"), format!("GH_TOKEN={}", withhold::MARK));
        assert_eq!(shown("ghs_canary_withhold_0001"), format!("GH_TOKEN={}", withhold::MARK));
    }

    #[tokio::test]
    async fn a_minted_token_stops_being_withheld_when_it_runs_out() {
        use crate::backend::transcript::withhold;
        let at = chrono::Utc::now().timestamp() - 1;
        let stamp = chrono::DateTime::from_timestamp(at, 0).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Ok(InstallationToken { token: "ghs_canary_withhold_0003".to_string(), ..token(&stamp) })]);
        let w = Want { agent: "withhold-gh-expired".into(), ..want("o", "r") };
        Tokens::default().token_for(&fake, &w, at - 3600).await.unwrap();
        let line = "GH_TOKEN=ghs_canary_withhold_0003";
        assert_eq!(withhold::text(line), line, "a token whose expiry has passed is not kept");
    }

    #[test]
    fn workflows_are_asked_for_only_when_allowed() {
        assert_eq!(permissions_for(true).get("workflows").map(String::as_str), Some("write"));
        assert!(!permissions_for(false).contains_key("workflows"));
        assert_eq!(permissions_for(false).get("metadata").map(String::as_str), Some("read"));
    }

    #[tokio::test]
    async fn the_cache_serves_a_token_until_five_minutes_remain() {
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Ok(ok_for(3600)), Ok(ok_for(7200))]);
        let tokens = Tokens::default();
        let w = want("o", "r");
        tokens.token_for(&fake, &w, NOW).await.unwrap();
        tokens.token_for(&fake, &w, NOW + 3000).await.unwrap();
        assert_eq!(fake.asked.lock().unwrap().len(), 1, "an agent's many commands share one mint");
        // 299 s left: renewed.
        let renewed = tokens.token_for(&fake, &w, NOW + 3600 - 299).await.unwrap();
        assert_eq!(fake.asked.lock().unwrap().len(), 2);
        assert_eq!(renewed.expires_at, NOW + 7200);
        // Another agent, or workflows on, is another token.
        tokens.token_for(&fake, &Want { agent: "agenty".into(), ..w.clone() }, NOW).await.unwrap();
        tokens.token_for(&fake, &Want { workflows: true, ..w.clone() }, NOW).await.unwrap();
        assert_eq!(fake.asked.lock().unwrap().len(), 4);
        assert_eq!(tokens.cached(), 3);
    }

    #[test]
    fn another_github_user_on_the_same_account_is_another_connection() {
        let key = |user: u64| connection_key("acct-1", &serde_json::json!({ "github_user_id": user }));
        assert_ne!(key(7), key(8));
        assert_eq!(key(7), key(7));
    }

    #[tokio::test]
    async fn after_a_link_is_ended_the_broker_is_asked_again() {
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Ok(ok_for(3600))]);
        let tokens = Tokens::default();
        let w = want("o", "r");
        tokens.token_for(&fake, &w, NOW).await.unwrap();
        tokens.forget();
        assert_eq!(tokens.cached(), 0);
        tokens.token_for(&fake, &w, NOW + 10).await.unwrap();
        assert_eq!(fake.asked.lock().unwrap().len(), 2);
        assert_eq!(*fake.listed.lock().unwrap(), 2, "the links are listed again too");
    }

    /// A link is ended while the broker is minting.
    struct EndsDuringMint<'a>(&'a Tokens, Fake);

    impl Backend for EndsDuringMint<'_> {
        async fn installations(&self) -> Result<Vec<LinkedInstallation>, BrokerError> {
            self.1.installations().await
        }
        async fn mint(&self, request: MintRequest) -> Result<InstallationToken, BrokerError> {
            self.0.forget();
            self.1.mint(request).await
        }
        async fn connection(&self) -> Result<String, TokenError> {
            self.1.connection().await
        }
        async fn revalidate(&self) -> Result<(), TokenError> {
            self.1.revalidate().await
        }
    }

    #[tokio::test]
    async fn a_token_minted_while_a_link_is_ended_is_not_kept() {
        let tokens = Tokens::default();
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Ok(ok_for(3600))]);
        tokens.token_for(&EndsDuringMint(&tokens, fake), &want("o", "r"), NOW).await.unwrap();
        assert_eq!(tokens.cached(), 0);
    }

    #[tokio::test]
    async fn a_disconnect_or_another_account_takes_back_the_cached_tokens() {
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Ok(ok_for(3600))]);
        let tokens = Tokens::default();
        let w = want("o", "r");
        tokens.token_for(&fake, &w, NOW).await.unwrap();
        tokens.token_for(&fake, &w, NOW + 10).await.unwrap();
        assert_eq!(fake.asked.lock().unwrap().len(), 1);
        // Disconnected (or signed out): no token, though the cached one has most of its hour left.
        *fake.connection.lock().unwrap() = Err(TokenError::NoGithubAccount);
        assert_eq!(tokens.token_for(&fake, &w, NOW + 20).await.unwrap_err(), TokenError::NoGithubAccount);
        assert_eq!(tokens.cached(), 0);
        // Connected again as the same account: asked afresh, not served from before.
        *fake.connection.lock().unwrap() = Ok("acct-1".to_string());
        tokens.token_for(&fake, &w, NOW + 30).await.unwrap();
        assert_eq!(fake.asked.lock().unwrap().len(), 2);
        // Another account: asked afresh too.
        *fake.connection.lock().unwrap() = Ok("acct-2".to_string());
        tokens.token_for(&fake, &w, NOW + 40).await.unwrap();
        assert_eq!(fake.asked.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn what_has_run_out_is_dropped_and_one_slow_token_does_not_hold_up_another() {
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Ok(ok_for(3600)), Ok(ok_for(3600)), Ok(ok_for(3600)), Ok(ok_for(10_800))]);
        let tokens = Tokens::default();
        for repo in ["a", "b", "c"] {
            tokens.token_for(&fake, &want("o", repo), NOW).await.unwrap();
        }
        assert_eq!((tokens.cached(), tokens.locks()), (3, 3));
        // An hour later all three have run out: asking for a fourth drops them.
        tokens.token_for(&fake, &want("o", "d"), NOW + 7200).await.unwrap();
        assert_eq!((tokens.cached(), tokens.locks()), (1, 1));
    }

    #[test]
    fn the_host_is_the_machines_short_lower_case_name() {
        assert_eq!(short_host("NICHE").as_deref(), Some("niche"));
        assert_eq!(short_host(" Atrium.lan. ").as_deref(), Some("atrium"));
        assert_eq!(short_host("").as_deref(), None);
        assert_eq!(short_host(".local").as_deref(), None);
    }

    #[test]
    fn the_host_name_rides_with_the_setup_and_leaves_with_it() {
        let mut e = env(&[]);
        apply_agent_git_in(&mut e, |_| None, true, None);
        assert_eq!(e.get(GIT_HOST_ENV).map(String::as_str), host_label().as_deref());
        assert!(!without_agent_git(&e).contains_key(GIT_HOST_ENV));
        apply_agent_git_in(&mut e, |_| None, false, None);
        assert!(!e.contains_key(GIT_HOST_ENV));
    }

    #[tokio::test]
    async fn a_container_gets_none_of_the_agent_git_setup() {
        let mut e = env(&[("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "user.name"), ("GIT_CONFIG_VALUE_0", "x"), ("OTHER", "kept")]);
        apply_agent_git_in(&mut e, |_| None, true, None);
        let out = without_agent_git(&e);
        assert_eq!(entries(&out), vec![("user.name".to_string(), "x".to_string())]);
        assert!(!out.contains_key(BROKER_ENV) && !out.contains_key(GH_FUNCTION_NAME));
        assert_eq!(out.get("GIT_TERMINAL_PROMPT").map(String::as_str), Some("0"), "the no-prompt values are not the broker's setup");
        assert_eq!(out["OTHER"], "kept");
        // An env that never had it is returned as it was.
        let plain = env(&[("A", "b")]);
        assert_eq!(without_agent_git(&plain), plain);
    }

    #[test]
    fn a_container_gets_the_helper_the_functions_and_the_hooks_where_the_image_finds_them() {
        let mut e = env(&[("OTHER", "kept")]);
        apply_container_git(&mut e);
        assert_eq!(e[BROKER_ENV], "1");
        assert!(e.contains_key(GH_FUNCTION_NAME) && e.contains_key(GIT_FUNCTION_NAME));
        let config = entries(&e);
        assert!(config.contains(&("core.hooksPath".to_string(), CONTAINER_HOOKS_DIR.to_string())), "{config:?}");
        assert!(config.iter().any(|(k, v)| k == HELPER_KEY && v == HELPER));
        assert!(config.contains(&("safe.directory".to_string(), "*".to_string())), "{config:?}");
        // The directory is named like the host's, which the hook forwarding knows it by.
        assert!(CONTAINER_HOOKS_DIR.ends_with("/github-hooks"));
        assert_eq!(e["OTHER"], "kept");
        // And a host path never reaches a container's config.
        assert!(!config.iter().any(|(_, v)| v.contains(":\\") || v.contains(".agentmux")));
    }

    #[tokio::test]
    async fn an_owner_without_an_active_link_gets_a_plain_answer_and_no_mint() {
        let fake = Fake::new(
            vec![vec![link(5, "other", "active", "active"), link(6, "o", "suspended", "active"), link(7, "o", "active", "revoked")]],
            vec![Ok(ok_for(3600))],
        );
        let tokens = Tokens::default();
        let err = tokens.token_for(&fake, &want("o", "r"), NOW).await.unwrap_err();
        assert_eq!(err, TokenError::NoInstallation { owner: "o".to_string() });
        assert!(err.to_string().contains("Install it in Connectors"), "{err}");
        assert!(fake.asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_refusal_is_remembered_briefly_so_a_command_does_not_ask_over_and_over() {
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Err(BrokerError::RepositoryNotVisible("r".into())), Ok(ok_for(3600))]);
        let tokens = Tokens::default();
        let w = want("o", "r");
        let first = tokens.token_for(&fake, &w, NOW).await.unwrap_err();
        let again = tokens.token_for(&fake, &w, NOW + 5).await.unwrap_err();
        assert_eq!(first, again);
        assert_eq!(fake.asked.lock().unwrap().len(), 1);
        assert!(tokens.token_for(&fake, &w, NOW + 25).await.is_ok(), "asked again after the refusal expires");
    }

    #[tokio::test]
    async fn a_brief_outage_keeps_serving_a_token_that_still_works() {
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Ok(ok_for(3600)), Err(BrokerError::Unavailable("503".into()))]);
        let tokens = Tokens::default();
        let w = want("o", "r");
        tokens.token_for(&fake, &w, NOW).await.unwrap();
        // 200 s left: due for renewal, the broker is down, the token still works.
        let served = tokens.token_for(&fake, &w, NOW + 3400).await.unwrap();
        assert_eq!(served.expires_at, NOW + 3600);
        // Once it has run out, it is an error, and a remembered one.
        assert!(tokens.token_for(&fake, &w, NOW + 3601).await.is_err());
    }

    #[tokio::test]
    async fn a_stale_link_is_revalidated_once_and_the_mint_retried() {
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Err(BrokerError::LinkStale), Ok(ok_for(3600))]);
        let tokens = Tokens::default();
        let minted = tokens.token_for(&fake, &want("o", "r"), NOW).await.unwrap();
        assert_eq!(minted.expires_at, NOW + 3600);
        assert_eq!((*fake.revalidated.lock().unwrap(), fake.asked.lock().unwrap().len()), (1, 2));
    }

    /// A broker whose revalidation takes a while between changing the grant and saving it, as a refresh does.
    struct SlowSave {
        fake: Fake,
        changed: Arc<tokio::sync::Notify>,
        go_on: Arc<tokio::sync::Notify>,
        saved: Arc<tokio::sync::Notify>,
    }

    impl Backend for SlowSave {
        async fn installations(&self) -> Result<Vec<LinkedInstallation>, BrokerError> {
            self.fake.installations().await
        }
        async fn mint(&self, request: MintRequest) -> Result<InstallationToken, BrokerError> {
            self.fake.mint(request).await
        }
        async fn connection(&self) -> Result<String, TokenError> {
            self.fake.connection().await
        }
        async fn revalidate(&self) -> Result<(), TokenError> {
            self.changed.notify_one();
            self.go_on.notified().await;
            self.saved.notify_one();
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_request_dropped_during_a_refresh_still_saves_it() {
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Err(BrokerError::LinkStale), Ok(ok_for(3600))]);
        let (changed, go_on, saved) = (Arc::default(), Arc::default(), Arc::default());
        let backend = SlowSave { fake, changed: Arc::clone(&changed), go_on: Arc::clone(&go_on), saved: Arc::clone(&saved) };
        let tokens: &'static Tokens = Box::leak(Box::default());
        let request = tokio::spawn(token_for_to_the_end(tokens, backend, want("o", "r"), NOW));
        changed.notified().await;
        request.abort();
        assert!(request.await.is_err(), "the request is gone between the change and the save");
        go_on.notify_one();
        tokio::time::timeout(std::time::Duration::from_secs(5), saved.notified()).await.expect("the new grant is saved");
    }

    #[tokio::test]
    async fn a_stale_link_that_cannot_be_revalidated_gives_no_token() {
        let mut fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Err(BrokerError::LinkStale)]);
        fake.revalidate_ok = false;
        let err = Tokens::default().token_for(&fake, &want("o", "r"), NOW).await.unwrap_err();
        assert_eq!(err, TokenError::NoGithubAccount);
        assert_eq!(fake.asked.lock().unwrap().len(), 1, "no second try without a fresh proof");
    }

    #[tokio::test]
    async fn a_new_install_is_found_without_waiting_for_the_list_to_age() {
        let fake = Fake::new(vec![vec![], vec![link(5, "o", "active", "active")]], vec![Ok(ok_for(3600))]);
        let tokens = Tokens::default();
        // The first look is stale-proof: an empty list, then the owner is installed and asked about again.
        assert!(tokens.token_for(&fake, &want("nobody", "r"), NOW).await.is_err());
        assert!(tokens.token_for(&fake, &want("o", "r"), NOW + 1).await.is_ok());
        assert_eq!(*fake.listed.lock().unwrap(), 2);
    }

    #[tokio::test]
    async fn names_that_are_not_github_names_never_reach_the_broker() {
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Ok(ok_for(3600))]);
        let tokens = Tokens::default();
        for (owner, repo) in [("o", "../x"), ("o/p", "r"), ("", "r"), ("o", ""), ("o", "a b"), ("o", &"x".repeat(101))] {
            let err = tokens.token_for(&fake, &want(owner, repo), NOW).await.unwrap_err();
            assert!(matches!(err, TokenError::BadTarget(_)), "{owner:?}/{repo:?}: {err}");
        }
        assert_eq!((*fake.listed.lock().unwrap(), fake.asked.lock().unwrap().len()), (0, 0));
    }

    #[tokio::test]
    async fn a_broker_that_cannot_mint_yet_says_so_and_gives_no_token() {
        let fake = Fake::new(vec![vec![link(5, "o", "active", "active")]], vec![Err(BrokerError::NotConfigured)]);
        let err = Tokens::default().token_for(&fake, &want("o", "r"), NOW).await.unwrap_err();
        assert_eq!(err, TokenError::Broker(BrokerError::NotConfigured));
        assert!(err.to_string().contains("can't mint GitHub tokens yet"), "{err}");
    }
}
