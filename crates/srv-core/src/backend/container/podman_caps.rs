// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether an existing agent container lacks `NET_RAW`, also on Podman.
//!
//! Docker lists what a container drops. Podman lists it against its own default set, which has no `NET_RAW`, so an
//! agent's container shows an empty list there. Podman's own inspect, a path Docker does not have, states the
//! container's capability sets; that is asked when Docker's answer lists no drop. Anything the runtime does not prove
//! counts as not dropped.
//!
//! Counting as not dropped recreates the container, and what lives only in it is lost, so a question that fails (no
//! connection, a busy pipe, an answer cut short) is asked again before it counts.

use std::time::Duration;

use bollard::models::ContainerInspectResponse;
use tokio::io::{AsyncRead, AsyncWrite};

use super::agent_caps::{self, NetRaw};
use super::runtime::Endpoint;
use super::ContainerManager;

/// How often the question is asked while it fails.
const ATTEMPTS: u32 = 3;
/// What one try may take, so that one that hangs leaves time for the next: all of them end within 10 s.
const ATTEMPT_TIMEOUT: Duration = Duration::from_millis(if cfg!(test) { 1_000 } else { 3_000 });
const RETRY_PAUSE: Duration = Duration::from_millis(200);
const MAX_ANSWER: usize = 8 * 1024 * 1024;

/// The parts of Podman's own inspect answer that are read.
#[derive(serde::Deserialize)]
struct PodmanInspect {
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "BoundingCaps")]
    bounding: Option<Vec<String>>,
    #[serde(rename = "EffectiveCaps")]
    effective: Option<Vec<String>>,
}

impl ContainerManager {
    /// Whether the existing container lacks `NET_RAW` and cannot get it back.
    pub(super) async fn lacks_net_raw(&self, details: &ContainerInspectResponse) -> bool {
        match agent_caps::net_raw(details) {
            NetRaw::Dropped => true,
            NetRaw::Held => false,
            NetRaw::Unlisted => self.podman_states_no_net_raw(details.id.as_deref()).await,
        }
    }

    async fn podman_states_no_net_raw(&self, id: Option<&str>) -> bool {
        let (Some(endpoint), Some(id)) = (self.inner.endpoint.as_ref(), id) else { return false };
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        let path = format!("/v4.0.0/libpod/containers/{id}/json");
        for attempt in 0..ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(RETRY_PAUSE).await;
            }
            match tokio::time::timeout(ATTEMPT_TIMEOUT, get(endpoint, &path)).await {
                Ok(Got::Nothing) => return false,
                Ok(Got::Body(body)) => {
                    if let Ok(it) = serde_json::from_slice::<PodmanInspect>(&body) {
                        return it.id == id && agent_caps::sets_lack_net_raw(it.bounding.as_deref(), it.effective.as_deref());
                    }
                }
                Ok(Got::Failed) | Err(_) => {}
            }
        }
        tracing::warn!(container_id = %id, attempts = ATTEMPTS, "the runtime did not say what capabilities the container has");
        false
    }
}

/// What one question came to.
enum Got {
    Body(Vec<u8>),
    /// Nothing to be had: the runtime has no such path (Docker), or is one that is not asked.
    Nothing,
    /// The connection or the answer failed; asking again may work.
    Failed,
}

/// `GET path` from the runtime. An endpoint that needs TLS is not asked.
async fn get(endpoint: &Endpoint, path: &str) -> Got {
    match endpoint {
        #[cfg(unix)]
        Endpoint::Unix(socket) => match tokio::net::UnixStream::connect(socket).await {
            Ok(stream) => get_over(stream, "localhost", path).await,
            Err(_) => Got::Failed,
        },
        Endpoint::Tcp { host, tls: false } => match tokio::net::TcpStream::connect(host.as_str()).await {
            Ok(stream) => get_over(stream, host, path).await,
            Err(_) => Got::Failed,
        },
        // A pipe with all its instances taken refuses to open (`ERROR_PIPE_BUSY`): one of the failures to ask again after.
        #[cfg(windows)]
        Endpoint::Pipe(pipe) => match tokio::net::windows::named_pipe::ClientOptions::new().open(pipe) {
            Ok(stream) => get_over(stream, "localhost", path).await,
            Err(_) => Got::Failed,
        },
        _ => Got::Nothing,
    }
}

async fn get_over<S>(stream: S, host: &str, path: &str) -> Got
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Ok((mut sender, connection)) = hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream)).await else {
        return Got::Failed;
    };
    tokio::spawn(connection);
    let Ok(request) = hyper::Request::get(path).header(hyper::header::HOST, host).body(axum::body::Body::empty()) else {
        return Got::Nothing;
    };
    let Ok(answer) = sender.send_request(request).await else { return Got::Failed };
    match answer.status() {
        hyper::StatusCode::OK => {}
        hyper::StatusCode::NOT_FOUND => return Got::Nothing,
        _ => return Got::Failed,
    }
    match axum::body::to_bytes(axum::body::Body::new(answer.into_body()), MAX_ANSWER).await {
        Ok(body) => Got::Body(body.to_vec()),
        Err(_) => Got::Failed,
    }
}

#[cfg(test)]
#[path = "podman_caps_tests.rs"]
mod tests;
