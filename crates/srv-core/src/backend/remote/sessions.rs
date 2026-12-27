// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The durable sessions on an SSH host (spec §7.6): what the helper's daemon
//! holds there, which pane (if any) each belongs to, and ending one. Behind
//! Connectors → Remotes' "Sessions…".

use std::time::Duration;

use serde::Serialize;

use super::host::HostSsh;
use crate::backend::blockcontroller::durable_ssh::{
    helper_path, valid_session_id, META_KEY_SESSION_ID,
};
use crate::backend::obj::{self, Block};
use crate::backend::storage::store::Store;
use crate::backend::tmux::{self, Socket};

/// `ssh` exits 127 when the remote shell cannot find the command: no helper.
const EXIT_COMMAND_NOT_FOUND: i32 = 127;

/// The backend holding a listed session: AgentMux's helper (the framed daemon) or tmux.
pub const BACKEND_HELPER: &str = "helper";
pub const BACKEND_TMUX: &str = "tmux";

/// How long listing or ending may take. ssh may first ask the user something
/// (askpass: a password, a passphrase, a new host key), and its dialog waits
/// up to two minutes (`connections::ask_user`), so this covers that plus the
/// command itself.
const LIMIT: Duration = Duration::from_secs(150);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HostSession {
    /// The session id (`remote:session_id` of the pane that made it).
    pub id: String,
    /// How much output the session has produced, in bytes.
    #[ts(type = "number")]
    pub bytes: u64,
    /// The shell's exit code, once it has exited (the daemon keeps an exited
    /// session for a few minutes so a reattach still sees how it ended).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub exited: Option<i32>,
    /// The pane on this connection holding the session; none for an orphan.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub blockid: Option<String>,
    /// Which backend holds it: `helper` (AgentMux's daemon) or `tmux` (§4.1, §4.4).
    pub backend: String,
}

/// The helper's `list`: one `id end exited` line per session, `exited` a code
/// or `-`. Lines that are not that are skipped, never guessed at.
pub fn parse_list(text: &str) -> Vec<HostSession> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let (id, end, exited) = (words.next()?, words.next()?, words.next()?);
            if words.next().is_some() || !valid_session_id(id) {
                return None;
            }
            let exited = match exited {
                "-" => None,
                code => Some(code.parse().ok()?),
            };
            Some(HostSession {
                id: id.to_string(),
                bytes: end.parse().ok()?,
                exited,
                blockid: None,
                backend: BACKEND_HELPER.to_string(),
            })
        })
        .collect()
}

/// The tmux sessions on AgentMux's own socket: one session name per line, names AgentMux will
/// accept only (§4.2, §4.4). tmux reports no output size, so `bytes` is 0 and the list shows the
/// `tmux` mark instead.
pub fn parse_tmux_list(text: &str) -> Vec<HostSession> {
    text.lines()
        .map(str::trim)
        .filter(|line| valid_session_id(line))
        .map(|id| HostSession {
            id: id.to_string(),
            bytes: 0,
            exited: None,
            blockid: None,
            backend: BACKEND_TMUX.to_string(),
        })
        .collect()
}

/// Mark each session with the pane on `conn` that holds it.
pub fn attribute(sessions: &mut [HostSession], blocks: &[Block], conn: &str) {
    for s in sessions.iter_mut() {
        s.blockid = blocks
            .iter()
            .find(|b| {
                obj::meta_get_string(&b.meta, META_KEY_SESSION_ID, "") == s.id
                    && super::conn::same_connection(
                        &obj::meta_get_string(
                            &b.meta,
                            crate::backend::blockcontroller::META_KEY_CONNECTION,
                            "",
                        ),
                        conn,
                    )
            })
            .map(|b| b.oid.clone());
    }
}

/// Where ssh's prompts go: the user's pane `block_id` (its window), with
/// srv's auth key for the askpass helper.
#[derive(Debug, Clone, Copy)]
pub struct AskIn<'a> {
    pub block_id: &'a str,
    pub auth_key: &'a str,
}

fn host_for(
    conn: &str,
    ask: Option<AskIn<'_>>,
) -> Result<(HostSsh, Option<super::askpass::Revoke>), String> {
    let mut host = HostSsh::for_connection(conn)?;
    let grant = ask.and_then(|a| host.ask_user_in(a.block_id, conn, a.auth_key));
    Ok((host, grant))
}

/// The tmux sessions on `conn`'s host, from AgentMux's own server only (§4.2, §3.5). Best
/// effort: a host with no tmux, or whose probe cannot run here, lists none, and the helper's
/// sessions are still returned by [`list`].
async fn tmux_sessions(conn: &str, path_override: Option<&str>) -> Vec<HostSession> {
    let Ok(probe) = tmux::probe_cached(conn, path_override).await else {
        return Vec::new();
    };
    let words = ["list-sessions", "-F", "#{session_name}"];
    let Ok(out) = probe.run(&Socket::agentmux(), &words).await else {
        return Vec::new();
    };
    if !out.success() {
        return Vec::new();
    }
    parse_tmux_list(&out.stdout_lossy())
}

/// The sessions on `conn`'s host, each with its pane: the helper's and tmux's, marked by
/// `backend`. A host without this version's helper has none of the helper's.
pub async fn list(
    store: &Store,
    conn: &str,
    ask: Option<AskIn<'_>>,
    path_override: Option<&str>,
) -> Result<Vec<HostSession>, String> {
    let (host, _grant) = host_for(conn, ask)?;
    let mut sessions = Vec::new();
    let out = host
        .run(&format!("{} list", helper_path()), None, LIMIT)
        .await?;
    if out.code != Some(EXIT_COMMAND_NOT_FOUND) {
        sessions.extend(parse_list(&out.ok()?));
    }
    sessions.extend(tmux_sessions(conn, path_override).await);
    let blocks = store.get_all::<Block>().map_err(|e| e.to_string())?;
    attribute(&mut sessions, &blocks, conn);
    Ok(sessions)
}

/// Whether a helper `end` exit code is the helper's own failure (so the person sees it), rather
/// than "no helper here" (127, tmux may hold the session) or "the helper does not hold it" (0).
fn helper_failed(code: Option<i32>) -> bool {
    code != Some(0) && code != Some(EXIT_COMMAND_NOT_FOUND)
}

/// End session `id` on `conn`'s host: its shell and everything it started. `false` if the host
/// had no such session. The helper is asked first; a session that is not the helper's (or a host
/// without this version's helper) may be one of tmux's, which is ended on AgentMux's own socket
/// (§4.4). A helper that answered with a failure returns its own reason.
pub async fn end(
    conn: &str,
    id: &str,
    ask: Option<AskIn<'_>>,
    path_override: Option<&str>,
) -> Result<bool, String> {
    if !valid_session_id(id) {
        return Err(format!("{id:?} is not a session id"));
    }
    let (host, _grant) = host_for(conn, ask)?;
    let out = host
        .run(
            &format!("{} end --session {id}", helper_path()),
            None,
            LIMIT,
        )
        .await?;
    if helper_failed(out.code) {
        // The helper answered and failed: its reason is the answer, not "already gone".
        return out.ok().map(|_| false);
    }
    if out.code == Some(0) && out.ok()?.trim() == "ok" {
        return Ok(true);
    }
    let Ok(probe) = tmux::probe_cached(conn, path_override).await else {
        return Ok(false);
    };
    let Ok(out) = probe
        .run(&Socket::agentmux(), &["kill-session", "-t", id])
        .await
    else {
        return Ok(false);
    };
    Ok(out.success())
}

/// How ending a session nothing here is attached to went ([`end_detached`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndedDetached {
    Ended,
    /// Somebody is attached to it, from another computer or another AgentMux: it was left alone.
    InUse,
    NotFound,
    /// The host doesn't have this version's helper: a session an older one holds may still run.
    NoHelper,
}

/// The helper's answer to `end-detached`; `None` when it doesn't hold the session, so tmux may.
fn helper_answer(stdout: &str) -> Result<Option<EndedDetached>, String> {
    match stdout.trim() {
        "ok" => Ok(Some(EndedDetached::Ended)),
        "attached" => Ok(Some(EndedDetached::InUse)),
        "none" | "" => Ok(None),
        _ => Err("the helper running there is an older one, which can't say whether the session is in use".into()),
    }
}

/// As [`end`], for a session nothing here is attached to: the host leaves it alone when somebody is. ssh asks nothing. A
/// helper too old to know the question ends nothing, and that is an error.
pub async fn end_detached(conn: &str, id: &str, path_override: Option<&str>) -> Result<EndedDetached, String> {
    let name = tmux::SessionName::from_id(id).map_err(|_| format!("{id:?} is not a session id"))?;
    let (host, _grant) = host_for(conn, None)?;
    let out = host.run(&format!("{} end-detached --session {id}", helper_path()), None, LIMIT).await?;
    let gone = if out.code == Some(EXIT_COMMAND_NOT_FOUND) { EndedDetached::NoHelper } else { EndedDetached::NotFound };
    if gone == EndedDetached::NotFound {
        if let Some(answer) = helper_answer(&out.ok()?)? {
            return Ok(answer);
        }
    }
    let Ok(probe) = tmux::probe_cached(conn, path_override).await else { return Ok(gone) };
    let argv = tmux::end_detached_argv(&name);
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    Ok(match probe.run(&Socket::agentmux(), &words).await {
        Ok(out) if out.success() && out.stdout_lossy().contains(tmux::STILL_ATTACHED) => EndedDetached::InUse,
        Ok(out) if out.success() => EndedDetached::Ended,
        _ => gone,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helper_list_is_read_line_by_line() {
        let got =
            parse_list("amx-1 1024 -\namx-2 7 0\n\ngarbage\namx-3 x -\na;b 1 -\namx-4 1 - extra\n");
        assert_eq!(
            got,
            vec![
                HostSession {
                    id: "amx-1".into(),
                    bytes: 1024,
                    exited: None,
                    blockid: None,
                    backend: BACKEND_HELPER.into()
                },
                HostSession {
                    id: "amx-2".into(),
                    bytes: 7,
                    exited: Some(0),
                    blockid: None,
                    backend: BACKEND_HELPER.into()
                },
            ]
        );
    }

    #[test]
    fn tmux_sessions_are_read_from_agentmuxs_own_server_and_marked() {
        let got = parse_tmux_list("amx-1\n\n  amx-2  \r\nnot a name\n../x\n");
        assert_eq!(
            got,
            vec![
                HostSession {
                    id: "amx-1".into(),
                    bytes: 0,
                    exited: None,
                    blockid: None,
                    backend: BACKEND_TMUX.into()
                },
                HostSession {
                    id: "amx-2".into(),
                    bytes: 0,
                    exited: None,
                    blockid: None,
                    backend: BACKEND_TMUX.into()
                },
            ]
        );
    }

    #[test]
    fn only_a_helper_that_answered_with_a_failure_is_an_error() {
        assert!(helper_failed(Some(1)), "a helper failure keeps its own reason");
        assert!(helper_failed(Some(255)), "ssh's own failure is the reason End failed");
        assert!(helper_failed(None), "a helper killed by a signal is not 'already gone'");
        assert!(!helper_failed(Some(0)), "an answer (ok or not) lets tmux be asked");
        assert!(!helper_failed(Some(EXIT_COMMAND_NOT_FOUND)), "no helper here: tmux may hold it");
    }

    #[test]
    fn only_a_helper_that_knows_the_question_ends_a_session_nobody_is_attached_to() {
        assert_eq!(helper_answer("ok\n"), Ok(Some(EndedDetached::Ended)));
        assert_eq!(helper_answer("attached\n"), Ok(Some(EndedDetached::InUse)));
        assert_eq!(helper_answer("none\n"), Ok(None), "tmux may hold it");
        assert_eq!(helper_answer(""), Ok(None), "no daemon runs there");
        assert!(helper_answer("\u{f}\0\0\0\u{b}bad request").is_err(), "an older daemon refuses the line");
    }

    #[test]
    fn a_session_belongs_to_the_pane_on_its_connection() {
        let block = |oid: &str, conn: &str, sid: &str| {
            let mut b = Block {
                oid: oid.into(),
                ..Default::default()
            };
            b.meta.insert("connection".into(), serde_json::json!(conn));
            b.meta
                .insert(META_KEY_SESSION_ID.into(), serde_json::json!(sid));
            b
        };
        let blocks = vec![
            block("b-other-host", "other", "amx-1"),
            block("b-here", "user@box", "amx-1"),
            block("b-none", "user@box", "amx-9"),
        ];
        let mut sessions = parse_list("amx-1 5 -\namx-2 5 -\n");
        attribute(&mut sessions, &blocks, "user@box");
        assert_eq!(sessions[0].blockid.as_deref(), Some("b-here"));
        // An orphan: no pane holds it.
        assert_eq!(sessions[1].blockid, None);
    }
}
