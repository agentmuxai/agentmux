// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! One login per email per provider: which logins of one account are copies.
//!
//! Signing in to an account again used to mint a second login slot beside the first, and two slots
//! of one account share a refresh token, so using one signs the other out. This module plans the
//! merge; `server::account_episodes::merge` carries it out.
//!
//! Logins are one account when the provider says so: the same provider account and organisation
//! ([`identity_key_from_oauth_dir`]). A login whose config dir doesn't say (no `.claude.json`
//! yet) joins the one account of its email, when there is exactly one. One email in two
//! organisations (a personal and a Team one) is two real accounts with separate quotas and is
//! never merged.

use std::collections::HashMap;

use crate::backend::storage::identities::{IdentityAccount, SecretRef};

/// One account's logins: the one kept and the copies to remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merge {
    pub keep: String,
    pub drop: Vec<String>,
}

fn email_of(a: &IdentityAccount) -> Option<String> {
    let email = a.context.get("email")?.as_str()?.trim().to_lowercase();
    (!email.is_empty()).then_some(email)
}

fn provider_of(a: &IdentityAccount) -> String {
    match crate::backend::providers::resolve_provider_alias(&a.provider) {
        "" => a.provider.to_lowercase(),
        c => c.to_string(),
    }
}

/// The logins to merge. `key_of` is the provider's own id of the account and organisation a login
/// is signed in as (`None`: its config dir doesn't say), `is_valid` whether it holds a working
/// sign-in. Only OAuth logins in a config dir are looked at.
///
/// The one kept holds a valid sign-in, the newest if several do, so a valid credential is never
/// the one removed while another login of the account could not run. With none valid, the newest.
pub fn plan(accounts: &[IdentityAccount], key_of: impl Fn(&IdentityAccount) -> Option<String>, is_valid: impl Fn(&IdentityAccount) -> bool) -> Vec<Merge> {
    // Only an email carried by two or more logins can hold a copy: the dirs of the rest aren't read.
    let mut by_email: HashMap<(String, String), Vec<&IdentityAccount>> = HashMap::new();
    for a in accounts.iter().filter(|a| a.kind == "oauth" && matches!(a.secret_ref, SecretRef::OAuthConfigDir { .. })) {
        if let Some(email) = email_of(a) {
            by_email.entry((provider_of(a), email)).or_default().push(a);
        }
    }
    let mut merges = Vec::new();
    for (_, logins) in by_email.into_iter().filter(|(_, v)| v.len() >= 2) {
        let mut accounts_of: HashMap<String, Vec<&IdentityAccount>> = HashMap::new();
        let mut unsaid: Vec<&IdentityAccount> = Vec::new();
        for a in logins {
            match key_of(a) {
                Some(key) => accounts_of.entry(key).or_default().push(a),
                None => unsaid.push(a),
            }
        }
        // A login that doesn't say whose it is joins the email's one account, or stays with the
        // other such logins when no account of this email is known.
        match accounts_of.len() {
            0 => {}
            1 => accounts_of.values_mut().for_each(|v| v.append(&mut unsaid)),
            _ => unsaid.clear(),
        }
        let mut groups: Vec<Vec<&IdentityAccount>> = accounts_of.into_values().collect();
        groups.push(unsaid);
        for group in groups.into_iter().filter(|g| g.len() >= 2) {
            let keep = group.iter().copied().max_by(|a, b| (is_valid(a), a.created_at, &b.id).cmp(&(is_valid(b), b.created_at, &a.id))).map(|a| a.id.clone());
            if let Some(keep) = keep {
                let mut drop: Vec<String> = group.iter().filter(|a| a.id != keep).map(|a| a.id.clone()).collect();
                drop.sort();
                merges.push(Merge { keep, drop });
            }
        }
    }
    merges.sort_by(|a, b| a.keep.cmp(&b.keep));
    merges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(id: &str, email: &str, created_at: i64) -> IdentityAccount {
        IdentityAccount {
            id: id.into(),
            name: "claude-oauth".into(),
            provider: "claude".into(),
            kind: "oauth".into(),
            display_name: String::new(),
            secret_ref: SecretRef::OAuthConfigDir { dir: format!("/d/{id}") },
            context: serde_json::json!({ "email": email }),
            status: "valid".into(),
            created_at,
            updated_at: created_at,
        }
    }

    /// `key_of` from a table: login id -> the provider's id of the account.
    fn keys<'a>(table: &'a [(&'a str, &'a str)]) -> impl Fn(&IdentityAccount) -> Option<String> + 'a {
        move |a| table.iter().find(|(id, _)| *id == a.id).map(|(_, k)| k.to_string())
    }

    fn valid_unless<'a>(signed_out: &'a [&'a str]) -> impl Fn(&IdentityAccount) -> bool + 'a {
        move |a| !signed_out.contains(&a.id.as_str())
    }

    #[test]
    fn two_logins_of_one_account_merge_into_the_newest_valid_one() {
        let all = [login("old", "me@x.com", 1), login("new", "Me@X.com", 2)];
        let got = plan(&all, keys(&[("old", "k1"), ("new", "k1")]), valid_unless(&[]));
        assert_eq!(got, vec![Merge { keep: "new".into(), drop: vec!["old".into()] }]);
    }

    #[test]
    fn a_valid_login_is_kept_over_a_newer_signed_out_one() {
        let all = [login("old", "me@x.com", 1), login("new", "me@x.com", 2)];
        let got = plan(&all, keys(&[("old", "k1"), ("new", "k1")]), valid_unless(&["new"]));
        assert_eq!(got, vec![Merge { keep: "old".into(), drop: vec!["new".into()] }]);
    }

    #[test]
    fn with_no_valid_login_the_newest_is_kept() {
        let all = [login("a", "me@x.com", 1), login("b", "me@x.com", 2), login("c", "me@x.com", 3)];
        let got = plan(&all, keys(&[("a", "k"), ("b", "k"), ("c", "k")]), valid_unless(&["a", "b", "c"]));
        assert_eq!(got, vec![Merge { keep: "c".into(), drop: vec!["a".into(), "b".into()] }]);
    }

    #[test]
    fn one_email_in_two_organisations_stays_two_accounts() {
        let all = [login("personal", "me@x.com", 1), login("team", "me@x.com", 2)];
        assert!(plan(&all, keys(&[("personal", "p"), ("team", "t")]), valid_unless(&[])).is_empty());
    }

    #[test]
    fn a_different_email_of_the_same_provider_is_a_separate_account() {
        let all = [login("a", "me@x.com", 1), login("b", "you@x.com", 2)];
        assert!(plan(&all, keys(&[("a", "k1"), ("b", "k2")]), valid_unless(&[])).is_empty());
    }

    #[test]
    fn a_login_that_does_not_say_whose_it_is_joins_the_emails_one_account() {
        let all = [login("known", "me@x.com", 1), login("bare", "me@x.com", 2)];
        let got = plan(&all, keys(&[("known", "k")]), valid_unless(&[]));
        assert_eq!(got, vec![Merge { keep: "bare".into(), drop: vec!["known".into()] }]);
    }

    #[test]
    fn a_login_that_does_not_say_whose_it_is_is_left_when_the_email_has_two_accounts() {
        let all = [login("p", "me@x.com", 1), login("t", "me@x.com", 2), login("bare", "me@x.com", 3)];
        assert!(plan(&all, keys(&[("p", "p"), ("t", "t")]), valid_unless(&[])).is_empty());
    }

    #[test]
    fn logins_that_say_nothing_and_share_an_email_are_one_account() {
        let all = [login("a", "me@x.com", 1), login("b", "me@x.com", 2)];
        let got = plan(&all, keys(&[]), valid_unless(&[]));
        assert_eq!(got, vec![Merge { keep: "b".into(), drop: vec!["a".into()] }]);
    }

    #[test]
    fn keys_and_other_kinds_are_not_merged() {
        let mut key = login("k", "me@x.com", 1);
        key.kind = "api_key".into();
        key.secret_ref = SecretRef::Env { env_var: "K".into() };
        let all = [key, login("a", "me@x.com", 2)];
        assert!(plan(&all, keys(&[("a", "k1")]), valid_unless(&[])).is_empty());
    }

    #[test]
    fn another_provider_with_the_same_email_is_not_a_copy() {
        let mut codex = login("c", "me@x.com", 2);
        codex.provider = "codex".into();
        let all = [login("a", "me@x.com", 1), codex];
        assert!(plan(&all, keys(&[]), valid_unless(&[])).is_empty());
    }
}
