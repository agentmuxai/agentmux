// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who runs the judge (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md` section 4). Three runners exist: Claude's
//! small model through the Claude CLI, a model on a route the person set up (`remote::RouteJudges`), and a model server on
//! this computer or the person's network. `supervisor:judge` chooses; `auto` takes the first that is there, in that order.
//!
//! The Claude runner does not need the supervised agent to be a Claude agent: for any other harness the call runs on the
//! sign-in of a Claude agent that is signed in on this computer, as an ambient call does (`ambient::cli`).
//! Which of them may read a given agent's conversation is `judge_rules`'s.

use std::sync::{Arc, OnceLock};

use crate::agents::failure::FailureClass;
use crate::ambient::call::CliTarget;
use crate::backend::agent_state::RUN_ACCOUNT_META_KEY;
use crate::backend::local_models::LocalModel;
use crate::backend::obj::{self, Block, MetaMapType};
use crate::backend::storage::store::Store;

use super::judge_rules::{self, Barred, Judge};
use super::remote;
use super::settings::{self, JudgeChoice, JudgeSettings};

/// The runners' names in the decision log.
pub const CLAUDE_HAIKU: &str = "claude-haiku";
pub const ROUTE_MODEL: &str = "route-model";
pub const LOCAL_MODEL: &str = "local-model";

/// What the pane says when no runner can judge it.
pub const NO_JUDGE: &str = "No judge is available: sign in a Claude agent, or name a route model or a local model in the Supervisor's settings (supervisor:judge).";

/// How every sentence that says why a rule kept a judge from an agent starts.
pub const NOT_JUDGED: &str = "Not judged: ";

/// What one judgement asks.
pub enum Ask {
    Cli(CliTarget),
    Route { route: String, model: String },
    Local { base: String, model: String },
}

/// What runs one judgement.
pub struct JudgeTarget {
    pub ask: Ask,
    pub runner: &'static str,
    pub model: String,
    /// Whose sign-in a CLI judge runs on, for the logs: [`OWN_SIGN_IN`], or the donor agent's id. Empty for a model
    /// route or a local model.
    pub account: String,
    /// The config folder a CLI judge signs in from (empty for the default one, and for no CLI).
    pub sign_in: String,
    /// The Connectors account of that sign-in, as the pane it comes from recorded it (`agent:run_account`); empty when it
    /// recorded none. An id: the screen names it, so its label is in no state, message or API answer.
    pub account_id: String,
}

/// Why nothing judges a pane: the sentence it shows, and, when the switch is all that keeps Claude from it, the account
/// that would read its conversation.
#[derive(Clone, Debug, Default)]
pub struct Refused {
    pub why: String,
    pub account_id: String,
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Refused { why, account_id: String::new() }
    }
}

/// What a person sees for an account id, registered by the server layer, which holds the accounts. For the decision log
/// alone: a name goes in no state, message or API answer.
pub type AccountNamer = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

static ACCOUNT_NAMER: OnceLock<AccountNamer> = OnceLock::new();

/// Register the namer. Later calls change nothing.
pub fn set_account_namer(namer: AccountNamer) {
    let _ = ACCOUNT_NAMER.set(namer);
}

pub(super) fn account_name(account_id: &str) -> Option<String> {
    if account_id.is_empty() {
        return None;
    }
    ACCOUNT_NAMER.get().and_then(|namer| namer(account_id))
}

/// [`JudgeTarget::account`] for a Claude pane judged on its own sign-in.
pub const OWN_SIGN_IN: &str = "its own sign-in";

/// The runner to judge `block`'s turn with, as `supervisor:judge` says, among those that may read its conversation
/// (`judge_rules`). `Err` says why not: there is none, or a rule keeps every one there is from this agent.
pub async fn target_for(mstore: &Store, block: &Block) -> Result<JudgeTarget, Refused> {
    let chosen = JudgeSettings::current();
    let kinds: &[Kind] = match chosen.choice {
        JudgeChoice::Claude => &[Kind::Claude],
        JudgeChoice::Route => &[Kind::Route],
        JudgeChoice::Local => &[Kind::Local],
        JudgeChoice::Auto => &[Kind::Claude, Kind::Route, Kind::Local],
    };
    let allowed = Allowed::of(mstore, block, &chosen);
    let mut barred = Vec::new();
    for &kind in kinds {
        // A route nobody named is no judge, so no rule has anything to say about it.
        if kind == Kind::Route && chosen.route.is_empty() {
            continue;
        }
        match allowed.check(kind) {
            Ok(()) => {
                if let Some(target) = target_of(kind, mstore, block, &chosen).await {
                    return Ok(target);
                }
            }
            // Claude waits for the person's leave: say so only when there is a sign-in it would be, and name it.
            Err(Barred::NotAllowedYet) => {
                if let Some(target) = claude_target(mstore, block).await {
                    barred.push((Barred::NotAllowedYet, target.account, target.account_id));
                }
            }
            Err(why) => barred.push((why, String::new(), String::new())),
        }
    }
    Err(refusal(&barred))
}

/// The three kinds of judge, in the order `auto` tries them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Claude,
    Route,
    Local,
}

async fn target_of(kind: Kind, mstore: &Store, block: &Block, chosen: &JudgeSettings) -> Option<JudgeTarget> {
    match kind {
        Kind::Claude => claude_target(mstore, block).await,
        Kind::Route => route_target(chosen),
        Kind::Local => local_target(chosen, chosen.choice == JudgeChoice::Auto).await,
    }
}

/// `judge_rules` for one pane under the settings in force.
struct Allowed<'a> {
    agent: judge_rules::Judged,
    chosen: &'a JudgeSettings,
    levels: std::collections::HashMap<String, serde_json::Value>,
}

impl<'a> Allowed<'a> {
    fn of(mstore: &Store, block: &Block, chosen: &'a JudgeSettings) -> Self {
        let levels = settings::live_extra();
        Allowed { agent: judge_rules::judged_of(mstore, block, &levels), chosen, levels }
    }

    fn check(&self, kind: Kind) -> Result<(), Barred> {
        let judge = match kind {
            Kind::Claude => Judge::Claude,
            Kind::Route => Judge::Route(&self.chosen.route),
            Kind::Local => Judge::Local,
        };
        judge_rules::check(&self.agent, judge, self.chosen.choice, self.chosen.others, &self.levels)
    }
}

/// What a pane nothing may judge says: what the person can do about it first.
fn refusal(barred: &[(Barred, String, String)]) -> Refused {
    if let Some((_, account, account_id)) = barred.iter().find(|(why, ..)| *why == Barred::NotAllowedYet) {
        let why = format!(
            "{NOT_JUDGED}this agent is not on Claude, and Claude ({}) would read the end of its conversation. To allow that, turn on \"Let Claude judge agents on other providers\" in Settings > Supervisor.",
            sign_in_of(account)
        );
        return Refused { why, account_id: account_id.clone() };
    }
    if barred.iter().any(|(why, ..)| *why == Barred::OwnServer) {
        return format!("{NOT_JUDGED}this agent is on a model server of its own, so only a local judge reads it. Name one in Settings > Supervisor.").into();
    }
    if barred.iter().any(|(why, ..)| *why == Barred::LessTrusted) {
        return format!("{NOT_JUDGED}the judge there is has a lower privacy level than this agent. Choose another in Settings > Supervisor.").into();
    }
    NO_JUDGE.to_string().into()
}

pub(super) fn sign_in_of(account: &str) -> String {
    if account == OWN_SIGN_IN {
        account.to_string()
    } else {
        format!("{account}'s sign-in")
    }
}

/// Who judged, in words for the pane and the log: the model and, for a Claude judge, whose sign-in ran it.
pub(super) fn judged_words(model: &str, account: &str) -> String {
    if account.is_empty() {
        model.to_string()
    } else {
        format!("{model} on {}", sign_in_of(account))
    }
}

/// Claude's small model through the CLI: the pane's own when it is a Claude agent on a Claude account that can run, else a
/// signed-in Claude agent's on this computer.
async fn claude_target(mstore: &Store, block: &Block) -> Option<JudgeTarget> {
    if has_own_sign_in(block) && !own_account_unavailable(mstore, block) && !sign_in_failed(&sign_in_key(&block.meta)) {
        let cli = CliTarget::from_meta(&block.meta)?;
        return Some(cli_target(cli, OWN_SIGN_IN.to_string(), &block.meta));
    }
    donor_target(mstore, Some(&block.oid)).await
}

/// Whether `block` is a Claude agent whose own sign-in runs both its turns and a judge call here. A pane on a model route
/// or a server of its own has no live Claude account of its own: what its config folder still holds is the sign-in it had
/// before it moved, which is expired or another person's, and a call on it only fails. Nor does a pane in a container run
/// its own CLI on this computer, as a donor never is one (`pick_donor`). A donor's account judges those.
fn has_own_sign_in(block: &Block) -> bool {
    obj::meta_get_string(&block.meta, "agentProvider", "") == "claude"
        && !crate::ambient::cli::recovery_skips(&block.meta)
        && crate::backend::container::container_of_meta(&block.meta).is_none()
}

/// Why the sign-in `block`'s turns run on could not be used when a judge call last tried it ([`note_failure`]).
pub(super) fn own_sign_in_failure(block: &Block) -> Option<Unusable> {
    has_own_sign_in(block).then(|| sign_in_failure(&sign_in_key(&block.meta))).flatten()
}

/// Whether the pane's own Claude account is out of quota or signed out, so a call on it would only be refused.
fn own_account_unavailable(mstore: &Store, block: &Block) -> bool {
    crate::backend::agent_state::unavailable_of_block(mstore, None, &block.oid, agentmux_common::time::now_ms_u64()).is_some()
}

fn cli_target(cli: CliTarget, account: String, meta: &MetaMapType) -> JudgeTarget {
    let (model, sign_in) = (crate::ambient::cli::AMBIENT_MODEL.to_string(), sign_in_key(meta));
    let account_id = obj::meta_get_string(meta, RUN_ACCOUNT_META_KEY, "");
    JudgeTarget { ask: Ask::Cli(cli), runner: CLAUDE_HAIKU, model, account, sign_in, account_id }
}

/// How long a sign-in that failed is left alone: long enough not to fail every look, short enough to be tried again when
/// nothing says it works before then ([`sign_in_confirmed`], [`turn_finished`]).
const FAILED_SIGN_IN_MS: u64 = 30 * 60 * 1000;

/// What a judge call said is wrong with a sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unusable {
    /// The CLI no longer takes it.
    SignIn,
    /// Its account is at a usage limit.
    Limit,
}

/// A sign-in that failed, and until when it is left alone.
struct FailedSignIn {
    /// Its config folder.
    key: String,
    /// The Connectors account of the pane it failed on; empty when that recorded none.
    account_id: String,
    until_ms: u64,
    why: Unusable,
}

static FAILED_SIGN_INS: std::sync::Mutex<Vec<FailedSignIn>> = std::sync::Mutex::new(Vec::new());

fn failed_sign_ins() -> std::sync::MutexGuard<'static, Vec<FailedSignIn>> {
    FAILED_SIGN_INS.lock().unwrap_or_else(|e| e.into_inner())
}

fn sign_in_key(meta: &MetaMapType) -> String {
    crate::backend::blockcontroller::cmd_env_of(meta).remove("CLAUDE_CONFIG_DIR").unwrap_or_default()
}

fn sign_in_failure(key: &str) -> Option<Unusable> {
    let now = agentmux_common::time::now_ms_u64();
    failed_sign_ins().iter().find(|f| f.key == key && f.until_ms > now).map(|f| f.why)
}

fn sign_in_failed(key: &str) -> bool {
    sign_in_failure(key).is_some()
}

/// A judge call failed: when the CLI said its sign-in no longer works, or that its account is at a usage limit, that
/// sign-in is left alone for a while.
pub fn note_failure(target: &JudgeTarget, why: &str) {
    const SAYS_SIGN_IN: [&str; 5] = ["failed to authenticate", "oauth session expired", "oauth token has expired", "please run /login", "authentication_error"];
    // A retry that a daily cap or the hourly budget refused says nothing about the sign-in.
    if !matches!(target.ask, Ask::Cli(_)) || super::caps::is_refusal(why) {
        return;
    }
    // The limit first: a refusal for a plan's quota can come worded as a sign-in failure.
    let said = why.to_ascii_lowercase();
    let unusable = if crate::agents::failure::classify(None, None, why, None).code == FailureClass::UsageLimit {
        Unusable::Limit
    } else if SAYS_SIGN_IN.iter().any(|s| said.contains(s)) {
        Unusable::SignIn
    } else {
        return;
    };
    let now = agentmux_common::time::now_ms_u64();
    let mut failed = failed_sign_ins();
    failed.retain(|f| f.until_ms > now && f.key != target.sign_in);
    failed.push(FailedSignIn { key: target.sign_in.clone(), account_id: target.account_id.clone(), until_ms: now + FAILED_SIGN_IN_MS, why: unusable });
    tracing::warn!(account = %target.account, why = ?unusable, "supervisor: a judge sign-in failed; it is left alone for a while");
}

/// `account_id` was just proven good (a sign-in completed, or a check of it passed): its sign-ins are tried again.
pub fn sign_in_confirmed(account_id: &str) {
    if !account_id.is_empty() {
        failed_sign_ins().retain(|f| f.account_id != account_id);
    }
}

/// A turn of `block`'s finished. Unless a sign-in or usage-limit failure is stored for it, the sign-in it ran on works.
pub(super) fn turn_finished(block: &Block) {
    use FailureClass::{AccountRefused, Auth, UsageLimit};
    let refused = crate::backend::agent_state::failure_of_block(block).is_some_and(|f| matches!(f.code, Auth | AccountRefused | UsageLimit));
    if has_own_sign_in(block) && !refused {
        let key = sign_in_key(&block.meta);
        failed_sign_ins().retain(|f| f.key != key);
    }
}

/// Another signed-in Claude agent's sign-in on this computer (never `exclude`'s own pane), when there is one.
async fn donor_target(mstore: &Store, exclude: Option<&str>) -> Option<JudgeTarget> {
    let blocks = mstore.get_all::<Block>().ok()?;
    let now_ms = agentmux_common::time::now_ms_u64();
    let usable = blocks.iter().filter(|b| !sign_in_failed(&sign_in_key(&b.meta)));
    let donor = pick_donor(usable.map(|b| (b.oid.as_str(), &b.meta)), |id| {
        exclude == Some(id) || crate::backend::agent_state::unavailable_of_block(mstore, None, id, now_ms).is_some()
    })?;
    let mut target = CliTarget::from_meta(donor)?;
    // The CLI the host would launch, when it is known; the donor's own path otherwise.
    if let Some(path) = crate::ambient::cli_locator::locate("claude").await {
        target.cli_path = path;
    }
    let who = obj::meta_get_string(donor, "agentId", "");
    Some(cli_target(target, if who.is_empty() { "a donor agent".to_string() } else { who }, donor))
}

/// Where the second try of a judgement goes when the first, through the Claude CLI, failed (a sign-in that expired, a stale
/// saved environment, a refused token: it would fail again): on the pane's own sign-in, a donor's; then, as `auto` orders them,
/// the route model or a model server the settings name. Each only where `judge_rules` allows it, as at the first try. `None`
/// when the first try was not through the CLI or there is no other runner.
pub async fn retry_target(mstore: &Store, block: &Block, failed: &JudgeTarget) -> Option<JudgeTarget> {
    if !matches!(failed.ask, Ask::Cli(_)) {
        return None;
    }
    let chosen = JudgeSettings::current();
    let allowed = Allowed::of(mstore, block, &chosen);
    // Another agent's sign-in: after the pane's own, or after one that no longer works.
    if (failed.account == OWN_SIGN_IN || sign_in_failed(&failed.sign_in)) && allowed.check(Kind::Claude).is_ok() {
        if let Some(donor) = donor_target(mstore, Some(&block.oid)).await {
            return Some(donor);
        }
    }
    if chosen.choice != JudgeChoice::Auto {
        return None;
    }
    for kind in [Kind::Route, Kind::Local] {
        if kind == Kind::Route && chosen.route.is_empty() {
            continue;
        }
        if allowed.check(kind).is_ok() {
            if let Some(target) = target_of(kind, mstore, block, &chosen).await {
                return Some(target);
            }
        }
    }
    None
}

/// The route model the settings name, when the route can be asked it now.
fn route_target(chosen: &JudgeSettings) -> Option<JudgeTarget> {
    let routes = remote::route_judges()?;
    route_target_with(chosen, |route, model| routes.ready(route, model))
}

fn route_target_with(chosen: &JudgeSettings, ready: impl Fn(&str, &str) -> bool) -> Option<JudgeTarget> {
    let (route, model) = (chosen.route.as_str(), chosen.model.as_str());
    if route.is_empty() || model.is_empty() || !ready(route, model) {
        return None;
    }
    let ask = Ask::Route { route: route.to_string(), model: model.to_string() };
    Some(JudgeTarget { ask, runner: ROUTE_MODEL, model: format!("{route}/{model}"), account: String::new(), sign_in: String::new(), account_id: String::new() })
}

/// The model server the settings name, else (not under `auto`, which uses only one the person named) the first model found
/// on this computer, or the one `supervisor:judge:model` names among them.
async fn local_target(chosen: &JudgeSettings, named_only: bool) -> Option<JudgeTarget> {
    let found = if chosen.local.is_empty() && !named_only { crate::backend::local_models::discover().await } else { Vec::new() };
    local_target_with(chosen, &found, &crate::backend::model_gateway::own_endpoint::srv_addresses())
}

fn local_target_with(chosen: &JudgeSettings, found: &[LocalModel], own: &[String]) -> Option<JudgeTarget> {
    let (base, model) = if !chosen.local.is_empty() {
        if chosen.model.is_empty() || remote::local_problem(&chosen.local, own).is_some() {
            return None;
        }
        (chosen.local.clone(), chosen.model.clone())
    } else {
        let pick = found.iter().find(|m| chosen.model.is_empty() || m.id == chosen.model)?;
        (pick.base_url.clone(), pick.id.clone())
    };
    Some(JudgeTarget { ask: Ask::Local { base, model: model.clone() }, runner: LOCAL_MODEL, model, account: String::new(), sign_in: String::new(), account_id: String::new() })
}

/// The Claude agent whose sign-in a judgement of another harness's agent runs on: a native Claude agent on its own
/// sign-in (not on a model server or a model route, which an ambient call never uses), whose account is not out of quota or
/// signed out. The first by pane id, so the same one is used while it stays eligible.
pub(crate) fn pick_donor<'a>(
    blocks: impl Iterator<Item = (&'a str, &'a MetaMapType)>,
    unavailable: impl Fn(&str) -> bool,
) -> Option<&'a MetaMapType> {
    let mut eligible: Vec<(&str, &MetaMapType)> = blocks
        .filter(|(_, meta)| obj::meta_get_string(meta, "agentProvider", "") == "claude")
        .filter(|(_, meta)| !obj::meta_get_string(meta, "cmd", "").is_empty())
        .filter(|(_, meta)| crate::backend::container::container_of_meta(meta).is_none())
        .filter(|(_, meta)| !crate::ambient::cli::recovery_skips(meta))
        .filter(|(id, _)| !unavailable(id))
        .collect();
    eligible.sort_by(|a, b| a.0.cmp(b.0));
    eligible.first().map(|(_, meta)| *meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta(provider: &str, cmd: &str) -> MetaMapType {
        let mut m = MetaMapType::new();
        m.insert("agentProvider".into(), json!(provider));
        m.insert("cmd".into(), json!(cmd));
        m
    }

    #[test]
    fn the_donor_is_a_native_claude_agent_on_its_own_sign_in_that_can_run() {
        let own_server = {
            let mut m = meta("claude", "claude");
            m.insert("cmd:env".into(), json!({ "ANTHROPIC_BASE_URL": "http://192.0.2.64:11434" }));
            m
        };
        let codex = meta("codex", "codex");
        let no_cli = meta("claude", "");
        let limited = meta("claude", "claude-limited");
        let good_b = meta("claude", "claude-b");
        let good_a = meta("claude", "claude-a");
        let blocks = [("p1", &own_server), ("p2", &codex), ("p3", &no_cli), ("p4", &limited), ("p6", &good_b), ("p5", &good_a)];
        let donor = pick_donor(blocks.iter().copied(), |id| id == "p4").expect("a donor");
        assert_eq!(obj::meta_get_string(donor, "cmd", ""), "claude-a", "the first eligible by pane id");
        assert!(pick_donor(blocks.iter().copied(), |_| true).is_none(), "none can run");
        assert!(pick_donor([("p2", &codex)].into_iter(), |_| false).is_none(), "no Claude agent");
    }

    fn pane(store: &Store, id: &str, agent: &str, cmd: &str) -> Block {
        let mut m = meta("claude", cmd);
        m.insert("agentId".into(), json!(agent));
        let mut block = Block { oid: id.to_string(), meta: m, ..Default::default() };
        store.insert(&mut block).unwrap();
        block
    }

    /// Spec D7a rule 3: the account is named, so a target says whose sign-in runs it, the pane's own or a donor's, and a
    /// refusal says whose would read the conversation.
    #[tokio::test]
    async fn the_target_and_the_refusal_name_the_account_whose_sign_in_runs() {
        let store = Store::open_in_memory().unwrap();
        let mut own = pane(&store, "p-own", "kimo", "claude-kimo");
        own.meta.insert("agent:run_account".into(), json!("acct-kimo"));
        settings::set_judge_for_test(settings(JudgeChoice::Auto, "", "", ""));
        assert_eq!(target_for(&store, &own).await.ok().expect("its own").account_id, "acct-kimo");
        let mut donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        donor.meta.insert("agent:run_account".into(), json!("acct-loap"));
        store.update(&mut donor).unwrap();
        let mut codex = pane(&store, "p-codex", "deke", "codex");
        codex.meta.insert("agentProvider".into(), json!("codex"));
        assert_eq!(target_for(&store, &codex).await.err().expect("not yet").account_id, "acct-loap");
        settings::set_judge_for_test(JudgeSettings { others: true, ..settings(JudgeChoice::Auto, "", "", "") });
        assert_eq!(target_for(&store, &codex).await.ok().expect("allowed").account_id, "acct-loap");
    }

    /// A call on the pane's own sign-in that failed is tried again on another Claude agent's, never on the pane's own.
    #[tokio::test]
    async fn a_failed_own_sign_in_is_retried_on_another_agents() {
        let store = Store::open_in_memory().unwrap();
        let own = pane(&store, "p-own", "loap", "claude-own");
        let _donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        let failed = cli_target(CliTarget::from_meta(&own.meta).unwrap(), OWN_SIGN_IN.to_string(), &own.meta);
        let retry = retry_target(&store, &own, &failed).await.expect("another Claude agent can judge");
        assert_eq!(retry.account, "loap-3");
        assert!(matches!(retry.ask, Ask::Cli(_)));
    }

    #[tokio::test]
    async fn a_retry_goes_elsewhere_only_from_a_pane_judged_on_its_own_sign_in() {
        let store = Store::open_in_memory().unwrap();
        let own = pane(&store, "p-own", "loap", "claude-own");
        let _donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        // Already on a donor, and no route or local model named: nothing else to ask.
        let on_donor = cli_target(CliTarget::from_meta(&own.meta).unwrap(), "loap-3".to_string(), &own.meta);
        assert!(retry_target(&store, &own, &on_donor).await.is_none());
        // A route model or a local model is asked again as it was.
        let route = route_target_with(&settings(JudgeChoice::Route, "openrouter", "small", ""), |_, _| true).unwrap();
        assert!(retry_target(&store, &own, &route).await.is_none());
        // No other Claude agent: nothing to retry on.
        let alone_store = Store::open_in_memory().unwrap();
        let alone = pane(&alone_store, "p-alone", "loap", "claude-own");
        let failed = cli_target(CliTarget::from_meta(&alone.meta).unwrap(), OWN_SIGN_IN.to_string(), &alone.meta);
        assert!(retry_target(&alone_store, &alone, &failed).await.is_none(), "the pane's own account is never the second try");
    }

    /// A pane on a model route keeps the Claude sign-in it had before it moved, which is dead: it is judged on a donor's, and
    /// is never a donor itself.
    #[tokio::test]
    async fn a_pane_on_a_model_route_is_judged_on_a_donor_and_not_on_its_stale_sign_in() {
        let store = Store::open_in_memory().unwrap();
        let mut routed = pane(&store, "p-routed", "deke", "claude-deke");
        routed.meta.insert(crate::backend::model_gateway::launch::BLOCK_META_KEY.into(), json!({ "route": "openrouter" }));
        let _donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        let target = claude_target(&store, &routed).await.expect("a donor can judge it");
        assert_eq!(target.account, "loap-3", "never its own sign-in");
        // With no other Claude agent there is no Claude judge for it: `auto` goes on to the route model.
        let alone = Store::open_in_memory().unwrap();
        assert!(claude_target(&alone, &routed).await.is_none());
        // A pane on a Claude account of its own still is judged on it.
        let plain = pane(&store, "p-plain", "kimo", "claude-kimo");
        assert_eq!(claude_target(&store, &plain).await.unwrap().account, OWN_SIGN_IN);
    }

    /// Under `auto`, a Claude pane on a model server of its own (`ANTHROPIC_BASE_URL`) is read by no Claude sign-in, on the
    /// first try or the retry: with no local model named there is no judge, and the pane says why. A person who chose Claude
    /// as the judge and turned the switch on has it judged on another agent's sign-in.
    #[tokio::test]
    async fn a_pane_on_its_own_model_server_is_judged_by_claude_only_when_the_person_chose_it() {
        let store = Store::open_in_memory().unwrap();
        let mut served = pane(&store, "p-served", "deke", "claude-deke");
        served.meta.insert("cmd:env".into(), json!({ "ANTHROPIC_BASE_URL": "http://192.0.2.64:11434" }));
        let _donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        settings::set_judge_for_test(settings(JudgeChoice::Auto, "", "", ""));
        let why = target_for(&store, &served).await.err().expect("no judge").why;
        assert!(why.starts_with(NOT_JUDGED) && why.contains("model server of its own"), "{why}");
        let failed = cli_target(CliTarget::from_meta(&served.meta).unwrap(), "loap-3".to_string(), &served.meta);
        assert!(retry_target(&store, &served, &failed).await.is_none());
        settings::set_judge_for_test(settings(JudgeChoice::Claude, "", "", ""));
        let why = target_for(&store, &served).await.err().expect("chosen, with the switch off").why;
        assert!(why.contains("Let Claude judge agents on other providers"), "{why}");
        settings::set_judge_for_test(JudgeSettings { others: true, ..settings(JudgeChoice::Claude, "", "", "") });
        assert_eq!(target_for(&store, &served).await.ok().expect("chosen").account, "loap-3");
        let plain = pane(&store, "p-plain", "kimo", "claude-kimo");
        settings::set_judge_for_test(settings(JudgeChoice::Auto, "", "", ""));
        assert_eq!(target_for(&store, &plain).await.ok().expect("its own sign-in").account, OWN_SIGN_IN);
    }

    /// An agent that is not on Claude is read by a Claude sign-in only once the person allows it.
    #[tokio::test]
    async fn claude_judges_another_vendors_agent_only_once_allowed() {
        let store = Store::open_in_memory().unwrap();
        let mut codex = pane(&store, "p-codex", "deke", "codex");
        codex.meta.insert("agentProvider".into(), json!("codex"));
        let _donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        settings::set_judge_for_test(settings(JudgeChoice::Auto, "", "", ""));
        let why = target_for(&store, &codex).await.err().expect("not yet").why;
        assert!(why.starts_with(NOT_JUDGED) && why.contains("loap-3's sign-in"), "{why}");
        assert!(why.contains("Let Claude judge agents on other providers"), "it names the switch: {why}");
        settings::set_judge_for_test(JudgeSettings { others: true, ..settings(JudgeChoice::Auto, "", "", "") });
        assert_eq!(target_for(&store, &codex).await.ok().expect("allowed").account, "loap-3");
    }

    /// A sign-in the CLI says no longer works is left alone: the retry goes to another agent's, and so does the next look.
    #[tokio::test]
    async fn a_sign_in_that_failed_is_not_picked_again_for_a_while() {
        let store = Store::open_in_memory().unwrap();
        let on = |id: &str, agent: &str, dir: &str| {
            let mut block = pane(&store, id, agent, "claude");
            block.meta.insert("cmd:env".into(), json!({ "CLAUDE_CONFIG_DIR": dir }));
            store.update(&mut block).unwrap();
            block
        };
        let asking = on("p-z", "deke", "C:/accounts/expired-asking");
        let _dead = on("p-a", "loap", "C:/accounts/expired-donor");
        let _live = on("p-b", "kimo", "C:/accounts/live");
        let first = donor_target(&store, Some("p-z")).await.expect("the first by pane id");
        assert_eq!(first.account, "loap");
        note_failure(&first, "ambient CLI exited with status 1 | stderr: Failed to authenticate: OAuth session expired");
        let next = retry_target(&store, &asking, &first).await.expect("another sign-in");
        assert_eq!(next.account, "kimo");
        assert_eq!(donor_target(&store, Some("p-z")).await.expect("the next look").account, "kimo");
    }

    /// A pane in a container does not run its own CLI on this computer for the judge: a donor's sign-in judges it.
    #[tokio::test]
    async fn a_pane_in_a_container_is_judged_on_a_donor_not_its_own_cli() {
        let store = Store::open_in_memory().unwrap();
        let mut boxed = pane(&store, "p-boxed", "deke", "claude-deke");
        boxed.meta.insert("agentMode".into(), json!("container"));
        assert!(crate::backend::container::container_of_meta(&boxed.meta).is_some(), "a container pane");
        let _donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        assert_eq!(claude_target(&store, &boxed).await.expect("a donor").account, "loap-3");
    }

    #[test]
    fn a_pane_on_a_model_route_is_no_donor() {
        let mut routed = meta("claude", "claude-routed");
        routed.insert(crate::backend::model_gateway::launch::BLOCK_META_KEY.into(), json!({ "route": "openrouter" }));
        assert!(pick_donor([("p1", &routed)].into_iter(), |_| false).is_none());
    }

    fn settings(choice: JudgeChoice, route: &str, model: &str, local: &str) -> JudgeSettings {
        JudgeSettings { choice, route: route.into(), model: model.into(), local: local.into(), others: false }
    }

    fn found(id: &str, base: &str) -> LocalModel {
        LocalModel { source: "ollama".into(), id: id.into(), base_url: base.into(), context_tokens: None }
    }

    #[test]
    fn a_route_model_is_used_only_when_it_is_named_and_the_route_can_be_asked() {
        let ready = |route: &str, model: &str| route == "openrouter" && model == "small";
        let named = settings(JudgeChoice::Route, "openrouter", "small", "");
        let target = route_target_with(&named, ready).expect("ready");
        assert_eq!((target.runner, target.model.as_str()), (ROUTE_MODEL, "openrouter/small"));
        assert!(matches!(target.ask, Ask::Route { .. }));
        assert!(route_target_with(&settings(JudgeChoice::Route, "openrouter", "other", ""), ready).is_none(), "a model the route does not serve");
        assert!(route_target_with(&settings(JudgeChoice::Route, "", "small", ""), ready).is_none(), "no route named");
        assert!(route_target_with(&settings(JudgeChoice::Route, "openrouter", "", ""), ready).is_none(), "no model named");
    }

    #[test]
    fn a_local_model_is_the_server_the_person_named_else_one_found_on_this_computer() {
        let own = vec!["http://127.0.0.1:4000".to_string()];
        let on_this_computer = [found("llama3.2:1b", "http://127.0.0.1:11434"), found("qwen3:4b", "http://127.0.0.1:11434")];
        let first = local_target_with(&settings(JudgeChoice::Local, "", "", ""), &on_this_computer, &own).unwrap();
        assert_eq!((first.runner, first.model.as_str()), (LOCAL_MODEL, "llama3.2:1b"), "the first found");
        let named = local_target_with(&settings(JudgeChoice::Local, "", "qwen3:4b", ""), &on_this_computer, &own).unwrap();
        assert_eq!(named.model, "qwen3:4b");
        assert!(local_target_with(&settings(JudgeChoice::Local, "", "gone", ""), &on_this_computer, &own).is_none());
        assert!(local_target_with(&settings(JudgeChoice::Local, "", "", ""), &[], &own).is_none(), "none found");
        // A server the person named needs its model named too, and an address the conversation may go to.
        assert!(local_target_with(&settings(JudgeChoice::Local, "", "", "http://127.0.0.1:1234"), &[], &own).is_none(), "no model named");
        let near = local_target_with(&settings(JudgeChoice::Local, "", "m", "http://127.0.0.1:1234"), &[], &own).unwrap();
        assert!(matches!(&near.ask, Ask::Local { base, .. } if base == "http://127.0.0.1:1234"));
        assert!(local_target_with(&settings(JudgeChoice::Local, "", "m", "http://203.0.113.9:1234"), &[], &own).is_none(), "a public address");
        assert!(local_target_with(&settings(JudgeChoice::Local, "", "m", "http://127.0.0.1:4000"), &[], &own).is_none(), "srv itself");
    }
}
