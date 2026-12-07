// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The rules of Chat that do not touch the store: ids, the text of a message, the limits, and the errors a person is
//! shown.

use super::types::{ChatPrincipal, ChatPrincipalKind};

/// A message's text, at most this many bytes (spec 4.4).
pub const MAX_BODY_BYTES: usize = 8 * 1024;
/// The most members one conversation has in v1 (spec 4.4).
pub const MAX_MEMBERS: usize = 200;
/// A channel's or group's name, and a topic, in characters.
pub const MAX_NAME_CHARS: usize = 80;
pub const MAX_TOPIC_CHARS: usize = 200;
/// A reaction's emoji, in characters (a ZWJ sequence is several).
pub const MAX_EMOJI_CHARS: usize = 16;
/// The most attachments on one message.
pub const MAX_ATTACHMENTS: usize = 10;

/// Why a Chat call was refused. The text is what the person (or the agent's tool) is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatError {
    NotFound(String),
    /// The caller is not in the conversation (or may not see it).
    NotMember,
    /// The caller may not do this to this conversation, message or member.
    Forbidden(String),
    /// The input is wrong (empty, too long, unknown kind).
    Invalid(String),
    /// The text looks like it holds a credential or a dangerous command: not stored (spec 4.4).
    Sensitive,
    /// The store failed.
    Store(String),
}

impl std::fmt::Display for ChatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(what) => write!(f, "{what} was not found"),
            Self::NotMember => write!(f, "you are not a member of that conversation"),
            Self::Forbidden(why) | Self::Invalid(why) => write!(f, "{why}"),
            Self::Sensitive => write!(
                f,
                "this message looks like it holds a credential or a dangerous command, so it was not sent: put secrets in the Vault, and tell the person what to run instead"
            ),
            Self::Store(e) => write!(f, "the chat store failed: {e}"),
        }
    }
}

impl std::error::Error for ChatError {}

impl From<rusqlite::Error> for ChatError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(e.to_string())
    }
}

/// The local person: who this AgentMux's own window is. The one person until several people on a LAN have ids of
/// their own (task #2848), which replaces this in one place.
pub fn local_person() -> ChatPrincipal {
    ChatPrincipal { kind: ChatPrincipalKind::Person, id: "local".to_string(), name: "You".to_string() }
}

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A new message or conversation id: a ULID (48 bits of milliseconds, 80 random), so ids sort by time and the same
/// text is never written twice by chance.
pub fn new_message_id() -> String {
    let ms = chrono::Utc::now().timestamp_millis().max(0) as u128;
    let random = uuid::Uuid::new_v4().as_u128() & ((1u128 << 80) - 1);
    let mut n = (ms << 80) | random;
    let mut out = [b'0'; 26];
    for slot in out.iter_mut().rev() {
        *slot = CROCKFORD[(n & 31) as usize];
        n >>= 5;
    }
    String::from_utf8(out.to_vec()).unwrap_or_default()
}

/// A message's text as it is stored: control characters other than line breaks and tabs become spaces, surrounding
/// blank space goes, and what is left must be there, within the limit, and free of a credential or a dangerous command.
pub fn clean_body(text: &str) -> Result<String, ChatError> {
    let cleaned: String = text.chars().map(|c| if c.is_control() && c != '\n' && c != '\t' { ' ' } else { c }).collect();
    let body = cleaned.trim().to_string();
    if body.is_empty() {
        return Err(ChatError::Invalid("a message needs some text".to_string()));
    }
    if body.len() > MAX_BODY_BYTES {
        return Err(ChatError::Invalid(format!("a message is at most {} kB of text", MAX_BODY_BYTES / 1024)));
    }
    if crate::backend::reactive::sanitize::is_sensitive_message(&body) {
        return Err(ChatError::Sensitive);
    }
    Ok(body)
}

/// A name or topic: one line, trimmed, within `max` characters.
pub fn clean_line(text: &str, max: usize, what: &str) -> Result<String, ChatError> {
    let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > max {
        return Err(ChatError::Invalid(format!("{what} is at most {max} characters")));
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_26_characters_and_sort_by_time() {
        let a = new_message_id();
        std::thread::sleep(std::time::Duration::from_millis(3));
        let b = new_message_id();
        assert_eq!(a.len(), 26);
        assert!(a < b, "{a} {b}");
        assert!(a.bytes().all(|c| CROCKFORD.contains(&c)));
    }

    #[test]
    fn a_body_is_cleaned_and_limited() {
        assert_eq!(clean_body("  hi\u{7} there \n").unwrap(), "hi  there");
        assert_eq!(clean_body("   ").unwrap_err(), ChatError::Invalid("a message needs some text".to_string()));
        assert!(matches!(clean_body(&"x".repeat(MAX_BODY_BYTES + 1)), Err(ChatError::Invalid(_))));
        assert_eq!(clean_body(&"x".repeat(MAX_BODY_BYTES)).unwrap().len(), MAX_BODY_BYTES);
    }

    #[test]
    fn a_body_with_a_credential_or_a_dangerous_command_is_refused() {
        assert_eq!(clean_body("my password is hunter2").unwrap_err(), ChatError::Sensitive);
        assert_eq!(clean_body("just run rm -rf /").unwrap_err(), ChatError::Sensitive);
        assert!(clean_body("the build is green").is_ok());
    }

    #[test]
    fn a_line_is_one_line() {
        assert_eq!(clean_line("  the\n team ", 20, "a name").unwrap(), "the team");
        assert!(clean_line(&"x".repeat(81), 80, "a name").is_err());
    }

    #[test]
    fn a_principal_is_keyed_by_kind_and_id() {
        assert_eq!(local_person().key(), "person:local");
        let a = ChatPrincipal { kind: ChatPrincipalKind::Agent, id: "jory".into(), name: "Jory".into() };
        assert_eq!(a.key(), "agent:jory");
    }
}
