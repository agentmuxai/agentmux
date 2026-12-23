// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The durable sessions on an SSH host (spec §7.6): what the helper's daemon
//! holds there, which pane (if any) each belongs to, and ending one. Behind
//! Connectors → Remotes' "Sessions…".

use std::time::Duration;

use serde::Serialize;

use super::helper_install::{any_end_command, any_list_command, NO_HELPER_ANSWERED};
use super::host::{HostOutput, HostSsh};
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

/// Why [`list`] failed when the host has a helper folder that no installed version answers from.
pub const UNCOUNTED: &str = "The sessions on this host could not be counted: the AgentMux helper there did not answer.";

/// The helper's sessions on a host, `run` running a command there. Without this version's helper (an upgrade that has
/// not installed it yet) every installed version is asked, so sessions an older one holds are not reported as none.
async fn helper_sessions<F: std::future::Future<Output = Result<HostOutput, String>>>(
    mut run: impl FnMut(String) -> F,
) -> Result<Vec<HostSession>, String> {
    let out = run(format!("{} list", helper_path())).await?;
    if out.code != Some(EXIT_COMMAND_NOT_FOUND) {
        return Ok(parse_list(&out.ok()?));
    }
    let out = run(any_list_command()).await?;
    if out.code == Some(NO_HELPER_ANSWERED) {
        return Err(UNCOUNTED.to_string());
    }
    let mut sessions = parse_list(&out.ok()?);
    // Two versions can report one session.
    let mut seen = std::collections::HashSet::new();
    sessions.retain(|s| seen.insert(s.id.clone()));
    Ok(sessions)
}

/// What "Remove helper" says ends with it, for `running` helper sessions (`None`: they can't be counted).
fn ends_line(running: Option<usize>) -> String {
    match running {
        None => "Its sessions could not be counted: any running there end, with everything running in them.".to_string(),
        Some(0) => "No sessions are running there.".to_string(),
        Some(1) => "The 1 session running there ends, with everything running in it.".to_string(),
        Some(n) => format!("The {n} sessions running there end, with everything running in them."),
    }
}

/// Ask to remove a helper until the person's yes covers what runs there now: the sessions are counted
/// again after the answer, and it asks again when there are more than it named. `ask` shows the line
/// about what ends and answers yes or no. The answer is the count the person agreed to.
pub async fn confirm_removal<C, A>(
    mut count: impl FnMut() -> C,
    mut ask: impl FnMut(String) -> A,
) -> Result<Option<usize>, String>
where
    C: std::future::Future<Output = Result<Option<usize>, String>>,
    A: std::future::Future<Output = Result<bool, String>>,
{
    let mut told = count().await?;
    let mut since = "";
    loop {
        if !ask(format!("{since}{}", ends_line(told))).await? {
            return Err("kept: the user chose not to remove it".to_string());
        }
        let now = count().await?;
        // Told that they can't be counted, the person agreed to whatever runs there.
        let grew = match (told, now) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(told), Some(now)) => now > told,
        };
        if !grew {
            return Ok(told);
        }
        told = now;
        since = "More sessions started since you were asked. ";
    }
}

/// The sessions on `conn`'s host, each with its pane: the helper's and tmux's, marked by
/// `backend`.
pub async fn list(
    store: &Store,
    conn: &str,
    ask: Option<AskIn<'_>>,
    path_override: Option<&str>,
) -> Result<Vec<HostSession>, String> {
    let (host, _grant) = host_for(conn, ask)?;
    let mut sessions = helper_sessions(|cmd| {
        let host = &host;
        async move { host.run(&cmd, None, LIMIT).await }
    })
    .await?;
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
    if out.code == Some(EXIT_COMMAND_NOT_FOUND) {
        // This version's helper is not there: an older one may hold the session.
        let older = host.run(&any_end_command(id), None, LIMIT).await?;
        if older.ok()?.trim() == "ok" {
            return Ok(true);
        }
    } else if out.code == Some(0) && out.ok()?.trim() == "ok" {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A host where this version's helper is missing (127) and `older` is what asking the installed ones answers.
    async fn without_this_version(older: (i32, &'static str)) -> Result<Vec<HostSession>, String> {
        helper_sessions(move |cmd| async move {
            let (code, stdout) = if cmd == format!("{} list", helper_path()) { (EXIT_COMMAND_NOT_FOUND, "") } else { older };
            Ok(HostOutput { code: Some(code), stdout: stdout.to_string(), stderr: String::new() })
        })
        .await
    }

    #[tokio::test]
    async fn an_older_helpers_sessions_are_listed() {
        let got = without_this_version((0, "amx-1 5 -\namx-1 5 -\n")).await.unwrap();
        assert_eq!(got.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["amx-1"]);
        assert!(without_this_version((0, "")).await.unwrap().is_empty());
        assert_eq!(without_this_version((NO_HELPER_ANSWERED, "")).await.unwrap_err(), UNCOUNTED);
    }

    /// [`confirm_removal`] with the counts the host gives in turn and a person who always says yes:
    /// what it returned and what it asked.
    async fn confirmed(counts: &[Result<Option<usize>, &str>]) -> (Result<Option<usize>, String>, Vec<String>) {
        let mut counts = counts.iter().map(|c| c.map_err(str::to_string));
        let asked = std::cell::RefCell::new(Vec::new());
        let got = confirm_removal(
            || std::future::ready(counts.next().expect("another count")),
            |line| {
                asked.borrow_mut().push(line);
                std::future::ready(Ok(true))
            },
        )
        .await;
        (got, asked.into_inner())
    }

    #[tokio::test]
    async fn a_session_that_starts_during_the_question_is_asked_about() {
        let (got, asked) = confirmed(&[Ok(Some(1)), Ok(Some(2)), Ok(Some(2))]).await;
        assert_eq!(got.unwrap(), Some(2));
        assert_eq!(asked.len(), 2);
        assert!(asked[1].starts_with("More sessions started") && asked[1].contains("The 2 sessions"), "{asked:?}");
    }

    #[tokio::test]
    async fn no_new_session_is_one_question() {
        for counts in [[Ok(Some(2)), Ok(Some(1))], [Ok(None), Ok(Some(3))]] {
            let (got, asked) = confirmed(&counts).await;
            assert!(got.is_ok());
            assert_eq!(asked.len(), 1);
        }
        let (got, _) = confirmed(&[Ok(Some(1)), Err("ssh failed")]).await;
        assert_eq!(got.unwrap_err(), "ssh failed", "nothing is removed when the recount fails");
    }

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
