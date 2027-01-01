// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The session daemon (spec §7.2): one per remote user, listening on a Unix
//! socket in a `0700` directory, so only that user can connect, as with tmux.
//! It keeps each session's terminal and output history; `attach` connects to
//! it, and srv's frames go straight through to it.
//!
//! A connection starts with one line, then frames (`frame.rs`):
//!
//! - `AMR <protocol> ATTACH <session> <offset> <cols> <rows>`: attach to the
//!   session (created with a login shell if it does not exist), replaying its
//!   output from `offset`, then live. One client at a time: a new attach takes
//!   the session over; the old client is sent `Frame::TakenOver`, so it doesn't
//!   take the session straight back, and its connection is closed.
//! - `AMR <protocol> END <session>`: end it. Answered `ok` or `none`.
//! - `AMR <protocol> END-DETACHED <session>`: end it unless a client is
//!   attached. Answered `ok`, `attached` (left running) or `none`. A daemon
//!   older than this answers it as a bad request, and ends nothing.
//! - `AMR <protocol> LIST`: one line per session, `id end exited`.
//! - `AMR <protocol> STOP`: end every session, then the daemon itself
//!   (Remotes' Remove helper). Answered `ok`. A daemon older than this
//!   answers it as a bad request, and exits once idle as before.
//! - `AMR <protocol> PID <session>`: its shell's process id, for its pane's
//!   stats badge (`serve`'s `PaneProcs`). Answered `<pid>` or `none`. A
//!   daemon older than this answers it as a bad request: the pane then reads
//!   as not measured.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agentmux_remote::frame::{Decoder, Frame, PROTOCOL};
use crate::pty;
use agentmux_remote::ring::{Ring, DEFAULT_CAPACITY};

/// Largest output frame sent in one piece when replaying.
const REPLAY_CHUNK: usize = 256 * 1024;

/// With no session and no connection for this long, the daemon exits.
const IDLE_EXIT: Duration = Duration::from_secs(60);

/// A session nobody has attached to for this long is ended (spec §7.6), so an
/// abandoned shell does not keep its ring, its terminal and the daemon alive
/// for ever.
const DETACHED_LIMIT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// A client that cannot take a frame for this long is dropped: a stalled link
/// must not hold the session's lock (and so every reattach) behind it.
const CLIENT_WRITE_TIMEOUT: Duration = Duration::from_secs(3);
/// The same for the last word to a client another one replaces. Short: its link is often the dead one the new client
/// comes to replace, and the session waits.
const TAKEN_OVER_WRITE: Duration = Duration::from_millis(200);
/// How long an attach waits before it looks again for a session that is being ended.
const ENDING_POLL: Duration = Duration::from_millis(5);

/// A session whose shell exited with no client attached keeps its last output
/// this long for a reattach to replay, then goes.
const EXITED_TTL: Duration = Duration::from_secs(10 * 60);

/// Once the shell has ended, the exit is sent when its output has been quiet this long, and at the latest after
/// `EXIT_DRAIN`. A job left in the background can hold the terminal open for good, so its end can't be waited for.
const EXIT_QUIET: Duration = Duration::from_millis(200);
const EXIT_DRAIN: Duration = Duration::from_secs(2);

/// `<base>/run`, the daemon's private directory, and its socket.
pub fn run_dir(base: &Path) -> PathBuf {
    base.join("run")
}

pub fn socket_path(base: &Path) -> PathBuf {
    run_dir(base).join("daemon.sock")
}

/// A session id is AgentMux's: letters, digits, `-` and `_`, up to 64.
pub fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

struct Inner {
    ring: Ring,
    /// The attached connection, and its generation: frames are written only
    /// under this lock, so output, replay and replies never interleave.
    client: Option<(u64, UnixStream)>,
    exited: Option<i32>,
    /// Since when no client has been attached (for the detached limit).
    detached_since: Option<Instant>,
    /// Decided to end ([`claim_end`]), and about to leave the map: no client attaches to it any more.
    ending: bool,
}

struct Session {
    id: String,
    master: File,
    pid: u32,
    inner: Mutex<Inner>,
}

type Sessions = Arc<Mutex<HashMap<String, Arc<Session>>>>;

static GENERATION: AtomicU64 = AtomicU64::new(1);

/// Set by `STOP`, under the sessions' lock, which every new session is made
/// under: no session is made after `STOP` has taken the list it ends. Every
/// session ended is taken out under that lock too, with its `pty::Ending`, so
/// `STOP` then waits for all of them, whoever ended them.
static STOPPING: AtomicBool = AtomicBool::new(false);

/// Run the daemon in the foreground until it has been idle for a minute.
pub fn run(base: &Path) -> io::Result<()> {
    let dir = run_dir(base);
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    let sock = socket_path(base);
    // One daemon per user: whoever holds this lock owns the socket. Several
    // attaches starting daemons at once all race here; the losers exit and
    // their attaches connect to the winner. Held (open) for the daemon's life.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("daemon.lock"))?;
    // SAFETY: flock on a descriptor this process owns.
    if unsafe {
        libc::flock(
            std::os::fd::AsRawFd::as_raw_fd(&lock),
            libc::LOCK_EX | libc::LOCK_NB,
        )
    } != 0
    {
        return Ok(()); // another daemon is running or starting
    }
    let _lock = lock;
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock)?;
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600))?;

    let sessions: Sessions = Arc::new(Mutex::new(HashMap::new()));
    let connections = Arc::new(AtomicUsize::new(0));
    {
        let (sessions, connections, sock) = (sessions.clone(), connections.clone(), sock.clone());
        std::thread::spawn(move || {
            let mut idle_since = Instant::now();
            loop {
                std::thread::sleep(Duration::from_secs(5));
                // The sessions first, then each one's state: never the map's
                // lock while waiting on a session's (as LIST does).
                let all: Vec<Arc<Session>> = sessions.lock().unwrap().values().cloned().collect();
                let abandoned: Vec<Arc<Session>> = all
                    .into_iter()
                    .filter(|s| {
                        claim_end(s, |inner| {
                            inner.exited.is_none()
                                && inner.client.is_none()
                                && inner
                                    .detached_since
                                    .is_some_and(|t| t.elapsed() >= DETACHED_LIMIT)
                        })
                    })
                    .collect();
                for s in abandoned {
                    end_session(&sessions, &s.id, Some(&s));
                }
                let busy =
                    !sessions.lock().unwrap().is_empty() || connections.load(Ordering::SeqCst) > 0;
                if busy {
                    idle_since = Instant::now();
                } else if idle_since.elapsed() >= IDLE_EXIT {
                    let _ = std::fs::remove_file(&sock);
                    std::process::exit(0);
                }
            }
        });
    }
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let (sessions, connections, sock) = (sessions.clone(), connections.clone(), sock.clone());
        connections.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let _ = handle(stream, &sessions, &sock);
            connections.fetch_sub(1, Ordering::SeqCst);
        });
    }
    Ok(())
}

fn handle(stream: UnixStream, sessions: &Sessions, sock: &Path) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let words: Vec<&str> = line.split_whitespace().collect();
    let mut out = stream.try_clone()?;
    match words.as_slice() {
        ["AMR", proto, rest @ ..] if proto.parse::<u32>().ok() == Some(PROTOCOL) => match rest {
            ["ATTACH", id, offset, cols, rows] if valid_session_id(id) => {
                let Ok(offset) = offset.parse::<u64>() else {
                    return out.write_all(&Frame::Error(format!("bad offset {offset:?}")).encode());
                };
                let (cols, rows) = (
                    cols.parse::<u16>().unwrap_or(80),
                    rows.parse::<u16>().unwrap_or(24),
                );
                attach(stream, reader, sessions, id, offset, cols, rows)
            }
            ["END", id] => {
                let found = end_session(sessions, id, None);
                out.write_all(if found { b"ok\n" } else { b"none\n" })
            }
            ["END-DETACHED", id] => out.write_all(end_detached(sessions, id)),
            ["PID", id] => {
                // An exited session stays listed for a while, but its shell
                // is gone and its PID may already be another process's.
                let session = sessions.lock().unwrap().get(*id).cloned();
                let pid = session.filter(|s| s.inner.lock().unwrap().exited.is_none()).map(|s| s.pid);
                out.write_all(pid.map_or_else(|| "none\n".to_string(), |p| format!("{p}\n")).as_bytes())
            }
            ["LIST"] => {
                // The sessions first, then each one's state: never the map's
                // lock while waiting on a session's.
                let all: Vec<Arc<Session>> = sessions.lock().unwrap().values().cloned().collect();
                let list: Vec<String> = all
                    .iter()
                    .map(|s| {
                        let inner = s.inner.lock().unwrap();
                        let exited = inner
                            .exited
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| "-".into());
                        format!("{} {} {}\n", s.id, inner.ring.end(), exited)
                    })
                    .collect();
                out.write_all(list.concat().as_bytes())
            }
            ["STOP"] => {
                // No new connection reaches this daemon from here on.
                let _ = std::fs::remove_file(sock);
                let (first, ids): (bool, Vec<String>) = {
                    let map = sessions.lock().unwrap();
                    (!STOPPING.swap(true, Ordering::SeqCst), map.keys().cloned().collect())
                };
                for id in ids {
                    end_session(sessions, &id, None);
                }
                let _ = out.write_all(b"ok\n");
                // The answer is complete once every handle on the connection
                // is closed.
                drop((out, reader, stream));
                if !first {
                    // The first STOP exits the daemon once all is ended.
                    loop {
                        std::thread::park();
                    }
                }
                pty::wait_for_endings();
                std::process::exit(0);
            }
            _ => out.write_all(&Frame::Error("bad request".into()).encode()),
        },
        _ => {
            out.write_all(&Frame::Error(format!("this helper speaks protocol {PROTOCOL}")).encode())
        }
    }
}

/// Take `session` out of the map, if the entry for its id is still this very
/// session: a newer session made under the same id in between is never
/// removed by a cleanup meant for an older one.
fn remove_if_same(sessions: &Sessions, session: &Arc<Session>) -> bool {
    let mut map = sessions.lock().unwrap();
    if map
        .get(&session.id)
        .is_some_and(|s| Arc::ptr_eq(s, session))
    {
        map.remove(&session.id);
        true
    } else {
        false
    }
}

/// End the session `id` (the END control line), or, given `only`, that exact
/// session (an End frame from its own client).
fn end_session(sessions: &Sessions, id: &str, only: Option<&Arc<Session>>) -> bool {
    let removed = {
        let mut map = sessions.lock().unwrap();
        match (map.get(id), only) {
            (Some(s), Some(o)) if !Arc::ptr_eq(s, o) => None,
            (Some(_), _) => map.remove(id).map(|s| (s, pty::Ending::start())),
            (None, _) => None,
        }
    };
    let Some((s, ending)) = removed else {
        return false;
    };
    let mut inner = s.inner.lock().unwrap();
    // A shell already reaped has no process group left to end, and its pid
    // may by now be another process's.
    if inner.exited.is_none() {
        pty::end_group(s.pid, ending);
    }
    if let Some((_, c)) = inner.client.take() {
        let _ = c.shutdown(std::net::Shutdown::Both);
    }
    true
}

/// Decide to end `session`, if `may` allows it. The look and the decision are one step under the lock a client attaches
/// under, so nobody attaches in between and loses the session: from here on, an attach gets a new one. Whoever is told true
/// calls [`end_session`] next.
fn claim_end(session: &Session, may: impl FnOnce(&Inner) -> bool) -> bool {
    let mut inner = session.inner.lock().unwrap();
    let claimed = may(&inner);
    inner.ending |= claimed;
    claimed
}

/// End the session `id` unless a client is attached to it: whoever asks is not that client, so somebody is using the session.
fn end_detached(sessions: &Sessions, id: &str) -> &'static [u8] {
    let Some(session) = sessions.lock().unwrap().get(id).cloned() else { return b"none\n" };
    if !claim_end(&session, |inner| inner.client.is_none()) {
        return b"attached\n";
    }
    if end_session(sessions, id, Some(&session)) { b"ok\n" } else { b"none\n" }
}

/// End the client another one has replaced, and say why, so it doesn't take the session straight back.
fn replaced(mut old: UnixStream) {
    let _ = old.set_write_timeout(Some(TAKEN_OVER_WRITE));
    let _ = old.write_all(&Frame::TakenOver.encode());
    let _ = old.shutdown(std::net::Shutdown::Both);
}

/// The session `id`, and whether it was started just now; what to tell the client when there is none.
fn find_or_start(sessions: &Sessions, id: &str, cols: u16, rows: u16) -> Result<(Arc<Session>, bool), Frame> {
    let mut map = sessions.lock().unwrap();
    if STOPPING.load(Ordering::SeqCst) {
        return Err(Frame::Error("the helper is stopping".into()));
    }
    if let Some(s) = map.get(id) {
        return Ok((s.clone(), false));
    }
    let p = pty::spawn_login_shell(cols, rows).map_err(|e| Frame::Error(format!("could not start a shell: {e}")))?;
    let s = Arc::new(Session {
        id: id.to_string(),
        master: p.master,
        pid: p.child.id(),
        inner: Mutex::new(Inner {
            ring: Ring::new(DEFAULT_CAPACITY),
            client: None,
            exited: None,
            detached_since: Some(Instant::now()),
            ending: false,
        }),
    });
    start_reader(s.clone(), p.child, sessions.clone());
    map.insert(id.to_string(), s.clone());
    Ok((s, true))
}

fn attach(
    stream: UnixStream,
    mut reader: BufReader<UnixStream>,
    sessions: &Sessions,
    id: &str,
    offset: u64,
    cols: u16,
    rows: u16,
) -> io::Result<()> {
    let (session, created) = match find_or_start(sessions, id, cols, rows) {
        Ok(found) => found,
        Err(why) => return (&stream).write_all(&why.encode()),
    };
    if !created {
        pty::resize(&session.master, cols, rows);
    }

    // Replay and take over, under the lock the reader appends under: nothing
    // between the replay and the live stream is lost or sent twice.
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst);
    stream.set_write_timeout(Some(CLIENT_WRITE_TIMEOUT))?;
    {
        let mut inner = session.inner.lock().unwrap();
        if inner.ending {
            // It leaves the map in a moment; then this id is a new session.
            drop(inner);
            std::thread::sleep(ENDING_POLL);
            return attach(stream, reader, sessions, id, offset, cols, rows);
        }
        let mut out = stream.try_clone()?;
        out.write_all(
            &Frame::Hello {
                session: id.to_string(),
                created,
                end: inner.ring.end(),
            }
            .encode(),
        )?;
        let replay = inner.ring.read_from(offset);
        if let Some((from, to)) = replay.lost {
            out.write_all(&Frame::Lost { from, to }.encode())?;
        }
        let mut at = replay.offset;
        for chunk in replay.data.chunks(REPLAY_CHUNK) {
            out.write_all(
                &Frame::Output {
                    offset: at,
                    data: chunk.to_vec(),
                }
                .encode(),
            )?;
            at += chunk.len() as u64;
        }
        if let Some(code) = inner.exited {
            // Replayed, but kept: `attach` taking the frame does not mean srv
            // got it, so a reattach in the exited TTL replays it again (the
            // reader thread removes the session when the TTL is up).
            out.write_all(&Frame::Exited { code }.encode())?;
            return Ok(());
        }
        if let Some((_, old)) = inner.client.replace((generation, out)) {
            replaced(old);
        }
        inner.detached_since = None;
    }

    // Frames from srv.
    let mut decoder = Decoder::new();
    let mut buf = [0u8; 16 * 1024];
    let mut master = session.master.try_clone()?;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) | Err(_) => break, // the link dropped: detach, the session stays
            Ok(n) => n,
        };
        let Ok(frames) = decoder.push(&buf[..n]) else {
            break;
        };
        for frame in frames {
            // A connection another attach took over may still have frames it
            // read before its socket was shut: none of them act any more.
            let current = session
                .inner
                .lock()
                .unwrap()
                .client
                .as_ref()
                .is_some_and(|(g, _)| *g == generation);
            if !current {
                return Ok(());
            }
            match frame {
                Frame::Input(data) => {
                    let _ = master.write_all(&data);
                }
                Frame::Resize { cols, rows } => pty::resize(&session.master, cols, rows),
                Frame::Ping => {
                    let mut inner = session.inner.lock().unwrap();
                    if let Some((g, c)) = inner.client.as_mut() {
                        if *g == generation && c.write_all(&Frame::Pong.encode()).is_err() {
                            drop_client(&mut inner);
                        }
                    }
                }
                Frame::Detach => {
                    release(&session, generation);
                    return Ok(());
                }
                Frame::End => {
                    let mine = |inner: &Inner| inner.client.as_ref().is_some_and(|(g, _)| *g == generation);
                    if claim_end(&session, mine) {
                        end_session(sessions, id, Some(&session));
                    }
                    return Ok(());
                }
                _ => {}
            }
        }
    }
    release(&session, generation);
    Ok(())
}

/// Drop this connection as the session's client, if it still is.
/// A client that could not take a frame (or took part of one): shut its
/// socket, so its `attach` exits and srv sees the drop at once and reattaches,
/// rather than waiting on a link that may now hold half a frame.
fn drop_client(inner: &mut Inner) {
    if let Some((_, c)) = inner.client.take() {
        let _ = c.shutdown(std::net::Shutdown::Both);
    }
    inner.detached_since = Some(Instant::now());
}

fn release(session: &Session, generation: u64) {
    let mut inner = session.inner.lock().unwrap();
    if inner.client.as_ref().is_some_and(|(g, _)| *g == generation) {
        inner.client = None;
        inner.detached_since = Some(Instant::now());
    }
}

/// Read the session's terminal into its ring and to its client, and report the
/// shell's exit, which a job left holding the terminal open must not delay.
fn start_reader(session: Arc<Session>, mut child: std::process::Child, sessions: Sessions) {
    // Dropped when the reading ends.
    let (reading_done, done) = mpsc::channel::<()>();
    let reading = session.clone();
    std::thread::spawn(move || {
        let _reading_done = reading_done;
        let session = reading;
        let mut master = match session.master.try_clone() {
            Ok(m) => m,
            Err(_) => return,
        };
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match master.read(&mut buf) {
                Ok(0) | Err(_) => break, // EOF or EIO: the terminal closed
                Ok(n) => {
                    let mut inner = session.inner.lock().unwrap();
                    let offset = inner.ring.end();
                    inner.ring.append(&buf[..n]);
                    let frame = Frame::Output {
                        offset,
                        data: buf[..n].to_vec(),
                    }
                    .encode();
                    if let Some((_, c)) = inner.client.as_mut() {
                        if c.write_all(&frame).is_err() {
                            drop_client(&mut inner);
                        }
                    }
                }
            }
        }
    });
    std::thread::spawn(move || {
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
        wait_for_last_output(&session, &done);
        let mut inner = session.inner.lock().unwrap();
        inner.exited = Some(code);
        // Tell an attached client, but keep the session (its last output and
        // its exit) for the TTL either way: `attach` taking the frame does not
        // mean it reached srv over ssh, and a reattach in that window must
        // replay the exit, not find a new shell.
        if let Some((_, mut c)) = inner.client.take() {
            let _ = c.write_all(&Frame::Exited { code }.encode());
            let _ = c.shutdown(std::net::Shutdown::Both);
        }
        drop(inner);
        // Ended (taken out of the map) already: nothing to keep.
        let still_listed = sessions
            .lock()
            .unwrap()
            .get(&session.id)
            .is_some_and(|s| Arc::ptr_eq(s, &session));
        if !still_listed {
            return;
        }
        std::thread::sleep(EXITED_TTL);
        remove_if_same(&sessions, &session);
    });
}

/// Returns when the output of an ended shell is in: the terminal closed, or nothing more has come for a moment.
fn wait_for_last_output(session: &Session, reading_done: &mpsc::Receiver<()>) {
    let started = Instant::now();
    let mut seen = None;
    while started.elapsed() < EXIT_DRAIN {
        let end = session.inner.lock().unwrap().ring.end();
        if seen.replace(end) == Some(end) {
            return;
        }
        if reading_done.recv_timeout(EXIT_QUIET) != Err(mpsc::RecvTimeoutError::Timeout) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Attach to `id` on a thread of its own, as a connection does: the client's end, once the session has answered, and
    /// whether the session was new.
    fn attached(sessions: &Sessions, id: &'static str) -> (UnixStream, bool) {
        let (mut client, server) = UnixStream::pair().unwrap();
        let sessions = sessions.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(server.try_clone().unwrap());
            let _ = attach(server, reader, &sessions, id, 0, 80, 24);
        });
        client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let (mut decoder, mut buf) = (Decoder::new(), [0u8; 4096]);
        loop {
            let n = client.read(&mut buf).expect("the session answers");
            assert!(n > 0, "the session answers");
            for frame in decoder.push(&buf[..n]).unwrap() {
                if let Frame::Hello { created, .. } = frame {
                    return (client, created);
                }
            }
        }
    }

    /// Drop the client, and wait until the session has noticed.
    fn left(sessions: &Sessions, id: &str, client: UnixStream) -> Arc<Session> {
        drop(client);
        let session = sessions.lock().unwrap().get(id).cloned().expect("the session stays");
        let deadline = Instant::now() + Duration::from_secs(10);
        while session.inner.lock().unwrap().client.is_some() {
            assert!(Instant::now() < deadline, "the dropped client is noticed");
            std::thread::sleep(Duration::from_millis(5));
        }
        session
    }

    /// Somebody attaches after it was decided to end a session nobody had open, and before it is gone. They got the session
    /// that was about to be killed.
    #[test]
    fn an_attach_does_not_get_a_session_that_is_being_ended() {
        let sessions: Sessions = Arc::default();
        let (client, created) = attached(&sessions, "t1");
        assert!(created);
        let old = left(&sessions, "t1", client);
        assert!(claim_end(&old, |inner| inner.client.is_none()));
        let late = {
            let sessions = sessions.clone();
            std::thread::spawn(move || attached(&sessions, "t1"))
        };
        std::thread::sleep(Duration::from_millis(100));
        assert!(!late.is_finished(), "it waits for the old session to go");
        assert!(end_session(&sessions, "t1", Some(&old)));
        let (_client, created) = late.join().unwrap();
        assert!(created, "and gets a new one");
        assert_eq!(end_detached(&sessions, "t1"), b"attached\n");
        assert!(end_session(&sessions, "t1", None));
    }

    /// One computer leaves a session while another opens it: either the session is in use and stays, or it is ended and the
    /// other computer has a new one.
    #[test]
    fn a_session_opened_while_it_is_ended_is_never_taken_from_who_opened_it() {
        let sessions: Sessions = Arc::default();
        for round in 0..40 {
            let (client, _) = attached(&sessions, "t2");
            left(&sessions, "t2", client);
            let start = Arc::new(std::sync::Barrier::new(2));
            let leaves = {
                let (sessions, start) = (sessions.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    std::thread::sleep(Duration::from_micros(round * 5));
                    end_detached(&sessions, "t2")
                })
            };
            start.wait();
            let (_client, created) = attached(&sessions, "t2");
            let ended = leaves.join().unwrap() == b"ok\n";
            assert_eq!(ended, created, "round {round}: the session was ended, and who opened it has a new one");
            assert!(end_session(&sessions, "t2", None), "round {round}: who opened it still has it");
        }
    }
}
