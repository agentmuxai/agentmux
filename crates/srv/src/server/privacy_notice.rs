// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The notice a filer gets when a task goes to an agent on a limited provider or route and the task names a
//! private repository, or is of a kind the person marked private
//! (`docs/specs/SPEC_PRIVACY_LEVEL_PER_PROVIDER_2026_12_15.md` section 6). It is information: the task is filed
//! either way. The task's text is not scanned.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::AppState;
use crate::backend::global_recipient::Recipient;

/// The app setting that lists the task kinds the person treats as private: a list of strings.
pub(crate) const PRIVATE_KINDS_SETTING: &str = "privacy:private_task_kinds";

/// The kinds treated as private until the person sets a list.
const DEFAULT_PRIVATE_KINDS: &[&str] = &["vault", "signin", "jekt-trust"];

/// How long an answer about a repository is kept: a public one a good while, any other one briefly, so a repository made
/// public is noticed soon and a failed lookup is not repeated for every task.
const PUBLIC_FOR: Duration = Duration::from_secs(6 * 3600);
const NOT_PUBLIC_FOR: Duration = Duration::from_secs(600);

static VISIBILITY: LazyLock<Mutex<HashMap<String, (bool, Instant)>>> = LazyLock::new(Default::default);

/// `owner/name`, with only the characters a GitHub name has.
fn is_repo_key(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    ok(owner) && ok(name)
}

/// Whether `repo` is a public GitHub repository. Anything else (a private one, one that does not exist, a name that is
/// no repository, a lookup that failed) counts as private: the notice errs toward telling.
pub(crate) async fn is_public(state: &AppState, repo: &str) -> bool {
    if !is_repo_key(repo) {
        return false;
    }
    let key = repo.to_ascii_lowercase();
    if let Some((public, at)) = VISIBILITY.lock().ok().and_then(|c| c.get(&key).copied()) {
        if at.elapsed() < if public { PUBLIC_FOR } else { NOT_PUBLIC_FOR } {
            return public;
        }
    }
    // A public repository answers without a credential; a private one answers 404 to a caller that has none.
    let answer = state
        .http_client
        .get(format!("https://api.github.com/repos/{repo}"))
        .header("User-Agent", "agentmux")
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(5))
        .send()
        .await;
    let public = matches!(answer, Ok(r) if r.status().is_success());
    if let Ok(mut cache) = VISIBILITY.lock() {
        cache.insert(key, (public, Instant::now()));
    }
    public
}

/// What a limited agent is told when it asks AgentMux for a GitHub credential for a repository that is not public: why,
/// and how to change it (spec section 6, the one exact refusal).
pub(crate) fn refusal(owner: &str, repo: &str) -> String {
    format!(
        "This agent is on a provider or route you trust less (limited), and {owner}/{repo} is not public, so AgentMux does not give it a GitHub credential for it. \
         To allow it, set the level of the agent's provider or route higher in Settings, Advanced, Privacy level."
    )
}

/// The kinds the person treats as private, lower-cased.
fn private_kinds(settings: &HashMap<String, Value>) -> Vec<String> {
    match settings.get(PRIVATE_KINDS_SETTING).and_then(Value::as_array) {
        Some(list) => list.iter().filter_map(Value::as_str).map(|k| k.trim().to_ascii_lowercase()).filter(|k| !k.is_empty()).collect(),
        None => DEFAULT_PRIVATE_KINDS.iter().map(|k| k.to_string()).collect(),
    }
}

/// The sentences for a task of `kind` that names `repo`, filed for the agent `agent`. `repo_is_private` is whether the
/// repository counts as private.
fn sentences(agent: &str, kind: &str, repo: &str, repo_is_private: bool, private_kinds: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    if repo_is_private && !repo.is_empty() {
        out.push(format!(
            "{agent} is on a provider or route you trust less (limited), and this task names a repository that is not public ({repo}). \
             Its provider receives everything {agent} reads there. The task is filed; to keep that material private, give it to an agent on a trusted provider."
        ));
    }
    let kind = kind.trim().to_ascii_lowercase();
    if !kind.is_empty() && private_kinds.iter().any(|k| *k == kind) {
        out.push(format!(
            "{agent} is on a provider or route you trust less (limited), and tasks of kind \"{kind}\" are ones you treat as private. \
             Its provider receives what {agent} reads for it. The task is filed; consider an agent on a trusted provider."
        ));
    }
    out
}

/// The notice for a task of `kind` on `repo` filed for the agent `lookup` (a UID or a name; `name` as the filer typed it),
/// as fields to put in the answer, or `None`: the target is not limited, is no agent defined here, or nothing in the task
/// is private.
pub(super) async fn enqueue_notice(state: &AppState, lookup: &str, name: &str, kind: &str, repo: &str) -> Option<Value> {
    let lookup = lookup.trim();
    if lookup.is_empty() {
        return None;
    }
    let (uid, _slug) = super::reactive::defined_here(&state.mstore, lookup)?;
    let def = state.mstore.agent_def_get(&uid).ok().flatten()?;
    if !Recipient::for_agent(&state.mstore, &def).is_limited() {
        return None;
    }
    let settings = state.config_watcher.get_settings().extra.clone();
    let kinds = private_kinds(&settings);
    let repo = repo.trim();
    let repo_is_private = !repo.is_empty() && !is_public(state, repo).await;
    let agent = Some(name.trim()).filter(|n| !n.is_empty()).unwrap_or(&def.name);
    let notices = sentences(agent, kind, repo, repo_is_private, &kinds);
    (!notices.is_empty()).then(|| json!({ "privacy_notice": notices.join(" ") }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_owner_slash_name_is_a_repository_key() {
        assert!(is_repo_key("agentmuxai/agentmux") && is_repo_key("a-b/c_d.e"));
        for bad in ["", "agentmux", "a/b/c", "/b", "a/", "a b/c", "a/b?x=1", "https://github.com/a/b"] {
            assert!(!is_repo_key(bad), "{bad}");
        }
    }

    #[test]
    fn the_kinds_are_the_persons_list_or_the_default() {
        let none: HashMap<String, Value> = HashMap::new();
        assert_eq!(private_kinds(&none), ["vault", "signin", "jekt-trust"]);
        let set: HashMap<String, Value> = [(PRIVATE_KINDS_SETTING.to_string(), json!([" Vault ", "billing", 3, ""]))].into();
        assert_eq!(private_kinds(&set), ["vault", "billing"]);
        let empty: HashMap<String, Value> = [(PRIVATE_KINDS_SETTING.to_string(), json!([]))].into();
        assert!(private_kinds(&empty).is_empty(), "an empty list turns the kind notice off");
    }

    #[test]
    fn a_private_repository_and_a_private_kind_each_give_a_sentence() {
        let kinds = vec!["vault".to_string()];
        assert!(sentences("Dee", "build", "acme/app", false, &kinds).is_empty());
        let repo = sentences("Dee", "build", "acme/app", true, &kinds);
        assert_eq!(repo.len(), 1);
        assert!(repo[0].contains("acme/app") && repo[0].contains("Dee"), "{repo:?}");
        let kind = sentences("Dee", "Vault", "", false, &kinds);
        assert_eq!(kind.len(), 1);
        assert!(kind[0].contains("\"vault\""), "{kind:?}");
        assert_eq!(sentences("Dee", "vault", "acme/app", true, &kinds).len(), 2);
    }

    #[test]
    fn the_refusal_names_the_repository_and_the_setting_to_change() {
        let text = refusal("acme", "app");
        assert!(text.contains("acme/app") && text.contains("Privacy level") && text.contains("limited"), "{text}");
    }

    #[test]
    fn a_task_with_no_repository_never_names_one() {
        assert!(sentences("Dee", "build", "", true, &[]).is_empty());
    }
}
