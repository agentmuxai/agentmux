// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// MPS event names: every `EVENT_*` constant in crates/srv-core/src/backend/mps.rs,
// plus the events other backend modules publish by name (`files:changed`,
// `waveobj:batchedupdates`, …). mps-events.test.ts checks them against the
// backend source and fails a subscription that spells a name by hand.

export const WpsEvent = {
    BlockFile: "blockfile",
    BlockClose: "blockclose",
    ConnChange: "connchange",
    /** The Connectors → Remotes list changed (SPEC_REMOTES_PANE_2026_10_05.md §4.6). */
    RemotesChange: "remoteschange",
    SysInfo: "sysinfo",
    ControllerStatus: "controllerstatus",
    // What an agent process was spawned with (model, effort, permission) and
    // whether a restart is pending. Mirrors EVENT_AGENT_RUNTIME in mps.rs.
    AgentRuntime: "agentruntime",
    // Where an agent process auto-compacts, as its CLI reports it. Mirrors
    // EVENT_AGENT_CONTEXT_USAGE in mps.rs.
    AgentContextUsage: "agentcontextusage",
    // The agent's turn as the user sees it, over its CLI passes. Mirrors
    // EVENT_AGENT_TURN in mps.rs; payload parsed by agent-pane-state/turn-ledger.ts.
    AgentTurn: "agentturn",
    MuxObjUpdate: "waveobj:update",
    // One WS frame carrying an ARRAY of MuxObjUpdates from a single atomic
    // backend transition (e.g. CloseTab's [update workspace, delete tab]
    // pair) — applied in one Solid batch() flush so the UI can't paint a
    // half-applied intermediate state. Mirrors
    // WS_EVENT_MUX_OBJ_BATCHED_UPDATES in
    // crates/srv-core/src/backend/eventbus.rs. See
    // docs/specs/SPEC_TAB_CLOSE_BUTTON_SELECT_FLASH_2026_08_25.md §7.
    MuxObjBatchedUpdates: "waveobj:batchedupdates",
    InstallProgress: "install_progress",
    Config: "config",
    // Sent once per WebSocket connect, after config: the srv reached and its
    // machine (crates/srv-core/src/srv_info.rs). Handled as it arrives, before any
    // subscription exists (app/store/srv-info.ts noteSrvInfoMessage).
    SrvInfo: "srvinfo",
    // srv dropped events for this window (its WebSocket lane was full); sent straight to the socket,
    // so handled as it arrives (app/store/resync.ts noteEventsDroppedMessage).
    EventsDropped: "ws:eventsdropped",
    AgentMessageAccepted: "agent-message-accepted",
    // A message reached srv while the agent's process is alive, so it waits for it to end. Payload MessageQueuedEvent.
    AgentMessageQueued: "agent-message-queued",
    // An agent left a pane: what the person had typed there and nothing had run is in its message box. Payload WordsReturnedEvent.
    AgentWordsReturned: "agent-words-returned",
    // One message between two agents handled by an srv: ids and times only (Atlas pulses). Payload MessageFlowEvent.
    MessageFlow: "message-flow",
    // A task filed, reassigned, started or handed back: names and numbers only (Atlas lines). Payload TaskFlowEvent.
    TaskFlow: "task-flow",
    // A review of a PR, the checks of its head commit, its end: ids, states and times only (Atlas review bot and CI nodes).
    // Payloads ReviewFlowEvent, ChecksFlowEvent, MergeFlowEvent.
    ReviewFlow: "review-flow",
    ChecksFlow: "checks-flow",
    MergeFlow: "merge-flow",
    // One of this machine's agent containers changed, `gone` once when it is removed: names and states only. Payload ContainerStatus.
    ContainerStatusChanged: "container-status",
    // The container runtime appeared, went away or changed. Payload ContainerRuntimeStatus.
    ContainerRuntimeChanged: "container-runtime",
    // Image attachment processing, scoped `block:<id>` of the pane that
    // started the batch. Payloads in frontend/types/rpc/Attachment*Event.ts;
    // see docs/specs/SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26.md §6.5.
    AttachmentProgress: "attachment:progress",
    AttachmentReady: "attachment:ready",
    AttachmentFailed: "attachment:failed",
    AttachmentBatchDone: "attachment:batch-done",
    BlockStats: "blockstats",
    AgentFailure: "agentfailure",
    ShellNodeCreate: "shell_node_create",
    ShellChunk: "shell_chunk",
    // Published by the `PreCompact` hook (`agentmux-bashwrap precompact`) the
    // instant Claude Code begins compacting — see
    // docs/specs/SPEC_COMPACTION_DETECTION_AND_HANDLING_2026_07_31.md §4.2.
    CompactionStarted: "compaction_started",
    // Published by the persistent controller's stale-`--resume` recovery
    // path — `{status:"retrying"|"resolved"}`. See
    // docs/status/STATUS_STALE_RESUME_LIVE_REPRO_AND_FIX_PLAN_2026_08_23.md §6.2.
    AgentResumeRetry: "agent-resume-retry",
    // srv's own panics, counted by `backend::panic_watch`: a health-signal-shaped payload (`kind: "panics"`, a level, the counts).
    // Persisted, so a window that opens mid-storm gets the current state. Mirrors EVENT_SRV_PANICS in mps.rs.
    SrvPanics: "srv-panics",
    // What the rules that read the long-run record have flagged and still say (`backend::record_notice`): a
    // health-signal-shaped payload (`kind: "record"`, `warn` or `normal`, the flags). Persisted. Mirrors EVENT_RECORD_FLAGS in mps.rs.
    RecordFlags: "record-flags",
    // A Claude CLI request is being retried, or no longer is (`{ retry }`,
    // `null` when cleared); see useApiRetryState.ts.
    AgentApiRetry: "agent-api-retry",
    // Published by SubagentWatcher::scan_session_subagents (pane-reopen
    // cold-backfill entry point) — `{status:"started"|"done"}`. See
    // docs/retro/retro-activity-dock-flicker-survives-debounce-fix-2026-08-24.md §5.
    SubagentBackfillStatus: "subagent:backfill_status",
    BlockActivity: "block:activity",
    // Fired when a file open in at least one editor/preview tab changes on
    // disk. Payload: `{ path }` — a wake signal only, no content; handlers
    // re-fetch via ReadEditorFileCommand. See
    // docs/specs/SPEC_EDITOR_LIVE_FILE_RELOAD_2026_07_18.md.
    EditorFileChanged: "editor:file_changed",
    // Fired when a file or folder is renamed through `fs.rename`, by any pane
    // or window. Payload: `{ old_path, new_path, connection }`. Not scoped:
    // every Editor moves its tabs on the old path to the new one. See
    // docs/specs/SPEC_EDITOR_TAB_RENAME_2026_11_14.md §4.
    FileRenamed: "fs:renamed",
    // Fired when a file matching a Media pane's extension filter is
    // created/modified in a directory it's watching. Payload: `{ path }` —
    // a wake signal only. See docs/specs/SPEC_MEDIA_PANE_2026_07_26.md.
    MediaFileChanged: "media:file_changed",
    // Fired when a folder a Files pane watches (`FsWatchCommand`) changes:
    // an entry created, modified, removed or renamed. Coalesced per folder;
    // also fired for every watched folder after a watcher overflow, so it
    // means "re-list", never a diff. Payload: `{ dir }`, the folder's path as
    // `FsListCommand` returns it. Scoped `block:<id>`. See
    // docs/specs/SPEC_FILE_BROWSER_PANE_2026_10_01.md §6.3.
    FilesChanged: "files:changed",
    // Progress of a copy/move job started with `FsOpStartCommand`. Payload:
    // `FsOpEvent` (`{ op_id, kind, state, done_items, total_items,
    // done_bytes, total_bytes, current?, conflict?, error?, failures? }`).
    // `running` is throttled to one per 100 ms; `done`, `failed` and
    // `canceled` are final. Scoped `block:<id>`. See
    // docs/specs/SPEC_FILE_BROWSER_PANE_2026_10_01.md §7.1.
    FilesOp: "files:op",
    // Published by `handle_muxspect_dock_clear` in response to a
    // `muxspect dock clear` request. Scoped `block:<id>` — only a
    // renderer currently displaying that block receives it. Payload:
    // `{ node_id }`. See
    // docs/specs/SPEC_MUXSPECT_DOCK_DIAGNOSIS_AND_REMEDIATION_2026_08_06.md §3.2.
    DockClear: "dock:clear",
    // Published whenever a block's db_background_tasks state changes
    // (observed, pid recorded, or completed) — an invalidation signal
    // only, no task data (see `publish_background_task_updated` in
    // websocket.rs). Handlers re-fetch via ListBackgroundTasksCommand.
    // See docs/specs/SPEC_BACKGROUND_TASK_DASHBOARD_INTELLIGENCE_2026_08_20.md §3.2.
    BackgroundTaskUpdated: "background-task-updated",
    // A short, model-voiced line describing something AgentMux did on its own
    // (first consumer: a tool call the harness detached to the background).
    // Unlike BackgroundTaskUpdated above this carries its payload —
    // `{ block_id, kind, text }` — because there is no list query to re-read,
    // so an invalidation ping would have nothing to invalidate.
    AmbientNarration: "ambient-narration",
    // Streamed answer chunks for a `/btw <question>` side question — scoped
    // `block:<blockId>:btw:<requestId>` (NOT plain `block:<blockId>`, unlike
    // most other block-scoped events here: a pane can have more than one
    // `/btw` in flight, and each overlay must only see its own answer).
    // Mirrors `mps::EVENT_BTW_ANSWER_CHUNK`
    // (crates/srv/src/server/agent_handlers/side_question.rs's
    // `publish_chunk`). Payload:
    // `{ blockId: string, requestId: string, event: AgentEvent, done: boolean }`
    // — `event` is the SAME tagged `AgentEvent` union every normal turn
    // streams (`type: "assistant_text"` with `delta`, `"done"` with the
    // final `response`, `"error"` with `message`, etc. — see
    // `frontend/types/rpc/AgentEvent.ts`). The outer `done: true`
    // (not `event.type === "done"`) is the authoritative completion signal
    // `components/BtwOverlay.tsx` waits on — it also fires on a terminal
    // `error` event, which `event.type` alone would not indicate as "done".
    BtwAnswerChunk: "btw_answer_chunk",
    // Published outside mps.rs's EVENT_* constants (by the module that owns
    // each), and subscribed to by name; listed so no subscription spells one
    // by hand (mps-events.test.ts).
    AgentProcessAdded: "agent:process-added",
    AgentProcessExited: "agent:process-exited",
    AgentProgress: "agent:progress",
    AgentReactiveRegistered: "agent:reactive-registered",
    AgentReactiveUnregistered: "agent:reactive-unregistered",
    AgentsChanged: "agents:changed",
    DreamsChanged: "dreams:changed",
    /** A Debug attach began or ended; the status bar's chip reads who is attached again (crates/srv/src/server/debug_attach.rs). */
    DebugAttachChanged: "debug:attach:changed",
    /** The history of toasts changed; the payload is the unread count (crates/srv/src/server/notifications_handlers.rs). */
    NotificationsChanged: "notifications:changed",
    /** An Audit row was written; the Audit asks `audit.query` for the newest rows (crates/srv-core/src/backend/audit_live.rs). */
    AuditChanged: "audit:changed",
    HistorySessionsChanged: "history:sessions:changed",
    CronChanged: "cron_changed",
    DispatchActivity: "dispatch:activity",
    DispatchUpdated: "dispatch:updated",
    IdentityAccountsChanged: "identityaccounts:changed",
    /** The run ledger, or Pause all, changed (the Warden Jobs tab). */
    JobsChanged: "jobs:changed",
    InstallChunk: "install_chunk",
    /** Widget packages changed (SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §8). */
    WidgetPackages: "widgetpackages",
    /** A widget package's storage changed: `{ id, keys }`. */
    WidgetStorage: "widgetstorage",
    /** Agents' widget install requests waiting for the user: `{ requests }`. */
    WidgetRequests: "widgetrequests",
    PacksChanged: "packs:changed",
    /** Agents' asks for the go-ahead with a host agent that shares a folder with a container agent: `{ asks }`. */
    FolderOverlapAsks: "folderoverlapasks",
    /** Agents' proposals to add a service to the Jekt registry, waiting for the person: `{ asks }`. */
    ServiceAsks: "serviceasks",
    /** The Vault changed, or agents' requests for entries did: `{ requests, changed_ms }`. */
    Vault: "vault",
    /** srv recorded an incident (a corrupt transcript zone, `backend::transcript::damage`): its notice shows now, not at the next window start. */
    IncidentRecorded: "incident:recorded",
    /** A call to action srv holds open started or ended (the waiting tone). */
    UserAttention: "userattention",
    /** "Pause all agent browsing" was turned on or off. Mirrors EVENT_BROWSER_PAUSE_ALL in mps.rs. */
    BrowserPauseAll: "browserpauseall",
    LanInstances: "laninstances",
    LanInstancesError: "laninstances:error",
    LanInstancesFirewall: "laninstances:firewall",
    LanInstancesHealth: "laninstances:health",
    LspMessage: "lsp:message",
    McpChanged: "mcp:changed",
    // The MCP servers a running agent's CLI reports changed
    // (crates/srv-core/src/backend/mcp_observed.rs).
    McpObserved: "mcp:observed",
    MemoriesChanged: "memories:changed",
    OpenFloatingPane: "openfloatingpane",
    PlaceFloatingPane: "placefloatingpane",
    MeasurePanes: "measurepanes",
    SigninLink: "identity:signinlink",
    GoogleNotice: "google:notice",
    ProcessBrokerTrackedBlocksChanged: "processbroker:tracked-blocks-changed",
    SkillsChanged: "skills:changed",
    SubagentAbandoned: "subagent:abandoned",
    SubagentBlockPruned: "subagent:block_pruned",
    SubagentCompleted: "subagent:completed",
    SubagentNamed: "subagent:named",
    SubagentSpawned: "subagent:spawned",
    // New events from one subagent. Typed in srv; nothing subscribes yet (Swarm uses dispatch:activity).
    SubagentActivity: "subagent:activity",
    SubagentUpdated: "subagent:updated",
    // No-payload signals typed in srv that nothing subscribes to yet.
    AgentContentChanged: "agentcontent:changed",
    AgentHistoryChanged: "agenthistory:changed",
    AgentSkillsChanged: "agentskills:changed",
    DronesChanged: "drones:changed",
    NamedAgentsChanged: "namedagents:changed",
    WorkQueueChanged: "workqueue:changed",
    /** A factory gate's mark changed (the Factory pane recounts). */
    FactoryGate: "factory:gate",
    /** A factory stage crossed its limit or came back under it. */
    FactoryLimit: "factory:limit",
    // Typed in srv; nothing subscribes to these yet.
    ProcessBrokerStatusChanged: "processbroker:status-changed",
    IdentityNoDirectLinks: "identity:no-direct-links",
    /** One protocol frame from an app-server agent pane. */
    AppServerOutput: "output",
    /** An OS notification to show, and one to take down (the host shows them). */
    Notification: "notification",
    NotificationRetract: "notification:retract",
    ToolChunk: "tool_chunk",
    ViewerPaired: "viewer:paired",
    /** The wake-ups for the Settings panels that list data (domain-store.ts): reload what you show. */
    AgentHiddenChanged: "agenthidden:changed",
    BrowserGrantsChanged: "browsergrants:changed",
    BrowserProfilesChanged: "browserprofiles:changed",
    PinsChanged: "pins:changed",
    ViewerDevicesChanged: "viewerdevices:changed",
    ViewerWatchingChanged: "viewerwatching:changed",
    /** What srv knows about newer AgentMux releases (crates/srv-core/src/backend/update/check.rs). */
    AppUpdateStatus: "app:updatestatus",
    /** Agents' requests to upgrade AgentMux, waiting for the user (crates/srv-core/src/backend/upgrade_request.rs). */
    AppUpgradeRequests: "app:upgraderequests",
    /** Agents' requests to drive a native app, and the grants in force (crates/srv-core/src/backend/desktop_gate.rs). */
    AppDesktop: "app:desktop",
    AgentEndpointNotice: "agent:endpoint-notice",
    /** An account episode opened, changed or closed: agents out of quota or signed out on one account
     *  (crates/srv/src/server/account_episodes/mod.rs). */
    AccountAvailability: "accountavailability",
    JektHeld: "jektheld",
    /** One more delivery of a broadcast this window sent has ended (crates/srv/src/server/app_api/fleet_pacing.rs). */
    FleetBroadcastProgress: "fleetbroadcastprogress",
    AgentInputHistoryChanged: "agent:inputhistory",
    AgentShutdown: "agent:shutdown",
    AgentShutdownPending: "agent:shutdown-pending",
    AgentShutdownPendingCleared: "agent:shutdown-pending-cleared",
    /** A headless workspace will stop at a time, or will not after all (crates/srv/src/server/host_control.rs). */
    WorkspaceStop: "workspace:stop",
    /** A sensitive request's countdown for the person to veto, and its end (crates/srv/src/sagas/sensitive_window.rs). */
    SensitivePending: "sensitive:pending",
    SensitiveCleared: "sensitive:cleared",
    /** A request that may have happened or not, for the person to look at, and the end of that (crates/srv-core/src/backend/sensitive_restart.rs). */
    SensitiveUnknown: "sensitive:unknown",
    /** An agent's start of an agent (or another act the person may stop): a one-line notice or a countdown card, and its end (crates/srv/src/sagas/agent_notice.rs). */
    AgentNotice: "agent:notice",
    /** A question srv asks the person in a pane, as a modal over that pane, and its end (crates/srv/src/sagas/pane_confirm.rs). */
    PaneConfirm: "pane:confirm",
    /** What a pane says about the messages in its agent's lead's hands, and its end (crates/srv-core/src/backend/jekt_wait_panel.rs). */
    JektWaiting: "jekt:waiting",
    /** An agent that needs the person and the calls of it that wait for an answer, and its end (crates/srv-core/src/backend/turn_gate_panel.rs). */
    TurnGate: "turn:gate",
    /** An agent's deep-link open, handed to the window that carries it out; it answers with deeplink.open.done (crates/srv/src/sagas/deeplink_open.rs). */
    DeepLinkOpen: "deeplink:open",
    /** A window capture asks for the rectangles of this window's private and secret panes; it answers with capture.mask.report (crates/srv/src/sagas/capture_mask.rs). */
    CaptureMask: "capture:mask",
    /** Something changed in a Chat conversation (crates/srv/src/server/chat_handlers.rs); the People pane never polls. */
    ChatChanged: "chat:changed",
    /** A member of a Chat conversation came, went or is typing (crates/srv/src/server/chat_handlers.rs). */
    ChatPresence: "chat:presence",
    /** The agents the person said "Always" to, after a change (crates/srv-core/src/backend/agent_grants.rs). */
    AgentGrants: "agent:grants",
    /** Who is one of your people, or what is shared with them, changed (crates/srv/src/server/people.rs). */
    PeopleChanged: "people:changed",
    /** A pairing with another machine was made or ended, or a pairing session moved on (crates/srv/src/server/lan_pairing/mod.rs). */
    LanPairing: "lan:pairing",
    AmbientSpent: "ambient:spent",
    BlockReveal: "block:reveal",
    /** An agent opened a pane without taking the person's tab; the window they are in offers to show it (crates/srv/src/server/http_open.rs). */
    PaneAgentOpened: "pane:agentopened",
    ConnectivityChanged: "connectivity:changed",
    MuxbusStatus: "muxbus:status",
    NotificationActivate: "notification:activate",
    NotificationState: "notification:state",
    // Published by the frontend itself (singleton-modal.ts).
    SingletonClaim: "singleton:claim",
} as const;

/**
 * DOM events the frontend raises on `window` for its own parts (not srv's broker). Named here so one file holds
 * every event name; they are deliberately not in `WpsEvent`, which mps-events.test.ts checks against the backend's
 * source.
 */
export const WpsDomEvent = {
    /**
     * The tab-switch cover's reveal asks the browser panes under it for a fresh frame of their page, before the
     * fade (`platform/pane-freeze-refresh.ts`); a pane answers only when the cover holds it.
     */
    PaneFreezeRefresh: "pane-freeze-refresh",
} as const;
