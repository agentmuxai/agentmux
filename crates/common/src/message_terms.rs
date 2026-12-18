// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! What a sending agent asked of a message beyond its words (Jekt v2 draft, section 7.5), carried on an inject request.

use serde::{Deserialize, Serialize};

/// What a sending agent asked of a message beyond its words (Jekt v2 draft, section 7.5): the sender's srv fills what is left
/// out and refuses what the draft does not allow (`jekt_v2::settle`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageTerms {
    /// `work`, `question`, `info`, `status` or `result`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Seconds from sending by which a reply is wanted; only with `reply: "required"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_within: Option<u64>,
    /// Seconds from sending after which the message must not be delivered; at most seven days.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in: Option<u64>,
    /// The task the message is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The thread the message belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// A message the person typed to the sending agent, named by the time its header carried (draft 8.3): the sender's machine
    /// turns it into a signed quote of the person's exact words. The agent names the message, never the words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_of: Option<String>,
    /// The `MSGID` of a message that was delivered to the sending agent and that this one is sent on the strength of (Jekt 2.2,
    /// section 4.1): the sender's machine makes a signed link from its own record of that delivery. The agent names the message,
    /// never the link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act_on: Option<String>,
    /// A sensitive action this message asks for (the `sensitive_action` argument of the `Message` tool; `action` there is the tool's own): `release`, `deploy`, `spend` or `delete_secret` (Jekt 2.2, section 6). Such a
    /// message goes only with the person's own words behind it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}
