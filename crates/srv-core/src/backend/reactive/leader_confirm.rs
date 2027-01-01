// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who may release a message that is waiting on the person (`TIER=sensitive`, `ESCALATE=required`): the one rule, in one place.
//!
//! A message whose sender was not proven, and that asks for something sensitive, waits. Its first reader is the receiving agent's
//! lead, who may confirm it, dismiss it or pass it to the person. A confirm is allowed only when every one of these holds, and no
//! other input can make it so:
//!
//! - the caller is the lead of the agent the message waits on, and is not the message's sender;
//! - no check srv made of the message failed, whatever its label says: the label is one word for all the checks. When it is
//!   not known which failed, the person decides;
//! - the sender's trust is one of the two that mean "nothing was checked" (`self-declared`, `network-claimed`): any proven or failed
//!   label, another person's agent included, keeps the message with the person;
//! - srv matched the sender to a record it holds itself (a drone's run, a running agent, a task);
//! - the message asks for none of the things the person keeps: a release, a deploy, spending, deleting a secret, a credential value.
//!
//! A trust label this code does not know is refused, so a label added later is kept with the person until it is named here.

use super::types::FailedChecks;

/// The trust labels whose message a lead may confirm: nothing about the sender was checked, so what the lead checks is srv's own
/// record of the sender, not the message.
pub const CONFIRMABLE_TRUST: [&str; 2] = ["self-declared", "network-claimed"];

/// What a waiting message is, as far as the decision reads it. Every field is a fact srv holds; none is read from the body.
#[derive(Debug, Clone, Copy)]
pub struct Waiting<'a> {
    /// The `TRUST=` label the message was delivered with.
    pub trust: &'a str,
    /// The checks of it that failed; `None` when that is not known (recorded before they were kept, or unreadable).
    pub failed: Option<FailedChecks>,
    /// The sensitive action the message declares (its Jekt v2 `sensitive_action`), if any.
    pub action: Option<&'a str>,
    /// The words ask for a credential value (the keyword scan, run by the caller).
    pub asks_credential: bool,
    /// srv matched the named sender to a record of its own.
    pub sender_matched: bool,
}

/// Who is acting, against the message's agents.
#[derive(Debug, Clone, Copy)]
pub struct Parties {
    /// The caller is the lead of the agent the message waits on.
    pub caller_is_lead: bool,
    /// The caller is the message's sender.
    pub caller_is_sender: bool,
    /// The lead is the message's sender (an agent does not confirm its own message).
    pub lead_is_sender: bool,
}

/// Why a confirm is refused. Each is a sentence the lead is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The caller is not the lead of the agent the message waits on.
    NotTheLead,
    /// The message is the lead's own (the lead, or the caller, is its sender).
    OwnMessage,
    /// These checks of the message failed.
    CheckFailed(FailedChecks),
    /// Which checks of the message failed is not known.
    ChecksUnknown,
    /// Another person's agent, a sender that was proven, or one whose check failed: the person's to decide.
    PersonKeeps,
    /// The message asks for a release, a deploy, spending, deleting a secret or a credential value.
    SensitiveClass,
    /// srv has no record of the sender to check it against.
    NoRecord,
}

impl Refused {
    /// The sentence for the lead.
    pub fn say(self) -> String {
        let why = match self {
            Refused::CheckFailed(failed) => {
                return format!("a check of this message failed ({}): only the person can confirm it. Dismiss it, or pass it to the person", failed.say());
            }
            Refused::ChecksUnknown => "AgentMux did not keep whether a check of this message failed: only the person can confirm it. Dismiss it, or pass it to the person",
            Refused::NotTheLead => "only the lead of the agent this message waits on can confirm it",
            Refused::OwnMessage => "an agent does not confirm its own message: dismiss it, or pass it to the person",
            Refused::PersonKeeps => "this sender was proven, or failed a check, or is another person's agent: only the person can confirm it. Dismiss it, or pass it to the person",
            Refused::SensitiveClass => "this asks for a release, a deploy, spending money, deleting a secret or a credential: only the person can confirm it. Dismiss it, or pass it to the person",
            Refused::NoRecord => "srv has no record of this sender to check it against: dismiss it, or pass it to the person",
        };
        why.to_string()
    }
}

/// Whether the sensitive action word names one of the classes the person keeps. Any word at all counts, known or not: the declaration
/// of an action is itself the request for one, and a word added later is kept with the person until it is judged here.
fn names_an_action(action: Option<&str>) -> bool {
    action.is_some_and(|word| !word.trim().is_empty())
}

/// Whether `caller` may confirm `message`. `Ok` only when every rule of the module holds; the first that fails is the refusal.
pub fn may_confirm(message: &Waiting<'_>, who: &Parties) -> Result<(), Refused> {
    if !who.caller_is_lead {
        return Err(Refused::NotTheLead);
    }
    // TRUST-38: A lead cannot confirm its own message.
    if who.caller_is_sender || who.lead_is_sender {
        return Err(Refused::OwnMessage);
    }
    // TRUST-42: A lead cannot confirm a message when a check of it failed, or when it is not known whether one did.
    if let Some(failed) = message.failed.filter(|failed| failed.any()) {
        return Err(Refused::CheckFailed(failed));
    }
    // TRUST-37: A lead cannot confirm a message whose label is proven, failed or another person's.
    if !CONFIRMABLE_TRUST.contains(&message.trust) {
        return Err(Refused::PersonKeeps);
    }
    if message.failed.is_none() {
        return Err(Refused::ChecksUnknown);
    }
    // TRUST-39: A lead cannot confirm a message that declares a release, a deployment, spending or deleting a secret.
    if names_an_action(message.action) || message.asks_credential {
        return Err(Refused::SensitiveClass);
    }
    // TRUST-40: A lead cannot confirm a message whose sender AgentMux has no record of.
    if !message.sender_matched {
        return Err(Refused::NoRecord);
    }
    Ok(())
}

/// Whether two agent names are the same agent: equal in lower case, the host part of a `Name@host` form ignored on either side. A
/// name that is empty is no agent, so it is never the same as anything.
///
/// For the direction of refusal only (`caller_is_sender`, `lead_is_sender`: a doubt makes a confirm refused). Never use it to establish
/// that the caller is the lead: that comes from srv's seat data, by agent id or uid, because the name match ignores the host.
pub fn same_agent(a: &str, b: &str) -> bool {
    let bare = |name: &str| name.split('@').next().unwrap_or("").trim().to_lowercase();
    let (a, b) = (bare(a), bare(b));
    !a.is_empty() && a == b
}

#[cfg(test)]
#[path = "leader_confirm_tests.rs"]
mod tests;

#[cfg(kani)]
#[path = "leader_confirm_proofs.rs"]
mod proofs;
