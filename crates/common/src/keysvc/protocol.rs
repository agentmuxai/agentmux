// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the server and the key service say to each other over the pipe: one request and one answer per connection, each a
//! JSON object behind a four-byte length. The messages never print a key: their `Debug` hides it, and a frame is capped,
//! so a damaged or hostile length cannot ask for a huge read.

use serde::{Deserialize, Serialize};

/// The pipe the service listens on.
pub const PIPE_NAME: &str = r"\\.\pipe\agentmux-vault-key";
/// The rights a program opens the pipe with: the ones the service's access list gives every signed-in user. Generic write
/// is not among them, because it includes the right to make another instance of the pipe, which the list withholds.
pub const CLIENT_ACCESS: u32 = 0x0012_019b;
/// The one account the service keeps in version 1: every other secret is sealed with the Vault key.
pub const ACCOUNT: &str = "vault-key";
/// The most a frame's payload can be.
pub const MAX_FRAME: usize = 8192;

/// Whether `account` is one the service keeps.
pub fn valid_account(account: &str) -> bool {
    account == ACCOUNT
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// Whether the service is up, which version it is, and what wraps this user's key.
    Status {},
    /// The user's key.
    Get { account: String },
    /// From the launcher: this process, which it started suspended, is the server to give the key to. Only the launcher
    /// the service has checked may ask, and only for its own child.
    Register { pid: u32 },
    /// Keep a key for the user (wrapped by the service).
    Put { account: String, value: String },
    Delete { account: String },
    /// A newer service program to take: its path, which the service copies itself before it checks anything.
    Update { path: String },
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Request::Status {} => write!(f, "Status"),
            Request::Register { pid } => write!(f, "Register({pid})"),
            Request::Get { account } => write!(f, "Get({account})"),
            Request::Put { account, .. } => write!(f, "Put({account}, [secret])"),
            Request::Delete { account } => write!(f, "Delete({account})"),
            Request::Update { .. } => write!(f, "Update"),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Response {
    Status {
        version: String,
        /// The version below which no server is given a key.
        floor: String,
        /// Whether this user has a key kept, and with the security chip.
        kept: bool,
        tpm: bool,
    },
    Value { value: String },
    Done,
    /// The caller was turned away: the name of the rule, never more.
    Refused { rule: String },
    Error { message: String },
}

impl std::fmt::Debug for Response {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Response::Status { version, floor, kept, tpm } => write!(f, "Status({version}, floor {floor}, kept {kept}, tpm {tpm})"),
            Response::Value { .. } => write!(f, "Value([secret])"),
            Response::Done => write!(f, "Done"),
            Response::Refused { rule } => write!(f, "Refused({rule})"),
            Response::Error { message } => write!(f, "Error({message})"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    /// More bytes are needed: this many in all.
    Short(usize),
    TooBig(usize),
    /// The payload is not a message of this protocol.
    Malformed,
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::Short(n) => write!(f, "the message is not all there yet ({n} bytes are needed)"),
            FrameError::TooBig(n) => write!(f, "the message says it is {n} bytes, more than the key service takes"),
            FrameError::Malformed => write!(f, "the message is not one the key service knows"),
        }
    }
}

impl std::error::Error for FrameError {}

/// A message as a frame: its length in four bytes (little-endian), then its JSON.
pub fn encode<T: Serialize>(message: &T) -> Result<Vec<u8>, FrameError> {
    let payload = serde_json::to_vec(message).map_err(|_| FrameError::Malformed)?;
    if payload.len() > MAX_FRAME {
        return Err(FrameError::TooBig(payload.len()));
    }
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// The size a frame says its payload is, from its first four bytes; refused when it is over the cap, before any of it is read.
pub fn payload_len(head: [u8; 4]) -> Result<usize, FrameError> {
    let n = u32::from_le_bytes(head) as usize;
    if n > MAX_FRAME {
        return Err(FrameError::TooBig(n));
    }
    Ok(n)
}

/// One message from the front of `bytes`, and how many bytes it took. Bytes after it are left alone.
pub fn decode<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<(T, usize), FrameError> {
    let Some(head) = bytes.get(..4) else { return Err(FrameError::Short(4)) };
    let n = payload_len([head[0], head[1], head[2], head[3]])?;
    let Some(payload) = bytes.get(4..4 + n) else { return Err(FrameError::Short(4 + n)) };
    serde_json::from_slice(payload).map(|m| (m, 4 + n)).map_err(|_| FrameError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_and_an_answer_read_back_as_written() {
        for r in [Request::Status {}, Request::Register { pid: 4242 }, Request::Get { account: ACCOUNT.into() }, Request::Put { account: ACCOUNT.into(), value: "k".into() }, Request::Delete { account: ACCOUNT.into() }, Request::Update { path: "C:/x.exe".into() }] {
            let frame = encode(&r).unwrap();
            assert_eq!(decode::<Request>(&frame).unwrap(), (r, frame.len()));
        }
        let a = Response::Status { version: "0.60.83.0".into(), floor: "0.60.0.0".into(), kept: true, tpm: false };
        assert_eq!(decode::<Response>(&encode(&a).unwrap()).unwrap().0, a);
    }

    #[test]
    fn a_frame_that_is_cut_short_says_how_many_bytes_it_needs() {
        let frame = encode(&Request::Status {}).unwrap();
        assert_eq!(decode::<Request>(&frame[..2]), Err(FrameError::Short(4)));
        assert_eq!(decode::<Request>(&frame[..frame.len() - 1]), Err(FrameError::Short(frame.len())));
    }

    #[test]
    fn a_length_over_the_cap_is_refused_before_anything_is_read() {
        let mut head = ((MAX_FRAME + 1) as u32).to_le_bytes().to_vec();
        head.extend_from_slice(b"{}");
        assert_eq!(decode::<Request>(&head), Err(FrameError::TooBig(MAX_FRAME + 1)));
        assert_eq!(payload_len(u32::MAX.to_le_bytes()), Err(FrameError::TooBig(u32::MAX as usize)));
        assert!(encode(&Request::Update { path: "x".repeat(MAX_FRAME) }).is_err());
    }

    #[test]
    fn a_message_of_another_shape_is_malformed() {
        let wrap = |json: &str| {
            let mut v = (json.len() as u32).to_le_bytes().to_vec();
            v.extend_from_slice(json.as_bytes());
            v
        };
        for bad in [r#"{"op":"register"}"#, r#"{"op":"register","pid":-1}"#, r#"{"op":"register","pid":1,"extra":1}"#, r#"{"op":"nope"}"#, r#"{"op":"get"}"#, r#"{"op":"status","extra":1}"#, "not json", "[]"] {
            assert_eq!(decode::<Request>(&wrap(bad)), Err(FrameError::Malformed), "{bad}");
        }
    }

    #[test]
    fn a_key_is_never_in_a_debug_line_and_only_one_account_is_kept() {
        let put = Request::Put { account: ACCOUNT.into(), value: "the-key-1234".into() };
        let answer = Response::Value { value: "the-key-1234".into() };
        assert!(!format!("{put:?} {answer:?}").contains("the-key-1234"));
        assert!(valid_account("vault-key"));
        assert!(!valid_account("other") && !valid_account("") && !valid_account("Vault-Key"));
    }
}
