// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Pub/Sub system: event brokering with scoped subscriptions.
//! Port of Go's pkg/wps/wps.go + wpstypes.go (Wave Terminal's original names).

//!
//! The Broker supports:
//! - All-scope subscriptions (receive all events of a type)
//! - Exact-scope subscriptions (e.g., "block:uuid")
//! - Star-scope subscriptions (e.g., "block:*")
//! - Event persistence (history/replay)

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

// ---- Event type constants (match Go) ----

#[allow(dead_code)]
pub const EVENT_BLOCK_CLOSE: &str = "blockclose";
#[allow(dead_code)]
pub const EVENT_CONN_CHANGE: &str = "connchange";
/// The Connectors → Remotes list changed in a way `connchange` doesn't cover: a
/// remote's settings, or a recent one forgotten (SPEC_REMOTES_PANE_2026_10_05.md §4.6).
pub const EVENT_REMOTES_CHANGE: &str = "remoteschange";
/// The widget packages changed: installed, approved, edited, removed
/// (SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §8). Payload `{ packages }`.
pub const EVENT_WIDGET_PACKAGES: &str = "widgetpackages";
/// A widget package's storage changed: `{ id, keys }`, never the values.
pub const EVENT_WIDGET_STORAGE: &str = "widgetstorage";
/// Agents' widget install requests waiting for the user: `{ requests }`.
pub const EVENT_WIDGET_REQUESTS: &str = "widgetrequests";
/// The asks agents made for the person's go-ahead with a host agent that shares a folder with a container agent:
/// `{ asks }` (`backend/folder_overlap_asks.rs`).
pub const EVENT_FOLDER_OVERLAP_ASKS: &str = "folderoverlapasks";
/// The agents' proposals to add a service to the Jekt registry, waiting for the person.
pub const EVENT_SERVICE_ASKS: &str = "serviceasks";
/// The Vault changed, or its agents' requests did: `{ requests, changed_ms }`,
/// never an entry or a value.
pub const EVENT_VAULT: &str = "vault";
/// A call to action srv holds open started or ended:
/// `{ key, block_id, kind, text, window_ids, active }` (`backend/user_attention.rs`).
pub const EVENT_USER_ATTENTION: &str = "userattention";
/// "Pause all agent browsing" was turned on or off, by the person or an agent: `{ paused, since_ms, by }`.
pub const EVENT_BROWSER_PAUSE_ALL: &str = "browserpauseall";
pub const EVENT_SYS_INFO: &str = "sysinfo";
pub const EVENT_CONTROLLER_STATUS: &str = "controllerstatus";
/// What an agent process was actually spawned with. See `agent_runtime.rs`.
pub const EVENT_AGENT_RUNTIME: &str = "agentruntime";
/// Where an agent process will auto-compact, as its CLI reports it. See
/// `agent_context_usage.rs`.
pub const EVENT_AGENT_CONTEXT_USAGE: &str = "agentcontextusage";
/// The agent's turn as the user sees it, over however many CLI passes. See
/// `blockcontroller::health::TurnLedger`.
pub const EVENT_AGENT_TURN: &str = "agentturn";
pub const EVENT_MUX_OBJ_UPDATE: &str = "waveobj:update";
pub const EVENT_BLOCK_FILE: &str = "blockfile";
pub const EVENT_INSTALL_PROGRESS: &str = "install_progress";
#[allow(dead_code)]
pub const EVENT_CONFIG: &str = "config";
/// Fired by `SubprocessController::spawn_turn` when a user message is
/// picked up (either direct-spawn or queue drain). Frontend uses this to
/// promote pending `PendingMessage` entries into the conversation
/// document. Payload: `{ block_id, message_id }`.
pub const EVENT_AGENT_MESSAGE_ACCEPTED: &str = "agent-message-accepted";
/// Fired when a message reaches srv while the agent's process is still alive (a turn running, or only a command the
/// model sent to the background), so the message waits for that process to end. Lets the pane say so, and how many
/// messages are ahead, instead of "reaching the agent any moment". Payload: `{ block_id, message_id, ahead }`.
pub const EVENT_AGENT_MESSAGE_QUEUED: &str = "agent-message-queued";
/// One message between two agents was handled by this srv: ids and times only, never its text
/// (`message_flow`). Not scoped: any window may subscribe. Payload: `MessageFlowEvent`.
pub const EVENT_MESSAGE_FLOW: &str = "message-flow";
/// One of this machine's agent containers changed (`container_status`). Not scoped. Payload: `ContainerStatus`.
pub const EVENT_CONTAINER_STATUS: &str = "container-status";
/// The container runtime appeared, went away or changed (`container_status`). Not scoped. Payload: `ContainerRuntimeStatus`.
pub const EVENT_CONTAINER_RUNTIME: &str = "container-runtime";
/// A task was filed, reassigned, started or handed back (`task_flow`): names, ids and times only, never its text.
/// Not scoped. Payload: `TaskFlowEvent`.
pub const EVENT_TASK_FLOW: &str = "task-flow";
/// A review of a PR for the agent it belongs to (`pr_flow`): ids, a state and times only, never the review's text.
/// Not scoped. Payload: `ReviewFlowEvent`.
pub const EVENT_REVIEW_FLOW: &str = "review-flow";
/// The checks of a PR's head commit (`pr_flow`): ids, a state and times only, never a log. Not scoped. Payload:
/// `ChecksFlowEvent`.
pub const EVENT_CHECKS_FLOW: &str = "checks-flow";
/// A PR reached its end (`pr_flow`): ids, a state and times only. Not scoped. Payload: `MergeFlowEvent`.
pub const EVENT_MERGE_FLOW: &str = "merge-flow";
/// Image attachment processing (SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26.md
/// §6.5). Scoped `block:<id>` of the pane that started the batch. Payloads are
/// `AttachmentProgressEvent` / `AttachmentReadyEvent` / `AttachmentFailedEvent`
/// / `AttachmentBatchDoneEvent` in `rpc_types::attachments`.
pub const EVENT_ATTACHMENT_PROGRESS: &str = "attachment:progress";
pub const EVENT_ATTACHMENT_READY: &str = "attachment:ready";
pub const EVENT_ATTACHMENT_FAILED: &str = "attachment:failed";
pub const EVENT_ATTACHMENT_BATCH_DONE: &str = "attachment:batch-done";
pub const EVENT_BLOCK_STATS: &str = "blockstats";
/// Fired when an agent subprocess exits non-zero (or reports an error on its
/// terminal `result` frame). Carries the classified `AgentFailure` so the pane
/// shows the real cause instead of a bare exit code.
pub const EVENT_AGENT_FAILURE: &str = "agentfailure";
/// Fired by the persistent controller's stale-`--resume` recovery path
/// (`retry_after_resume_failure` / `publish_resume_retry_status`,
/// `docs/status/STATUS_STALE_RESUME_LIVE_REPRO_AND_FIX_PLAN_2026_08_23.md` §6.2)
/// so the pane can show a "Reconnecting…" readout instead of going silent for
/// the ~seconds-to-tens-of-seconds it can take the controller to detect a
/// stale registry `session_id` and respawn against a recovered one.
/// Payload: `{ "status": "retrying", "startedAt": "<rfc3339>" }` or
/// `{ "status": "resolved" }`. `persist: 2` (unlike `compaction_started`'s
/// `persist: 0`) is deliberate: both ends of this signal travel over this
/// same MPS channel (there's no separate out-of-band completion marker the
/// way `compact_boundary` is for compaction), so replaying the latest
/// retrying→resolved pair to a freshly (re)subscribed pane is always the
/// *correct* current state, not a stale echo — see
/// `publish_resume_retry_status`'s own doc comment for why 2, not 1.
pub const EVENT_AGENT_RESUME_RETRY: &str = "agent-resume-retry";
/// srv's own panics, counted (`panic_watch`): warn above 20 in a minute, critical above 200. Persisted (1), so a window that opens mid-storm gets it.
pub const EVENT_SRV_PANICS: &str = "srv-panics";
/// What the rules that read the record have flagged and still say (`record_notice`): stalls in an hour, a size that
/// keeps growing. Persisted (1), so a window that opens later gets it; an empty list clears it.
pub const EVENT_RECORD_FLAGS: &str = "record-flags";
/// A Claude CLI request is being retried, or no longer is
/// (`backend::agent_api_retry`). Payload: `{ "retry": {…} | null }`. Not
/// persisted: it carries time remaining as of sending.
pub const EVENT_AGENT_API_RETRY: &str = "agent-api-retry";
/// Fired by `SubagentWatcher::scan_session_subagents` (the pane-reopen
/// cold-backfill entry point, `subagent_watcher/scan.rs`) so a pane can
/// show its BrainSpinner overlay (`block.tsx`'s `ready()` gate) until its
/// own subagent/dispatch history has actually finished backfilling, instead
/// of exposing the Activity Dock's genuinely-changing intermediate states —
/// see `docs/retro/retro-activity-dock-flicker-survives-debounce-fix-2026-08-24.md`
/// §5 option 1/2. Payload: `{ "status": "started" | "done" }`. `persist: 2`,
/// same rationale as `EVENT_AGENT_RESUME_RETRY` above — both ends travel
/// over this one channel, so a mount-time `EventReadHistoryCommand` read
/// (guarding the same "pane subscribed after the backend already finished"
/// race that event's own hook already handles) always recovers the correct
/// current status rather than a stale one.
pub const EVENT_SUBAGENT_BACKFILL_STATUS: &str = "subagent:backfill_status";
/// Fired by `handle_shell_create` when a persistent shell is launched.
/// Frontend creates the ShellNode row on receipt.
/// Payload: `{ shell_id, cmd, cwd?, title, timestamp }`.
pub const EVENT_SHELL_NODE_CREATE: &str = "shell_node_create";
/// Fired per stdout/stderr line and on process exit by `ShellNodeRunner`.
/// `op: "chunk"` carries `{ shell_id, kind, content, timestamp }`;
/// `op: "exit"` carries `{ shell_id, exit_code, timestamp }`.
pub const EVENT_SHELL_CHUNK: &str = "shell_chunk";
/// Fired by the agent-pane PTY read loop when an OSC 0/2 window-title sequence
/// from Claude Code is extracted. Carries the normalised conversation-topic string
/// so the frontend can surface it as a `term:osc_title` tab label.
/// Payload: `{ "blockId": "...", "activity": "auth refactor" }`.
pub const EVENT_BLOCK_ACTIVITY: &str = "block:activity";
/// Fired whenever a cron job is created, fires, is paused/resumed, or
/// deleted (SPEC_SWARM_LONG_RUNNING_PROCESS_ROWS_2026_07_20 Phase 2).
/// Payload-free, unscoped — the Swarm pane just reloads the full list via
/// `cron.ListActive` on receipt, the same "any event of this type ⇒ refetch"
/// pattern `shell_node_create`/`shell_chunk(op:"exit")` already use.
pub const EVENT_CRON_CHANGED: &str = "cron_changed";
/// Fired by `handle_muxspect_dock_clear` when a `muxspect dock clear`
/// request is served. Scoped `block:<id>`, same convention as
/// `shell_node_create` — only a renderer currently displaying that block
/// receives it. Payload: `{ node_id }`. The receiving renderer flips that
/// one `ToolNode` to `status: "canceled"` via the `ForceCancelToolNode`
/// document-reducer command; a renderer without that node (already
/// resolved, or a different pane's block) no-ops.
/// See `docs/specs/SPEC_MUXSPECT_DOCK_DIAGNOSIS_AND_REMEDIATION_2026_08_06.md` §3.2.
pub const EVENT_DOCK_CLEAR: &str = "dock:clear";
/// Fired by the `/btw` slash command's one-shot side-question turn
/// (`server/agent_handlers/side_question.rs`, `AskSideQuestionCommand`) —
/// one event per `AgentEvent` translated from the throwaway turn's
/// stream-json output (same `ClaudeTranslator` the drone Agent block runner
/// uses, `agents/translator/claude.rs`), plus a final event with
/// `"done": true` when the turn completes (successfully, with an error, or
/// via a timeout/no-response fallback).
///
/// Scoped `block:<source_block_id>:btw:<request_id>` — the block id of the
/// PANE THAT ASKED, not the throwaway block the turn actually ran on (that
/// one is never surfaced, is deleted when the turn ends, and nothing is
/// ever subscribed to its scope). `request_id` is the UUID
/// `AskSideQuestionCommand` mints and returns, so two concurrent `/btw`
/// asks from the same pane get independently-scoped streams. Payload:
/// `{ "blockId": "<source_block_id>", "requestId": "<request_id>",
/// "event": <AgentEvent JSON>, "done": bool }`. `persist: 0` — a `/btw`
/// overlay is transient UI, not conversation history, so a pane that
/// wasn't subscribed while it ran has nothing worth replaying.
pub const EVENT_BTW_ANSWER_CHUNK: &str = "btw_answer_chunk";

// File operation constants
#[allow(dead_code)]
pub const FILE_OP_DELETE: &str = "delete";
pub const FILE_OP_APPEND: &str = "append";
pub const FILE_OP_TRUNCATE: &str = "truncate";
/// A transcript `output` replaced by other content (restore): `pos` names the
/// new generation and its line count (Phase 5a-3).
pub const FILE_OP_REPLACE: &str = "replace";

const MAX_PERSIST: usize = 4096;
const REMAKE_ARR_THRESHOLD: usize = 10 * 1024;
/// A scope's kept events of one name are also trimmed to this many bytes (`kept_event_bytes`), oldest
/// first, and the newest always stays. A keep-count alone lets a pane hold 1,024 large output chunks.
const MAX_KEPT_BYTES_PER_SCOPE: usize = 2 * 1024 * 1024;

// ---- Types ----

/// One event on the broker. The envelope is typed; `data` is each event's own
/// payload, still untyped (`any`) on the frontend: srv builds most payloads with
/// `json!`, so there is no Rust type per event to generate yet.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MuxEvent {
    pub event: String,
    // The skipped-when-empty fields are absent on the wire, so optional in TS.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    #[ts(as = "Option<Vec<String>>", optional)]
    pub scopes: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    #[ts(as = "Option<String>", optional)]
    pub sender: String,
    #[serde(skip_serializing_if = "is_zero", default)]
    #[ts(as = "Option<u32>", optional)]
    pub persist: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "any")]
    pub data: Option<serde_json::Value>,
}

fn is_zero(v: &usize) -> bool {
    *v == 0
}

impl MuxEvent {
    #[allow(dead_code)]
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SubscriptionRequest {
    pub event: String,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub allscopes: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WSFileEventData {
    pub zoneid: String,
    pub filename: String,
    pub fileop: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    #[ts(as = "Option<String>", optional)]
    pub data64: String,
    /// File size immediately before this append (the chunk spans
    /// `[offset, offset + data.len())`). Only populated for filestore-
    /// write-through-backed appends (`handle_append_block_file`); absent
    /// means "no offset info available" — consumers should treat that as
    /// "always new" (the pre-existing, always-write behavior).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[ts(optional, type = "number")]
    pub offset: Option<u64>,
    /// Where this append landed, per transcript stream, for agent `output`
    /// appends to a counted file (Phase 5a-3,
    /// SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md §6.3.7).
    /// Empty for anything else (terminal data, uncounted files). Consumers
    /// pick the entry for the stream they read from.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    #[ts(as = "Option<Vec<StreamPos>>", optional)]
    pub pos: Vec<StreamPos>,
    /// Set when the records are an echo of something the pane already shows:
    /// `"stdin"` for a user message the controller wrote to the agent's stdin
    /// (the pane has its optimistic node). Written to the transcript like any
    /// record, with positions, so the stream has no gap; the pane doesn't add
    /// a second node for it (Phase 5a-3c).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[ts(optional)]
    pub echo: Option<String>,
}

/// One transcript stream's position for an append: the records it wrote are
/// lines `line .. lines` of generation `gen` of `stream`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct StreamPos {
    /// `b:<blockId>` for the block's own `output`, `g:<zone>` for the
    /// agent's global transcript zone.
    pub stream: String,
    pub gen: String,
    /// Index of the first record this append wrote.
    #[ts(type = "number")]
    pub line: u64,
    /// The stream's line count after this append.
    #[ts(type = "number")]
    pub lines: u64,
}

// ---- Client trait ----

/// Trait for event delivery to connected clients.
pub trait WpsClient: Send + Sync {
    fn send_event(&self, route_id: &str, event: MuxEvent);
}

// ---- Subscription internals ----

#[derive(Default)]
struct BrokerSubscription {
    /// Route IDs subscribed to all scopes for this event.
    all_subs: Vec<String>,
    /// Exact scope → route IDs.
    scope_subs: HashMap<String, Vec<String>>,
    /// Star/wildcard scope → route IDs.
    star_subs: HashMap<String, Vec<String>>,
}

impl BrokerSubscription {
    fn is_empty(&self) -> bool {
        self.all_subs.is_empty() && self.scope_subs.is_empty() && self.star_subs.is_empty()
    }
}

#[derive(Hash, Eq, PartialEq, Clone)]
struct PersistKey {
    event: String,
    scope: String,
}

/// One kept event. It is stored once and shared by every list it is in: its scopes' and the ""
/// scope's.
#[derive(Clone)]
struct Kept {
    event: std::sync::Arc<MuxEvent>,
    bytes: usize,
}

struct PersistEventWrap {
    arr_total_adds: usize,
    events: Vec<Kept>,
    /// The sum of the events' bytes.
    bytes: usize,
}

/// An estimate of the bytes one kept event holds: the event, and what its strings and payload own.
fn kept_event_bytes(e: &MuxEvent) -> usize {
    std::mem::size_of::<MuxEvent>()
        + e.event.capacity()
        + e.sender.capacity()
        + e.scopes.iter().map(|s| s.capacity() + std::mem::size_of::<String>()).sum::<usize>()
        + e.data.as_ref().map_or(0, crate::backend::mem_census::json_bytes)
}

/// A failure event says when it was recorded (`atMs`, as the stored failure does), so a window that gets it
/// from the kept events can tell how old it is.
fn with_recorded_at(mut event: MuxEvent) -> MuxEvent {
    if event.event == EVENT_AGENT_FAILURE {
        if let Some(data) = event.data.as_mut().and_then(|d| d.as_object_mut()) {
            data.entry(crate::backend::blockcontroller::core::META_FAILURE_AT_MS)
                .or_insert_with(|| agentmux_common::time::now_ms_u64().into());
        }
    }
    event
}

/// A failure sent from the kept events says so: a pane must not take it for a new one and send the turn again.
fn marked_replayed(mut event: MuxEvent) -> MuxEvent {
    if event.event == EVENT_AGENT_FAILURE {
        if let Some(data) = event.data.as_mut().and_then(|d| d.as_object_mut()) {
            data.insert("replayed".to_string(), true.into());
        }
    }
    event
}

// ---- Broker ----

/// The central pub/sub broker for MuxEvents.
pub struct Broker {
    inner: Mutex<BrokerInner>,
    /// In-process observers, called on every `publish` BEFORE the inner lock
    /// is taken. They must be cheap and must not publish synchronously — the
    /// notification Router's observer only parses and enqueues.
    observers: std::sync::RwLock<Vec<BrokerObserver>>,
}

/// See [`Broker::add_observer`].
pub type BrokerObserver = std::sync::Arc<dyn Fn(&MuxEvent) + Send + Sync>;

/// Tracks `(route_id, event_name, scope)` tuples whose persisted
/// history has already been replayed to a given route. Skipping
/// replay on resubscribe prevents the frontend's `eventsub`
/// flushes (sent on every listener add/remove, once per conn_id)
/// from re-emitting completed bash logs on every pane mount or
/// tab switch. Codex P2 on PR #817; route keying updated PR #1418.
type ReplayKey = (String, String, String);

struct BrokerInner {
    client: Option<Box<dyn WpsClient>>,
    sub_map: HashMap<String, BrokerSubscription>,
    persist_map: HashMap<PersistKey, PersistEventWrap>,
    replayed: HashSet<ReplayKey>,
}

impl Broker {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(BrokerInner {
                client: None,
                sub_map: HashMap::new(),
                persist_map: HashMap::new(),
                replayed: HashSet::new(),
            }),
            observers: std::sync::RwLock::new(Vec::new()),
        }
    }

    /// Observe every published event in-process (the broker otherwise has a
    /// single fan-out client — the WS bridge). Used by the notification
    /// Router to watch `agentfailure` without touching its publish sites.
    pub fn add_observer(&self, f: BrokerObserver) {
        self.observers.write().unwrap_or_else(|e| e.into_inner()).push(f);
    }

    pub fn set_client(&self, client: Box<dyn WpsClient>) {
        let mut inner = self.inner.lock().unwrap();
        inner.client = Some(client);
    }

    /// Subscribe a route to an event, optionally scoped.
    ///
    /// **Replay-on-subscribe**: after registering the route, immediately
    /// deliver any persisted events that match the subscription. Lets
    /// late subscribers catch up on the most recent state without
    /// waiting for the next publish — closes the race for live-log
    /// streaming where the frontend learns the tool_use_id only after
    /// the wrapper has already finished publishing.
    pub fn subscribe(&self, route_id: &str, sub: SubscriptionRequest) {
        if sub.event.is_empty() {
            return;
        }
        let mut inner = self.inner.lock().unwrap();
        // Remove existing subscription first (re-subscribe)
        Self::unsubscribe_nolock(&mut inner, route_id, &sub.event);

        let bs = inner
            .sub_map
            .entry(sub.event.clone())
            .or_default();

        if sub.allscopes {
            add_unique(&mut bs.all_subs, route_id);
        } else {
            for scope in &sub.scopes {
                if scope_has_star(scope) {
                    add_to_scope_map(&mut bs.star_subs, scope, route_id);
                } else {
                    add_to_scope_map(&mut bs.scope_subs, scope, route_id);
                }
            }
        }

        Self::replay_to_route(&mut inner, route_id, &sub);
    }

    /// Deliver any persisted events matching `sub` to `route_id`.
    /// Called inside `subscribe` so replay happens atomically under
    /// the broker lock — no live event published mid-replay can
    /// interleave.
    ///
    /// **Once-per-(route, event, scope).** The frontend
    /// (`frontend/app/store/mps.ts`) flushes `eventsub` on every
    /// listener add/remove; each WebSocket connection has its own
    /// `conn_id` as the route key (PR #1418). Replaying persisted
    /// history on each of those flushes would re-emit completed bash
    /// logs every pane mount / tab switch / sibling subscription. The
    /// `replayed` set tracks tuples that already received their backfill
    /// and short-circuits subsequent resubscribes. Cleared per-route in
    /// `unsubscribe_all` so a true reconnect (route dropped +
    /// re-registered) gets a fresh replay.
    ///
    /// Star-scope replay is intentionally not implemented (rare,
    /// requires scanning every persist key; can add later if needed).
    fn replay_to_route(
        inner: &mut BrokerInner,
        route_id: &str,
        sub: &SubscriptionRequest,
    ) {
        let client = match &inner.client {
            Some(c) => c,
            None => return,
        };

        let mut scopes_to_deliver: Vec<String> = Vec::new();
        if sub.allscopes {
            // "" key holds the global history per persist_event's scope_set.
            scopes_to_deliver.push(String::new());
        } else {
            for scope in &sub.scopes {
                if !scope_has_star(scope) {
                    scopes_to_deliver.push(scope.clone());
                }
            }
        }

        let mut to_send: Vec<MuxEvent> = Vec::new();
        for scope in scopes_to_deliver {
            let key = (route_id.to_string(), sub.event.clone(), scope.clone());
            if inner.replayed.contains(&key) {
                continue;
            }
            let pkey = PersistKey {
                event: sub.event.clone(),
                scope: scope.clone(),
            };
            if let Some(pe) = inner.persist_map.get(&pkey) {
                for kept in &pe.events {
                    to_send.push(marked_replayed(MuxEvent::clone(&kept.event)));
                }
            }
            inner.replayed.insert(key);
        }
        for event in to_send {
            client.send_event(route_id, event);
        }
    }

    /// Whether any route is subscribed to `event_name`, in any scope. For a
    /// publisher that can skip measuring what nobody reads.
    pub fn has_subscribers(&self, event_name: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.sub_map.get(event_name).is_some_and(|bs| !bs.is_empty())
    }

    /// Unsubscribe a route from a specific event.
    pub fn unsubscribe(&self, route_id: &str, event_name: &str) {
        let mut inner = self.inner.lock().unwrap();
        Self::unsubscribe_nolock(&mut inner, route_id, event_name);
    }

    /// Unsubscribe a route from all events.
    ///
    /// Also clears the `replayed` tracker for this route so a future
    /// reconnect (route registers again from scratch) gets a fresh
    /// replay of persisted history. Without this, a transient
    /// WebSocket drop would silently lose all subsequent replay.
    pub fn unsubscribe_all(&self, route_id: &str) {
        let mut inner = self.inner.lock().unwrap();
        let events: Vec<String> = inner.sub_map.keys().cloned().collect();
        for event in events {
            Self::unsubscribe_nolock(&mut inner, route_id, &event);
        }
        inner.replayed.retain(|(r, _, _)| r != route_id);
    }

    /// Purge all persisted history for a scope (e.g. `block:<id>` or
    /// `shell:<id>`), regardless of event name. Call when the underlying
    /// block/shell is deleted — `persist_map`'s key set is otherwise never
    /// pruned (each key's event Vec is capped, but the map only grows over
    /// a session's cumulative block/shell count). Also drops matching
    /// `replayed` entries so a stale scope can't linger across route
    /// reconnects.
    pub fn purge_scope(&self, scope: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner.persist_map.retain(|k, _| k.scope != scope);
        inner.replayed.retain(|(_, _, s)| s != scope);
    }

    fn unsubscribe_nolock(inner: &mut BrokerInner, route_id: &str, event_name: &str) {
        let bs = match inner.sub_map.get_mut(event_name) {
            Some(bs) => bs,
            None => return,
        };
        bs.all_subs.retain(|s| s != route_id);
        remove_from_all_scopes(&mut bs.scope_subs, route_id);
        remove_from_all_scopes(&mut bs.star_subs, route_id);
        if bs.is_empty() {
            inner.sub_map.remove(event_name);
        }
    }

    /// Publish a typed event (`mps_events`): `payload` is `E::Payload`, so its
    /// frontend subscribers get it as that type.
    pub fn publish_event<E: super::mps_events::Event>(&self, payload: &E::Payload, scopes: Vec<String>, persist: usize) {
        // typed-helper: builds the event from a declared event and its payload type.
        self.publish(MuxEvent {
            event: E::NAME.to_string(),
            scopes,
            sender: String::new(),
            persist,
            data: super::mps_events::payload_data(payload),
        });
    }

    /// Publishes a per-id event (`mps_events::PerIdEvent`) under its prefix plus `id`.
    pub fn publish_event_for<E: super::mps_events::PerIdEvent>(&self, id: &str, payload: &E::Payload, scopes: Vec<String>, persist: usize) {
        // typed-helper: builds the event from a declared per-id event and its payload type.
        self.publish(MuxEvent {
            event: format!("{}{id}", E::PREFIX),
            scopes,
            sender: String::new(),
            persist,
            data: super::mps_events::payload_data(payload),
        });
    }

    /// Publish an event to all matching subscribers.
    pub fn publish(&self, event: MuxEvent) {
        for o in self.observers.read().unwrap_or_else(|e| e.into_inner()).iter() {
            o(&event);
        }
        let event = with_recorded_at(event);
        let mut inner = self.inner.lock().unwrap();

        // Persist if requested
        if event.persist > 0 {
            Self::persist_event(&mut inner, &event);
        }

        let client = match &inner.client {
            Some(c) => c,
            None => return,
        };

        let route_ids = Self::get_matching_routes(&inner, &event);
        for route_id in route_ids {
            client.send_event(&route_id, event.clone());
        }
    }

    /// The kept events, by event name: how many are stored (an event is stored once, however many
    /// scopes' lists share it), in how many lists, and an estimate of their bytes with the lists'
    /// own. For the `srv memory` log line (`mem_census`).
    pub fn kept_events_census(&self) -> Vec<crate::backend::mem_census::Held> {
        use crate::backend::mem_census::Held;
        let inner = self.inner.lock().unwrap();
        let mut by_event: HashMap<String, Held> = HashMap::new();
        let mut counted: HashSet<*const MuxEvent> = HashSet::new();
        for (key, kept) in &inner.persist_map {
            let held = by_event
                .entry(key.event.clone())
                .or_insert_with(|| Held { name: format!("kept events: {}", key.event), ..Held::default() });
            held.groups += 1;
            held.bytes += (kept.events.capacity() * std::mem::size_of::<Kept>() + key.event.capacity() + key.scope.capacity()) as u64;
            for k in &kept.events {
                if counted.insert(std::sync::Arc::as_ptr(&k.event)) {
                    held.count += 1;
                    held.bytes += k.bytes as u64;
                }
            }
        }
        drop(inner);
        by_event.into_values().collect()
    }

    /// Read persisted event history.
    pub fn read_event_history(
        &self,
        event_type: &str,
        scope: &str,
        max_items: usize,
    ) -> Vec<MuxEvent> {
        if max_items == 0 {
            return Vec::new();
        }
        let inner = self.inner.lock().unwrap();
        let key = PersistKey {
            event: event_type.to_string(),
            scope: scope.to_string(),
        };
        match inner.persist_map.get(&key) {
            Some(pe) if !pe.events.is_empty() => {
                let n = max_items.min(pe.events.len());
                pe.events[pe.events.len() - n..].iter().map(|k| MuxEvent::clone(&k.event)).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Drop the kept `event_type` events for `scope`: a window that subscribes later is not replayed
    /// what is no longer true (a failure the agent has since recovered from). The all-scope list drops
    /// the events that were published to `scope` too.
    pub fn forget_event_history(&self, event_type: &str, scope: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner.persist_map.remove(&PersistKey { event: event_type.to_string(), scope: scope.to_string() });
        if let Some(all) = inner.persist_map.get_mut(&PersistKey { event: event_type.to_string(), scope: String::new() }) {
            all.events.retain(|k| !k.event.scopes.iter().any(|s| s == scope));
            all.bytes = all.events.iter().map(|k| k.bytes).sum();
            all.arr_total_adds = all.events.len();
        }
    }

    fn persist_event(inner: &mut BrokerInner, event: &MuxEvent) {
        let num_persist = event.persist.min(MAX_PERSIST);
        let kept = Kept { bytes: kept_event_bytes(event), event: std::sync::Arc::new(event.clone()) };
        let mut scope_set: Vec<String> = event.scopes.clone();
        scope_set.push(String::new()); // "" scope for global persistence

        for scope in scope_set {
            let key = PersistKey {
                event: event.event.clone(),
                scope,
            };
            // No room is reserved: most lists hold a few events, and room for the whole keep-count
            // in every list cost more than the events did.
            let pe = inner.persist_map.entry(key).or_insert_with(|| PersistEventWrap { arr_total_adds: 0, events: Vec::new(), bytes: 0 });
            pe.events.push(kept.clone());
            pe.arr_total_adds += 1;
            // Trim to the keep-count, then to the byte cap, oldest first; the newest always stays.
            let mut gone = pe.events.len().saturating_sub(num_persist);
            let mut bytes = pe.bytes + kept.bytes - pe.events[..gone].iter().map(|k| k.bytes).sum::<usize>();
            while bytes > MAX_KEPT_BYTES_PER_SCOPE && gone + 1 < pe.events.len() {
                bytes -= pe.events[gone].bytes;
                gone += 1;
            }
            pe.events.drain(..gone);
            pe.bytes = bytes;
            // Compact if too many additions (reduce memory fragmentation)
            if pe.arr_total_adds > REMAKE_ARR_THRESHOLD {
                let compacted: Vec<Kept> = pe.events.drain(..).collect();
                pe.events = compacted;
                pe.arr_total_adds = pe.events.len();
            }
        }
    }

    fn get_matching_routes(inner: &BrokerInner, event: &MuxEvent) -> Vec<String> {
        let bs = match inner.sub_map.get(&event.event) {
            Some(bs) => bs,
            None => return Vec::new(),
        };

        let mut route_ids: HashMap<&str, ()> = HashMap::new();

        // All-scope subscribers
        for route_id in &bs.all_subs {
            route_ids.insert(route_id, ());
        }

        // Exact-scope subscribers
        for scope in &event.scopes {
            if let Some(routes) = bs.scope_subs.get(scope) {
                for route_id in routes {
                    route_ids.insert(route_id, ());
                }
            }
            // Star-scope subscribers
            for (star_scope, routes) in &bs.star_subs {
                if star_match(star_scope, scope, ":") {
                    for route_id in routes {
                        route_ids.insert(route_id, ());
                    }
                }
            }
        }

        route_ids.keys().map(|s| s.to_string()).collect()
    }
}

impl Default for Broker {
    fn default() -> Self {
        Self::new()
    }
}

// ---- Helpers ----

fn scope_has_star(scope: &str) -> bool {
    scope.split(':').any(|part| part == "*" || part == "**")
}

/// Simple star matching: each segment separated by `sep` is compared.
/// "*" matches any single segment, "**" matches any remaining segments.
fn star_match(pattern: &str, value: &str, sep: &str) -> bool {
    let pat_parts: Vec<&str> = pattern.split(sep).collect();
    let val_parts: Vec<&str> = value.split(sep).collect();

    let mut pi = 0;
    let mut vi = 0;
    while pi < pat_parts.len() && vi < val_parts.len() {
        if pat_parts[pi] == "**" {
            return true; // matches everything remaining
        }
        if pat_parts[pi] != "*" && pat_parts[pi] != val_parts[vi] {
            return false;
        }
        pi += 1;
        vi += 1;
    }
    pi == pat_parts.len() && vi == val_parts.len()
}

fn add_unique(vec: &mut Vec<String>, val: &str) {
    if !vec.iter().any(|s| s == val) {
        vec.push(val.to_string());
    }
}

fn add_to_scope_map(map: &mut HashMap<String, Vec<String>>, scope: &str, route_id: &str) {
    let entry = map.entry(scope.to_string()).or_default();
    add_unique(entry, route_id);
}

fn remove_from_all_scopes(map: &mut HashMap<String, Vec<String>>, route_id: &str) {
    let empty_scopes: Vec<String> = map
        .iter_mut()
        .filter_map(|(scope, routes)| {
            routes.retain(|r| r != route_id);
            if routes.is_empty() {
                Some(scope.clone())
            } else {
                None
            }
        })
        .collect();
    for scope in empty_scopes {
        map.remove(&scope);
    }
}

/// Publish a single install-progress line to the frontend for a given block.
/// The frontend subscribes to `install_progress` events scoped to `block:{block_id}`
/// and displays each message as a log line in the agent presentation view.
pub fn publish_install_progress(broker: &Broker, block_id: &str, message: &str) {
    let scope = format!("block:{}", block_id);
    let line = super::mps_events::InstallProgressEvent { message: message.to_string() };
    broker.publish_event::<super::mps_events::InstallProgress>(&line, vec![scope], 0);
}

/// Publish a Claude Code OSC window-title activity string to the frontend
/// for a given agent-pane block. Frontend subscribes to `block:activity`
/// events scoped to `block:{block_id}` and writes the payload to
/// `term:osc_title` block metadata, which the tab label reads.
pub fn publish_block_activity(broker: &Broker, block_id: &str, activity: &str) {
    let scope = format!("block:{}", block_id);
    let event = super::mps_events::BlockActivityEvent { block_id: block_id.to_string(), activity: activity.to_string() };
    broker.publish_event::<super::mps_events::BlockActivity>(&event, vec![scope], 0);
}

// ====================================================================
// Tests
// ====================================================================

#[cfg(test)]
mod tests {
    /// A kept event is stored for its scope and again for the "" scope; the census counts both
    /// copies, the room each list reserves, and the event's content.
    #[test]
    fn the_census_counts_a_kept_event_once_however_many_lists_share_it() {
        let broker = Broker::new();
        assert!(broker.kept_events_census().is_empty());
        let text = "x".repeat(1000);
        for scope in ["block:a", "block:b"] {
            for _ in 0..3 {
                broker.publish(MuxEvent {
                    event: "bash:output".into(),
                    scopes: vec![scope.into()],
                    sender: String::new(),
                    persist: 8,
                    data: Some(serde_json::json!({ "text": text })),
                });
            }
        }
        // Not kept: no entry at all.
        broker.publish(MuxEvent { event: "passing".into(), scopes: vec![], sender: String::new(), persist: 0, data: None });

        let census = broker.kept_events_census();
        assert_eq!(census.len(), 1, "{census:?}");
        let held = &census[0];
        assert_eq!(held.name, "kept events: bash:output");
        assert_eq!(held.groups, 3, "two block scopes and the shared one");
        assert_eq!(held.count, 6, "6 events, each stored once and in two lists");
        let stored = 6 * (1000 + std::mem::size_of::<MuxEvent>() as u64);
        assert!(held.bytes >= stored, "{} bytes for {stored} of events", held.bytes);
        assert!(held.bytes < 2 * stored, "{} bytes is more than twice the events: a second copy is back", held.bytes);
        assert_eq!(broker.read_event_history("bash:output", "", 10).len(), 6, "the shared list still has them all");
    }

    #[test]
    fn a_scope_keeps_its_newest_events_within_the_byte_cap_and_reserves_nothing() {
        let broker = Broker::new();
        let publish = |n: usize, text: &str| {
            broker.publish(MuxEvent {
                event: "bash:output".into(),
                scopes: vec!["block:a".into()],
                sender: String::new(),
                persist: 1024,
                data: Some(serde_json::json!({ "n": n, "text": text })),
            })
        };
        // Each is a quarter of the cap and a little more: three fit.
        let quarter = "x".repeat(MAX_KEPT_BYTES_PER_SCOPE / 4);
        for n in 0..10 {
            publish(n, &quarter);
        }
        let kept = broker.read_event_history("bash:output", "block:a", usize::MAX);
        let ns: Vec<u64> = kept.iter().map(|e| e.data.as_ref().unwrap()["n"].as_u64().unwrap()).collect();
        assert_eq!(ns, [7, 8, 9]);
        // One event larger than the whole cap is still kept, alone: the newest always is.
        publish(10, &"y".repeat(2 * MAX_KEPT_BYTES_PER_SCOPE));
        assert_eq!(broker.read_event_history("bash:output", "block:a", usize::MAX).len(), 1);
        // A scope that keeps one small event of a large keep-count holds little more than the event.
        broker.publish(MuxEvent { event: "tiny".into(), scopes: vec!["block:b".into()], sender: String::new(), persist: 1024, data: None });
        let tiny = broker.kept_events_census().into_iter().find(|h| h.name == "kept events: tiny").unwrap();
        assert!(tiny.bytes < 1024, "{tiny:?}");
    }

    #[test]
    fn observers_see_every_publish_even_without_a_client() {
        let b = Broker::new();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        b.add_observer(std::sync::Arc::new(move |e: &MuxEvent| s2.lock().unwrap().push(e.event.clone())));
        for name in ["agentfailure", "config"] {
            b.publish(MuxEvent { event: name.into(), scopes: vec![], sender: String::new(), persist: 0, data: None });
        }
        assert_eq!(*seen.lock().unwrap(), vec!["agentfailure".to_string(), "config".to_string()]);
    }

    #[test]
    fn a_signal_event_goes_out_with_no_data_and_a_payload_event_with_its_payload() {
        use crate::backend::mps_events::{AgentsChanged, FilesChanged, FilesChangedEvent};
        let b = Broker::new();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<MuxEvent>::new()));
        let s2 = seen.clone();
        b.add_observer(std::sync::Arc::new(move |e: &MuxEvent| s2.lock().unwrap().push(e.clone())));
        b.publish_event::<AgentsChanged>(&(), vec![], 0);
        b.publish_event::<FilesChanged>(&FilesChangedEvent { dir: "/tmp".into() }, vec![], 0);
        let seen = seen.lock().unwrap();
        // As the hand-built `data: None` it replaces: no `data` key on the wire at all.
        let signal = serde_json::to_value(&seen[0]).unwrap();
        assert_eq!(signal["event"], "agents:changed");
        assert!(signal.get("data").is_none(), "{signal}");
        assert_eq!(seen[1].data, Some(serde_json::json!({ "dir": "/tmp" })));
    }

    #[test]
    fn a_per_id_event_goes_out_under_its_prefix_and_the_id() {
        use crate::backend::mps_events::{AgentCredentialsRevoked, AgentMemoryChanged, CredentialsRevokedEvent};
        let b = Broker::new();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<MuxEvent>::new()));
        let s2 = seen.clone();
        b.add_observer(std::sync::Arc::new(move |e: &MuxEvent| s2.lock().unwrap().push(e.clone())));
        let revoked = CredentialsRevokedEvent { credentials_revoked: true, provider: "claude".into(), account_id: None };
        b.publish_event_for::<AgentCredentialsRevoked>("agent-1", &revoked, vec![], 0);
        b.publish_event_for::<AgentMemoryChanged>("agent-2", &(), vec![], 0);
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].event, "agentcredentials:revoked:agent-1");
        // As the json! it replaces: no accountId when no one account was unlinked.
        assert_eq!(seen[0].data, Some(serde_json::json!({ "credentialsRevoked": true, "provider": "claude" })));
        assert_eq!(seen[1].event, "agent:memory:changed:agent-2");
        assert_eq!(seen[1].data, None);
    }

    use super::*;
    use std::sync::Arc;

    struct TestClient {
        events: Mutex<Vec<(String, MuxEvent)>>,
    }

    impl TestClient {
        fn new() -> Self {
            Self {
                events: Mutex::new(Vec::new()),
            }
        }

        fn received_events(&self) -> Vec<(String, MuxEvent)> {
            self.events.lock().unwrap().clone()
        }
    }

    impl WpsClient for TestClient {
        fn send_event(&self, route_id: &str, event: MuxEvent) {
            self.events
                .lock()
                .unwrap()
                .push((route_id.to_string(), event));
        }
    }

    impl WpsClient for Arc<TestClient> {
        fn send_event(&self, route_id: &str, event: MuxEvent) {
            self.events
                .lock()
                .unwrap()
                .push((route_id.to_string(), event));
        }
    }

    #[test]
    fn a_failure_says_when_it_was_recorded_and_a_replayed_one_says_it_is_replayed() {
        let broker = Broker::new();
        let client = Arc::new(TestClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));
        let sub = || SubscriptionRequest {
            event: EVENT_AGENT_FAILURE.to_string(),
            scopes: vec!["block:a".to_string()],
            allscopes: false,
        };

        broker.subscribe("live", sub());
        broker.publish(MuxEvent {
            event: EVENT_AGENT_FAILURE.to_string(),
            scopes: vec!["block:a".to_string()],
            sender: String::new(),
            persist: 1,
            data: Some(serde_json::json!({ "code": "rate_limited" })),
        });
        broker.subscribe("late", sub());

        let events = client.received_events();
        assert_eq!(events.len(), 2);
        let data = |n: usize| events[n].1.data.clone().unwrap();
        assert!(data(0)["atMs"].as_u64().unwrap() > 0, "{}", data(0));
        assert!(data(0).get("replayed").is_none(), "{}", data(0));
        assert_eq!(data(1)["replayed"], true, "{}", data(1));
        assert_eq!(data(1)["atMs"], data(0)["atMs"], "the kept event keeps its own time");
        let kept = broker.read_event_history(EVENT_AGENT_FAILURE, "block:a", 1);
        assert!(kept[0].data.as_ref().unwrap().get("replayed").is_none(), "only the copy sent to the late route is marked");
    }

    #[test]
    fn test_subscribe_all_scopes() {
        let broker = Broker::new();
        let client = Arc::new(TestClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));

        broker.subscribe(
            "route-1",
            SubscriptionRequest {
                event: EVENT_MUX_OBJ_UPDATE.to_string(),
                scopes: vec![],
                allscopes: true,
            },
        );

        broker.publish(MuxEvent {
            event: EVENT_MUX_OBJ_UPDATE.to_string(),
            scopes: vec!["block:abc".to_string()],
            sender: String::new(),
            persist: 0,
            data: None,
        });

        let events = client.received_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, "route-1");
    }

    #[test]
    fn test_subscribe_exact_scope() {
        let broker = Broker::new();
        let client = Arc::new(TestClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));

        broker.subscribe(
            "route-1",
            SubscriptionRequest {
                event: EVENT_MUX_OBJ_UPDATE.to_string(),
                scopes: vec!["block:abc".to_string()],
                allscopes: false,
            },
        );

        // Should match
        broker.publish(MuxEvent {
            event: EVENT_MUX_OBJ_UPDATE.to_string(),
            scopes: vec!["block:abc".to_string()],
            sender: String::new(),
            persist: 0,
            data: None,
        });

        // Should NOT match
        broker.publish(MuxEvent {
            event: EVENT_MUX_OBJ_UPDATE.to_string(),
            scopes: vec!["block:xyz".to_string()],
            sender: String::new(),
            persist: 0,
            data: None,
        });

        let events = client.received_events();
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn test_subscribe_star_scope() {
        let broker = Broker::new();
        let client = Arc::new(TestClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));

        broker.subscribe(
            "route-1",
            SubscriptionRequest {
                event: EVENT_MUX_OBJ_UPDATE.to_string(),
                scopes: vec!["block:*".to_string()],
                allscopes: false,
            },
        );

        broker.publish(MuxEvent {
            event: EVENT_MUX_OBJ_UPDATE.to_string(),
            scopes: vec!["block:abc".to_string()],
            sender: String::new(),
            persist: 0,
            data: None,
        });

        broker.publish(MuxEvent {
            event: EVENT_MUX_OBJ_UPDATE.to_string(),
            scopes: vec!["tab:xyz".to_string()],
            sender: String::new(),
            persist: 0,
            data: None,
        });

        let events = client.received_events();
        assert_eq!(events.len(), 1); // only block:* matches block:abc
    }

    #[test]
    fn test_unsubscribe() {
        let broker = Broker::new();
        let client = Arc::new(TestClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));

        broker.subscribe(
            "route-1",
            SubscriptionRequest {
                event: EVENT_BLOCK_CLOSE.to_string(),
                scopes: vec![],
                allscopes: true,
            },
        );

        broker.unsubscribe("route-1", EVENT_BLOCK_CLOSE);

        broker.publish(MuxEvent {
            event: EVENT_BLOCK_CLOSE.to_string(),
            scopes: vec![],
            sender: String::new(),
            persist: 0,
            data: None,
        });

        assert!(client.received_events().is_empty());
    }

    #[test]
    fn test_unsubscribe_all() {
        let broker = Broker::new();
        let client = Arc::new(TestClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));

        broker.subscribe(
            "route-1",
            SubscriptionRequest {
                event: EVENT_BLOCK_CLOSE.to_string(),
                scopes: vec![],
                allscopes: true,
            },
        );
        broker.subscribe(
            "route-1",
            SubscriptionRequest {
                event: EVENT_CONFIG.to_string(),
                scopes: vec![],
                allscopes: true,
            },
        );

        broker.unsubscribe_all("route-1");

        broker.publish(MuxEvent {
            event: EVENT_BLOCK_CLOSE.to_string(),
            scopes: vec![],
            sender: String::new(),
            persist: 0,
            data: None,
        });
        broker.publish(MuxEvent {
            event: EVENT_CONFIG.to_string(),
            scopes: vec![],
            sender: String::new(),
            persist: 0,
            data: None,
        });

        assert!(client.received_events().is_empty());
    }

    /// A publisher that measures something for a subscriber asks this before
    /// doing the work: any route, any scope, and gone again once the last
    /// route unsubscribes.
    #[test]
    fn test_has_subscribers_follows_any_subscription_of_the_event() {
        let broker = Broker::new();
        assert!(!broker.has_subscribers(EVENT_BLOCK_STATS));
        let sub = |event: &str, scopes: Vec<&str>, allscopes: bool| SubscriptionRequest {
            event: event.to_string(),
            scopes: scopes.into_iter().map(String::from).collect(),
            allscopes,
        };
        broker.subscribe("route-1", sub(EVENT_BLOCK_STATS, vec!["block:abc"], false));
        assert!(broker.has_subscribers(EVENT_BLOCK_STATS), "an exact scope counts");
        assert!(!broker.has_subscribers(EVENT_SYS_INFO), "another event doesn't");
        broker.subscribe("route-2", sub(EVENT_BLOCK_STATS, vec![], true));
        broker.unsubscribe("route-1", EVENT_BLOCK_STATS);
        assert!(broker.has_subscribers(EVENT_BLOCK_STATS), "route-2 still watches every scope");
        broker.subscribe("route-3", sub(EVENT_BLOCK_STATS, vec!["block:*"], false));
        broker.unsubscribe_all("route-2");
        assert!(broker.has_subscribers(EVENT_BLOCK_STATS), "a wildcard scope counts");
        broker.unsubscribe_all("route-3");
        assert!(!broker.has_subscribers(EVENT_BLOCK_STATS));
    }

    /// Regression: replay-on-subscribe delivers persisted events that
    /// were published BEFORE the route subscribed. This closes the
    /// late-subscribe race for tool_chunk streaming.
    #[test]
    fn test_replay_on_subscribe_exact_scope() {
        let broker = Broker::new();
        let client = Arc::new(TestClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));

        // Publish 5 persisted events BEFORE any subscriber exists.
        for i in 0..5 {
            broker.publish(MuxEvent {
                event: "tool_chunk".to_string(),
                scopes: vec!["block:abc".to_string()],
                sender: String::new(),
                persist: 10,
                data: Some(serde_json::json!({"tool_id": "t1", "n": i})),
            });
        }
        assert!(
            client.received_events().is_empty(),
            "no subscriber yet, no delivery"
        );

        // Subscribe to the matching scope — replay should fire.
        broker.subscribe(
            "route-1",
            SubscriptionRequest {
                event: "tool_chunk".to_string(),
                scopes: vec!["block:abc".to_string()],
                allscopes: false,
            },
        );

        let events = client.received_events();
        assert_eq!(events.len(), 5, "all 5 persisted events replayed");
        assert_eq!(events[0].1.data, Some(serde_json::json!({"tool_id": "t1", "n": 0})));
        assert_eq!(events[4].1.data, Some(serde_json::json!({"tool_id": "t1", "n": 4})));
    }

    /// Regression: re-subscribing the SAME route to the SAME
    /// (event, scope) does NOT replay again. The frontend's
    /// `eventsub` flushes happen on every listener add/remove, so
    /// the broker has to be idempotent across resubscribe calls.
    /// Codex P2 on PR #817.
    #[test]
    fn test_replay_on_resubscribe_is_idempotent() {
        let broker = Broker::new();
        let client = Arc::new(TestClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));

        for i in 0..3 {
            broker.publish(MuxEvent {
                event: "tool_chunk".to_string(),
                scopes: vec!["block:abc".to_string()],
                sender: String::new(),
                persist: 10,
                data: Some(serde_json::json!({"n": i})),
            });
        }

        let sub = SubscriptionRequest {
            event: "tool_chunk".to_string(),
            scopes: vec!["block:abc".to_string()],
            allscopes: false,
        };

        broker.subscribe("route-1", sub.clone());
        assert_eq!(
            client.received_events().len(),
            3,
            "first subscribe replays all 3 persisted events"
        );

        // Re-subscribe (same route, same event+scope) — must not
        // replay a second time.
        broker.subscribe("route-1", sub.clone());
        assert_eq!(
            client.received_events().len(),
            3,
            "re-subscribe is a no-op for replay; received count stays at 3"
        );

        // Live publish after re-subscribe still delivers.
        broker.publish(MuxEvent {
            event: "tool_chunk".to_string(),
            scopes: vec!["block:abc".to_string()],
            sender: String::new(),
            persist: 10,
            data: Some(serde_json::json!({"n": "live"})),
        });
        assert_eq!(
            client.received_events().len(),
            4,
            "live publish after resubscribe is delivered exactly once"
        );

        // Disconnect (unsubscribe_all) + reconnect — fresh replay.
        broker.unsubscribe_all("route-1");
        broker.subscribe("route-1", sub.clone());
        assert_eq!(
            client.received_events().len(),
            8,
            "reconnect after unsubscribe_all clears the replayed tracker; \
             gets all 4 persisted events again"
        );
    }

    /// Regression: replay does NOT cross-pollute scopes. Subscriber to
    /// `block:abc` must not receive events persisted for `block:xyz`.
    #[test]
    fn test_replay_on_subscribe_scope_isolation() {
        let broker = Broker::new();
        let client = Arc::new(TestClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));

        broker.publish(MuxEvent {
            event: "tool_chunk".to_string(),
            scopes: vec!["block:xyz".to_string()],
            sender: String::new(),
            persist: 10,
            data: Some(serde_json::json!({"tool_id": "other"})),
        });

        broker.subscribe(
            "route-1",
            SubscriptionRequest {
                event: "tool_chunk".to_string(),
                scopes: vec!["block:abc".to_string()],
                allscopes: false,
            },
        );

        let events = client.received_events();
        assert_eq!(events.len(), 0, "scope:abc must not get block:xyz events");
    }

    #[test]
    fn test_event_persistence() {
        let broker = Broker::new();
        let client = Arc::new(TestClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));

        // Subscribe so events are dispatched
        broker.subscribe(
            "route-1",
            SubscriptionRequest {
                event: EVENT_SYS_INFO.to_string(),
                scopes: vec![],
                allscopes: true,
            },
        );

        // Publish persistent events
        for i in 0..5 {
            broker.publish(MuxEvent {
                event: EVENT_SYS_INFO.to_string(),
                scopes: vec!["cpu".to_string()],
                sender: String::new(),
                persist: 3, // keep last 3
                data: Some(serde_json::json!(i)),
            });
        }

        // Read history (global scope "")
        let history = broker.read_event_history(EVENT_SYS_INFO, "", 10);
        assert_eq!(history.len(), 3);
        assert_eq!(history[0].data, Some(serde_json::json!(2)));
        assert_eq!(history[2].data, Some(serde_json::json!(4)));

        // Read scoped history
        let scoped = broker.read_event_history(EVENT_SYS_INFO, "cpu", 2);
        assert_eq!(scoped.len(), 2);
    }

    #[test]
    fn test_purge_scope_removes_only_matching_scope() {
        let broker = Broker::new();

        // Two different event names persisted under the same scope
        // (block:abc), plus one persisted under a different scope
        // (block:xyz) that must survive the purge.
        broker.publish(MuxEvent {
            event: "install_progress".to_string(),
            scopes: vec!["block:abc".to_string()],
            sender: String::new(),
            persist: 5,
            data: Some(serde_json::json!("a")),
        });
        broker.publish(MuxEvent {
            event: EVENT_BLOCK_ACTIVITY.to_string(),
            scopes: vec!["block:abc".to_string()],
            sender: String::new(),
            persist: 5,
            data: Some(serde_json::json!("b")),
        });
        broker.publish(MuxEvent {
            event: "install_progress".to_string(),
            scopes: vec!["block:xyz".to_string()],
            sender: String::new(),
            persist: 5,
            data: Some(serde_json::json!("c")),
        });

        assert_eq!(broker.read_event_history("install_progress", "block:abc", 10).len(), 1);
        assert_eq!(broker.read_event_history(EVENT_BLOCK_ACTIVITY, "block:abc", 10).len(), 1);
        assert_eq!(broker.read_event_history("install_progress", "block:xyz", 10).len(), 1);

        broker.purge_scope("block:abc");

        // Both event names under the purged scope are gone...
        assert_eq!(broker.read_event_history("install_progress", "block:abc", 10).len(), 0);
        assert_eq!(broker.read_event_history(EVENT_BLOCK_ACTIVITY, "block:abc", 10).len(), 0);
        // ...but the other scope is untouched.
        assert_eq!(broker.read_event_history("install_progress", "block:xyz", 10).len(), 1);
    }

    #[test]
    fn test_purge_scope_on_unknown_scope_is_noop() {
        // Purging a scope with no persisted entries must not panic.
        let broker = Broker::new();
        broker.purge_scope("block:never-existed");
    }

    #[test]
    fn test_star_match() {
        assert!(star_match("block:*", "block:abc", ":"));
        assert!(star_match("*:abc", "block:abc", ":"));
        assert!(!star_match("block:*", "tab:abc", ":"));
        assert!(star_match("**", "block:abc:xyz", ":"));
        assert!(!star_match("block:*", "block:abc:xyz", ":")); // * matches one segment only
    }

    #[test]
    fn test_mux_event_serialization() {
        let event = MuxEvent {
            event: "test".to_string(),
            scopes: vec!["scope1".to_string()],
            sender: String::new(),
            persist: 0,
            data: Some(serde_json::json!({"key": "value"})),
        };
        let json = serde_json::to_string(&event).unwrap();
        let parsed: MuxEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.event, "test");
        assert_eq!(parsed.scopes, vec!["scope1"]);
        // Empty sender and zero persist should be omitted
        assert!(!json.contains("\"sender\""));
        assert!(!json.contains("\"persist\""));
    }

    #[test]
    fn test_subscription_request_serialization() {
        let req = SubscriptionRequest {
            event: "blockclose".to_string(),
            scopes: vec!["block:123".to_string()],
            allscopes: false,
        };
        let json = serde_json::to_string(&req).unwrap();
        let parsed: SubscriptionRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.event, "blockclose");
    }

    #[test]
    fn test_no_client_publish_does_not_panic() {
        let broker = Broker::new();
        // No client set — should not panic
        broker.publish(MuxEvent {
            event: "test".to_string(),
            scopes: vec![],
            sender: String::new(),
            persist: 0,
            data: None,
        });
    }

    #[test]
    fn test_double_star_scope() {
        let broker = Broker::new();
        let client = Arc::new(TestClient::new());
        broker.set_client(Box::new(Arc::clone(&client)));

        broker.subscribe(
            "route-1",
            SubscriptionRequest {
                event: EVENT_MUX_OBJ_UPDATE.to_string(),
                scopes: vec!["**".to_string()],
                allscopes: false,
            },
        );

        broker.publish(MuxEvent {
            event: EVENT_MUX_OBJ_UPDATE.to_string(),
            scopes: vec!["block:abc:def".to_string()],
            sender: String::new(),
            persist: 0,
            data: None,
        });

        assert_eq!(client.received_events().len(), 1);
    }
}
