// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who a Claude login belongs to, as far as the container's own files say.
//!
//! A container's copy of its account's login is either a plain refresh of that login (the refresh token rotated) or a
//! sign-in the container made as someone else. The account id in the container's own `.claude.json` says which only
//! when it is the host's. AgentMux does not ask Anthropic who owns a login: that would use a Claude subscription token
//! to call Anthropic's API, which its terms do not allow outside Claude Code. When the file does not name the host's
//! account, the owner is unknown and the login is left where it is.

/// What the container's login is taken to be signed in as, when it is time to write a refresh back: the id its
/// `.claude.json` names when that is the host's (the CLI keeps it). Otherwise `owner`, an owner known some other way
/// (none is asked of the provider today), and with neither, `None`: it cannot be said, so the login stays where it
/// is and is never replaced.
pub(super) fn settled_account(file_id: Option<&str>, host: &str, owner: Option<&str>) -> Option<String> {
    if !host.is_empty() && file_id == Some(host) {
        return Some(host.to_string());
    }
    owner.map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_container_that_names_the_host_account_is_taken_at_its_word_without_asking() {
        assert_eq!(settled_account(Some("host"), "host", None).as_deref(), Some("host"));
    }

    #[test]
    fn a_leftover_id_is_overruled_by_the_provider_and_never_trusted_alone() {
        // The file names an earlier account, the provider says the login is the host's: it is the host's refresh.
        assert_eq!(settled_account(Some("earlier"), "host", Some("host")).as_deref(), Some("host"));
        // The provider says it is someone else's: that is a sign-in as another account.
        assert_eq!(settled_account(Some("earlier"), "host", Some("someone")).as_deref(), Some("someone"));
        // The provider can't be asked: the leftover id alone proves nothing, so nothing is said.
        assert_eq!(settled_account(Some("earlier"), "host", None), None);
        assert_eq!(settled_account(None, "host", None), None);
        // No file at all, but the provider answers.
        assert_eq!(settled_account(None, "host", Some("host")).as_deref(), Some("host"));
        // The host's own id unknown: nothing the file says matches it.
        assert_eq!(settled_account(Some(""), "", None), None);
    }
}
