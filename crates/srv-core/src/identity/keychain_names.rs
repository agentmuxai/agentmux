// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The OS keychain account names, qualified by channel.

use super::secret_store::account_key;

/// The keychain account name for an identity-account id in `channel`: [`account_key`] unchanged for `stable` and the
/// headless service, which keep the names they have always had, and qualified by the channel for any other, so two
/// channels on one machine never read or write one keychain item. Only the keychain is qualified: the file store's folder
/// is already the channel's own, and an account's stored pointer stays `acct:<id>`. The MuxBus sign-in tokens are the
/// exception: their id already names the channel (`muxbus:channel:<ch>`), so they are not qualified a second time and
/// keep the names they have today.
pub(super) fn keychain_account_in(account_id: &str, channel: &str) -> String {
    let key = account_key(account_id);
    if account_id.starts_with("muxbus:") {
        return key;
    }
    agentmux_common::data_paths::keychain_name(&key, channel)
}

/// [`keychain_account_in`] for this process's channel (`AGENTMUX_CHANNEL`; a bare run that has none is `stable`'s).
pub(super) fn keychain_account(account_id: &str) -> String {
    keychain_account_in(account_id, &std::env::var("AGENTMUX_CHANNEL").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_and_the_headless_service_keep_every_name_they_have_always_had() {
        for channel in ["stable", "headless", ""] {
            for id in ["vault-key", "connector-token-v1:abc", "muxbus:global", "abc123"] {
                assert_eq!(keychain_account_in(id, channel), account_key(id), "{channel:?} {id}");
            }
        }
    }

    #[test]
    fn every_other_channel_has_its_own_account_for_each_name() {
        for id in ["vault-key", "connector-token-v1:abc", "connector-client-v1:google", "abc123"] {
            let (staging, local) = (keychain_account_in(id, "staging"), keychain_account_in(id, "local-main-abc-1"));
            assert_ne!(staging, account_key(id));
            assert_ne!(staging, local);
            assert!(staging.starts_with(&account_key(id)) && staging.ends_with(":channel:staging"), "the name for {id:?} is not the old name plus the channel");
        }
    }

    #[test]
    fn a_muxbus_token_name_that_already_carries_its_channel_is_not_qualified_again() {
        for id in ["muxbus:channel:staging", "muxbus:global"] {
            assert_eq!(keychain_account_in(id, "staging"), account_key(id), "{id}");
        }
    }

    #[test]
    fn the_vault_key_of_two_channels_is_two_keychain_items() {
        let key = crate::backend::vault::seal::KEY_ID;
        let names = ["stable", "staging", "local-a-1", "local-b-1"].map(|c| keychain_account_in(key, c));
        for (i, a) in names.iter().enumerate() {
            for b in &names[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }
}
