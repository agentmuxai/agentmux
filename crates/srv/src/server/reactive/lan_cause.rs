// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Why a key shown for a name was not vouched for, as one of a short list, and what the install the name's pin is bound to says
//! about the name (`SPEC_UNVOUCHED_PIN_CHANGES_REVIEWED_BY_THE_SUPER_AGENT`, 3.3 A and B). The sentence `lan_continuity` gives
//! stays what the person reads; the cause is what a count or a review can group by. Nothing here moves a pin.

use agentmux_common::jekt_sign::WanKeyRecord;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

use super::lan_continuity::{fingerprint, REVOKED};
use super::AppState;
use crate::backend::lan::discovery::uid_refetch::HostAnswer;

/// One of the reasons a key is not vouched for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cause {
    /// The peer sent no certificate with the key.
    NoCertificate,
    /// The certificate is not valid for this name and key (does not verify, another agent, another channel, another key).
    CertificateInvalid,
    /// The certificate is older than allowed, or older than the pin it would replace.
    CertificateStale,
    /// The install that vouched is not one this computer trusts.
    InstallNotTrusted,
    /// The install that vouched is another person's machine.
    InstallOfAnotherPerson,
    /// The install that vouched is known to be revoked.
    InstallRevoked,
    /// The pin is bound to one install and another install vouched.
    BoundToOtherInstall,
    /// The pin is bound to no install yet.
    PinNotBound,
    /// The name moved off this key and a retired key is not taken back.
    KeyRetired,
    /// Anything else (the pin changed while checking, the store could not be read).
    Other,
}

impl Cause {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Cause::NoCertificate => "no_certificate",
            Cause::CertificateInvalid => "certificate_invalid",
            Cause::CertificateStale => "certificate_stale",
            Cause::InstallNotTrusted => "install_not_trusted",
            Cause::InstallOfAnotherPerson => "install_of_another_person",
            Cause::InstallRevoked => "install_revoked",
            Cause::BoundToOtherInstall => "bound_to_other_install",
            Cause::PinNotBound => "pin_not_bound",
            Cause::KeyRetired => "key_retired",
            Cause::Other => "other",
        }
    }

    /// The cause of a refusal, from the sentence `lan_continuity` gave for it. `why` is `None` when no check ran (a first key
    /// seen with no way to look into it), which reads as no certificate.
    pub(crate) fn of(why: Option<&str>, cert: Option<&WanKeyRecord>) -> Cause {
        let Some(why) = why else { return if cert.is_none() { Cause::NoCertificate } else { Cause::Other } };
        // Each sentence is told by its fixed beginning: some carry text a peer supplied (a host name) after it, which must not be
        // read as another sentence.
        let starts = |s: &str| why.starts_with(s);
        if starts("the peer sent no certificate") {
            Cause::NoCertificate
        } else if starts("the certificate is not fresh") || starts("the certificate is older than the pin") {
            Cause::CertificateStale
        } else if starts("the certificate ") {
            Cause::CertificateInvalid
        } else if why == REVOKED {
            Cause::InstallRevoked
        } else if starts("the install is another person's machine") {
            Cause::InstallOfAnotherPerson
        } else if starts("the install is not pinned") {
            Cause::InstallNotTrusted
        } else if starts("the pin is not bound to an install yet") {
            Cause::PinNotBound
        } else if starts("the pin was vouched for by the install on") {
            Cause::BoundToOtherInstall
        } else if starts("this key was retired") {
            Cause::KeyRetired
        } else {
            Cause::Other
        }
    }
}

/// What the install the pin is bound to says about the name, next to the key that was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostSays {
    /// It holds the name under the refused key.
    HoldsRefusedKey,
    /// It holds the name under the key that is pinned.
    HoldsPinnedKey,
    /// It holds the name under a third key.
    HoldsOtherKey,
    /// It answered and does not hold the name.
    NotHere,
    /// It could not be asked or did not answer.
    NoAnswer,
    /// The pin is bound to no install, or no listed peer advertises it.
    NoPeer,
}

impl HostSays {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            HostSays::HoldsRefusedKey => "holds_refused_key",
            HostSays::HoldsPinnedKey => "holds_pinned_key",
            HostSays::HoldsOtherKey => "holds_other_key",
            HostSays::NotHere => "not_here",
            HostSays::NoAnswer => "no_answer",
            HostSays::NoPeer => "no_peer",
        }
    }

    /// An answer read against the two keys: `pinned_b64` is what this computer holds, `refused_b64` the key shown.
    pub(crate) fn read(answer: &HostAnswer, pinned_b64: Option<&str>, refused_b64: &str) -> HostSays {
        match answer {
            HostAnswer::NotHere => HostSays::NotHere,
            HostAnswer::NoAnswer => HostSays::NoAnswer,
            HostAnswer::NoPeer => HostSays::NoPeer,
            HostAnswer::Key(key) => {
                let held = BASE64.encode(key);
                if held == refused_b64 {
                    HostSays::HoldsRefusedKey
                } else if pinned_b64 == Some(held.as_str()) {
                    HostSays::HoldsPinnedKey
                } else {
                    HostSays::HoldsOtherKey
                }
            }
        }
    }
}

/// A name is asked about at most this often, whatever keys it shows, so a peer that keeps changing its key cannot make this computer ask its host each time.
const ASK_AGAIN_AFTER_SECS: i64 = 3600;

/// Asks the install the name's pin is bound to what it says about the name, and keeps the answer with the refusal for that key.
/// Asked once an hour per name, in the background: the message that was refused is not held up. A name whose pin is
/// bound to no install has no host to ask and is recorded as such.
pub(super) fn ask_the_host(state: &AppState, agent: &str, refused_key_b64: &str) {
    let now = agentmux_common::time::now_secs();
    if !super::lan_refusals::host_asked_due(agent, refused_key_b64, now, ASK_AGAIN_AFTER_SECS) {
        return;
    }
    let pinned = state.mstore.lan_peer_pubkey_pin_since(agent).ok().flatten().map(|(k, _)| k);
    let bound = state.mstore.lan_pin_installed(agent).ok().flatten();
    let (state, agent, refused) = (state.clone(), agent.to_string(), refused_key_b64.to_string());
    tokio::spawn(async move {
        let says = match bound {
            None => HostSays::NoPeer,
            Some(install) => {
                let answer = state.lan_discovery.ask_install_about(&install.instance_id, &agent, &state.local_http_client).await;
                HostSays::read(&answer, pinned.as_deref(), &refused)
            }
        };
        tracing::info!(agent_id = %agent, host_says = says.as_str(), pinned = ?pinned.as_deref().map(fingerprint), "LAN refusal: what the pinned install says about the name");
        super::lan_refusals::set_host_says(&agent, &refused, says);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_sentence_lan_continuity_gives_reads_as_its_cause() {
        let cases = [
            (None, Cause::NoCertificate),
            (Some("the peer sent no certificate for the key"), Cause::NoCertificate),
            (Some("the certificate does not verify"), Cause::CertificateInvalid),
            (Some("the certificate names another agent"), Cause::CertificateInvalid),
            (Some("the certificate is not for a LAN key"), Cause::CertificateInvalid),
            (Some("the certificate is for another key"), Cause::CertificateInvalid),
            (Some("the certificate is not fresh"), Cause::CertificateStale),
            (Some("the certificate is older than the pin it would replace"), Cause::CertificateStale),
            (Some("the install is revoked"), Cause::InstallRevoked),
            (Some("the install is another person's machine: it does not vouch for my own agents"), Cause::InstallOfAnotherPerson),
            (Some("the install is not pinned here, not paired and not listed by the account's directory as a live install"), Cause::InstallNotTrusted),
            (Some("the install is not pinned here: the directory could not be asked"), Cause::InstallNotTrusted),
            (Some("the pin is not bound to an install yet: it binds when the agent next sends a message"), Cause::PinNotBound),
            (Some("the pin was vouched for by the install on another host and only that install can move it"), Cause::BoundToOtherInstall),
            (Some("this key was retired on 2026-12-01 by automatic: the name moved to another key"), Cause::KeyRetired),
            (Some("the pin changed while the key was being checked; it was not moved"), Cause::Other),
            (Some("the pin was vouched for by the install on the certificate is not fresh and only that install, or one it handed over to, can move it"), Cause::BoundToOtherInstall),
        ];
        for (why, want) in cases {
            assert_eq!(Cause::of(why, None), want, "{why:?}");
        }
    }

    #[test]
    fn the_hosts_answer_is_read_against_the_pinned_and_the_refused_key() {
        let (pinned, refused, third) = (BASE64.encode([1u8; 32]), BASE64.encode([2u8; 32]), vec![3u8; 32]);
        let read = |a: HostAnswer| HostSays::read(&a, Some(&pinned), &refused);
        assert_eq!(read(HostAnswer::Key(vec![2u8; 32])), HostSays::HoldsRefusedKey);
        assert_eq!(read(HostAnswer::Key(vec![1u8; 32])), HostSays::HoldsPinnedKey);
        assert_eq!(read(HostAnswer::Key(third)), HostSays::HoldsOtherKey);
        assert_eq!(read(HostAnswer::NotHere), HostSays::NotHere);
        assert_eq!(read(HostAnswer::NoAnswer), HostSays::NoAnswer);
        assert_eq!(read(HostAnswer::NoPeer), HostSays::NoPeer);
    }
}
