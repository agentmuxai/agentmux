// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What each kind of LAN peer install may do on this machine
//! (`docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md` sections 3.2 and 5.2): the states and the table,
//! with no I/O. Which state an install is in is srv's to find out (`server::lan_gate`); this is what each state is
//! allowed.

use serde::{Deserialize, Serialize};

/// The state of a peer install, as this machine sees it. Every install seen on the LAN is in exactly one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PeerState {
    /// The signed-in account's directory lists it live and not revoked: my fleet. No code was needed.
    Account,
    /// Paired by code, both people said "my own machine": my fleet.
    PairedOwn,
    /// Paired by code, at least one side said "another person's": another person's agents, with strictly less power.
    PairedPerson,
    /// Pinned before pairing existed and not (yet) on the account: treated as my fleet until its grace ends.
    Legacy,
    /// Everything else, every machine just discovered included: listed and nothing else.
    Unpaired,
}

impl PeerState {
    /// The name the Swarm and the typed event show.
    pub fn label(self) -> &'static str {
        match self {
            PeerState::Account => "account",
            PeerState::PairedOwn => "paired-own",
            PeerState::PairedPerson => "paired-person",
            PeerState::Legacy => "legacy",
            PeerState::Unpaired => "unpaired",
        }
    }

    /// Whether the install counts as part of this person's own fleet: what `lan-verified` has always meant.
    pub fn is_own_fleet(self) -> bool {
        matches!(self, PeerState::Account | PeerState::PairedOwn | PeerState::Legacy)
    }
}

/// A thing a peer install can ask of this machine, or this machine of it: one row of the table of section 5.2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    /// A jekt to one of my agents (`reactive/inject`).
    Jekt,
    /// Names and status (`agent-names`, `fleet`, `agent/holding`, the agent lookup): what another machine asks of this one.
    Names,
    /// My agents asking the install who hosts an agent, which key it signs with, or what it lists: only my own fleet is asked, so a name of one of
    /// mine is never taken to another person's machine, and its answer never reaches my own fleet's caches.
    Lookup,
    /// A remote operation (`remote/op`).
    RemoteOp,
    /// Files that come with a jekt (`inject-files`).
    Files,
    /// A quiet note about an agent that has gone quiet.
    QuietNote,
    /// An urgent ask.
    UrgentAsk,
    /// A Swarm broadcast.
    Broadcast,
    /// A Vault join or share.
    Vault,
    /// Chat (the room and direct messages of the Chat spec).
    Chat,
    /// One of my agents sending to the install.
    Send,
    /// An offer to watch a computer's agents (`server::lan_viewer_offer`): only between my own computers.
    Watch,
}

/// What the table says for one state and one surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Refused, with the sentence the person and the sender's Swarm can read.
    Refuse(&'static str),
}

/// The sentence for an unpaired install.
pub const NOT_PAIRED: &str = "not paired with this machine";
/// The sentence for a surface another person's install never has.
pub const NOT_FOR_PEOPLE: &str = "another person's machine may only send messages to the agents shared with it";

/// The table of section 5.2. For `PairedPerson` a jekt, a lookup, Chat and a send are allowed here and narrowed to the
/// agents shared with that person by the caller (`server::lan_gate`), which holds the shares.
pub fn verdict(state: PeerState, surface: Surface) -> Verdict {
    use Surface::*;
    match state {
        PeerState::Account | PeerState::PairedOwn | PeerState::Legacy => Verdict::Allow,
        PeerState::PairedPerson => match surface {
            Jekt | Names | Chat | Send => Verdict::Allow,
            Lookup | RemoteOp | Files | QuietNote | UrgentAsk | Broadcast | Vault | Watch => Verdict::Refuse(NOT_FOR_PEOPLE),
        },
        PeerState::Unpaired => Verdict::Refuse(NOT_PAIRED),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Surface; 12] = [
        Surface::Jekt,
        Surface::Names,
        Surface::Lookup,
        Surface::RemoteOp,
        Surface::Files,
        Surface::QuietNote,
        Surface::UrgentAsk,
        Surface::Broadcast,
        Surface::Vault,
        Surface::Chat,
        Surface::Send,
        Surface::Watch,
    ];

    #[test]
    fn my_own_fleet_is_unchanged_on_every_surface() {
        for state in [PeerState::Account, PeerState::PairedOwn, PeerState::Legacy] {
            assert!(state.is_own_fleet());
            for surface in ALL {
                assert_eq!(verdict(state, surface), Verdict::Allow, "{state:?} {surface:?}");
            }
        }
    }

    #[test]
    fn another_persons_install_may_only_message_chat_and_be_listed() {
        for surface in [Surface::Jekt, Surface::Names, Surface::Chat, Surface::Send] {
            assert_eq!(verdict(PeerState::PairedPerson, surface), Verdict::Allow, "{surface:?}");
        }
        for surface in [Surface::Lookup, Surface::RemoteOp, Surface::Files, Surface::QuietNote, Surface::UrgentAsk, Surface::Broadcast, Surface::Vault, Surface::Watch] {
            assert_eq!(verdict(PeerState::PairedPerson, surface), Verdict::Refuse(NOT_FOR_PEOPLE), "{surface:?}");
        }
        assert!(!PeerState::PairedPerson.is_own_fleet());
    }

    #[test]
    fn an_unpaired_install_is_refused_everything_with_the_reason() {
        for surface in ALL {
            assert_eq!(verdict(PeerState::Unpaired, surface), Verdict::Refuse(NOT_PAIRED), "{surface:?}");
        }
        assert!(!PeerState::Unpaired.is_own_fleet());
    }

    #[test]
    fn the_states_have_the_names_the_swarm_shows() {
        let labels: Vec<_> = [PeerState::Account, PeerState::PairedOwn, PeerState::PairedPerson, PeerState::Legacy, PeerState::Unpaired].map(PeerState::label).to_vec();
        assert_eq!(labels, ["account", "paired-own", "paired-person", "legacy", "unpaired"]);
        assert_eq!(serde_json::to_string(&PeerState::PairedPerson).unwrap(), "\"paired-person\"");
    }
}
