// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Discord Gateway WebSocket client.
//!
//! Protocol flow: connect → HELLO → IDENTIFY (or RESUME) → READY → event loop.
//!
//! On disconnect:
//!   - If we have a stored session_id + last_seq, attempt RESUME using the
//!     `resume_gateway_url` from the prior READY payload.
//!   - On INVALID_SESSION(resumable=false) or RECONNECT, drop session and re-IDENTIFY.
//!
//! Heartbeat:
//!   - HELLO provides `heartbeat_interval` in milliseconds.
//!   - We send HEARTBEAT every interval, tracking ACK. If the prior heartbeat
//!     was not ACK'd, the connection is a zombie — close and reconnect.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::backend::reactive::types::InjectionRequest;
use crate::messaging::{BridgeHealth, BridgeStatus, OutboundMsg};

use super::rest;
use super::types::{
    opcode, GatewayPayload, HeartbeatPayload, IdentifyData, IdentifyPayload, IdentifyProperties,
    MessageCreate, ReadyEvent, ResumeData, ResumePayload, INTENTS,
};

const GATEWAY_URL: &str = "wss://gateway.discord.gg/?v=10&encoding=json";
const RECONNECT_DELAY_SECS: u64 = 5;
const MAX_RECONNECT_DELAY_SECS: u64 = 60;

#[derive(Clone)]
struct Session {
    session_id: String,
    resume_url: String,
    last_seq: u64,
}

pub async fn run_gateway_loop(
    token: String,
    channel_id: String,
    target_agent: Option<String>,
    http: reqwest::Client,
    mut outbound_rx: mpsc::UnboundedReceiver<OutboundMsg>,
    health: Arc<Mutex<BridgeHealth>>,
) {
    let mut delay_secs = RECONNECT_DELAY_SECS;
    let mut session: Option<Session> = None;

    loop {
        {
            let mut h = health.lock().unwrap();
            h.status = BridgeStatus::Connecting;
        }

        let connect_url = session
            .as_ref()
            .map(|s| {
                // Append gateway params if the resume URL doesn't include them.
                if s.resume_url.contains("?v=") {
                    s.resume_url.clone()
                } else {
                    format!("{}?v=10&encoding=json", s.resume_url)
                }
            })
            .unwrap_or_else(|| GATEWAY_URL.to_string());

        tracing::info!("discord_bridge: connecting to {}", connect_url);
        let session_start = std::time::Instant::now();

        match run_session(
            &token,
            &channel_id,
            &target_agent,
            &connect_url,
            &http,
            &mut outbound_rx,
            &health,
            session.take(),
        )
        .await
        {
            Ok(new_session) => {
                session = new_session;
                if session_start.elapsed().as_secs() > 30 {
                    delay_secs = RECONNECT_DELAY_SECS;
                }
                tracing::info!("discord_bridge: session ended cleanly");
            }
            Err(e) => {
                session = None;
                if session_start.elapsed().as_secs() > 30 {
                    delay_secs = RECONNECT_DELAY_SECS;
                }
                tracing::warn!("discord_bridge: session error: {e}");
                {
                    let mut h = health.lock().unwrap();
                    h.status = BridgeStatus::Error;
                    h.error = Some(e);
                    h.reconnect_count += 1;
                }
            }
        }

        {
            let mut h = health.lock().unwrap();
            if h.status != BridgeStatus::Error {
                h.status = BridgeStatus::Disconnected;
            }
        }

        tokio::time::sleep(Duration::from_secs(delay_secs)).await;
        delay_secs = (delay_secs * 2).min(MAX_RECONNECT_DELAY_SECS);
    }
}

/// What the session loop does after one event.
enum Step {
    Continue,
    End(Result<Option<Session>, String>),
}

/// What the session loop needs from its caller, fixed for the whole session.
struct Ctx<'a> {
    token: &'a str,
    channel_id: &'a str,
    target_agent: &'a Option<String>,
    http: &'a reqwest::Client,
    health: &'a Arc<Mutex<BridgeHealth>>,
    resume_session: Option<Session>,
}

/// Heartbeat timing. The sleep starts as pending and is replaced with a timed one on HELLO;
/// a boxed future keeps the `select!` arms free of pinning.
struct Heartbeat {
    sleep: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>,
    interval_ms: u64,
    acked: bool,
}

/// What changes while a session runs.
struct State {
    hb: Heartbeat,
    session: Option<Session>,
    identified: bool,
}

type WsError = tokio_tungstenite::tungstenite::Error;

/// Run a single Gateway session. Returns:
///   Ok(Some(session)) — clean disconnect, can attempt RESUME
///   Ok(None)          — clean disconnect, session is invalid (re-IDENTIFY)
///   Err(e)            — unexpected error, will re-IDENTIFY after backoff
async fn run_session(
    token: &str,
    channel_id: &str,
    target_agent: &Option<String>,
    connect_url: &str,
    http: &reqwest::Client,
    outbound_rx: &mut mpsc::UnboundedReceiver<OutboundMsg>,
    health: &Arc<Mutex<BridgeHealth>>,
    resume_session: Option<Session>,
) -> Result<Option<Session>, String> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    // From the address, so the handshake headers (Sec-WebSocket-Key and the rest) are added.
    let request = connect_url
        .into_client_request()
        .map_err(|e| format!("build ws request: {e}"))?;

    let (ws_stream, _) = crate::muxbus::ws_connect::connect(request)
        .await
        .map_err(|e| format!("ws connect: {e}"))?;

    let (mut write, mut read) = ws_stream.split();
    let ctx = Ctx { token, channel_id, target_agent, http, health, resume_session };
    let mut st = State {
        hb: Heartbeat { sleep: Box::pin(std::future::pending()), interval_ms: 0, acked: true },
        session: None,
        identified: false,
    };

    loop {
        let step = tokio::select! {
            _ = &mut st.hb.sleep, if st.hb.interval_ms > 0 => on_heartbeat_tick(&mut write, &mut st).await,
            msg = outbound_rx.recv() => on_outbound(msg, &ctx, &mut st).await,
            frame = read.next() => on_frame(&mut write, &ctx, &mut st, frame).await,
        };
        if let Step::End(result) = step {
            return result;
        }
    }
}

fn heartbeat_text(seq: Option<u64>) -> String {
    serde_json::to_string(&HeartbeatPayload { op: opcode::HEARTBEAT, d: seq }).unwrap_or_default()
}

/// The heartbeat timer fired: a connection that never acknowledged the last one is a zombie.
async fn on_heartbeat_tick<W>(write: &mut W, st: &mut State) -> Step
where
    W: futures_util::Sink<Message, Error = WsError> + Unpin,
{
    if !st.hb.acked {
        tracing::warn!("discord_bridge: heartbeat zombie — reconnecting");
        let _ = write.send(Message::Close(None)).await;
        return Step::End(Ok(st.session.take()));
    }
    let payload = heartbeat_text(st.session.as_ref().map(|s| s.last_seq));
    if let Err(e) = write.send(Message::Text(payload.into())).await {
        return Step::End(Err(format!("heartbeat send: {e}")));
    }
    st.hb.acked = false;
    st.hb.sleep = Box::pin(tokio::time::sleep(Duration::from_millis(st.hb.interval_ms)));
    Step::Continue
}

/// A message from an agent, to go to Discord over REST; a closed queue ends the session.
async fn on_outbound(msg: Option<OutboundMsg>, ctx: &Ctx<'_>, st: &mut State) -> Step {
    let Some(outbound) = msg else {
        return Step::End(Ok(st.session.take()));
    };
    let channel = if outbound.channel_id.is_empty() {
        ctx.channel_id
    } else {
        outbound.channel_id.as_str()
    };
    if let Err(e) = rest::send_message(ctx.http, ctx.token, channel, &outbound).await {
        tracing::warn!("discord_bridge: send failed: {e}");
    }
    Step::Continue
}

/// One frame from the Gateway.
async fn on_frame<W>(
    write: &mut W,
    ctx: &Ctx<'_>,
    st: &mut State,
    frame: Option<Result<Message, WsError>>,
) -> Step
where
    W: futures_util::Sink<Message, Error = WsError> + Unpin,
{
    match frame {
        None | Some(Ok(Message::Close(_))) => Step::End(Ok(st.session.take())),
        Some(Err(e)) => Step::End(Err(format!("ws recv: {e}"))),
        Some(Ok(Message::Text(text))) => {
            let payload: GatewayPayload = match serde_json::from_str(&text) {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!("discord_bridge: parse error: {e}");
                    return Step::Continue;
                }
            };
            // Track sequence number on every dispatch
            if let (Some(seq), Some(sess)) = (payload.seq, st.session.as_mut()) {
                if seq > sess.last_seq {
                    sess.last_seq = seq;
                }
            }
            on_payload(write, ctx, st, payload).await
        }
        Some(Ok(Message::Ping(data))) => {
            let _ = write.send(Message::Pong(data)).await;
            Step::Continue
        }
        Some(Ok(_)) => Step::Continue,
    }
}

/// A parsed Gateway payload, by opcode.
async fn on_payload<W>(write: &mut W, ctx: &Ctx<'_>, st: &mut State, payload: GatewayPayload) -> Step
where
    W: futures_util::Sink<Message, Error = WsError> + Unpin,
{
    match payload.opcode {
        opcode::HELLO => match on_hello(write, ctx, st, payload.data.as_ref()).await {
            Ok(()) => Step::Continue,
            Err(e) => Step::End(Err(e)),
        },
        opcode::HEARTBEAT_ACK => {
            st.hb.acked = true;
            let mut h = ctx.health.lock().unwrap();
            h.status = BridgeStatus::Connected;
            h.error = None;
            h.last_event_at = Some(unix_secs());
            Step::Continue
        }
        opcode::HEARTBEAT => {
            // Server-initiated heartbeat request
            let payload = heartbeat_text(st.session.as_ref().map(|s| s.last_seq));
            let _ = write.send(Message::Text(payload.into())).await;
            Step::Continue
        }
        opcode::RECONNECT => {
            tracing::info!("discord_bridge: server requested reconnect (RESUME eligible)");
            let _ = write.send(Message::Close(None)).await;
            Step::End(Ok(st.session.take()))
        }
        opcode::INVALID_SESSION => {
            let resumable = payload.data.as_ref().and_then(Value::as_bool).unwrap_or(false);
            tracing::warn!("discord_bridge: invalid session (resumable={resumable})");
            let _ = write.send(Message::Close(None)).await;
            Step::End(Ok(if resumable { st.session.take() } else { None }))
        }
        opcode::DISPATCH => {
            handle_dispatch(
                payload.event_type.as_deref(),
                payload.data,
                ctx.channel_id,
                ctx.target_agent,
                &mut st.session,
                ctx.health,
            );
            Step::Continue
        }
        op => {
            tracing::debug!("discord_bridge: unhandled opcode {op}");
            Step::Continue
        }
    }
}

/// HELLO: start the heartbeat clock, then RESUME the session we had or IDENTIFY.
async fn on_hello<W>(
    write: &mut W,
    ctx: &Ctx<'_>,
    st: &mut State,
    data: Option<&Value>,
) -> Result<(), String>
where
    W: futures_util::Sink<Message, Error = WsError> + Unpin,
{
    st.hb.interval_ms = data
        .and_then(|d| d.get("heartbeat_interval"))
        .and_then(Value::as_u64)
        .unwrap_or(41_250);
    // First heartbeat fires after one full interval
    st.hb.sleep = Box::pin(tokio::time::sleep(Duration::from_millis(st.hb.interval_ms)));
    st.hb.acked = true;

    if let Some(prev) = ctx.resume_session.as_ref().filter(|_| !st.identified) {
        write
            .send(Message::Text(resume_text(ctx.token, prev).into()))
            .await
            .map_err(|e| format!("resume send: {e}"))?;
        st.session = Some(prev.clone());
    } else {
        write
            .send(Message::Text(identify_text(ctx.token).into()))
            .await
            .map_err(|e| format!("identify send: {e}"))?;
    }
    st.identified = true;
    Ok(())
}

fn resume_text(token: &str, prev: &Session) -> String {
    serde_json::to_string(&ResumePayload {
        op: opcode::RESUME,
        d: ResumeData {
            token: token.to_string(),
            session_id: prev.session_id.clone(),
            seq: prev.last_seq,
        },
    })
    .unwrap_or_default()
}

fn identify_text(token: &str) -> String {
    serde_json::to_string(&IdentifyPayload {
        op: opcode::IDENTIFY,
        d: IdentifyData {
            token: token.to_string(),
            intents: INTENTS,
            properties: IdentifyProperties {
                os: std::env::consts::OS.to_string(),
                browser: "agentmux".to_string(),
                device: "agentmux".to_string(),
            },
        },
    })
    .unwrap_or_default()
}

fn handle_dispatch(
    event_type: Option<&str>,
    data: Option<Value>,
    channel_id: &str,
    target_agent: &Option<String>,
    session: &mut Option<Session>,
    health: &Arc<Mutex<BridgeHealth>>,
) {
    match event_type {
        Some("READY") => {
            if let Some(data) = data {
                if let Ok(ready) = serde_json::from_value::<ReadyEvent>(data) {
                    let username = ready
                        .user
                        .as_ref()
                        .map(|u| u.username.as_str())
                        .unwrap_or("unknown");
                    tracing::info!(
                        "discord_bridge: READY as {}, session {}",
                        username,
                        ready.session_id
                    );
                    *session = Some(Session {
                        session_id: ready.session_id.clone(),
                        resume_url: ready.resume_gateway_url.clone(),
                        last_seq: 0,
                    });
                    let mut h = health.lock().unwrap();
                    h.status = BridgeStatus::Connected;
                    h.error = None;
                }
            }
        }

        Some("RESUMED") => {
            tracing::info!("discord_bridge: session RESUMED");
            let mut h = health.lock().unwrap();
            h.status = BridgeStatus::Connected;
            h.error = None;
        }

        Some("MESSAGE_CREATE") => {
            let data = match data {
                Some(d) => d,
                None => return,
            };
            let msg: MessageCreate = match serde_json::from_value(data) {
                Ok(m) => m,
                Err(e) => {
                    tracing::warn!("discord_bridge: parse MESSAGE_CREATE: {e}");
                    return;
                }
            };

            // Ignore bot messages (including our own bot)
            if msg.author.bot.unwrap_or(false) {
                return;
            }

            // Only process messages from the configured channel
            if msg.channel_id != channel_id {
                return;
            }

            {
                let mut h = health.lock().unwrap();
                h.last_event_at = Some(unix_secs());
            }

            let Some(target) = target_agent else {
                tracing::debug!(
                    "discord_bridge: message from {} (no target agent configured)",
                    msg.author.username
                );
                return;
            };

            let envelope = format!("[Discord @{}]: {}", msg.author.username, msg.content);
            let req = InjectionRequest {
                target_agent: target.clone(),
                message: envelope,
                source_agent: Some("discord".to_string()),
                request_id: Some(msg.id.clone()),
                priority: None,
                jekt_tier: None,
                delivery_tier: Some("wan".to_string()),
                forward_hops: 0,
                ..Default::default()
            };
            let result = crate::server::jekt_entry::inject_from_bridge(req, &msg.content);
            if result.success {
                tracing::debug!(
                    "discord_bridge: injected msg from {} to agent {}",
                    msg.author.username,
                    target
                );
            } else {
                tracing::warn!(
                    "discord_bridge: inject to agent {} failed: {:?}",
                    target,
                    result.error
                );
            }
        }

        Some(t) => {
            tracing::debug!("discord_bridge: unhandled event {t}");
        }
        None => {}
    }
}

fn unix_secs() -> u64 {
    agentmux_common::time::now_secs_u64()
}

#[cfg(test)]
#[path = "gateway_tests.rs"]
mod tests;
