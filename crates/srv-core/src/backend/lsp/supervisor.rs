// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// LspSupervisor — spawns language-server child processes and proxies
// LSP messages between the editor pane and the server.
//
// Design notes:
//   * One server per (workspace_root, language). Same workspace open in
//     two panes shares one server (refcounted).
//   * Backend is a dumb proxy: it frames messages on the wire and
//     forwards bodies. LSP semantics (didOpen, …) are enforced on the
//     frontend in LspClient. The one exception is `initialize`, which a
//     shared server is sent once (handshake.rs).
//   * Server stdout is read on a tokio task; each framed message is
//     broadcast as a `lsp:message` event on the EventBus.
//   * Process is killed on supervisor drop (kill_on_drop=true).
//
// Spec: docs/specs/SPEC_EDITOR_LSP_AND_THEMES_2026-05-26.md (Tier 1).

#[cfg(windows)]
use agentmux_common::win32::NoWindow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

use super::documents::{document_message, Documents};
use super::handshake::{FromClient, Handshake};
use crate::backend::eventbus::EventBus;

pub type ServerId = String;

pub struct StartArgs {
    pub language: String,
    pub workspace_root: PathBuf,
    /// The file the server is asked for: with the root, it decides whether a server runs on the host.
    pub file_path: PathBuf,
}

pub struct StartResult {
    pub server_id: ServerId,
    pub workspace_root: String,
}

#[derive(thiserror::Error, Debug)]
pub enum LspError {
    /// The configured server binary couldn't be found on PATH. The
    /// frontend uses this to render the install banner.
    #[error("server_binary_not_found:{language}")]
    BinaryNotFound { language: String },

    #[error("unsupported language: {0}")]
    UnsupportedLanguage(String),

    /// The file, or its project folder, is one a container agent can write, or the project folder holds
    /// one: no server runs on the host for it, whatever the language. The frontend shows this as a state
    /// of its own.
    #[error("no_host_server_for_container_agent_folder")]
    ContainerAgentFolder,

    /// A document was opened by an address that is not a file's path: a server is given files only.
    #[error("not a file: {0}")]
    NotAFile(String),

    /// A message that would give a running server a folder was sent to it.
    #[error("not allowed: {0}")]
    NotAllowed(String),

    #[error("spawn failed: {0}")]
    SpawnFailed(String),

    #[error("server not running: {0}")]
    ServerNotFound(String),

    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

impl LspError {
    pub fn to_wire_string(&self) -> String {
        self.to_string()
    }
}

struct ServerHandle {
    stdin: Mutex<ChildStdin>,
    refcount: std::sync::atomic::AtomicUsize,
    child: Mutex<Child>, // hold ownership; kill_on_drop fires when the last holder lets go
    handshake: SharedHandshake,
    documents: std::sync::Mutex<Documents>,
}

/// How long a caller waits for a server to take the news that a window's files are closed.
const CLOSE_WITHIN: Duration = Duration::from_secs(2);

/// One message to a server, framed as the protocol has it: `Content-Length: <bytes>\r\n\r\n` and the body.
async fn write_message(
    stdin: &mut (impl AsyncWrite + Unpin),
    message_json: &str,
) -> std::io::Result<()> {
    let body = message_json.as_bytes();
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    stdin.write_all(header.as_bytes()).await?;
    stdin.write_all(body).await?;
    stdin.flush().await
}

/// Runs `write` to its end in a task of its own, and waits for it no longer than `within`: whether it was done by
/// then. A write dropped part way leaves half a message, and a server reads every later one wrongly.
async fn wait_for_write(
    within: Duration,
    write: impl std::future::Future<Output = std::io::Result<()>> + Send + 'static,
) -> bool {
    matches!(
        tokio::time::timeout(within, tokio::spawn(write)).await,
        Ok(Ok(Ok(())))
    )
}

/// One server's `initialize`, seen by `send` and by the task reading the server.
type SharedHandshake = Arc<std::sync::Mutex<Handshake>>;

/// A message of the server `server_id`, to every client; each takes what is its own.
fn broadcast_message(event_bus: &EventBus, server_id: &str, message: serde_json::Value) {
    let event = crate::backend::mps_events::LspMessageEvent { server_id: server_id.to_string(), message };
    event_bus.broadcast_event(&EventBus::typed_ws_event::<crate::backend::mps_events::LspMessage>(&event, String::new()));
}

impl ServerHandle {
    /// `window` has none of the server's files open any more: the server is told of those no other window has.
    /// A server that reads nothing keeps the task, and the lock, until [`Self::end`] kills it.
    async fn forget_window(self: &Arc<Self>, window: &str) {
        let (handle, window) = (self.clone(), window.to_string());
        // The task is in line for the lock before the caller stops waiting, so what is sent afterwards comes later.
        let told = wait_for_write(CLOSE_WITHIN, async move {
            let mut stdin = handle.stdin.lock().await;
            let closed = handle
                .documents
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .window_gone(&window);
            for message in closed {
                write_message(&mut *stdin, &message.to_string()).await?;
            }
            Ok(())
        })
        .await;
        if !told {
            tracing::warn!("LSP: a server has not taken the closing of a window's files");
        }
    }

    /// Ends the process now. Taking the handle out of the map is not enough: a `send` that is writing to the
    /// server holds the handle too (and may wait on a server that reads nothing), and the child lives as long
    /// as any holder does.
    async fn end(&self) {
        let _ = self.child.lock().await.kill().await;
    }
}

pub struct LspSupervisor {
    servers: Arc<Mutex<HashMap<(String, String), Arc<ServerHandle>>>>,
    /// Each connection and how many holds it has on each server, so a window that closes or reloads lets go.
    holds: Arc<Mutex<HashMap<String, HashMap<(String, String), usize>>>>,
    event_bus: Arc<EventBus>,
}

/// Refuses a server for a file or a project folder that a container agent can write, and for a project
/// folder that holds one. The check reads the disk and the store, so it runs off the async workers.
async fn on_host_only(args: &StartArgs) -> Result<(), LspError> {
    let (file, root) = (args.file_path.clone(), args.workspace_root.clone());
    let on_host = tokio::task::spawn_blocking(move || super::workspace::served_on_host(&file, &root))
        .await
    .map_err(|e| LspError::SpawnFailed(format!("the folder check did not finish: {e}")))?;
    if on_host {
        Ok(())
    } else {
        Err(LspError::ContainerAgentFolder)
    }
}

/// How often a running server's project folder is looked at again.
const RECHECK_EVERY: Duration = Duration::from_secs(5);

/// The method of the message that tells the Editor a running server was stopped because its project folder
/// came to be one a container agent can write. It is sent as a message of the server, on the server's id, so
/// every client of that server hears it.
pub const NOT_ON_HOST_NOTICE: &str = "agentmux/notOnHost";

/// The method of the message telling every client of a server that its process ended by itself. The entry is
/// removed, so the next start makes a new server.
pub const SERVER_EXITED_NOTICE: &str = "agentmux/serverExited";

/// The messages the Editor's client sends a server are `initialize` (with the root srv gave it), `initialized`,
/// and `textDocument/didOpen`, `didChange` and `didClose`: none of them hands the server a folder or a file
/// other than by `didOpen`. A client that adds a folder to a running server is refused here.
const FOLDER_MESSAGES: [&str; 1] = ["workspace/didChangeWorkspaceFolders"];

/// Whether `message_json` is a message that gives a running server a folder ([`FOLDER_MESSAGES`]). A message
/// that does not name one of them is not parsed: a `didChange` carries the whole buffer on every keystroke.
fn adds_a_folder(message_json: &str) -> bool {
    if !FOLDER_MESSAGES.iter().any(|method| message_json.contains(method)) {
        return false;
    }
    serde_json::from_str::<serde_json::Value>(message_json)
        .ok()
        .and_then(|m| m.get("method").and_then(serde_json::Value::as_str).map(|m| FOLDER_MESSAGES.contains(&m)))
        .unwrap_or(false)
}

/// The file a `textDocument/didOpen` message opens, which is what a server is given to serve: `None` for any
/// other message, `Some(None)` for a document whose address is not a file's path. A message that does not name
/// `textDocument/didOpen` is not parsed.
fn opened_document(message_json: &str) -> Option<Option<PathBuf>> {
    if !message_json.contains("textDocument/didOpen") {
        return None;
    }
    let message: serde_json::Value = serde_json::from_str(message_json).ok()?;
    if message.get("method")?.as_str()? != "textDocument/didOpen" {
        return None;
    }
    let uri = message.pointer("/params/textDocument/uri").and_then(serde_json::Value::as_str);
    Some(uri.and_then(|uri| url::Url::parse(uri).ok()).and_then(|url| url.to_file_path().ok()))
}

impl LspSupervisor {
    pub fn new(event_bus: Arc<EventBus>) -> Self {
        Self {
            servers: Arc::new(Mutex::new(HashMap::new())),
            holds: Arc::new(Mutex::new(HashMap::new())),
            event_bus,
        }
    }

    /// Counts one more user of the server running for `key`; false when there is none.
    async fn attach(&self, key: &(String, String), connection: Option<&str>) -> bool {
        let servers = self.servers.lock().await;
        let running = servers.get(key);
        if let Some(handle) = running {
            handle.refcount.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.record_hold(connection, key).await;
        }
        running.is_some()
    }

    async fn record_hold(&self, connection: Option<&str>, key: &(String, String)) {
        if let Some(connection) = connection {
            let mut holds = self.holds.lock().await;
            *holds.entry(connection.to_string()).or_default().entry(key.clone()).or_default() += 1;
        }
    }

    /// Start (or attach to existing) server for `(workspace_root, language)`, with no owning connection.
    pub async fn start(&self, args: StartArgs) -> Result<StartResult, LspError> {
        self.start_owned(None, args).await
    }

    /// Start (or attach to existing) server and remember that `connection` holds it.
    pub async fn start_for(&self, connection: &str, args: StartArgs) -> Result<StartResult, LspError> {
        self.start_owned(Some(connection), args).await
    }

    /// Spawn the server process and start its stdout/stderr readers (stdout also watches the process ending).
    async fn spawn_and_watch(
        &self,
        args: &StartArgs,
        lang: &str,
        key: &(String, String),
        server_id: &str,
    ) -> Result<Arc<ServerHandle>, LspError> {
        // Resolve binary on PATH. Phase 1 is opinionated about supported
        // languages — see `binary_for_language`.
        let binary = binary_for_language(lang)
            .ok_or_else(|| LspError::UnsupportedLanguage(lang.to_string()))?;
        let resolved = which::which(binary).map_err(|_| LspError::BinaryNotFound {
            language: lang.to_string(),
        })?;

        tracing::info!(
            language = %lang,
            workspace = %args.workspace_root.to_string_lossy(),
            binary = %resolved.display(),
            "LSP: spawning server"
        );

        let mut cmd = Command::new(&resolved);
        // A long-lived third-party language server. Not ours, not a helper, so it
        // gets the strict policy — no instance identity, no API endpoint.
        crate::backend::pane_env::sanitize_external_command(&mut cmd);
        // typescript-language-server, pyright-langserver, gopls — all use --stdio
        // by convention. rust-analyzer reads from stdio without a flag (the
        // flag is ignored). Safe to pass on all.
        cmd.arg("--stdio")
            .current_dir(&args.workspace_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        // On Windows: suppress console-window allocation. Spawned from the
        // windowless srv without CREATE_NO_WINDOW, each LSP server (ts-language-
        // server, pyright, gopls, rust-analyzer) opens a Windows Terminal window
        // (Win11 default-terminal handler). stdio is piped, so no console is
        // needed. See docs/retro/retro-windows-terminal-window-leak-2026-06-21.md.
        #[cfg(windows)]
        {
            cmd.no_window();
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| LspError::SpawnFailed(e.to_string()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| LspError::SpawnFailed("no stdin".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| LspError::SpawnFailed("no stdout".to_string()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| LspError::SpawnFailed("no stderr".to_string()))?;

        let handle = Arc::new(ServerHandle {
            stdin: Mutex::new(stdin),
            refcount: std::sync::atomic::AtomicUsize::new(1),
            child: Mutex::new(child),
            handshake: SharedHandshake::default(),
            documents: Default::default(),
        });

        self.watch(stdout, stderr, &handle, key, server_id);

        Ok(handle)
    }

    /// The tasks that read a new server: what it says goes to its clients, and its end is noticed.
    fn watch(&self, stdout: ChildStdout, stderr: ChildStderr, handle: &Arc<ServerHandle>, key: &(String, String), server_id: &str) {
        let handshake = handle.handshake.clone();
        // Spawn the stdout reader. Each framed message becomes an
        // `lsp:message` WSEvent broadcast for the frontend to dispatch.
        let event_bus = self.event_bus.clone();
        let server_id_for_stdout = server_id.to_string();
        let key_for_stdout = key.clone();
        let weak_handle = Arc::downgrade(handle);
        let servers_for_stdout = self.servers.clone();
        let holds_for_stdout = self.holds.clone();
        let bus_for_exit = self.event_bus.clone();
        tokio::spawn(async move {
            read_lsp_messages(stdout, server_id_for_stdout.clone(), event_bus, handshake).await;
            server_output_ended(
                weak_handle,
                key_for_stdout,
                server_id_for_stdout,
                servers_for_stdout,
                holds_for_stdout,
                bus_for_exit,
            )
            .await;
        });

        // Drain stderr — a chatty server (rust-analyzer, tsserver on errors)
        // can fill the pipe buffer and stall its own stdin/stdout. Log each
        // line via tracing so the supervisor surface remains observable.
        let server_id_for_stderr = server_id.to_string();
        tokio::spawn(async move {
            drain_lsp_stderr(stderr, server_id_for_stderr).await;
        });
    }

    async fn start_owned(&self, connection: Option<&str>, args: StartArgs) -> Result<StartResult, LspError> {
        let lang = args.language.clone();
        let root_str = args.workspace_root.to_string_lossy().to_string();
        let key = (root_str.clone(), lang.clone());
        let server_id = make_server_id(&root_str, &lang);

        // The answer is about the folder, so it comes first: before a running server is attached to and
        // before the language is looked at.
        on_host_only(&args).await?;
        if self.attach(&key, connection).await {
            return Ok(StartResult { server_id, workspace_root: root_str });
        }

        let handle = self.spawn_and_watch(&args, &lang, &key, &server_id).await?;

        // Re-check under the second lock — a concurrent start() for the same
        // (workspace, language) could have raced past the fast-path check
        // above. If so, drop our just-spawned child (kill_on_drop reaps it)
        // and bump the existing entry's refcount instead.
        let mut servers = self.servers.lock().await;
        if let Some(existing) = servers.get(&key) {
            existing
                .refcount
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.record_hold(connection, &key).await;
            drop(servers);
            drop(handle); // releases our spawned child via kill_on_drop
            return Ok(StartResult {
                server_id,
                workspace_root: root_str,
            });
        }
        servers.insert(key.clone(), handle.clone());
        self.record_hold(connection, &key).await;
        drop(servers);
        // One that exited before it was in the map (its runtime is missing) has had no one take it out.
        let exited = matches!(handle.child.lock().await.try_wait(), Ok(Some(_)));
        if exited {
            let (servers, holds, bus) = (self.servers.clone(), self.holds.clone(), self.event_bus.clone());
            server_output_ended(Arc::downgrade(&handle), key, server_id.clone(), servers, holds, bus).await;
        }

        Ok(StartResult {
            server_id,
            workspace_root: root_str,
        })
    }

    /// Forward an LSP message (pre-serialized JSON) to the server's stdin, from no window in particular.
    pub async fn send(&self, server_id: &str, message_json: &str) -> Result<(), LspError> {
        self.send_for("", server_id, message_json).await
    }

    /// Forward an LSP message that `connection`'s window sent.
    pub async fn send_for(&self, connection: &str, server_id: &str, message_json: &str) -> Result<(), LspError> {
        let key = parse_server_id(server_id)?;
        // A server is given a file only by `didOpen`, and a running server is shared by every file under its
        // root: the file is asked about here, as `start` asks about the first one, so a file that is a link
        // into a container agent's folder is refused whichever client opens it.
        if adds_a_folder(message_json) {
            return Err(LspError::NotAllowed(server_id.to_string()));
        }
        if let Some(opened) = opened_document(message_json) {
            let file = opened.ok_or_else(|| LspError::NotAFile(server_id.to_string()))?;
            let root = PathBuf::from(&key.0);
            let on_host = tokio::task::spawn_blocking(move || super::workspace::served_on_host(&file, &root))
                .await
                .map_err(|e| LspError::SpawnFailed(format!("the folder check did not finish: {e}")))?;
            if !on_host {
                return Err(LspError::ContainerAgentFolder);
            }
        }
        let handle = {
            let servers = self.servers.lock().await;
            servers
                .get(&key)
                .cloned()
                .ok_or_else(|| LspError::ServerNotFound(server_id.to_string()))?
        };
        // Only these two are looked at; a document that merely says the word is forwarded as any other.
        if message_json.contains("initialize") {
            if let Ok(message) = serde_json::from_str::<serde_json::Value>(message_json) {
                let step = handle.handshake.lock().unwrap_or_else(|e| e.into_inner()).from_client(&message);
                match step {
                    FromClient::Forward => {}
                    FromClient::Answer(answer) => {
                        broadcast_message(&self.event_bus, server_id, answer);
                        return Ok(());
                    }
                    FromClient::Drop => return Ok(()),
                }
            }
        }
        // A document is open at the server once, however many windows have it. What it is told is decided and
        // written under the one lock, so it gets a document's versions in order.
        let mut stdin = handle.stdin.lock().await;
        let rewritten;
        let message_json = match document_message(message_json) {
            Some(message) => {
                let to_server = handle.documents.lock().unwrap_or_else(|e| e.into_inner()).from_client(connection, message);
                let Some(to_server) = to_server else { return Ok(()) };
                rewritten = to_server.to_string();
                rewritten.as_str()
            }
            None => message_json,
        };
        write_message(&mut *stdin, message_json).await?;
        Ok(())
    }

    /// Decrement refcount. When it reaches zero, drop the handle so the
    /// child process exits via `kill_on_drop`. Phase 1 does not yet
    /// implement the 60s idle grace from the spec (deferred — see
    /// supervisor.rs Open Questions follow-up).
    pub async fn stop(&self, server_id: &str) -> Result<(), LspError> {
        let key = parse_server_id(server_id)?;
        let ended = {
            let mut servers = self.servers.lock().await;
            release_server_count(&mut servers, &key, 1)
        };
        if let Some(handle) = ended {
            tracing::info!(server_id = %server_id, "LSP: shutting down (refcount=0)");
            handle.end().await;
        }
        Ok(())
    }

    /// Release one hold `connection` has on `server_id`; a connection that holds nothing for it does nothing.
    pub async fn stop_for(&self, connection: &str, server_id: &str) -> Result<(), LspError> {
        let key = parse_server_id(server_id)?;
        let mut servers = self.servers.lock().await;
        let mut holds = self.holds.lock().await;
        let held = holds.get_mut(connection).and_then(|by_key| {
            let count = by_key.get_mut(&key)?;
            *count -= 1;
            let remaining = *count;
            if remaining == 0 {
                by_key.remove(&key);
            }
            Some(remaining)
        });
        let Some(remaining) = held else {
            return Ok(());
        };
        if holds.get(connection).is_some_and(|by_key| by_key.is_empty()) {
            holds.remove(connection);
        }
        let ended = release_server_count(&mut servers, &key, 1);
        if ended.is_some() {
            for by_key in holds.values_mut() {
                by_key.remove(&key);
            }
            holds.retain(|_, by_key| !by_key.is_empty());
        }
        // The window's last hold: it has no file of this server's open, whether or not it said so.
        let left = servers.get(&key).filter(|_| remaining == 0).cloned();
        drop(holds);
        drop(servers);
        if let Some(handle) = ended {
            tracing::info!(server_id = %server_id, "LSP: shutting down (refcount=0)");
            handle.end().await;
        }
        if let Some(handle) = left {
            handle.forget_window(connection).await;
        }
        Ok(())
    }

    /// A WebSocket connection ended: release every server hold it had, ending servers left with no users.
    pub async fn release_connection(&self, connection: &str) {
        let mut servers = self.servers.lock().await;
        let mut holds = self.holds.lock().await;
        let Some(held) = holds.remove(connection) else {
            return;
        };
        let mut ended = Vec::new();
        let mut ended_keys = Vec::new();
        let mut left = Vec::new();
        for (key, count) in held {
            if let Some(handle) = release_server_count(&mut servers, &key, count) {
                tracing::info!(server_id = %make_server_id(&key.0, &key.1), "LSP: shutting down (connection closed)");
                ended.push(handle);
                ended_keys.push(key);
            } else if let Some(handle) = servers.get(&key) {
                left.push(handle.clone());
            }
        }
        if !ended_keys.is_empty() {
            for by_key in holds.values_mut() {
                for key in &ended_keys {
                    by_key.remove(key);
                }
            }
            holds.retain(|_, by_key| !by_key.is_empty());
        }
        drop(holds);
        drop(servers);
        for handle in ended {
            handle.end().await;
        }
        for handle in left {
            handle.forget_window(connection).await;
        }
    }

    /// A start can finish after its connection closed; if the connection is gone from the event bus, release what
    /// the late start recorded.
    pub async fn release_if_connection_gone(&self, connection: &str, event_bus: &EventBus) {
        if !event_bus.is_ws_registered(connection) {
            self.release_connection(connection).await;
        }
    }
}

/// Decrement a server's users by `count`, removing and returning the handle when no user is left.
fn release_server_count(
    servers: &mut HashMap<(String, String), Arc<ServerHandle>>,
    key: &(String, String),
    count: usize,
) -> Option<Arc<ServerHandle>> {
    let handle = servers.get(key)?;
    let removed = handle
        .refcount
        .fetch_update(std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst, |n| {
            Some(n.saturating_sub(count))
        })
        .map(|prev| prev <= count)
        .unwrap_or(false);
    if removed {
        servers.remove(key)
    } else {
        None
    }
}

impl LspSupervisor {
    /// Stops every running server whose project folder is no longer one the host serves: a container agent
    /// came to be able to write the folder, or a folder beneath it, after the server started. Each client of
    /// a stopped server is told on the server's id ([`NOT_ON_HOST_NOTICE`]). Returns the ids stopped.
    pub async fn stop_where_not_on_host(&self) -> Vec<ServerId> {
        let keys: Vec<(String, String)> = self.servers.lock().await.keys().cloned().collect();
        let mut stopped = Vec::new();
        for key in keys {
            let root = PathBuf::from(&key.0);
            // Where it can't be told, the server is not kept.
            let on_host = tokio::task::spawn_blocking(move || super::workspace::served_on_host(&root, &root)).await.unwrap_or(false);
            let removed = if on_host {
                None
            } else {
                let mut servers = self.servers.lock().await;
                let removed = servers.remove(&key);
                if removed.is_some() {
                    let mut holds = self.holds.lock().await;
                    for by_key in holds.values_mut() {
                        by_key.remove(&key);
                    }
                    holds.retain(|_, by_key| !by_key.is_empty());
                }
                removed
            };
            let Some(handle) = removed else { continue };
            handle.end().await;
            let server_id = make_server_id(&key.0, &key.1);
            tracing::warn!(server_id = %server_id, "LSP: stopped, its project folder is now one a container agent can write");
            let notice = serde_json::json!({ "jsonrpc": "2.0", "method": NOT_ON_HOST_NOTICE, "params": {} });
            let event = crate::backend::mps_events::LspMessageEvent { server_id: server_id.clone(), message: notice };
            self.event_bus.broadcast_event(&EventBus::typed_ws_event::<crate::backend::mps_events::LspMessage>(&event, String::new()));
            stopped.push(server_id);
        }
        stopped
    }

    /// Looks at the running servers' folders again every few seconds ([`Self::stop_where_not_on_host`]) until
    /// the supervisor is dropped. Needs a running tokio runtime.
    pub fn spawn_recheck(self: &Arc<Self>) {
        let supervisor = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(RECHECK_EVERY);
            loop {
                tick.tick().await;
                let Some(supervisor) = supervisor.upgrade() else { return };
                supervisor.stop_where_not_on_host().await;
            }
        });
    }
}

fn make_server_id(workspace_root: &str, language: &str) -> ServerId {
    // Use a sentinel separator unlikely to appear in either component.
    format!("lsp://{language}::{workspace_root}")
}

fn parse_server_id(server_id: &str) -> Result<(String, String), LspError> {
    let stripped = server_id
        .strip_prefix("lsp://")
        .ok_or_else(|| LspError::ServerNotFound(server_id.to_string()))?;
    let (lang, root) = stripped
        .split_once("::")
        .ok_or_else(|| LspError::ServerNotFound(server_id.to_string()))?;
    Ok((root.to_string(), lang.to_string()))
}

/// Phase 1 binary table — the cross-platform `--stdio`-mode binary name
/// for each supported language. Extended in Phase 3.
fn binary_for_language(language: &str) -> Option<&'static str> {
    Some(match language {
        "typescript" | "javascript" => "typescript-language-server",
        // Phase 3 candidates — pre-listed so the discovery path works
        // for follow-up phases without code churn.
        "rust" => "rust-analyzer",
        "python" => "pyright-langserver",
        "go" => "gopls",
        "c" | "cpp" => "clangd",
        _ => return None,
    })
}

/// The server process ended by itself: remove its entry if it is still this process, let go of its users, and
/// tell its clients (as `stop_where_not_on_host` does) so the next start makes a new one.
async fn server_output_ended(
    weak_handle: Weak<ServerHandle>,
    key: (String, String),
    server_id: ServerId,
    servers: Arc<Mutex<HashMap<(String, String), Arc<ServerHandle>>>>,
    holds: Arc<Mutex<HashMap<String, HashMap<(String, String), usize>>>>,
    event_bus: Arc<EventBus>,
) {
    let Some(handle) = weak_handle.upgrade() else { return };
    let handle = {
        let mut running = servers.lock().await;
        if !running.get(&key).is_some_and(|current| Arc::ptr_eq(current, &handle)) {
            return;
        }
        let Some(removed) = running.remove(&key) else { return };
        // Tell clients while the entry is still removed under the lock: a start that runs after the lock is
        // dropped makes a new server with the same id, and a later notice would mark that new one as crashed.
        let notice = serde_json::json!({ "jsonrpc": "2.0", "method": SERVER_EXITED_NOTICE, "params": {} });
        let event = crate::backend::mps_events::LspMessageEvent { server_id: server_id.clone(), message: notice };
        event_bus.broadcast_event(&EventBus::typed_ws_event::<crate::backend::mps_events::LspMessage>(&event, String::new()));
        let mut connections = holds.lock().await;
        for by_key in connections.values_mut() {
            by_key.remove(&key);
        }
        connections.retain(|_, by_key| !by_key.is_empty());
        removed
    };
    handle.end().await;
    tracing::warn!(server_id = %server_id, "LSP: server exited by itself");
}

/// Read framed LSP messages from the server's stdout. Each message is
/// broadcast as an `lsp:message` event with `{ server_id, message }`.
/// Loop exits on EOF (server died); the caller then removes the entry and tells its clients.
async fn read_lsp_messages(stdout: ChildStdout, server_id: ServerId, event_bus: Arc<EventBus>, handshake: SharedHandshake) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut content_length: usize = 0;
        // Read headers until blank line.
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line).await {
                Ok(0) => {
                    tracing::info!(server_id = %server_id, "LSP: stdout EOF (server exited)");
                    return;
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(server_id = %server_id, error = %e, "LSP: stdout read error");
                    return;
                }
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                break;
            }
            if let Some(value) = trimmed.strip_prefix("Content-Length:") {
                content_length = value.trim().parse().unwrap_or(0);
            }
            // Other headers (e.g. Content-Type) are ignored — LSP only
            // requires Content-Length.
        }
        if content_length == 0 {
            continue;
        }
        let mut buf = vec![0u8; content_length];
        if reader.read_exact(&mut buf).await.is_err() {
            tracing::warn!(server_id = %server_id, "LSP: body read failed");
            return;
        }
        let body = match std::str::from_utf8(&buf) {
            Ok(s) => s,
            Err(_) => {
                tracing::warn!(server_id = %server_id, "LSP: non-UTF8 body");
                continue;
            }
        };
        // Parse to a serde_json::Value so the frontend gets structured JSON,
        // not a string-of-JSON.
        let message = match serde_json::from_str::<serde_json::Value>(body) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(server_id = %server_id, error = %e, "LSP: invalid JSON body");
                continue;
            }
        };
        let copies = handshake.lock().unwrap_or_else(|e| e.into_inner()).from_server(&message);
        broadcast_message(&event_bus, &server_id, message);
        for copy in copies {
            broadcast_message(&event_bus, &server_id, copy);
        }
    }
}

/// Drain the server's stderr line-by-line, logging each line via tracing.
/// Without this the OS pipe buffer fills up on chatty servers (rust-analyzer
/// during indexing, tsserver on startup errors) and the server's own writes
/// block, which can stall stdin/stdout handling.
async fn drain_lsp_stderr(stderr: ChildStderr, server_id: ServerId) {
    let mut reader = BufReader::new(stderr);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) => return, // EOF
            Ok(_) => {
                tracing::debug!(
                    server_id = %server_id,
                    stderr = %line.trim_end_matches(['\r', '\n']),
                    "LSP stderr"
                );
            }
            Err(e) => {
                tracing::warn!(server_id = %server_id, error = %e, "LSP: stderr read error");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_id_roundtrip() {
        let id = make_server_id("/Users/asaf/project", "typescript");
        let (root, lang) = parse_server_id(&id).unwrap();
        assert_eq!(root, "/Users/asaf/project");
        assert_eq!(lang, "typescript");
    }

    #[test]
    fn server_id_with_double_colon_in_root() {
        // Edge case — Windows paths can contain colons (`C:`); make sure
        // our separator doesn't trip them.
        let id = make_server_id("C:\\Users\\asaf\\project", "rust");
        let (root, lang) = parse_server_id(&id).unwrap();
        assert_eq!(root, "C:\\Users\\asaf\\project");
        assert_eq!(lang, "rust");
    }

    #[test]
    fn binary_lookup_table() {
        assert_eq!(binary_for_language("typescript"), Some("typescript-language-server"));
        assert_eq!(binary_for_language("javascript"), Some("typescript-language-server"));
        assert_eq!(binary_for_language("rust"), Some("rust-analyzer"));
        assert_eq!(binary_for_language("python"), Some("pyright-langserver"));
        assert_eq!(binary_for_language("go"), Some("gopls"));
        assert_eq!(binary_for_language("c"), Some("clangd"));
        assert_eq!(binary_for_language("cpp"), Some("clangd"));
        assert_eq!(binary_for_language("brainfuck"), None);
    }

    fn start_args(language: &str, root: &std::path::Path) -> StartArgs {
        StartArgs { language: language.to_string(), workspace_root: root.to_path_buf(), file_path: root.join("a.ts") }
    }

    #[tokio::test]
    async fn a_container_agents_folder_gets_no_server_on_the_host_in_any_language() {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, own) = (tmp.path().join("ws"), tmp.path().join("own"));
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&own).unwrap();
        crate::backend::fs_ops::container_folders::add_for_test(&ws, &format!("lsp-{}", uuid::Uuid::new_v4().simple()), "/workspace");
        let supervisor = LspSupervisor::new(Arc::new(EventBus::new()));

        for language in ["typescript", "javascript", "rust", "python", "go", "c", "cpp", "no-such-language"] {
            let refused = supervisor.start(start_args(language, &ws)).await;
            assert!(matches!(refused, Err(LspError::ContainerAgentFolder)), "{language}: {:?}", refused.err());
        }
        assert_eq!(LspError::ContainerAgentFolder.to_wire_string(), "no_host_server_for_container_agent_folder");
        assert!(supervisor.servers.lock().await.is_empty());

        // The person's own folder passes the check and goes on to the language.
        let own_folder = supervisor.start(start_args("no-such-language", &own)).await;
        assert!(matches!(own_folder, Err(LspError::UnsupportedLanguage(_))), "{:?}", own_folder.err());
    }

    /// A child that stays up and reads nothing: it stands for a language server that is running.
    fn quiet_child() -> Child {
        #[cfg(windows)]
        let mut cmd = {
            let mut cmd = Command::new("ping");
            cmd.args(["-n", "120", "127.0.0.1"]);
            cmd.no_window();
            cmd
        };
        #[cfg(not(windows))]
        let mut cmd = {
            let mut cmd = Command::new("sleep");
            cmd.arg("120");
            cmd
        };
        cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        cmd.spawn().unwrap()
    }

    /// A server for `root` that is already running, as `start` leaves one.
    async fn running(supervisor: &LspSupervisor, root: &std::path::Path, language: &str) -> (ServerId, Arc<ServerHandle>) {
        running_with_users(supervisor, root, language, 1).await
    }

    async fn running_with_users(
        supervisor: &LspSupervisor,
        root: &std::path::Path,
        language: &str,
        users: usize,
    ) -> (ServerId, Arc<ServerHandle>) {
        let mut child = quiet_child();
        let stdin = child.stdin.take().unwrap();
        let handle = Arc::new(ServerHandle {
            stdin: Mutex::new(stdin),
            refcount: std::sync::atomic::AtomicUsize::new(users),
            child: Mutex::new(child),
            handshake: SharedHandshake::default(),
            documents: Default::default(),
        });
        let root = root.to_string_lossy().into_owned();
        supervisor.servers.lock().await.insert((root.clone(), language.to_string()), handle.clone());
        (make_server_id(&root, language), handle)
    }

    fn a_project(root: &std::path::Path) {
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("package.json"), "{}").unwrap();
        std::fs::write(root.join("src").join("a.ts"), "").unwrap();
    }

    fn did_open(file: &std::path::Path) -> String {
        let uri = url::Url::from_file_path(file).unwrap().to_string();
        serde_json::json!({ "jsonrpc": "2.0", "method": "textDocument/didOpen", "params": { "textDocument": { "uri": uri, "languageId": "typescript", "version": 1, "text": "" } } }).to_string()
    }

    /// A server that starts reading only after the wait still gets a whole message.
    #[tokio::test]
    async fn a_write_no_longer_waited_for_still_ends_whole() {
        let (mut ours, mut theirs) = tokio::io::duplex(16);
        let body = "x".repeat(1000);
        let sent = body.clone();
        let write = async move { write_message(&mut ours, &sent).await };
        assert!(
            !wait_for_write(Duration::from_millis(20), write).await,
            "nothing has read yet"
        );
        let mut read = String::new();
        theirs.read_to_string(&mut read).await.unwrap();
        assert_eq!(
            read,
            format!("Content-Length: {}\r\n\r\n{body}", body.len())
        );
    }

    /// A window that closes, or lets go of the server, leaves no file open at it for itself.
    #[tokio::test]
    async fn a_window_that_goes_away_has_no_file_open_any_more() {
        let tmp = tempfile::tempdir().unwrap();
        a_project(tmp.path());
        let supervisor = LspSupervisor::new(Arc::new(EventBus::new()));
        let (id, handle) = running_with_users(&supervisor, tmp.path(), "typescript", 3).await;
        let key = parse_server_id(&id).unwrap();
        let file = tmp.path().join("src").join("a.ts");
        let uri = url::Url::from_file_path(&file).unwrap().to_string();
        let open_on = |handle: &Arc<ServerHandle>| handle.documents.lock().unwrap().windows_on(&uri);
        for window in ["conn-a", "conn-b"] {
            supervisor.record_hold(Some(window), &key).await;
            supervisor.send_for(window, &id, &did_open(&file)).await.unwrap();
        }
        assert_eq!(open_on(&handle), 2);

        supervisor.release_connection("conn-a").await;
        assert_eq!(open_on(&handle), 1);
        supervisor.stop_for("conn-b", &id).await.unwrap();
        assert_eq!(open_on(&handle), 0);
    }

    fn link_file(to: &std::path::Path, at: &std::path::Path) -> bool {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(to, at).is_ok();
        #[cfg(windows)]
        return std::os::windows::fs::symlink_file(to, at).is_ok();
    }

    #[tokio::test]
    async fn a_file_that_resolves_into_a_container_agents_folder_is_not_opened_on_a_running_server() {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, own) = (tmp.path().join("ws"), tmp.path().join("own"));
        a_project(&ws);
        a_project(&own);
        crate::backend::fs_ops::container_folders::add_for_test(&ws, &format!("lsp-{}", uuid::Uuid::new_v4().simple()), "/workspace");
        let supervisor = LspSupervisor::new(Arc::new(EventBus::new()));
        let (id, _handle) = running(&supervisor, &own, "typescript").await;

        // A plain file of the project: the running server takes it.
        assert!(supervisor.send(&id, &did_open(&own.join("src").join("a.ts"))).await.is_ok());
        // Its other messages carry no file to ask about.
        assert!(supervisor.send(&id, r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#).await.is_ok());

        // A file under the project's path that is a link into the agent's folder: refused, and the answer is
        // the one `start` gives, which the Editor shows as the folder being a container agent's.
        let linked = own.join("src").join("linked.ts");
        if link_file(&ws.join("src").join("a.ts"), &linked) {
            let refused = supervisor.send(&id, &did_open(&linked)).await;
            assert!(matches!(refused, Err(LspError::ContainerAgentFolder)), "{:?}", refused.err());
            assert!(supervisor.send(&id, &did_open(&own.join("src").join("a.ts"))).await.is_ok(), "the plain file is still served");
        } else {
            eprintln!("no link could be made here: the linked file is not tried");
        }
        // A file written as a path inside the agent's folder is refused too, whatever the server's root.
        let refused = supervisor.send(&id, &did_open(&ws.join("src").join("a.ts"))).await;
        assert!(matches!(refused, Err(LspError::ContainerAgentFolder)), "{:?}", refused.err());
        // A message that gives the server a folder is refused, whatever the folder.
        let adds = r#"{"jsonrpc":"2.0","method":"workspace/didChangeWorkspaceFolders","params":{"event":{"added":[{"uri":"file:///x","name":"x"}],"removed":[]}}}"#;
        assert!(matches!(supervisor.send(&id, adds).await, Err(LspError::NotAllowed(_))));
        // A document that is no file is not given to a server.
        let not_a_file = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"untitled:one","languageId":"typescript","version":1,"text":""}}}"#;
        assert!(matches!(supervisor.send(&id, not_a_file).await, Err(LspError::NotAFile(_))));
    }

    fn did_open_uri(uri: &str) -> String {
        format!(r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{uri}","languageId":"typescript","version":1,"text":""}}}}}}"#)
    }

    #[test]
    fn a_network_path_is_the_file_it_names_on_windows_and_no_file_elsewhere() {
        let opened = opened_document(&did_open_uri("file://fileserver/share/src/a%20b.ts")).expect("a didOpen");
        if cfg!(windows) {
            assert_eq!(opened, Some(PathBuf::from(r"\\fileserver\share\src\a b.ts")));
        } else {
            assert_eq!(opened, None, "a host in a file address is no path here");
        }
        let plain = opened_document(&did_open_uri("file:///proj/src/a.ts")).expect("a didOpen");
        assert!(plain.is_some() || cfg!(windows), "a path's address still names its file");
    }

    #[tokio::test]
    async fn ending_a_connection_releases_the_server_it_started() {
        let tmp = tempfile::tempdir().unwrap();
        let own = tmp.path().join("own");
        a_project(&own);
        let supervisor = LspSupervisor::new(Arc::new(EventBus::new()));
        let (id, held) = running_with_users(&supervisor, &own, "typescript", 0).await;

        let attached = supervisor.start_for("conn-a", start_args("typescript", &own)).await.unwrap();
        assert_eq!(attached.server_id, id);
        assert_eq!(supervisor.servers.lock().await.len(), 1, "the connection is its one user");

        supervisor.release_connection("conn-a").await;
        assert!(supervisor.servers.lock().await.is_empty(), "the server has no user left");
        assert!(held.child.lock().await.try_wait().unwrap().is_some(), "the process has ended");
    }

    #[tokio::test]
    async fn a_servers_exit_removes_its_entry_if_it_is_still_the_same_process_and_tells_clients() {
        let tmp = tempfile::tempdir().unwrap();
        let own = tmp.path().join("own");
        a_project(&own);
        let bus = Arc::new(EventBus::new());
        let mut heard = bus.register_ws("lsp-exit", "lsp-exit-tab");
        let supervisor = LspSupervisor::new(bus.clone());
        let (id, held) = running(&supervisor, &own, "typescript").await;
        let root = own.to_string_lossy().into_owned();
        let key = (root, "typescript".to_string());
        server_output_ended(
            Arc::downgrade(&held),
            key.clone(),
            id.clone(),
            supervisor.servers.clone(),
            supervisor.holds.clone(),
            bus.clone(),
        )
        .await;
        assert!(supervisor.servers.lock().await.is_empty());
        let frame = heard.priority.try_recv().expect("clients are told the server exited").to_string();
        assert!(frame.contains("lsp:message") && frame.contains(SERVER_EXITED_NOTICE), "{frame}");

        // A replacement for the same key is not removed by the old process's exit.
        let (new_id, new_held) = running(&supervisor, &own, "typescript").await;
        server_output_ended(
            Arc::downgrade(&held),
            key,
            id,
            supervisor.servers.clone(),
            supervisor.holds.clone(),
            bus,
        )
        .await;
        assert_eq!(supervisor.servers.lock().await.len(), 1);
        assert_eq!(make_server_id(&own.to_string_lossy(), "typescript"), new_id);
        assert!(new_held.child.lock().await.try_wait().unwrap().is_none());
    }

    #[cfg(unix)]
    async fn wait_for_pids(path: &std::path::Path, count: usize) -> String {
        for _ in 0..100 {
            if let Ok(text) = std::fs::read_to_string(path) {
                if text.lines().count() >= count {
                    return text;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("server did not write pid {count}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_server_that_exits_is_replaced_by_the_next_start() {
        use std::os::unix::fs::PermissionsExt;
        struct RestorePath(Option<std::ffi::OsString>);
        impl Drop for RestorePath {
            fn drop(&mut self) {
                if let Some(path) = self.0.take() {
                    std::env::set_var("PATH", path);
                }
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let own = tmp.path().join("own");
        let bin = tmp.path().join("bin");
        let pids = tmp.path().join("pids");
        a_project(&own);
        std::fs::create_dir_all(&bin).unwrap();
        let script = bin.join("typescript-language-server");
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho $$ >> '{}'\n/bin/sleep 0.3\n", pids.display()),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let old_path = std::env::var_os("PATH");
        let mut new_path = bin.clone().into_os_string();
        if let Some(old) = &old_path {
            new_path.push(":");
            new_path.push(old);
        }
        std::env::set_var("PATH", &new_path);
        let _restore = RestorePath(old_path);

        let bus = Arc::new(EventBus::new());
        let mut heard = bus.register_ws("lsp-restart", "lsp-restart-tab");
        let supervisor = LspSupervisor::new(bus);
        let first = supervisor.start_for("conn-a", start_args("typescript", &own)).await.unwrap();
        let first_pid = wait_for_pids(&pids, 1).await.lines().next().unwrap().to_string();
        let frame = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Ok(frame) = heard.priority.try_recv() {
                    let text = frame.to_string();
                    if text.contains("lsp:message") && text.contains(SERVER_EXITED_NOTICE) {
                        return text;
                    }
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("clients are told the server exited");
        assert!(frame.contains(&first.server_id), "{frame}");

        let second = supervisor.start_for("conn-a", start_args("typescript", &own)).await.unwrap();
        assert_eq!(second.server_id, first.server_id);
        let pids_now = wait_for_pids(&pids, 2).await;
        let lines: Vec<&str> = pids_now.lines().collect();
        assert_ne!(lines[0], lines[1], "the next start made a new process");
    }

    #[tokio::test]
    async fn a_start_whose_connection_ended_before_it_finished_leaves_no_server_or_hold() {
        let tmp = tempfile::tempdir().unwrap();
        let own = tmp.path().join("own");
        a_project(&own);
        let bus = Arc::new(EventBus::new());
        let _heard = bus.register_ws("conn-a", "lsp-start-race-tab");
        let supervisor = LspSupervisor::new(bus.clone());
        let (id, held) = running_with_users(&supervisor, &own, "typescript", 0).await;
        let started = supervisor.start_for("conn-a", start_args("typescript", &own)).await.unwrap();
        assert_eq!(started.server_id, id);
        assert_eq!(supervisor.servers.lock().await.len(), 1);

        // The connection ended while start was running: its websocket close had already looked before the
        // hold was recorded, so the lspstart handler's post-start check is what releases it.
        bus.unregister_ws("conn-a");
        supervisor.release_if_connection_gone("conn-a", &bus).await;
        assert!(supervisor.servers.lock().await.is_empty());
        assert!(supervisor.holds.lock().await.is_empty());
        assert!(held.child.lock().await.try_wait().unwrap().is_some());
    }

    #[tokio::test]
    async fn the_last_client_to_stop_ends_the_process_even_while_a_send_holds_the_handle() {
        let tmp = tempfile::tempdir().unwrap();
        let own = tmp.path().join("own");
        a_project(&own);
        let supervisor = LspSupervisor::new(Arc::new(EventBus::new()));
        let (id, held) = running(&supervisor, &own, "typescript").await;
        supervisor.stop(&id).await.unwrap();
        assert!(supervisor.servers.lock().await.is_empty());
        assert!(held.child.lock().await.try_wait().unwrap().is_some(), "the process has ended");
    }

    #[tokio::test]
    async fn a_running_server_is_stopped_when_its_folder_comes_to_hold_a_container_agents_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        a_project(&a);
        a_project(&b);
        let bus = Arc::new(EventBus::new());
        let mut heard = bus.register_ws("lsp-recheck", "lsp-recheck-tab");
        let supervisor = LspSupervisor::new(bus);
        // A holder of a's handle that outlives the stop, as a `send` that is writing to the server does.
        let (id_a, held_a) = running(&supervisor, &a, "typescript").await;
        let (id_b, held_b) = running(&supervisor, &b, "typescript").await;

        assert!(supervisor.stop_where_not_on_host().await.is_empty(), "nothing has changed");
        assert_eq!(supervisor.servers.lock().await.len(), 2);

        // A container agent comes to be able to write a folder beneath a's root, and one beside b.
        crate::backend::fs_ops::container_folders::add_for_test(&a.join("src"), &format!("lsp-{}", uuid::Uuid::new_v4().simple()), "/workspace");
        crate::backend::fs_ops::container_folders::add_for_test(&tmp.path().join("beside"), &format!("lsp-{}", uuid::Uuid::new_v4().simple()), "/workspace");
        assert_eq!(supervisor.stop_where_not_on_host().await, vec![id_a.clone()]);
        let left: Vec<String> = supervisor.servers.lock().await.keys().map(|(root, _)| root.clone()).collect();
        assert_eq!(left, vec![b.to_string_lossy().into_owned()], "the one beside it keeps running");
        assert!(held_a.child.lock().await.try_wait().unwrap().is_some(), "the stopped server's process has ended, though a holder of its handle is still there");
        assert!(held_b.child.lock().await.try_wait().unwrap().is_none(), "the one beside it is still running");
        assert!(supervisor.send(&id_a, &did_open(&a.join("src").join("a.ts"))).await.is_err(), "a stopped server takes nothing");
        assert!(supervisor.send(&id_b, &did_open(&b.join("src").join("a.ts"))).await.is_ok());

        // Its clients are told, on its id, as the server's own message.
        let frame = heard.priority.try_recv().expect("the clients of the stopped server are told").to_string();
        assert!(frame.contains("lsp:message") && frame.contains(NOT_ON_HOST_NOTICE), "{frame}");
        assert!(heard.priority.try_recv().is_err(), "once, and only for the one stopped");
        assert!(supervisor.stop_where_not_on_host().await.is_empty(), "and not again");
    }
}
