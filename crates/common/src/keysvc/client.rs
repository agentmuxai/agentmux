// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Asking the key service something: one request, one answer, over the pipe. The exchange itself works on any stream, so
//! it is tested with no pipe; [`call`] opens the real one. A caller that cannot wait puts [`call`] on its own thread.

use super::protocol::{self, FrameError, Request, Response};
use std::io::{Read, Write};

#[derive(Debug)]
pub enum ClientError {
    /// The pipe could not be opened: the service is not installed, or not running.
    Unavailable(std::io::Error),
    Io(std::io::Error),
    Frame(FrameError),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Unavailable(e) => write!(f, "the key service is not there: {e}"),
            ClientError::Io(e) => write!(f, "the key service did not answer: {e}"),
            ClientError::Frame(e) => write!(f, "the key service answered badly: {e}"),
        }
    }
}

impl std::error::Error for ClientError {}

/// Write `request` to `stream` and read the one answer.
pub fn exchange<S: Read + Write>(stream: &mut S, request: &Request) -> Result<Response, ClientError> {
    let frame = protocol::encode(request).map_err(ClientError::Frame)?;
    stream.write_all(&frame).and_then(|()| stream.flush()).map_err(ClientError::Io)?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).map_err(ClientError::Io)?;
    let n = protocol::payload_len(head).map_err(ClientError::Frame)?;
    let mut body = head.to_vec();
    body.resize(4 + n, 0);
    stream.read_exact(&mut body[4..]).map_err(ClientError::Io)?;
    protocol::decode::<Response>(&body).map(|(answer, _)| answer).map_err(ClientError::Frame)
}

/// Ask the service on its pipe. Blocks until it answers; the service gives up on a connection after a few seconds.
pub fn call(request: &Request) -> Result<Response, ClientError> {
    let mut pipe = open().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { ClientError::Unavailable(e) } else { ClientError::Io(e) })?;
    exchange(&mut pipe, request)
}

#[cfg(windows)]
fn open() -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().access_mode(protocol::CLIENT_ACCESS).open(protocol::PIPE_NAME)
}

#[cfg(not(windows))]
fn open() -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().read(true).write(true).open(protocol::PIPE_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A stream that reads from one buffer and records what is written.
    struct Fake {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }

    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for Fake {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.output.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn fake(answer: &[u8]) -> Fake {
        Fake { input: Cursor::new(answer.to_vec()), output: Vec::new() }
    }

    #[test]
    fn the_request_is_written_as_a_frame_and_the_answer_read_back() {
        let mut stream = fake(&protocol::encode(&Response::Done).unwrap());
        assert_eq!(exchange(&mut stream, &Request::Register { pid: 4242 }).unwrap(), Response::Done);
        assert_eq!(protocol::decode::<Request>(&stream.output).unwrap().0, Request::Register { pid: 4242 });
    }

    #[test]
    fn an_answer_that_is_cut_short_or_too_big_is_an_error_not_a_hang() {
        let whole = protocol::encode(&Response::Refused { rule: "signature".into() }).unwrap();
        assert!(matches!(exchange(&mut fake(&whole[..whole.len() - 1]), &Request::Status {}), Err(ClientError::Io(_))));
        let too_big = (protocol::MAX_FRAME as u32 + 1).to_le_bytes();
        assert!(matches!(exchange(&mut fake(&too_big), &Request::Status {}), Err(ClientError::Frame(FrameError::TooBig(_)))));
        assert!(matches!(exchange(&mut fake(&[]), &Request::Status {}), Err(ClientError::Io(_))));
    }

    #[test]
    fn an_answer_of_another_shape_is_a_frame_error() {
        let json = br#"{"kind":"nope"}"#;
        let mut bytes = (json.len() as u32).to_le_bytes().to_vec();
        bytes.extend_from_slice(json);
        assert!(matches!(exchange(&mut fake(&bytes), &Request::Status {}), Err(ClientError::Frame(FrameError::Malformed))));
    }
}
