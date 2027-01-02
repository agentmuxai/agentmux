// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the session does with one thing that reaches it: a frame from the relay, or a control message from this srv.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::SinkExt;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

use super::{catch_up, handle_server_msg, session, ClientMsg, CtrlMsg, ServerMsg};
use crate::backend::storage::store::Store;

/// The longest one send may wait on a socket that takes nothing more.
const SEND_WITHIN: Duration = Duration::from_secs(30);

/// Send `msg`, or say why not. Never waits longer than [`SEND_WITHIN`].
pub(super) async fn send<W>(write: &mut W, msg: Message) -> Result<(), String>
where
    W: futures_util::Sink<Message, Error = WsError> + Unpin,
{
    match tokio::time::timeout(SEND_WITHIN, write.send(msg)).await {
        Ok(sent) => sent.map_err(|e| e.to_string()),
        Err(_) => Err(format!("not sent in {}s", SEND_WITHIN.as_secs())),
    }
}

/// One frame from the relay. `Some` ends the session, with how.
pub(super) async fn on_frame<W>(
    msg: Option<Result<Message, WsError>>,
    write: &mut W,
    base: &str,
    token: &str,
    http: &reqwest::Client,
    agents: &Arc<Mutex<HashSet<String>>>,
    shared_store: &Arc<Store>,
) -> Option<Result<(), String>>
where
    W: futures_util::Sink<Message, Error = WsError> + Unpin,
{
    match msg {
        None => return Some(Ok(())), // server closed
        Some(Err(e)) => return Some(Err(format!("ws recv: {e}"))),
        Some(Ok(Message::Text(text))) => {
            if let Ok(server_msg) = serde_json::from_str::<ServerMsg>(&text) {
                match handle_server_msg(server_msg, base, token, http, agents, shared_store).await {
                    Ok(()) => {}
                    // Eviction or expired token — close stream to trigger reconnect.
                    Err(ref e) if e.starts_with("reconnect:") => {
                        tracing::info!("cloud_subscriber: {e}, reconnecting");
                        return Some(Ok(()));
                    }
                    Err(e) => {
                        tracing::warn!("cloud_subscriber: handle msg error: {e}");
                    }
                }
            }
        }
        Some(Ok(Message::Ping(data))) => {
            let _ = send(write, Message::Pong(data)).await;
        }
        Some(Ok(Message::Close(_))) => return Some(Ok(())),
        Some(Ok(_)) => {} // binary frames etc — ignore
    }
    None
}

/// An agent added or removed, or a new token, while the socket is up. True ends the session.
pub(super) async fn on_control<W>(
    ctrl: Option<CtrlMsg>,
    write: &mut W,
    base: &str,
    token: &str,
    http: &reqwest::Client,
    agents: &Arc<Mutex<HashSet<String>>>,
    shared_store: &Arc<Store>,
) -> bool
where
    W: futures_util::Sink<Message, Error = WsError> + Unpin,
{
    match ctrl {
        None => return true, // channel closed
        Some(CtrlMsg::AddAgent(id)) => {
            let msg = serde_json::to_string(&ClientMsg::SubscribeAdd { agents: vec![id] })
                .unwrap_or_default();
            let _ = send(write, Message::Text(msg.into())).await;
            // A message may already be waiting for this agent (it
            // reached the relay before the agent was subscribed).
            return catch_up(base, token, http, agents, shared_store).await;
        }
        Some(CtrlMsg::RemoveAgent(id)) => {
            session::release_in_background(id.clone(), base.to_string(), token.to_string(), http.clone(), shared_store.clone(), agents.clone());
            let msg = serde_json::to_string(&ClientMsg::SubscribeRemove { agents: vec![id] })
                .unwrap_or_default();
            let _ = send(write, Message::Text(msg.into())).await;
        }
        Some(CtrlMsg::ReloadToken) => {
            // Close and let the outer loop reconnect with the new token
            let _ = send(write, Message::Close(None)).await;
            return true;
        }
    }
    false
}
