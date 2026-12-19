// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Grok Build or Muse Code agent with no account of its own, on a machine with one login for that
//! provider: the login is the agent's account.
//!
//! These two sign in with `<cli> login` and keep the result in a folder (`<shared>/providers/<name>`
//! before they took accounts, an account's own folder since). A computer with no screen has nobody to
//! open Connectors and bind an account, so an agent started after the login was made (a restart, a
//! new agent) was refused by the spawn gate although the machine was signed in. When exactly one
//! login exists, the gate binds the agent to it, once: the link is written like any other, so
//! Connectors shows it and the person can change it. Where the launch's bindings came from its
//! template (the template has links the launch inherits), the link is written on the template; a
//! launch with links of its own, and a template with none, take it on the launch. Two or more
//! accounts are the person's choice and
//! the refusal stands. With no account at all, on a computer with no screen only, the login in AgentMux's
//! own shared folder (never the person's `~/.grok` or `~/.config/muse`) becomes the account, as
//! `0048_seed_grok_muse_accounts` did for the agents that existed then. The login moves into the account's
//! folder (the shared one is emptied), so deleting the account ends the login for good: nothing is left to
//! make a new account from. Where a person is at the screen, deleting the account still refuses its agents
//! until one is bound in Connectors.

use std::path::Path;
use std::sync::Mutex;

use crate::backend::providers::get_provider;
use crate::backend::storage::store::AgentInstance;
use crate::migrations::m0048_seed_grok_muse_accounts::{copy_dir, usable};

use super::*;

/// The providers whose single login is adopted.
const PROVIDERS: [&str; 2] = ["grok", "muse"];

/// Two agents starting together find no account and would each make one: one at a time.
static ADOPTING: Mutex<()> = Mutex::new(());

/// Step 3b of the gate: an agent of `provider` with no account bound takes the machine's only one.
/// `bindings` gets the new link, as if it had been there. Nothing changes for any other provider, for an
/// agent that has an account, or when the choice is not clear. `parent_template_id` is the launch's
/// eligible template parent (`""` when it has none): a launch whose bindings came from that template
/// takes the link on the template, so its next spawn inherits the template's other links with it.
/// `broker`, when the spawn has one, is told of the writes, so open panels refresh.
pub(super) fn adopt_sole_login(id_store: &Store, identity_store: &Store, instance: &AgentInstance, provider: Option<&str>, parent_template_id: &str, broker: Option<&Broker>, bindings: &mut Vec<IdentityBinding>) {
    let Some(provider) = provider.filter(|p| PROVIDERS.contains(p)) else { return };
    if bindings.iter().any(|b| resolve_provider_alias(&b.provider) == provider) {
        return;
    }
    let Some(paths) = agentmux_common::DataPaths::from_env() else { return };
    let may_seed = crate::backend::pane_env::is_headless_server();
    adopt_in(&paths.providers_dir(), &paths.identities_dir(), may_seed, (id_store, identity_store), instance, provider, parent_template_id, broker, bindings);
}

/// Where the adopted link is written: on the template when the launch has no direct links of its
/// own and the template has links (its bindings are the template's, and a direct link would end
/// the template fallback that supplies them), else on the launch. A template with no links of its
/// own gives the launch nothing to inherit, so the adopted account is the launch's alone, as
/// before: writing it on the shared template would hand it to every other launch of that template.
fn link_target(identity_store: &Store, instance: &AgentInstance, parent_template_id: &str) -> String {
    if parent_template_id.is_empty() {
        return instance.definition_id.clone();
    }
    match identity_store.agent_identity_list_for_agent(&instance.definition_id) {
        Ok(links) if links.is_empty() => match identity_store.agent_identity_list_for_agent(parent_template_id) {
            Ok(tpl) if !tpl.is_empty() => parent_template_id.to_string(),
            Ok(_) => instance.definition_id.clone(),
            Err(e) => {
                tracing::warn!(target: "identity", agent = %instance.definition_id, error = %e, "template-link lookup failed while adopting the only login; linking the launch");
                instance.definition_id.clone()
            }
        },
        Ok(_) => instance.definition_id.clone(),
        Err(e) => {
            tracing::warn!(target: "identity", agent = %instance.definition_id, error = %e, "direct-link lookup failed while adopting the only login; linking the launch");
            instance.definition_id.clone()
        }
    }
}

fn adopt_in(providers_root: &Path, identities_root: &Path, may_seed: bool, (id_store, identity_store): (&Store, &Store), instance: &AgentInstance, provider: &str, parent_template_id: &str, broker: Option<&Broker>, bindings: &mut Vec<IdentityBinding>) {
    let _one_at_a_time = ADOPTING.lock().unwrap_or_else(|e| e.into_inner());
    let mut seeded = false;
    let account_id = match sole_account(id_store, provider) {
        Some(Some(id)) => id,
        Some(None) if !may_seed => return,
        Some(None) => match seed_from_shared(providers_root, identities_root, id_store, identity_store, provider) {
            Ok(Some(id)) => {
                seeded = true;
                id
            }
            Ok(None) => return,
            Err(why) => {
                tracing::warn!(target: "identity", provider, error = %why, "the shared {provider} login could not be made an account");
                return;
            }
        },
        None => return,
    };
    let target = link_target(identity_store, instance, parent_template_id);
    if let Err(e) = identity_store.agent_identity_link(&target, &account_id, provider) {
        tracing::warn!(target: "identity", provider, agent = %instance.definition_id, error = %e, "could not link the agent to the only {provider} account");
        return;
    }
    tracing::info!(target: "identity", provider, agent = %instance.definition_id, on = %target, account = %account_id, "linked an agent with no {provider} account to the machine's only login");
    // Tell open panels, as a link from Connectors does: without it a connected client keeps
    // showing no linked account (and, for a seeded account, no account at all) while the
    // agent runs on one. The event names where the link landed (the template, when it did).
    if let Some(broker) = broker {
        if seeded {
            broker.publish_event::<crate::backend::mps_events::IdentityAccountsChanged>(&(), vec![], 0);
        }
        broker.publish_event_for::<crate::backend::mps_events::AgentIdentitiesChanged>(&target, &(), vec![], 0);
    }
    bindings.push(IdentityBinding { provider: provider.to_string(), account_id });
}

/// `Some(Some(id))`: the one account of `provider`. `Some(None)`: there is none. `None`: several, or the list cannot be read.
fn sole_account(id_store: &Store, provider: &str) -> Option<Option<String>> {
    let accounts = id_store.identity_list(Some(provider)).ok()?;
    match accounts.as_slice() {
        [] => Some(None),
        [one] => Some(Some(one.id.clone())),
        _ => None,
    }
}

/// Moves the provider's shared login into a new account folder and records the account. `None` when the folder holds no login
/// worth carrying over (one that is good, or that the CLI can refresh).
fn seed_from_shared(providers_root: &Path, identities_root: &Path, id_store: &Store, identity_store: &Store, provider: &str) -> Result<Option<String>, String> {
    let config = get_provider(provider).ok_or_else(|| format!("{provider} is not in the registry"))?;
    let source = providers_root.join(config.auth_dir_name);
    let now_ms = agentmux_common::time::now_ms();
    let Some(status) = usable(probe_oauth_status(provider, &source.to_string_lossy(), now_ms)) else {
        return Ok(None);
    };
    let account_id = uuid::Uuid::new_v4().to_string();
    let dir = identities_root.join(&account_id).join(config.auth_dir_name);
    if let Err(e) = copy_dir(&source, &dir) {
        let _ = std::fs::remove_dir_all(identities_root.join(&account_id));
        return Err(format!("copy {} to {}: {e}", source.display(), dir.display()));
    }
    let account = IdentityAccount {
        id: account_id.clone(),
        name: format!("{provider}-oauth"),
        provider: provider.to_string(),
        kind: "oauth".to_string(),
        display_name: String::new(),
        secret_ref: SecretRef::OAuthConfigDir { dir: dir.to_string_lossy().into_owned() },
        context: serde_json::json!({}),
        status: status.to_string(),
        created_at: now_ms,
        updated_at: now_ms,
    };
    id_store.identity_upsert_with_mirror(identity_store, &account).map_err(|e| format!("record the account: {e}"))?;
    // The account holds the login now: the shared copy goes, so deleting the account cannot be undone by the next start.
    if let Err(e) = std::fs::remove_dir_all(&source) {
        tracing::warn!(target: "identity", provider, error = %e, "the shared {provider} login could not be removed after it became an account");
    }
    Ok(Some(account_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::agents::{test_agent_def, test_agent_instance};

    struct Fixture {
        dir: tempfile::TempDir,
        id_store: Store,
        identity_store: Store,
        may_seed: bool,
        broker: std::sync::Arc<Broker>,
        events: std::sync::Arc<Mutex<Vec<String>>>,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let id_store = Store::open(&dir.path().join("objects.db")).unwrap();
            let identity_store = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
            let events = std::sync::Arc::new(Mutex::new(Vec::new()));
            let broker = std::sync::Arc::new(Broker::new());
            let seen = events.clone();
            broker.add_observer(std::sync::Arc::new(move |e| seen.lock().unwrap().push(e.event.clone())));
            Fixture { dir, id_store, identity_store, may_seed: true, broker, events }
        }
        fn published(&self) -> Vec<String> {
            self.events.lock().unwrap().clone()
        }
        fn providers(&self) -> std::path::PathBuf {
            self.dir.path().join("providers")
        }
        fn identities(&self) -> std::path::PathBuf {
            self.dir.path().join("identities")
        }
        fn agent(&self, id: &str, provider: &str) -> AgentInstance {
            let mut def = test_agent_def(id, id, "claude", "host", 1, "");
            def.provider = provider.to_string();
            self.id_store.agent_def_insert(&mut def).unwrap();
            test_agent_instance(&format!("inst-{id}"), id, &format!("block-{id}"), 0)
        }
        fn sign_muse_in(&self) {
            let dir = self.providers().join("muse").join("muse");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("auth.json"), r#"{"tokens":{"access":"a"}}"#).unwrap();
        }
        fn account(&self, id: &str, provider: &str) {
            let account = IdentityAccount {
                id: id.to_string(),
                name: id.to_string(),
                provider: provider.to_string(),
                kind: "oauth".to_string(),
                display_name: String::new(),
                secret_ref: SecretRef::OAuthConfigDir { dir: self.identities().join(id).to_string_lossy().into_owned() },
                context: serde_json::json!({}),
                status: "valid".to_string(),
                created_at: 0,
                updated_at: 0,
            };
            self.id_store.identity_upsert_with_mirror(&self.identity_store, &account).unwrap();
        }
        fn adopt(&self, instance: &AgentInstance, provider: &str) -> Vec<IdentityBinding> {
            self.adopt_with_parent(instance, provider, "", Vec::new())
        }
        fn adopt_with_parent(&self, instance: &AgentInstance, provider: &str, parent_template_id: &str, mut bindings: Vec<IdentityBinding>) -> Vec<IdentityBinding> {
            adopt_in(&self.providers(), &self.identities(), self.may_seed, (&self.id_store, &self.identity_store), instance, provider, parent_template_id, Some(&self.broker), &mut bindings);
            bindings
        }
        fn linked(&self, agent: &str, provider: &str) -> Option<String> {
            let links = self.identity_store.agent_identity_list_for_agent(agent).unwrap();
            links.into_iter().find(|l| l.provider == provider).map(|l| l.account_id)
        }
    }

    #[test]
    fn the_only_muse_account_is_linked_to_an_agent_with_none() {
        let f = Fixture::new();
        f.account("only", "muse");
        let agent = f.agent("m", "muse");

        let bindings = f.adopt(&agent, "muse");

        assert_eq!(bindings.len(), 1);
        assert_eq!((bindings[0].provider.as_str(), bindings[0].account_id.as_str()), ("muse", "only"));
        assert_eq!(f.linked("m", "muse").as_deref(), Some("only"), "the link is written, so Connectors shows it");
    }

    #[test]
    fn linking_the_only_account_tells_open_panels_the_agents_links_changed() {
        let f = Fixture::new();
        f.account("only", "muse");
        let agent = f.agent("m", "muse");

        assert_eq!(f.adopt(&agent, "muse").len(), 1);

        assert_eq!(f.published(), ["agentidentities:changed:m"], "the account row did not change, so no accounts-changed");
    }

    #[test]
    fn seeding_an_account_tells_open_panels_both_changed() {
        let f = Fixture::new();
        f.sign_muse_in();
        let agent = f.agent("m", "muse");

        assert_eq!(f.adopt(&agent, "muse").len(), 1);

        assert_eq!(
            f.published(),
            ["identityaccounts:changed", "agentidentities:changed:m"],
            "a new account row and a new link, in the order a Connectors link announces them"
        );
    }

    #[test]
    fn linking_on_the_template_tells_panels_the_templates_links_changed() {
        let f = Fixture::new();
        f.account("only", "muse");
        f.account("gh-one", "github");
        let _tpl = f.agent("tpl", "muse");
        // The template has a link of its own, so the adopted account is linked there (a template with none
        // gains none: see a_template_launch_whose_template_has_no_links_takes_the_adopted_link_on_the_launch).
        f.identity_store.agent_identity_link("tpl", "gh-one", "github").unwrap();
        let launch = f.agent("m", "muse");

        assert_eq!(f.adopt_with_parent(&launch, "muse", "tpl", Vec::new()).len(), 1);
        assert_eq!(f.linked("tpl", "muse").as_deref(), Some("only"), "the link landed on the template");

        assert_eq!(f.published(), ["agentidentities:changed:tpl"], "the event names where the link landed, not the launch");
    }

    #[test]
    fn several_accounts_are_the_persons_choice() {
        let f = Fixture::new();
        f.account("one", "muse");
        f.account("two", "muse");
        let agent = f.agent("m", "muse");

        assert!(f.adopt(&agent, "muse").is_empty());
        assert_eq!(f.linked("m", "muse"), None);
    }

    #[test]
    fn the_shared_login_becomes_the_account_when_there_is_none_and_the_next_agent_shares_it() {
        let f = Fixture::new();
        f.sign_muse_in();
        let (first, second) = (f.agent("m1", "muse"), f.agent("m2", "muse"));

        let a = f.adopt(&first, "muse");
        let b = f.adopt(&second, "muse");

        assert_eq!(a.len(), 1);
        assert_eq!(b[0].account_id, a[0].account_id, "one login, one account");
        assert_eq!(f.id_store.identity_list(Some("muse")).unwrap().len(), 1);
        let SecretRef::OAuthConfigDir { dir } = f.id_store.identity_get(&a[0].account_id).unwrap().unwrap().secret_ref else { panic!() };
        assert!(Path::new(&dir).join("muse").join("auth.json").exists(), "the account has its own copy of the login");
        assert!(f.identity_store.identity_get(&a[0].account_id).unwrap().is_some(), "and the identity store knows it");
    }

    #[test]
    fn the_shared_login_is_moved_so_a_deleted_account_is_not_made_again() {
        let f = Fixture::new();
        f.sign_muse_in();
        let first = f.agent("m1", "muse");
        let id = f.adopt(&first, "muse")[0].account_id.clone();
        assert!(!f.providers().join("muse").exists(), "the shared copy is gone");

        f.id_store.identity_delete(&id).unwrap();
        let second = f.agent("m2", "muse");

        assert!(f.adopt(&second, "muse").is_empty(), "nothing is left to make an account from");
        assert!(f.id_store.identity_list(Some("muse")).unwrap().is_empty());
    }

    #[test]
    fn where_a_person_is_at_the_screen_no_account_is_made_from_the_shared_login() {
        let mut f = Fixture::new();
        f.may_seed = false;
        f.sign_muse_in();
        let agent = f.agent("m", "muse");

        assert!(f.adopt(&agent, "muse").is_empty());
        assert!(f.providers().join("muse").join("muse").join("auth.json").exists(), "the login is left where it is");
    }

    #[test]
    fn the_only_account_is_linked_wherever_the_server_runs() {
        let mut f = Fixture::new();
        f.may_seed = false;
        f.account("only", "muse");
        let agent = f.agent("m", "muse");

        assert_eq!(f.adopt(&agent, "muse").len(), 1);
    }

    #[test]
    fn no_login_anywhere_is_left_to_the_gate() {
        let f = Fixture::new();
        let agent = f.agent("m", "muse");

        assert!(f.adopt(&agent, "muse").is_empty());
        assert!(f.id_store.identity_list(Some("muse")).unwrap().is_empty());
        assert!(!f.identities().exists(), "nothing was made");
    }

    #[test]
    fn a_login_that_needs_signing_in_again_is_not_made_an_account() {
        let f = Fixture::new();
        let dir = f.providers().join("muse").join("muse");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("auth.json"), "{}").unwrap();
        let agent = f.agent("m", "muse");

        assert!(f.adopt(&agent, "muse").is_empty());
    }

    #[test]
    fn only_grok_and_muse_are_adopted_and_an_agent_with_an_account_keeps_it() {
        let f = Fixture::new();
        f.account("claude-one", "claude");
        let claude = f.agent("c", "claude");
        let mut bindings = Vec::new();
        adopt_sole_login(&f.id_store, &f.identity_store, &claude, Some("claude"), "", None, &mut bindings);
        assert!(bindings.is_empty(), "claude is not adopted");

        f.account("muse-one", "muse");
        let muse = f.agent("m", "muse");
        let mut bound = vec![IdentityBinding { provider: "muse".to_string(), account_id: "mine".to_string() }];
        adopt_sole_login(&f.id_store, &f.identity_store, &muse, Some("muse"), "", None, &mut bound);
        assert_eq!(bound.len(), 1, "an agent with an account is not given another");
        assert_eq!(f.linked("m", "muse"), None);
    }

    #[test]
    fn a_template_launch_keeps_the_templates_other_bindings_when_the_only_muse_account_is_adopted() {
        let f = Fixture::new();
        f.account("only", "muse");
        f.account("gh-one", "github");
        let _tpl = f.agent("tpl", "muse");
        f.identity_store.agent_identity_link("tpl", "gh-one", "github").unwrap();
        let launch = f.agent("m", "muse");
        // The bindings the gate resolved for this spawn: the template fallback's.
        let inherited = vec![IdentityBinding { provider: "github".to_string(), account_id: "gh-one".to_string() }];

        let bindings = f.adopt_with_parent(&launch, "muse", "tpl", inherited);

        assert_eq!(bindings.len(), 2);
        assert!(bindings.iter().any(|b| b.provider == "github" && b.account_id == "gh-one"));
        assert!(bindings.iter().any(|b| b.provider == "muse" && b.account_id == "only"));
        assert_eq!(f.linked("tpl", "muse").as_deref(), Some("only"), "the link is written at the template's scope");
        assert_eq!(f.linked("m", "muse"), None);

        // The next spawn resolves the same set again, GitHub included.
        let next = super::super::resolve_bindings_for_instance(&f.identity_store, &launch, "tpl", None);
        assert_eq!(next.len(), 2, "the template's GitHub link survives the adoption");
        assert!(next.iter().any(|b| b.provider == "github" && b.account_id == "gh-one"));
        assert!(next.iter().any(|b| b.provider == "muse" && b.account_id == "only"));
    }

    #[test]
    fn a_launch_with_its_own_links_takes_the_adopted_link_on_the_launch() {
        let f = Fixture::new();
        f.account("only", "muse");
        f.account("gh-one", "github");
        let _tpl = f.agent("tpl", "muse");
        f.identity_store.agent_identity_link("tpl", "gh-one", "github").unwrap();
        let launch = f.agent("m", "muse");
        f.identity_store.agent_identity_link("m", "gh-one", "github").unwrap();
        let direct = vec![IdentityBinding { provider: "github".to_string(), account_id: "gh-one".to_string() }];

        let bindings = f.adopt_with_parent(&launch, "muse", "tpl", direct);

        assert_eq!(bindings.len(), 2);
        assert_eq!(f.linked("m", "muse").as_deref(), Some("only"));
        assert_eq!(f.linked("tpl", "muse"), None, "a launch with its own links does not write on the template");
    }

    #[test]
    fn a_template_launch_whose_template_has_no_links_takes_the_adopted_link_on_the_launch() {
        let f = Fixture::new();
        f.account("only", "muse");
        let _tpl = f.agent("tpl", "muse");
        let launch = f.agent("m", "muse");

        let bindings = f.adopt_with_parent(&launch, "muse", "tpl", Vec::new());

        assert_eq!(bindings.len(), 1);
        assert_eq!(f.linked("m", "muse").as_deref(), Some("only"), "the adopted account is this launch's, as before");
        assert_eq!(f.linked("tpl", "muse"), None, "a template with no links of its own gains none");
    }
}
