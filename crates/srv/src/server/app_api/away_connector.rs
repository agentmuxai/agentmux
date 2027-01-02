// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away: joining a paired browser's session from AgentMux Cloud to this computer.
//!
//! When the cloud says a browser is waiting (`muxbus::away_open`), and "Allow AgentMux Away" is on and the session is for this
//! computer, srv opens one connection to the cloud's stream and runs the session over it (`away_session`). The connector carries
//! messages and nothing else: every check on what a browser may see is the session's. A session that is not wanted is simply not
//! joined.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{Sink, SinkExt, Stream, StreamExt};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{mpsc, Semaphore};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use tokio_tungstenite::tungstenite::http::Uri;
use tokio_tungstenite::tungstenite::{ClientRequestBuilder, Message};

use super::away::away_allowed;
use super::away_session::{run_session, AwayLink, Held, Outgoing, SessionTiming};
use crate::muxbus::away_install;
use crate::muxbus::away_open::{self, AwayOpen};
use crate::server::AppState;

/// The path this computer signs when it asks for a session.
const STREAM_PATH: &str = "/away/stream/host";
/// The most sessions at once: what the cloud allows one computer.
const MAX_SESSIONS: usize = 8;
/// A quiet connection is closed by the cloud after ten minutes.
const PING_EVERY: Duration = Duration::from_secs(4 * 60);
const CONNECT_WITHIN: Duration = Duration::from_secs(10);
const SEND_WITHIN: Duration = Duration::from_secs(10);
/// Said first: until the cloud has it, it passes nothing.
const HERE: &str = r#"{"relay":"here"}"#;
const PING: &str = r#"{"relay":"ping"}"#;

fn is_session_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether to join: the setting is on and the session is for this computer.
fn wanted(allowed: bool, own_computer: &str, open: &AwayOpen) -> bool {
    allowed && !own_computer.is_empty() && open.computer_id == own_computer && is_session_id(&open.session_id)
}

/// A message from the cloud itself (it has a `relay` key), not from the browser.
fn is_cloud_notice(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text).is_ok_and(|v| v.get("relay").is_some())
}

/// Listen for browsers waiting, for as long as srv runs.
pub fn start(state: AppState) {
    let mut opens = away_open::listen();
    tokio::spawn(async move {
        let slots = Arc::new(Semaphore::new(MAX_SESSIONS));
        loop {
            match opens.recv().await {
                Ok(open) => {
                    // The computer's id alone, and only with the setting on: the sign-in is not read here.
                    let allowed = away_allowed(&state);
                    let own = allowed.then(crate::backend::fleet_source::install_id).flatten().unwrap_or_default();
                    if !wanted(allowed, &own, &open) {
                        continue;
                    }
                    let Ok(slot) = slots.clone().try_acquire_owned() else {
                        tracing::warn!("away: too many sessions at once; one was not joined");
                        continue;
                    };
                    let state = state.clone();
                    tokio::spawn(async move {
                        if let Err(why) = join(&state, &open.session_id).await {
                            tracing::info!(why, "away: a browser's session was not joined");
                        }
                        drop(slot);
                    });
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            }
        }
    });
}

/// Connect to the cloud's stream for one session and run it to its end.
async fn join(state: &AppState, session_id: &str) -> Result<(), &'static str> {
    let settings = crate::muxbus::discovery::cloud_settings(&state.http_client).await.ok_or("the cloud publishes no settings")?;
    if settings.away.is_empty() || !settings.allows_host_of(&settings.away) {
        return Err("this cloud has no Away stream");
    }
    let scheduler = crate::broker::get_global().ok_or("AgentMux Cloud is not reachable from here")?;
    let token = crate::muxbus::cloud_subscriber::load_valid_token(&state.id_store, &scheduler).await.ok_or("not signed in")?;
    let (instance_id, seed) = crate::muxbus::github_broker::install_identity(&state.mstore).map_err(|_| "this computer has no identity yet")?;
    let ts = agentmux_common::time::now_ms().to_string();
    let signed = away_install::headers(&instance_id, &seed, "GET", STREAM_PATH, &ts, &[session_id]).ok_or("the request could not be signed")?;
    let uri: Uri = format!("{}/?session={session_id}", settings.away.trim_end_matches('/')).parse().map_err(|_| "the stream address is not usable")?;
    let mut request = ClientRequestBuilder::new(uri).with_header("Authorization", format!("Bearer {token}"));
    for (name, value) in signed {
        request = request.with_header(name, value);
    }
    let (socket, _) = crate::muxbus::ws_connect::connect_within(request, CONNECT_WITHIN).await.map_err(|_| "the cloud did not take the connection")?;
    let (write, read) = socket.split();
    // Reading the account takes the sign-in's lock and the keychain: off the async workers.
    let held = {
        let state = state.clone();
        tokio::task::spawn_blocking(move || Held::of(&state)).await.map_err(|_| "this computer's account could not be read")?
    };
    bridge(read, write, PING_EVERY, SEND_WITHIN, |link| run_session(state, link, &held, SessionTiming::default())).await;
    Ok(())
}

async fn send<W: Sink<Message> + Unpin>(write: &mut W, text: String, within: Duration) -> bool {
    matches!(timeout(within, write.send(Message::Text(text.into()))).await, Ok(Ok(())))
}

/// Carry messages between a connection and a session until the session ends. The session's view of the browser closes when the
/// connection does; the connection closes when the session has nothing more to say.
///
/// Reading, writing and the session go on side by side: a write that does not finish never stops the session from hearing that the
/// setting went off or the person disconnected, and once its view has ended no more of the feed is written.
pub(super) async fn bridge<R, W, E, F, Fut>(mut read: R, mut write: W, ping_every: Duration, send_within: Duration, session: F)
where
    R: Stream<Item = Result<Message, E>> + Unpin,
    W: Sink<Message> + Unpin,
    F: FnOnce(AwayLink) -> Fut,
    Fut: Future<Output = ()>,
{
    let (in_tx, in_rx) = mpsc::channel::<String>(32);
    // One waiting besides the one being written: an ended view has at most that much left behind, and it is dropped.
    let (out_tx, mut out_rx) = mpsc::channel::<Outgoing>(1);
    // The connection is of no more use, from either end.
    let gone = CancellationToken::new();

    let writer = async {
        let mut ping = tokio::time::interval(ping_every);
        ping.tick().await;
        if send(&mut write, HERE.to_string(), send_within).await {
            loop {
                let text = tokio::select! {
                    said = out_rx.recv() => match said {
                        // Sealed here, as it is written. A piece of an ended view's feed is passed over and takes no number.
                        Some(said) => match said.into_text() {
                            Some(text) => text,
                            None => continue,
                        },
                        None => break,
                    },
                    _ = ping.tick() => PING.to_string(),
                };
                if !send(&mut write, text, send_within).await {
                    break;
                }
            }
        }
        gone.cancel();
        // What the session still says is taken and dropped, so that it can finish.
        while out_rx.recv().await.is_some() {}
        let _ = timeout(send_within, write.close()).await;
    };

    let reader = async {
        // Dropped when this ends: the session then sees the browser gone.
        let to_session = in_tx;
        loop {
            let got = tokio::select! {
                _ = gone.cancelled() => break,
                got = read.next() => got,
            };
            match got {
                Some(Ok(Message::Text(text))) => {
                    // A session that is not taking what the browser sends is not kept waiting for.
                    if !is_cloud_notice(&text) && to_session.try_send(text.to_string()).is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => break,
            }
        }
    };

    tokio::join!(session(AwayLink { incoming: in_rx, outgoing: out_tx }), writer, reader);
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{sink, stream};
    use std::convert::Infallible;

    fn open(session_id: &str, computer_id: &str) -> AwayOpen {
        AwayOpen { session_id: session_id.to_string(), computer_id: computer_id.to_string() }
    }

    #[test]
    fn only_a_session_for_this_computer_with_the_setting_on_is_joined() {
        let id = "a".repeat(32);
        assert!(wanted(true, "me", &open(&id, "me")));
        assert!(!wanted(false, "me", &open(&id, "me")), "the setting is off");
        assert!(!wanted(true, "me", &open(&id, "another")), "another computer's");
        assert!(!wanted(true, "", &open(&id, "")), "this computer has no identity");
        assert!(!wanted(true, "me", &open("../x", "me")), "not a session id");
    }

    /// The two halves of a connection: what arrives is put in, what is sent is read out. `None` sent out is the close.
    fn connection() -> (
        mpsc::Sender<Message>,
        std::pin::Pin<Box<dyn Stream<Item = Result<Message, Infallible>> + Send>>,
        std::pin::Pin<Box<dyn Sink<Message, Error = mpsc::error::SendError<Message>> + Send>>,
        mpsc::Receiver<Message>,
    ) {
        let (in_tx, in_rx) = mpsc::channel::<Message>(16);
        let (out_tx, out_rx) = mpsc::channel::<Message>(16);
        let read = stream::unfold(in_rx, |mut rx| async move { rx.recv().await.map(|m| (Ok(m), rx)) });
        let write = sink::unfold(out_tx, |tx, m: Message| async move {
            tx.send(m).await?;
            Ok::<_, mpsc::error::SendError<Message>>(tx)
        });
        (in_tx, Box::pin(read), Box::pin(write), out_rx)
    }

    fn text(s: &str) -> Message {
        Message::Text(s.to_string().into())
    }

    async fn next(out: &mut mpsc::Receiver<Message>) -> Option<String> {
        timeout(Duration::from_secs(2), out.recv()).await.expect("said in time").map(|m| m.into_text().unwrap().to_string())
    }

    #[tokio::test]
    async fn it_says_it_is_here_first_carries_both_ways_and_keeps_the_clouds_own_messages_from_the_session() {
        let (from_cloud, read, write, mut to_cloud) = connection();
        let task = tokio::spawn(bridge(read, write, Duration::from_secs(600), SEND_WITHIN, |mut link: AwayLink| async move {
            let got = link.incoming.recv().await.unwrap();
            assert!(link.outgoing.send(Outgoing::Word(format!("heard {got}"))).await.is_ok());
        }));
        assert_eq!(next(&mut to_cloud).await.as_deref(), Some(HERE));
        from_cloud.send(text(r#"{"relay":"joined"}"#)).await.unwrap();
        from_cloud.send(text("hello")).await.unwrap();
        assert_eq!(next(&mut to_cloud).await.as_deref(), Some("heard hello"));
        // The session is over, so the connection is closed.
        assert_eq!(next(&mut to_cloud).await, None);
        task.await.unwrap();
    }

    #[tokio::test]
    async fn a_connection_that_closes_is_a_browser_that_has_gone() {
        let (from_cloud, read, write, mut to_cloud) = connection();
        let task = tokio::spawn(bridge(read, write, Duration::from_secs(600), SEND_WITHIN, |mut link: AwayLink| async move {
            assert!(link.incoming.recv().await.is_none());
            // What it still says is taken, so it can finish.
            let _ = link.outgoing.send(Outgoing::Word("bye".to_string())).await;
        }));
        assert_eq!(next(&mut to_cloud).await.as_deref(), Some(HERE));
        from_cloud.send(Message::Close(None)).await.unwrap();
        timeout(Duration::from_secs(2), task).await.expect("ends").unwrap();
    }

    #[tokio::test]
    async fn a_quiet_connection_is_pinged() {
        let (_from_cloud, read, write, mut to_cloud) = connection();
        let task = tokio::spawn(bridge(read, write, Duration::from_millis(30), SEND_WITHIN, |link: AwayLink| async move {
            // The whole link is held: with only its receiving half taken, the other is dropped and the connection closes.
            let mut link = link;
            let _ = link.incoming.recv().await;
        }));
        assert_eq!(next(&mut to_cloud).await.as_deref(), Some(HERE));
        assert_eq!(next(&mut to_cloud).await.as_deref(), Some(PING));
        task.abort();
    }
}
