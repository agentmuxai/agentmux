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
}
