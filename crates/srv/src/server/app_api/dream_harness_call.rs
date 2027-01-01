// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One call of a harness runner of a group's walk (SPEC_DREAMS_ANY_RUNNER §2.2): the harness's own CLI, once, with no tools and
//! nothing saved, on the dreamed agent's own account. This build calls the Claude CLI; any other harness, and any credential
//! but the agent's own, is recorded as skipped with a reason, never run on another account.

use crate::backend::memory::dream_harness::{adapter_for, invoke, Call};
use crate::backend::memory::dream_runner::{CallFailed, ModelAnswer};
use crate::backend::memory::dream_runners::{Credential, RunnerConfig};

/// Why a harness runner's call is only recorded in this build.
pub(super) const NOT_WALKED: &str = "this build calls the Claude CLI on the agent's own account; any other harness or credential comes in a later build";

/// The dreamed agent's own account, as the pass resolved it before the walk began. There is no `Default`: a walk that was never
/// told the account holds [`OwnAccount::unset`], which is unusable, so it can never fall onto the machine's default sign-in.
#[derive(Clone, Debug)]
pub(crate) struct OwnAccount {
    /// The account's config folder; `None` is the machine's default sign-in, which only [`OwnAccount::default_sign_in`] says.
    dir: Option<String>,
    /// Why the agent's account cannot be used: the pass never runs on another one.
    unusable: Option<String>,
}

impl OwnAccount {
    /// The config folder of the agent's own account.
    pub(crate) fn folder(dir: String) -> Self {
        Self { dir: Some(dir), unusable: None }
    }

    /// The agent has no account recorded: its own sign-in is the machine's default one.
    pub(crate) fn default_sign_in() -> Self {
        Self { dir: None, unusable: None }
    }

    /// The agent's account cannot be resolved: no call runs on another one.
    pub(crate) fn unresolved(why: String) -> Self {
        Self { dir: None, unusable: Some(why) }
    }

    /// The pass was never told the agent's account.
    pub(crate) fn unset() -> Self {
        Self::unresolved("the pass was not given the agent's account".to_string())
    }
}

/// Why `cfg` is not called now, or `None` when it is.
fn refusal(cfg: &RunnerConfig, own: &OwnAccount) -> Option<String> {
    if cfg.harness != "claude" || cfg.credential != Credential::Own {
        return Some(NOT_WALKED.to_string());
    }
    own.unusable.clone()
}

/// Run the harness once on `prompt`. A pass is only text: a call that made a tool call fails, whatever it answered.
pub(super) async fn call(cfg: &RunnerConfig, own: &OwnAccount, prompt: &str) -> Result<ModelAnswer, CallFailed> {
    if let Some(reason) = refusal(cfg, own) {
        return Err(CallFailed { reason, spent: None, skip: true });
    }
    let adapter = adapter_for(&cfg.harness).map_err(|reason| CallFailed { reason, spent: None, skip: true })?;
    let Some(cli_path) = crate::ambient::cli_locator::locate(adapter.binary).await else {
        return Err(CallFailed::from(format!("the {} CLI is not installed", adapter.binary)));
    };
    let called = invoke(adapter, &Call { cli_path, model: cfg.model.clone(), config_dir: own.dir.clone() }, prompt).await?;
    if called.tool_calls > 0 {
        return Err(CallFailed { reason: format!("the {} call made a tool call, which a pass never allows", cfg.harness), spent: Some(called.answer), skip: false });
    }
    Ok(called.answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::memory::dream_runners::{Caps, Kind};

    fn cfg(harness: &str, credential: Credential) -> RunnerConfig {
        RunnerConfig {
            id: "h1".into(),
            kind: Kind::Harness,
            harness: harness.into(),
            route: String::new(),
            connection: String::new(),
            model: "m".into(),
            credential,
            caps: Caps::default(),
            spend_down: false,
        }
    }

    #[test]
    fn claude_on_the_agents_own_account_is_called() {
        assert_eq!(refusal(&cfg("claude", Credential::Own), &OwnAccount::default_sign_in()), None);
        assert_eq!(refusal(&cfg("claude", Credential::Own), &OwnAccount::folder("/acct".into())), None);
    }

    #[test]
    fn any_other_harness_or_credential_is_skipped_not_run_somewhere_else() {
        let own = OwnAccount::default_sign_in();
        assert_eq!(refusal(&cfg("muse", Credential::Own), &own).as_deref(), Some(NOT_WALKED));
        assert_eq!(refusal(&cfg("claude", Credential::Account { id: "a1".into() }), &own).as_deref(), Some(NOT_WALKED));
        assert_eq!(refusal(&cfg("claude", Credential::Vault { label: None }), &own).as_deref(), Some(NOT_WALKED));
    }

    #[test]
    fn an_account_that_cannot_be_resolved_is_never_replaced_by_the_default() {
        let own = OwnAccount::unresolved("the agent's account could not be resolved".into());
        assert_eq!(refusal(&cfg("claude", Credential::Own), &own).as_deref(), Some("the agent's account could not be resolved"));
    }

    #[test]
    fn a_walk_never_told_the_account_skips_a_harness_proposer_instead_of_using_the_default() {
        let own = OwnAccount::unset();
        assert!(refusal(&cfg("claude", Credential::Own), &own).is_some());
        assert!(refusal(&cfg("claude", Credential::Own), &OwnAccount::default_sign_in()).is_none());
    }

    #[tokio::test]
    async fn a_refused_call_is_a_skip_with_the_reason() {
        let failed = call(&cfg("muse", Credential::Own), &OwnAccount::default_sign_in(), "prompt").await.unwrap_err();
        assert!(failed.skip, "a skip moves the walk on to the next runner");
        assert_eq!(failed.reason, NOT_WALKED);
        assert!(failed.spent.is_none());
    }
}
