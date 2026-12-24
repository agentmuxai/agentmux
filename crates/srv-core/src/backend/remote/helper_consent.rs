// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Asking before AgentMux's helper is installed on a host
//! (SPEC_REMOTES_PANE_2026_10_05.md §4.9).
//!
//! The helper is software put on someone's machine, so nothing is uploaded
//! until the user says so: in a modal over the pane that needs it
//! (`sagas::pane_confirm`; with no pane, a card above the status bar), which agents
//! can neither read nor answer. `conn:helper` for the host, else
//! the global `conn:helper`, says `ask` (the default), `always` or `never`.
//! An install an agent's pane sets off is always asked about, whatever the
//! setting: letting an agent use a host is not letting it install software
//! there.
//!
//! The one install that asks nothing new is an upgrade for a session already
//! waiting on a host, held by an older helper ([`upgrade_without_asking`]).
//! Removing the helper takes back every earlier yes ([`take_back_yes`]).
//!
//! The server installs the window and the settings ([`install`]) once srv is
//! up; until then (and in tests) there is no one to ask, so nothing installs.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, OnceLock};

use tokio::sync::watch;

/// What the settings say for a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    Ask,
    Always,
    Never,
}

impl Policy {
    /// `always` and `never` as stored; anything else (unset included) is ask.
    pub fn parse(value: &str) -> Policy {
        match value.trim().to_ascii_lowercase().as_str() {
            "always" => Policy::Always,
            "never" => Policy::Never,
            _ => Policy::Ask,
        }
    }

    /// The host's own setting, else the global one.
    pub fn resolve(host: &str, global: &str) -> Policy {
        if host.trim().is_empty() {
            Policy::parse(global)
        } else {
            Policy::parse(host)
        }
    }
}

/// What to do before installing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Install,
    Refuse,
    Ask,
}

/// `Always` installs and `Never` refuses without asking, for the user's own
/// panes only; an agent's always asks.
pub fn step(policy: Policy, by_agent: bool) -> Step {
    match (policy, by_agent) {
        (_, true) | (Policy::Ask, false) => Step::Ask,
        (Policy::Always, false) => Step::Install,
        (Policy::Never, false) => Step::Refuse,
    }
}

/// The user's answer to the question.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Answer {
    /// False when the window was closed, timed out or could not open.
    pub answered: bool,
    /// Install.
    pub approve: bool,
    /// "Don't ask again for this host".
    pub remember: bool,
}

/// What an answer does: install or not, and what to store for the host.
pub fn outcome(answer: Answer) -> (bool, Option<&'static str>) {
    let install = answer.answered && answer.approve;
    let remember = (answer.answered && answer.remember).then_some(if install { "always" } else { "never" });
    (install, remember)
}

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// What [`allow_install`] needs from the server.
pub struct Deps {
    /// Ask the question in the pane (`block_id`), as a modal over it; with none
    /// (empty), in a card above the status bar.
    pub ask: Box<dyn Fn(String, serde_json::Value) -> BoxFuture<Result<Answer, String>> + Send + Sync>,
    /// `conn:helper` for the host, and the global one.
    pub settings: Box<dyn Fn(&str) -> (String, String) + Send + Sync>,
    /// Store `conn:helper` for the host.
    pub remember: Box<dyn Fn(&str, &str) -> Result<(), String> + Send + Sync>,
}

static DEPS: OnceLock<Deps> = OnceLock::new();

/// Called once, when srv is up.
pub fn install(deps: Deps) {
    let _ = DEPS.set(deps);
}

/// For tests that install the helper: every question is answered Install.
#[cfg(test)]
pub fn install_answering_yes() {
    install(Deps {
        ask: Box::new(|_, _| Box::pin(async { Ok(Answer { answered: true, approve: true, remember: false }) })),
        settings: Box::new(|_| (String::new(), String::new())),
        remember: Box::new(|_, _| Ok(())),
    });
}

/// The most agent panes remembered; past it the oldest go (a pane that old
/// has long since installed the helper, or not).
const MAX_AGENT_PANES: usize = 512;

/// Panes an agent opened on a host, and the agent: an install from one of
/// them is the agent's doing. Kept in memory, not in the pane's meta, which
/// any caller holding srv's key could clear. `opening` counts the agent
/// `pane.open`s in flight per host: until one returns its pane isn't noted
/// yet, so any install on that host asks.
#[derive(Default)]
struct AgentPanes {
    by_block: HashMap<String, String>,
    order: std::collections::VecDeque<String>,
    opening: HashMap<String, u32>,
}

fn agent_panes() -> &'static Mutex<AgentPanes> {
    static PANES: OnceLock<Mutex<AgentPanes>> = OnceLock::new();
    PANES.get_or_init(|| Mutex::new(AgentPanes::default()))
}

fn lock() -> std::sync::MutexGuard<'static, AgentPanes> {
    agent_panes().lock().unwrap_or_else(|e| e.into_inner())
}

/// Hosts (by [`host_key`]) remembered until srv restarts.
type Hosts = OnceLock<Mutex<HashSet<String>>>;

fn hosts(set: &'static Hosts) -> std::sync::MutexGuard<'static, HashSet<String>> {
    set.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Hosts the user answered "Not now" for since srv started.
fn declined() -> std::sync::MutexGuard<'static, HashSet<String>> {
    static DECLINED: Hosts = OnceLock::new();
    hosts(&DECLINED)
}

/// Hosts whose terminals were durable by default ([`Mode::Default`]) and whose helper
/// didn't get installed since srv started: the question went unanswered, or
/// the install failed. Their panes are plain until then, unless durable is
/// asked for.
///
/// [`Mode::Default`]: crate::backend::blockcontroller::durable_mode::Mode::Default
fn not_installed_hosts() -> std::sync::MutexGuard<'static, HashSet<String>> {
    static NOT_INSTALLED: Hosts = OnceLock::new();
    hosts(&NOT_INSTALLED)
}

/// Whether `connection`'s helper didn't get installed for a terminal durable by default, since srv started.
pub fn not_installed(connection: &str) -> bool {
    not_installed_hosts().contains(&host_key(connection))
}

/// `connection`'s helper didn't get installed for a terminal durable by default.
pub fn note_not_installed(connection: &str) {
    not_installed_hosts().insert(host_key(connection));
}

/// Whether a durable pane on `connection` runs as a plain SSH terminal
/// instead, because the user doesn't want the helper there (§4.9: "Not now,
/// or Never: the pane falls back"): the host is set to Never, or the user
/// answered "Not now" for it since srv started. Set to Always, never. Also
/// a host the helper can't run on (a Windows host), whatever the setting.
pub fn plain_instead(connection: &str) -> bool {
    if unsupported_host(connection) {
        return true;
    }
    let Some(deps) = DEPS.get() else {
        return false;
    };
    let (host, global) = (deps.settings)(connection);
    plain_for(
        Policy::resolve(&host, &global),
        declined().contains(&host_key(connection)),
    )
}

/// Hosts found since srv started to be ones the helper can't run on.
fn unsupported() -> std::sync::MutexGuard<'static, HashSet<String>> {
    static UNSUPPORTED: Hosts = OnceLock::new();
    hosts(&UNSUPPORTED)
}

/// Whether `connection`'s host was found to be one the helper can't run on.
pub fn unsupported_host(connection: &str) -> bool {
    unsupported().contains(&host_key(connection))
}

/// `connection`'s host can't run the helper (a Windows host, spec §6.4 of
/// the remote-terminals spec): its durable panes run as plain SSH terminals.
pub fn note_unsupported(connection: &str) {
    unsupported().insert(host_key(connection));
}

/// [`plain_instead`] from the host's policy and whether the user answered
/// "Not now" for it since srv started.
fn plain_for(policy: Policy, declined: bool) -> bool {
    match policy {
        Policy::Always => false,
        Policy::Never => true,
        Policy::Ask => declined,
    }
}

/// Hosts the user answered Install for since srv started: the host's other
/// terminals install without asking again, the first maybe still uploading.
fn approved() -> std::sync::MutexGuard<'static, HashSet<String>> {
    static APPROVED: Hosts = OnceLock::new();
    hosts(&APPROVED)
}

/// The helper was removed from `connection`'s host: what was answered for it
/// since srv started (Install, Not now, a failed try) no longer holds, and
/// its next need asks again. A stored Always or Never is a setting, and stays.
pub fn forget_answers(connection: &str) {
    let key = host_key(connection);
    approved().remove(&key);
    declined().remove(&key);
    not_installed_hosts().remove(&key);
}

/// The person confirmed removing the helper from `connection`: every earlier yes is taken back, so nothing installs it
/// there again until they say yes again. What was answered since srv started is forgotten, and a stored Always (the
/// host's, or the global one) is outweighed by this host's own Ask, which holds across a restart.
pub fn take_back_yes(connection: &str) {
    forget_answers(connection);
    if let Some(deps) = DEPS.get() {
        take_back_stored_yes(deps, connection);
    }
}

fn take_back_stored_yes(deps: &Deps, connection: &str) {
    let (host, global) = (deps.settings)(connection);
    if Policy::resolve(&host, &global) == Policy::Always {
        if let Err(e) = (deps.remember)(connection, "ask") {
            tracing::warn!(connection = %connection, error = %e, "removing the helper: could not set the host back to Ask");
        }
    }
}

/// Remember an answer until srv restarts: "Not now" for [`plain_instead`],
/// Install so the host isn't asked again; each undoes the other. A closed
/// window is no answer.
pub(crate) fn note_answer(connection: &str, answer: Answer) {
    if !answer.answered {
        return;
    }
    let key = host_key(connection);
    if answer.approve {
        declined().remove(&key);
        approved().insert(key);
    } else {
        approved().remove(&key);
        declined().insert(key);
    }
}

/// One host, however it is spelled.
fn host_key(connection: &str) -> String {
    super::ConnTarget::parse(connection)
        .map(|t| t.name())
        .unwrap_or_else(|_| connection.trim().to_string())
}

/// `block_id` was opened by `agent` (a verified agent's `pane.open` on a host).
pub fn note_agent_pane(block_id: &str, agent: &str) {
    lock().note(block_id, agent);
}

impl AgentPanes {
    /// [`note_agent_pane`] in this set: past [`MAX_AGENT_PANES`] the oldest go.
    fn note(&mut self, block_id: &str, agent: &str) {
        if block_id.is_empty() {
            return;
        }
        if self.by_block.insert(block_id.to_string(), agent.to_string()).is_none() {
            self.order.push_back(block_id.to_string());
        }
        while self.order.len() > MAX_AGENT_PANES {
            if let Some(old) = self.order.pop_front() {
                self.by_block.remove(&old);
            }
        }
    }
}

/// An agent's `pane.open` on a host is in flight while this lives.
pub struct AgentOpening(String);

impl Drop for AgentOpening {
    fn drop(&mut self) {
        let mut panes = lock();
        if let Some(n) = panes.opening.get_mut(&self.0) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                panes.opening.remove(&self.0);
            }
        }
    }
}

/// Call before an agent's `pane.open` on `connection`; hold the guard until
/// the pane is noted ([`note_agent_pane`]).
pub fn begin_agent_open(connection: &str) -> AgentOpening {
    let key = host_key(connection);
    *lock().opening.entry(key.clone()).or_default() += 1;
    AgentOpening(key)
}

fn agent_of(block_id: Option<&str>) -> Option<String> {
    let block_id = block_id.filter(|b| !b.is_empty())?;
    lock().by_block.get(block_id).cloned()
}

fn agent_opening(connection: &str) -> bool {
    lock().opening.contains_key(&host_key(connection))
}

/// The question (§4.9).
pub fn question(connection: &str, agent: Option<&str>) -> serde_json::Value {
    let who = match agent {
        Some(a) => format!("{a} is using a pane on {connection} that needs it. "),
        None => String::new(),
    };
    serde_json::json!({
        "kind": "consent",
        "title": format!("Install AgentMux's helper on {connection}?"),
        "message": format!(
            "{who}The helper enables file browsing and terminals that survive disconnects. \
             It is about 500 KB, in ~/.agentmux-remote on that machine; it needs no root, \
             and you can remove it any time from Connectors > Remotes."
        ),
        "checkbox": format!("Don't ask again for {connection}"),
        "ok_label": "Install",
        "cancel_label": "Not now",
    })
}

/// What needs the helper on a host: it decides what an answer given earlier
/// for the host (since srv started) means now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// The host's files: after a Not now, Reconnect asks again.
    Files,
    /// A terminal: a Not now holds until srv restarts, and so does an earlier
    /// failed try when it is durable only `by_default`.
    Terminal { by_default: bool },
}

/// Whether the helper may be installed on `connection` now, for the pane
/// `block_id` (`None`: no pane, which counts as an agent's doing). `Err`
/// says why not, for the pane to show.
pub async fn allow_install(connection: &str, block_id: Option<&str>, need: Need) -> Result<(), String> {
    let deps = DEPS
        .get()
        .ok_or_else(|| "AgentMux could not ask whether to install its helper".to_string())?;
    allow_install_with(deps, connection, block_id, need).await
}

/// Whether a terminal may bring a host's helper up to this AgentMux's version without a new question. Only for a
/// session waiting there, held by an older helper (the caller's to check), on a host the helper was installed on.
pub fn upgrade_without_asking(connection: &str, block_id: Option<&str>, need: Need) -> bool {
    let ran_here = super::helper_hosts::known(connection);
    DEPS.get().is_some_and(|deps| upgrade_install_allowed(deps, connection, block_id, need, ran_here))
}

/// [`upgrade_without_asking`] with its dependencies given. No on a host the helper never ran on (`ran_here`), when the
/// setting is Never, the person said Not now since srv started, a try already failed for an offered pane, or the pane
/// is an agent's.
fn upgrade_install_allowed(deps: &Deps, connection: &str, block_id: Option<&str>, need: Need, ran_here: bool) -> bool {
    let Need::Terminal { by_default } = need else { return false };
    let key = host_key(connection);
    if !ran_here || declined().contains(&key) || (by_default && not_installed_hosts().contains(&key)) {
        return false;
    }
    if by_agent(connection, block_id) {
        return false;
    }
    let (host, global) = (deps.settings)(connection);
    Policy::resolve(&host, &global) != Policy::Never
}

/// Is an install from this pane an agent's doing (or nobody's pane at all)?
fn by_agent(connection: &str, block_id: Option<&str>) -> bool {
    agent_of(block_id).is_some() || block_id.is_none_or(str::is_empty) || agent_opening(connection)
}

/// The user's question per host while it is open: their other panes on that
/// host wait for its answer instead of asking again.
fn open_questions() -> std::sync::MutexGuard<'static, HashMap<String, watch::Receiver<Option<Answer>>>> {
    static OPEN: OnceLock<Mutex<HashMap<String, watch::Receiver<Option<Answer>>>>> = OnceLock::new();
    OPEN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// What was answered for the host since srv started, as it holds for
/// `need`: `None` to ask. Read with the open questions locked, so a question
/// closing meanwhile can't be missed (its answer is noted before it closes).
fn held(connection: &str, key: &str, need: Need) -> Option<Result<(), String>> {
    // A failed try first: an Install answered before it doesn't make the
    // upload work this time.
    if need == (Need::Terminal { by_default: true }) && not_installed_hosts().contains(key) {
        return Some(Err("it didn't install on this host earlier".to_string()));
    }
    if approved().contains(key) {
        return Some(Ok(()));
    }
    match need {
        Need::Terminal { .. } if declined().contains(key) => {
            Some(Err(format!("you chose not to install AgentMux's helper on {connection}")))
        }
        _ => None,
    }
}

/// Ask the user about `connection` once: a question already open for the
/// host answers this pane too, and so does an answer given earlier
/// ([`held`]). A failed question counts as no answer.
async fn ask_once(deps: &Deps, connection: &str, block_id: &str, need: Need) -> Result<(), String> {
    let key = host_key(connection);
    let tx = loop {
        let open = {
            let mut open = open_questions();
            match open.get(&key) {
                Some(rx) => Err(rx.clone()),
                None => {
                    if let Some(earlier) = held(connection, &key, need) {
                        return earlier;
                    }
                    let (tx, rx) = watch::channel(None);
                    open.insert(key.clone(), rx);
                    Ok(tx)
                }
            }
        };
        match open {
            Ok(tx) => break tx,
            Err(mut rx) => match rx.wait_for(Option::is_some).await {
                Ok(answer) => return verdict(connection, answer.unwrap_or_default()),
                // The asking pane went away without an answer (closed, or
                // stopped): this pane asks instead. The user said nothing
                // about it.
                Err(_) => continue,
            },
        }
    };
    // However this ends, even dropped with its pane, the question closes.
    let _open = OpenQuestion(key);
    let answer = match (deps.ask)(block_id.to_string(), question(connection, None)).await {
        Ok(answer) => answer,
        Err(e) => {
            tracing::warn!(connection = %connection, error = %e, "helper install: could not ask");
            Answer::default()
        }
    };
    record(deps, connection, None, answer);
    // Unanswered, for a terminal durable only by default: a failed try,
    // noted before the question closes so a terminal arriving now sees it.
    if !answer.answered && need == (Need::Terminal { by_default: true }) {
        note_not_installed(connection);
    }
    let _ = tx.send(Some(answer));
    verdict(connection, answer)
}

/// What an answer means for the pane: install, or why not.
fn verdict(connection: &str, answer: Answer) -> Result<(), String> {
    if outcome(answer).0 {
        Ok(())
    } else if answer.answered {
        Err(format!("you chose not to install AgentMux's helper on {connection}"))
    } else {
        Err(format!("nobody answered whether to install AgentMux's helper on {connection}"))
    }
}

/// A host's open question, closed on drop.
struct OpenQuestion(String);

impl Drop for OpenQuestion {
    fn drop(&mut self) {
        open_questions().remove(&self.0);
    }
}

/// Store and log an answer once, where it was asked.
fn record(deps: &Deps, connection: &str, agent: Option<&str>, answer: Answer) {
    let (install, remember) = outcome(answer);
    if let Some(value) = remember {
        if let Err(e) = (deps.remember)(connection, value) {
            tracing::warn!(connection = %connection, error = %e, "helper install: could not store the answer");
        }
    }
    tracing::info!(connection = %connection, agent = ?agent, install, remember = ?remember, "helper install: asked");
    note_answer(connection, answer);
}

/// [`allow_install`] with its dependencies given.
async fn allow_install_with(deps: &Deps, connection: &str, block_id: Option<&str>, need: Need) -> Result<(), String> {
    let agent = agent_of(block_id);
    let by_agent = by_agent(connection, block_id);
    let (host, global) = (deps.settings)(connection);
    match step(Policy::resolve(&host, &global), by_agent) {
        Step::Install => return Ok(()),
        Step::Refuse => {
            return Err(format!(
                "installing AgentMux's helper on {connection} is set to Never (change it in Connectors > Remotes)"
            ))
        }
        Step::Ask => {}
    }
    if !by_agent {
        return ask_once(deps, connection, block_id.unwrap_or_default(), need).await;
    }
    // An agent's question names the agent, and is its own.
    let answer = (deps.ask)(
        block_id.unwrap_or_default().to_string(),
        question(connection, agent.as_deref()),
    )
    .await?;
    record(deps, connection, agent.as_deref(), answer);
    verdict(connection, answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_upgrades_install_needs_no_new_answer_on_a_host_the_helper_ran_on() {
        let deps = |setting: &'static str| Deps {
            ask: Box::new(|_, _| Box::pin(async { panic!("nothing is asked") })),
            settings: Box::new(move |_| (setting.to_string(), String::new())),
            remember: Box::new(|_, _| Ok(())),
        };
        let terminal = Need::Terminal { by_default: true };
        let allowed = |setting, need, ran, pane| upgrade_install_allowed(&deps(setting), "upgrade@box", pane, need, ran);
        assert!(allowed("", terminal, true, Some("upgrade-pane")));
        assert!(!allowed("", terminal, false, Some("upgrade-pane")), "a host it never ran on is asked about");
        assert!(!allowed("never", terminal, true, Some("upgrade-pane")));
        assert!(!allowed("", Need::Files, true, Some("upgrade-pane")));
        assert!(!allowed("", terminal, true, None), "no pane counts as an agent's");
        note_answer("upgrade-declined@box", Answer { answered: true, approve: false, remember: false });
        assert!(!upgrade_install_allowed(&deps(""), "upgrade-declined@box", Some("upgrade-pane"), terminal, true));
    }

    /// Removing the helper takes back a stored Always, the host's or the global one, and leaves Ask and Never be.
    #[test]
    fn removing_the_helper_takes_back_a_stored_yes() {
        use std::sync::{Arc, Mutex};
        let stored = |host: &'static str, global: &'static str| {
            let written: Arc<Mutex<Vec<String>>> = Default::default();
            let seen = written.clone();
            let deps = Deps {
                ask: Box::new(|_, _| Box::pin(async { panic!("nothing is asked") })),
                settings: Box::new(move |_| (host.to_string(), global.to_string())),
                remember: Box::new(move |_, value| {
                    seen.lock().unwrap().push(value.to_string());
                    Ok(())
                }),
            };
            take_back_stored_yes(&deps, "removed@box");
            let written = written.lock().unwrap().clone();
            written
        };
        assert_eq!(stored("always", ""), ["ask"]);
        assert_eq!(stored("", "always"), ["ask"], "the host's own Ask outweighs a global Always");
        assert!(stored("", "").is_empty());
        assert!(stored("never", "always").is_empty(), "Never is not a yes, and stays");

        note_answer("removed@box", Answer { answered: true, approve: true, remember: false });
        take_back_yes("removed@box");
        assert!(!approved().contains(&host_key("removed@box")), "an Install said since srv started goes too");
    }

    /// A restart brings back all of a host's terminals at once: they share
    /// one question rather than each opening its own window.
    #[tokio::test]
    async fn a_hosts_panes_share_one_question() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let asked = std::sync::Arc::new(AtomicUsize::new(0));
        let deps = {
            let asked = asked.clone();
            Deps {
                ask: Box::new(move |_, _| {
                    asked.fetch_add(1, Ordering::SeqCst);
                    Box::pin(async {
                        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                        Ok(Answer { answered: true, approve: true, remember: false })
                    })
                }),
                settings: Box::new(|_| (String::new(), String::new())),
                remember: Box::new(|_, _| Ok(())),
            }
        };
        let (a, b, c) = tokio::join!(
            allow_install_with(&deps, "me@shared-question-host", Some("blk-shared-1"), Need::Files),
            allow_install_with(&deps, " me@shared-question-host ", Some("blk-shared-2"), Need::Files),
            allow_install_with(&deps, "me@other-question-host", Some("blk-shared-3"), Need::Files),
        );
        assert_eq!((a, b, c), (Ok(()), Ok(()), Ok(())));
        assert_eq!(asked.load(Ordering::SeqCst), 2, "one question per host");

        // A terminal that gets to the host after the question closed (the
        // first is still uploading the helper) doesn't ask again.
        let later = allow_install_with(&deps, "me@shared-question-host", Some("blk-shared-4"), Need::Files).await;
        assert_eq!(later, Ok(()));
        assert_eq!(asked.load(Ordering::SeqCst), 2, "Install holds until srv restarts");

        // Removing the helper (Remotes) undoes it: the next need asks again.
        forget_answers(" me@shared-question-host ");
        let after_removal = allow_install_with(&deps, "me@shared-question-host", Some("blk-shared-5"), Need::Files).await;
        assert_eq!(after_removal, Ok(()));
        assert_eq!(asked.load(Ordering::SeqCst), 3, "asked again after the helper was removed");

    }

    /// A terminal holds a Not now (and, durable only by default, an earlier
    /// failed try) until srv restarts, read in the same step that would open a
    /// question; Files asks again (its Reconnect).
    #[tokio::test]
    async fn what_an_earlier_answer_means_depends_on_the_need() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        static DEPS_COUNTS: OnceLock<Deps> = OnceLock::new();
        let deps = DEPS_COUNTS.get_or_init(|| Deps {
            ask: Box::new(|_, _| {
                ASKED.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Ok(Answer { answered: true, approve: false, remember: false }) })
            }),
            settings: Box::new(|_| (String::new(), String::new())),
            remember: Box::new(|_, _| Ok(())),
        });
        let terminal = Need::Terminal { by_default: true };
        note_answer("me@need-declined-host", Answer { answered: true, approve: false, remember: false });
        assert!(allow_install_with(deps, "me@need-declined-host", Some("blk-need-1"), terminal).await.is_err());
        assert_eq!(ASKED.load(Ordering::SeqCst), 0, "a terminal isn't asked again after Not now");
        let _ = allow_install_with(deps, "me@need-declined-host", Some("blk-need-2"), Need::Files).await;
        assert_eq!(ASKED.load(Ordering::SeqCst), 1, "Files' Reconnect asks again");

        note_not_installed("me@need-failed-host");
        let failed = allow_install_with(deps, "me@need-failed-host", Some("blk-need-3"), terminal).await;
        assert_eq!(failed, Err("it didn't install on this host earlier".to_string()));
        assert_eq!(ASKED.load(Ordering::SeqCst), 1);
        let chosen = Need::Terminal { by_default: false };
        let _ = allow_install_with(deps, "me@need-failed-host", Some("blk-need-4"), chosen).await;
        assert_eq!(ASKED.load(Ordering::SeqCst), 2, "a terminal set to durable asks");
    }

    /// Install was answered but the upload failed: a terminal durable only by
    /// default doesn't try again (Files may). And a question closed
    /// unanswered is noted as a failed try before it closes, so no terminal
    /// slips in between and asks again.
    #[tokio::test]
    async fn a_failed_or_unanswered_try_holds_for_default_terminals() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        static DEPS_NO_ANSWER: OnceLock<Deps> = OnceLock::new();
        let deps = DEPS_NO_ANSWER.get_or_init(|| Deps {
            ask: Box::new(|_, _| {
                ASKED.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Ok(Answer::default()) })
            }),
            settings: Box::new(|_| (String::new(), String::new())),
            remember: Box::new(|_, _| Ok(())),
        });
        let terminal = Need::Terminal { by_default: true };
        note_answer("me@approved-failed-host", Answer { answered: true, approve: true, remember: false });
        note_not_installed("me@approved-failed-host");
        let retry = allow_install_with(deps, "me@approved-failed-host", Some("blk-af-1"), terminal).await;
        assert!(retry.is_err(), "a failed install outweighs the Install answer");
        let files = allow_install_with(deps, "me@approved-failed-host", Some("blk-af-2"), Need::Files).await;
        assert_eq!(files, Ok(()), "Files tries again on the Install answer");
        assert_eq!(ASKED.load(Ordering::SeqCst), 0);

        let unanswered = allow_install_with(deps, "me@unanswered-host", Some("blk-af-3"), terminal).await;
        assert!(unanswered.is_err());
        assert!(not_installed("me@unanswered-host"), "noted before the question closed");
    }

    /// The pane asking is closed mid-question: a pane waiting on its answer
    /// asks instead, rather than taking the closed pane's "no answer".
    #[tokio::test]
    async fn a_waiting_pane_asks_when_the_asking_pane_closes() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        static DEPS_SECOND_ANSWERS: OnceLock<Deps> = OnceLock::new();
        let deps = DEPS_SECOND_ANSWERS.get_or_init(|| Deps {
            ask: Box::new(|_, _| {
                if ASKED.fetch_add(1, Ordering::SeqCst) == 0 {
                    Box::pin(std::future::pending())
                } else {
                    Box::pin(async { Ok(Answer { answered: true, approve: true, remember: false }) })
                }
            }),
            settings: Box::new(|_| (String::new(), String::new())),
            remember: Box::new(|_, _| Ok(())),
        });
        let asking = tokio::spawn(allow_install_with(deps, "me@handover-host", Some("blk-handover-1"), Need::Files));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let waiting = tokio::spawn(allow_install_with(deps, "me@handover-host", Some("blk-handover-2"), Need::Files));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        asking.abort();
        let waited = tokio::time::timeout(std::time::Duration::from_secs(5), waiting).await;
        assert_eq!(waited.expect("the waiting pane gets an answer").unwrap(), Ok(()));
        assert_eq!(ASKED.load(Ordering::SeqCst), 2, "asked again, by the pane still open");
    }

    /// The pane asking is closed mid-question: the question doesn't stay
    /// open for the host, answering every later pane "no answer".
    #[tokio::test]
    async fn a_question_whose_pane_closed_is_not_left_open() {
        static DEPS_NEVER_ANSWERS: OnceLock<Deps> = OnceLock::new();
        let deps = DEPS_NEVER_ANSWERS.get_or_init(|| Deps {
            ask: Box::new(|_, _| Box::pin(std::future::pending())),
            settings: Box::new(|_| (String::new(), String::new())),
            remember: Box::new(|_, _| Ok(())),
        });
        let asking = tokio::spawn(allow_install_with(deps, "me@closed-question-host", Some("blk-closed"), Need::Files));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(open_questions().contains_key("me@closed-question-host"));
        asking.abort();
        let _ = asking.await;
        assert!(!open_questions().contains_key("me@closed-question-host"));
    }

    #[test]
    fn the_hosts_setting_wins_over_the_global_one() {
        assert_eq!(Policy::resolve("", ""), Policy::Ask);
        assert_eq!(Policy::resolve("", "Always"), Policy::Always);
        assert_eq!(Policy::resolve("never", "always"), Policy::Never);
        assert_eq!(Policy::resolve("ask", "never"), Policy::Ask);
        assert_eq!(Policy::resolve("nonsense", "always"), Policy::Ask);
    }

    #[test]
    fn an_agents_install_is_always_asked_about() {
        assert_eq!(step(Policy::Always, false), Step::Install);
        assert_eq!(step(Policy::Never, false), Step::Refuse);
        assert_eq!(step(Policy::Ask, false), Step::Ask);
        for p in [Policy::Ask, Policy::Always, Policy::Never] {
            assert_eq!(step(p, true), Step::Ask, "{p:?}");
        }
    }

    #[test]
    fn the_four_answers() {
        let a = |approve, remember| Answer { answered: true, approve, remember };
        assert_eq!(outcome(a(true, false)), (true, None), "Install");
        assert_eq!(outcome(a(true, true)), (true, Some("always")), "Always for this host");
        assert_eq!(outcome(a(false, false)), (false, None), "Not now");
        assert_eq!(outcome(a(false, true)), (false, Some("never")), "Never for this host");
        let closed = Answer { answered: false, approve: false, remember: true };
        assert_eq!(outcome(closed), (false, None), "a closed window stores nothing");
    }

    #[test]
    fn a_host_the_user_doesnt_want_the_helper_on_gets_a_plain_terminal() {
        assert!(plain_for(Policy::Never, false), "Never");
        assert!(plain_for(Policy::Ask, true), "Not now, since srv started");
        assert!(!plain_for(Policy::Ask, false), "not asked yet");
        assert!(!plain_for(Policy::Always, true), "Always wins over an earlier Not now");
    }

    #[test]
    fn not_now_is_remembered_until_an_install_and_a_closed_window_is_no_answer() {
        let a = |answered, approve| Answer { answered, approve, remember: false };
        let host = "me@declined-host";
        note_answer(host, a(false, false));
        assert!(!declined().contains(host), "a closed window");
        note_answer(&format!(" {host} "), a(true, false));
        assert!(declined().contains(host), "Not now, however the host is spelled");
        note_answer(host, a(true, true));
        assert!(!declined().contains(host), "a later Install");
    }

    #[test]
    fn a_host_the_helper_cant_run_on_gets_a_plain_terminal_whatever_the_setting() {
        assert!(!plain_instead("me@windows-host"));
        note_unsupported(" me@windows-host ");
        assert!(plain_instead("me@windows-host"));
    }

    #[test]
    fn the_question_names_the_host_and_the_agent() {
        let q = question("db1", Some("korp"));
        assert_eq!(q["kind"], "consent");
        assert!(q["title"].as_str().unwrap().contains("db1"));
        assert!(q["message"].as_str().unwrap().starts_with("korp is using"));
        assert_eq!(q["ok_label"], "Install");
        assert!(!question("db1", None)["message"].as_str().unwrap().contains("is using"));
    }

    #[test]
    fn a_pane_an_agent_opened_is_the_agents() {
        note_agent_pane("blk-agent-opened", "korp");
        assert_eq!(agent_of(Some("blk-agent-opened")).as_deref(), Some("korp"));
        assert_eq!(agent_of(Some("blk-users-own")), None);
        assert_eq!(agent_of(None), None);
    }

    #[test]
    fn a_host_an_agent_is_opening_a_pane_on_asks() {
        assert!(!agent_opening("me@opening-host"));
        let first = begin_agent_open("me@opening-host");
        let second = begin_agent_open(" me@opening-host ");
        assert!(agent_opening("me@opening-host"), "however it is spelled");
        assert!(!agent_opening("me@other-host"));
        drop(first);
        assert!(agent_opening("me@opening-host"), "one still in flight");
        drop(second);
        assert!(!agent_opening("me@opening-host"));
    }

    /// In a set of its own: filling the shared one evicted what the test
    /// above had just noted, when the two ran at once.
    #[test]
    fn the_agent_panes_kept_are_bounded() {
        let mut panes = AgentPanes::default();
        for i in 0..MAX_AGENT_PANES + 10 {
            panes.note(&format!("blk-bound-{i}"), "korp");
        }
        assert!(panes.by_block.len() <= MAX_AGENT_PANES);
        assert_eq!(panes.by_block.len(), panes.order.len());
        assert!(!panes.by_block.contains_key("blk-bound-0"), "the oldest went");
    }
}
