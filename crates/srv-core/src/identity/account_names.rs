// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! How a person names an account: by its email.
//!
//! One email has one login per provider (`account_merge`), so an account is shown as its
//! email and named by it. There are no numbers (`·2`) to tell two logins of one address apart.
//! The one case two accounts can still share an address is one email in two organisations of a
//! provider (a personal and a Team one); a bare email then names neither, and the caller lists
//! the candidates by stable id instead.

use crate::backend::storage::identities::{is_api_key, key_name, shown_address, IdentityAccount, SecretRef};

/// The provider and (case-folded) email two accounts must share to be told apart by more than
/// their email. `None` without an email.
fn group_key(a: &IdentityAccount) -> Option<(String, String)> {
    let email = a.context.get("email")?.as_str()?.trim().to_lowercase();
    if email.is_empty() {
        return None;
    }
    let provider = match crate::backend::providers::resolve_provider_alias(&a.provider) {
        "" => a.provider.to_lowercase(),
        c => c.to_string(),
    };
    Some((provider, email))
}

/// How many of `all` share `a`'s provider and email, `a` included; 1 without an email.
fn group_size(a: &IdentityAccount, all: &[IdentityAccount]) -> usize {
    match group_key(a) {
        Some(key) => all.iter().filter(|o| group_key(o).as_ref() == Some(&key)).count(),
        None => 1,
    }
}

/// The organisation a login belongs to, while another account of the provider has the same email (a
/// personal and a Team sign-in): what tells the two apart. `None` for a lone account, and for a login
/// whose config dir names no organisation.
pub fn organization_when_shared(a: &IdentityAccount, all: &[IdentityAccount]) -> Option<String> {
    if group_size(a, all) < 2 {
        return None;
    }
    let SecretRef::OAuthConfigDir { dir } = &a.secret_ref else { return None };
    super::account_email::organization_name_from_oauth_dir(&a.provider, dir)
}

/// `label` for a person, with the organisation's name after it (`a@x.com (Acme Team)`) while
/// [`organization_when_shared`] names one; the bare label otherwise.
pub fn label_in(a: &IdentityAccount, label: &str, all: &[IdentityAccount]) -> String {
    match organization_when_shared(a, all) {
        Some(org) => format!("{label} ({org})"),
        None => label.to_string(),
    }
}

/// Whether two emails are the same: equal ignoring case and padding.
pub fn same_email(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Whether `wanted` (an id, name, display name or email, or what a key with no name is called) names `a`.
/// A bare email that more than one account in `all` carries names none of them, and so does a
/// display name or a key's label two accounts carry: the caller reports the candidates instead of taking the first.
pub fn names(a: &IdentityAccount, wanted: &str, all: &[IdentityAccount]) -> bool {
    let wanted = wanted.trim();
    let email = a.context.get("email").and_then(|e| e.as_str()).unwrap_or("");
    let shared = group_size(a, all) >= 2;
    let same_display = |o: &IdentityAccount| !o.display_name.is_empty() && o.display_name.eq_ignore_ascii_case(wanted);
    // The label a person is shown while two accounts share the email: `a@x.com (Acme Team)`.
    if !email.is_empty() && label_in(a, email.trim(), all).eq_ignore_ascii_case(wanted) && label_in(a, email.trim(), all) != email.trim() {
        return true;
    }
    // A key saved without a name is shown by its provider and the end of the key ([`key_name`]).
    let shown_as_key = |o: &IdentityAccount| is_api_key(o) && key_name(o).eq_ignore_ascii_case(wanted);
    if a.name.trim().is_empty() && a.display_name.trim().is_empty() && shown_as_key(a) {
        return all.iter().filter(|o| shown_as_key(o)).count() == 1;
    }
    // A typed address names its account only while no other account is shown by it: whoever types an address must
    // not take the name of the account whose provider reports it.
    let shown_as = |o: &IdentityAccount| shown_address(o).is_some_and(|s| s.eq_ignore_ascii_case(wanted));
    if shown_as(a) && !email.trim().eq_ignore_ascii_case(wanted) {
        return all.iter().filter(|o| shown_as(o)).count() == 1;
    }
    let bare_is_ambiguous = (shared && !email.is_empty() && email.trim().eq_ignore_ascii_case(wanted))
        || (same_display(a) && all.iter().filter(|o| same_display(o)).count() >= 2);
    !bare_is_ambiguous
        && [a.id.as_str(), a.name.as_str(), a.display_name.as_str(), email.trim()]
            .into_iter()
            .any(|l| !l.is_empty() && l.eq_ignore_ascii_case(wanted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::identities::SecretRef;

    fn acct(id: &str, email: &str) -> IdentityAccount {
        IdentityAccount {
            id: id.into(),
            name: "claude-oauth".into(),
            provider: "claude".into(),
            kind: "oauth".into(),
            display_name: String::new(),
            secret_ref: SecretRef::OAuthConfigDir { dir: format!("/d/{id}") },
            context: serde_json::json!({ "email": email }),
            status: "valid".into(),
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn an_account_is_named_by_id_or_email_ignoring_case() {
        let all = [acct("a", "Me@Example.com"), acct("b", "other@example.com")];
        assert!(names(&all[0], "me@example.com", &all));
        assert!(names(&all[0], " ME@EXAMPLE.COM ", &all));
        assert!(names(&all[0], "a", &all));
        assert!(!names(&all[1], "me@example.com", &all));
    }

    #[test]
    fn a_bare_email_two_accounts_share_names_neither() {
        let all = [acct("a", "me@example.com"), acct("b", "ME@example.com")];
        assert!(!names(&all[0], "me@example.com", &all));
        assert!(!names(&all[1], "me@example.com", &all));
        assert!(names(&all[1], "b", &all), "an id still names its own account");
    }

    #[test]
    fn a_typed_address_names_its_account_only_while_no_other_is_shown_by_it() {
        let typed = |id: &str, address: &str| {
            let mut a = acct(id, "");
            a.context = serde_json::json!({ "typed_email": { "address": address, "by": "agent-x" } });
            a
        };
        let all = [typed("k", "Me@example.com"), acct("b", "other@example.com")];
        assert!(names(&all[0], "me@example.com", &all));
        let all = [typed("k", "me@example.com"), acct("b", "me@example.com")];
        assert!(!names(&all[0], "me@example.com", &all), "typing an address does not take the name");
        assert!(names(&all[1], "me@example.com", &all), "the account that reports it keeps it");
        let all = [typed("k", "me@example.com"), typed("m", "me@example.com")];
        assert!(!names(&all[0], "me@example.com", &all));
        assert!(!names(&all[1], "me@example.com", &all));
    }

    #[test]
    fn a_key_with_no_name_is_named_by_what_it_is_shown_as() {
        let key = |id: &str, tail: &str| {
            let mut a = acct(id, "");
            a.name = String::new();
            a.provider = "anthropic".into();
            a.kind = "api_key".into();
            a.secret_ref = SecretRef::Env { env_var: "K".into() };
            a.context = serde_json::json!({ "masked_tail": tail });
            a
        };
        let all = [key("a", "\u{2026}wxyz"), key("b", "\u{2026}abcd")];
        assert!(names(&all[0], "anthropic \u{2026}WXYZ", &all));
        assert!(!names(&all[1], "Anthropic \u{2026}wxyz", &all));
        let all = [key("a", "\u{2026}wxyz"), key("b", "\u{2026}wxyz")];
        assert!(!names(&all[0], "Anthropic \u{2026}wxyz", &all), "two shown alike: neither is named");
        assert!(names(&all[0], "a", &all));
    }

    #[test]
    fn a_number_names_nothing() {
        let all = [acct("a", "me@example.com"), acct("b", "other@example.com")];
        assert!(!names(&all[0], "me@example.com \u{b7}1", &all));
        assert!(!names(&all[0], "me@example.com 1", &all));
    }

    #[test]
    fn two_accounts_of_one_email_are_told_apart_by_their_organisation() {
        let dir = |org: &str| {
            let d = tempfile::tempdir().unwrap();
            std::fs::write(d.path().join(".claude.json"), format!(r#"{{"oauthAccount":{{"emailAddress":"me@x.com","organizationName":"{org}"}}}}"#)).unwrap();
            d
        };
        let (personal, team) = (dir("Personal"), dir("Acme Team"));
        let mut a = acct("a", "me@x.com");
        a.secret_ref = SecretRef::OAuthConfigDir { dir: personal.path().to_str().unwrap().into() };
        let mut b = acct("b", "me@x.com");
        b.secret_ref = SecretRef::OAuthConfigDir { dir: team.path().to_str().unwrap().into() };
        let all = [a, b];
        assert_eq!(label_in(&all[1], "me@x.com", &all), "me@x.com (Acme Team)");
        assert!(names(&all[1], "me@x.com (acme team)", &all));
        assert!(!names(&all[0], "me@x.com (acme team)", &all));
        assert!(!names(&all[1], "me@x.com", &all), "the bare email is ambiguous");
    }

    #[test]
    fn a_lone_account_is_shown_as_its_bare_email() {
        let all = [acct("a", "me@x.com")];
        assert_eq!(label_in(&all[0], "me@x.com", &all), "me@x.com");
    }

    #[test]
    fn same_email_ignores_case_and_padding() {
        assert!(same_email(" Me@X.com", "me@x.com "));
        assert!(!same_email("me@x.com", "you@x.com"));
    }
}
