// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whose archive it is, as far as this computer can tell, for `Agents import`.
//!
//! An archive is signed by the key of the computer that wrote it, and that key is named inside the archive itself, so a
//! signature that verifies says only that the file was signed by the key it names. It says "from one of my computers" only
//! when that key belongs to an install this computer already pins: this install's own, the install a LAN name is bound to,
//! or the install a WAN agent name is pinned to (an install's id is the hash of its key, so the key names the install
//! without trusting whoever wrote the file). Only then is the archive worded as verified; every other signed archive is
//! "from an unknown computer", and the import goes on only through the person's card (see `import`).

use agentmux_common::jekt_sign::wan_instance_id;

use crate::backend::agent_archive::SignatureState;

use super::AppState;

/// How an install came to be one this computer knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pin {
    /// This install's own key: an archive this computer wrote.
    ThisComputer,
    /// An install a pinned LAN name is bound to.
    Lan,
    /// An install a WAN agent name is pinned to.
    Wan,
    /// The install that offered the agent over the LAN and signed the offer the person decided on.
    Offer,
}

/// Where an archive comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Origin {
    /// Signed by the key of an install this computer pins. `computer` is the name its pin records, never the archive's own.
    Pinned { computer: String, how: Pin },
    /// Signed, and the signature verifies, but under a key no pin here holds: it proves nothing about who wrote it.
    Unpinned,
    Unsigned,
    /// The signature does not verify.
    Invalid,
}

/// An install this computer pins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Known {
    pub instance_id: String,
    pub computer: String,
    pub how: Pin,
}

impl Origin {
    /// Whether the archive may be worded as verified: only a pinned computer.
    pub(super) fn verified(&self) -> bool {
        matches!(self, Origin::Pinned { .. })
    }

    /// What the person, the arrival note and the answer say. "Verified" is in no other.
    pub(super) fn line(&self, claimed: &str) -> String {
        match self {
            Origin::Pinned { computer, how } => {
                let by = match how {
                    Pin::ThisComputer => "this computer wrote it",
                    Pin::Lan => "a computer on this network that this one pins",
                    Pin::Wan => "a computer of the account that this one pins",
                    Pin::Offer => "the computer that offered it and signed the offer",
                };
                format!("from {computer}, verified: {by}")
            }
            Origin::Unpinned => format!("from an unknown computer (it says {claimed:?}, but nothing here pins the key that signed it, so that is only its own claim)"),
            Origin::Unsigned => "not signed, so from an unknown computer".to_string(),
            Origin::Invalid => "its signature does not verify".to_string(),
        }
    }
}

/// The origin of an archive whose signature is `signature`, among `known` installs and those `revoked`.
pub(super) fn classify(signature: &SignatureState, known: &[Known], revoked: &dyn Fn(&str) -> bool) -> Origin {
    match signature {
        SignatureState::Unsigned => Origin::Unsigned,
        SignatureState::Invalid => Origin::Invalid,
        SignatureState::Valid { public_key } => {
            let id = wan_instance_id(public_key);
            match known.iter().find(|k| k.instance_id == id) {
                Some(k) if !revoked(&id) => Origin::Pinned { computer: k.computer.clone(), how: k.how },
                _ => Origin::Unpinned,
            }
        }
    }
}

/// The installs this computer pins: its own, the LAN names' and the WAN names'.
fn known_installs(state: &AppState) -> Vec<Known> {
    let mut known = Vec::new();
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global);
    if let Some(me) = wan.as_ref().and_then(|w| w.instance_get().ok().flatten()) {
        known.push(Known { instance_id: me.instance_id, computer: if me.host_hint.is_empty() { "this computer".to_string() } else { me.host_hint }, how: Pin::ThisComputer });
    }
    for p in state.mstore.lan_pin_installs_list().unwrap_or_default() {
        known.push(Known { instance_id: p.instance_id, computer: p.host_hint, how: Pin::Lan });
    }
    for p in wan.as_ref().and_then(|w| w.agent_instance_pins_list().ok()).unwrap_or_default() {
        known.push(Known { instance_id: p.instance_id, computer: p.host_hint, how: Pin::Wan });
    }
    known
}

/// Where the archive with `signature` comes from, by the pins here. A pin does not outlive a revocation this computer has
/// recorded for its install.
pub(super) fn of(state: &AppState, signature: &SignatureState) -> Origin {
    if !matches!(signature, SignatureState::Valid { .. }) {
        return classify(signature, &[], &|_| false);
    }
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global);
    let revoked = |id: &str| wan.as_ref().and_then(|w| w.known_instance_get(id).ok().flatten()).is_some_and(|k| k.revoked_at.is_some());
    classify(signature, &known_installs(state), &revoked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> [u8; 32] {
        [n; 32]
    }

    fn known(n: u8, computer: &str, how: Pin) -> Known {
        Known { instance_id: wan_instance_id(&key(n)), computer: computer.to_string(), how }
    }

    fn valid(n: u8) -> SignatureState {
        SignatureState::Valid { public_key: key(n) }
    }

    #[test]
    fn a_key_a_pin_here_holds_is_a_verified_computer_named_by_the_pin() {
        let pins = [known(1, "narko", Pin::Lan), known(2, "starpower", Pin::Wan)];
        assert_eq!(classify(&valid(1), &pins, &|_| false), Origin::Pinned { computer: "narko".into(), how: Pin::Lan });
        assert_eq!(classify(&valid(2), &pins, &|_| false), Origin::Pinned { computer: "starpower".into(), how: Pin::Wan });
    }

    #[test]
    fn a_valid_signature_under_a_key_no_pin_holds_is_never_verified_whatever_the_archive_says_of_itself() {
        let pins = [known(1, "narko", Pin::Lan)];
        let origin = classify(&valid(9), &pins, &|_| false);
        assert_eq!(origin, Origin::Unpinned);
        assert!(!origin.verified());
        let line = origin.line("narko");
        assert!(line.starts_with("from an unknown computer"), "{line}");
        assert!(!line.contains("verified"), "an unpinned signature is not worded as verified: {line}");
        // The name it gives itself is quoted as its claim, not stated as the origin.
        assert!(line.contains("\"narko\"") && line.contains("only its own claim"), "{line}");
    }

    #[test]
    fn a_pin_of_a_revoked_install_does_not_make_an_archive_verified() {
        let pins = [known(1, "narko", Pin::Lan)];
        let id = wan_instance_id(&key(1));
        assert_eq!(classify(&valid(1), &pins, &|i| i == id), Origin::Unpinned);
    }

    #[test]
    fn unsigned_and_invalid_archives_are_not_verified_and_say_so() {
        let pins = [known(1, "narko", Pin::Lan)];
        for (sig, word) in [(SignatureState::Unsigned, "not signed"), (SignatureState::Invalid, "does not verify")] {
            let origin = classify(&sig, &pins, &|_| false);
            assert!(!origin.verified());
            let line = origin.line("narko");
            assert!(line.contains(word), "{line}");
            assert!(!line.contains("verified:"), "{line}");
        }
    }

    #[test]
    fn only_a_pinned_origin_has_the_word_verified_in_its_line() {
        let line = Origin::Pinned { computer: "narko".into(), how: Pin::ThisComputer }.line("anything");
        assert!(line.contains("verified") && line.contains("narko"), "{line}");
        for o in [Origin::Unpinned, Origin::Unsigned, Origin::Invalid] {
            assert!(!o.line("narko").contains("verified:"), "{o:?}");
        }
    }
}
