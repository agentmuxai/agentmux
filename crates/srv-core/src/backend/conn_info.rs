// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What every listener says about a connection it accepted: both ends of it, and a number that tells it from every other.
//! The loopback listeners and the LAN listeners serve their requests with the same [`Conn`], so a decision made from the
//! other end of a connection sees the same thing on whichever listener took it.

use std::net::SocketAddr;

use axum::extract::connect_info::{ConnectInfo, Connected};
use axum::serve::IncomingStream;

/// Both ends of a connection as the listener accepted it. The peer alone is not enough to find who holds the other end: the
/// server's own end is whichever listener took the connection, not always the web port.
#[derive(Debug, Clone, Copy)]
pub struct Conn {
    /// Told apart from every other connection this srv accepted: what a per-connection answer is kept under.
    pub id: u64,
    pub peer: SocketAddr,
    /// The listener's address for this connection; `None` when the system did not say.
    pub local: Option<SocketAddr>,
}

impl Connected<IncomingStream<'_>> for Conn {
    fn connect_info(stream: IncomingStream<'_>) -> Self {
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Conn { id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed), peer: stream.remote_addr(), local: stream.local_addr().ok() }
    }
}

/// Make the plain peer address (`ConnectInfo<SocketAddr>`, which the other routes read) available beside [`Conn`].
pub fn with_plain_peer(router: axum::Router) -> axum::Router {
    router.layer(axum::middleware::from_fn(plain_peer))
}

async fn plain_peer(mut req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    if let Some(ConnectInfo(conn)) = req.extensions().get::<ConnectInfo<Conn>>().copied() {
        req.extensions_mut().insert(ConnectInfo(conn.peer));
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request served through `with_plain_peer` carries both the connection and the plain peer address, and two connections
    /// are told apart.
    #[tokio::test]
    async fn a_served_request_carries_the_connection_and_the_plain_peer() {
        let app = with_plain_peer(axum::Router::new().route(
            "/",
            axum::routing::get(|conn: ConnectInfo<Conn>, peer: ConnectInfo<SocketAddr>| async move {
                format!("{} {} {} {}", conn.0.id, conn.0.peer == peer.0, conn.0.local.is_some(), peer.0.ip().is_loopback())
            }),
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app.into_make_service_with_connect_info::<Conn>()).await });
        let get = |path: &str| {
            let url = format!("http://{addr}{path}");
            async move { reqwest::Client::builder().pool_max_idle_per_host(0).build().unwrap().get(url).send().await.unwrap().text().await.unwrap() }
        };
        let (first, second) = (get("/").await, get("/").await);
        for answer in [&first, &second] {
            assert!(answer.ends_with("true true true"), "{answer}");
        }
        assert_ne!(first.split(' ').next(), second.split(' ').next(), "each connection has its own number");
    }
}
