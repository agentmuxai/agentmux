// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who this machine is when it pairs (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 3.1): the person id a peer sees.

use sha2::{Digest, Sha256};

/// The person id of a signed-in account: `acct:` and the first 16 hex characters of SHA-256 of `agentmux-person-v1` and the account's id, so the
/// raw account id is not shown to a peer, and every install of one account has the same one.
pub fn account_person_id(account_id: &str) -> String {
    let digest = Sha256::digest([b"agentmux-person-v1".as_slice(), account_id.as_bytes()].concat());
    format!("acct:{}", &hex::encode(digest)[..16])
}

/// A person id for a machine that is not signed in: `loc:` and 128 random bits, made once, the first time the machine pairs.
pub fn new_local_person_id() -> String {
    format!("loc:{}", hex::encode(crate::backend::viewer::pairing::random_bytes::<16>()))
}

/// Whether `id` is a person id this build knows (`acct:` or `loc:` and lower-case hex).
pub fn valid(id: &str) -> bool {
    crate::backend::storage::people::valid_person_id(id)
}

/// The id two machines paired as "my own" both keep: the smaller of the two, so one person has one id.
pub fn adopted(mine: &str, theirs: &str) -> String {
    if theirs < mine { theirs.to_string() } else { mine.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_has_one_person_id_that_does_not_show_the_account() {
        let id = account_person_id("sub-1234");
        assert!(id.starts_with("acct:") && id.len() == "acct:".len() + 16, "{id}");
        assert!(valid(&id));
        assert_eq!(id, account_person_id("sub-1234"));
        assert_ne!(id, account_person_id("sub-1235"));
        assert!(!id.contains("1234"));
    }

    #[test]
    fn a_local_person_id_is_random_and_valid() {
        let (a, b) = (new_local_person_id(), new_local_person_id());
        assert!(valid(&a) && a.starts_with("loc:"));
        assert_ne!(a, b);
    }

    #[test]
    fn two_own_machines_keep_the_smaller_id() {
        assert_eq!(adopted("loc:bbbb", "loc:aaaa"), "loc:aaaa");
        assert_eq!(adopted("loc:aaaa", "loc:bbbb"), "loc:aaaa");
        assert_eq!(adopted("acct:1111", "loc:aaaa"), "acct:1111");
    }
}
