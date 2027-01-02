// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Broker events with a typed payload (docs/specs/SPEC_TYPED_EVENT_PAYLOADS_2026_10_13.md).
//!
//! Each event is a marker type naming its wire name and its payload type, declared once in the
//! `events!` list below. That list is also the schema: `schema()` (exported to
//! `frontend/types/rpc/event-schema.json`) feeds the generated `MuxEventPayloads` map, so the
//! frontend's `onMuxEvent(WpsEvent.X, (data) => …)` gets `data` as the Rust type. Publish one with
//! [`Broker::publish_event`](super::mps::Broker::publish_event). An event not listed here is still
//! published as a plain `MuxEvent` with untyped data.
//!
//! An event sent under a name per id (`agent:memory:changed:<agent id>`) is a [`PerIdEvent`],
//! declared in the `per_id_events!` list by the name before the id, and published with
//! [`Broker::publish_event_for`](super::mps::Broker::publish_event_for).

use serde::Serialize;

#[cfg(any(test, feature = "test-support"))]
use crate::backend::rpc::schema::{ts_type, TsType};

/// A broker event with a typed payload.
pub trait Event {
    /// The wire name (`MuxEvent::event`).
    const NAME: &'static str;
    type Payload: Serialize + ts_rs::TS + 'static;
}

/// A broker event sent under a name per id: its prefix, then the id.
pub trait PerIdEvent {
    /// The wire name before the id (`agent:memory:changed:`).
    const PREFIX: &'static str;
    type Payload: Serialize + ts_rs::TS + 'static;
}

macro_rules! per_id_events {
    ($($(#[$doc:meta])* $marker:ident: $prefix:expr => $payload:ty,)*) => {
        $(
            $(#[$doc])*
            pub struct $marker;
            impl PerIdEvent for $marker {
                const PREFIX: &'static str = $prefix;
                type Payload = $payload;
            }
        )*
        /// Every per-id event: its prefix and its payload as TypeScript.
        #[cfg(any(test, feature = "test-support"))]
        pub fn per_id_schema() -> Vec<(&'static str, TsType)> {
            vec![$(($prefix, ts_type::<$payload>())),*]
        }
        /// Whether `name` is a per-id event's name: one of the prefixes above, then an id.
        pub fn is_per_id_event(name: &str) -> bool {
            $(name.starts_with(<$marker as PerIdEvent>::PREFIX) ||)* false
        }
    };
}

macro_rules! events {
    ($($(#[$doc:meta])* $marker:ident: $name:expr => $payload:ty,)*) => {
        $(
            $(#[$doc])*
            pub struct $marker;
            impl Event for $marker {
                const NAME: &'static str = $name;
                type Payload = $payload;
            }
        )*
        /// Every typed event: its wire name and its payload as TypeScript (the export test reads it).
        #[cfg(any(test, feature = "test-support"))]
        pub fn schema() -> Vec<(&'static str, TsType)> {
            vec![$(($name, ts_type::<$payload>())),*]
        }
        /// Whether `name` is one of the events above (not a per-id one: [`is_per_id_event`]).
        pub fn is_typed_event(name: &str) -> bool {
            $(name == <$marker as Event>::NAME ||)* false
        }
    };
}

events! {
    /// Something changed in a chat conversation (`server::chat_handlers`); the Chat pane never polls.
    ChatChanged: "chat:changed" => crate::backend::chat::ChatChangedEvent,
    /// A member's presence in a chat conversation changed, or they are typing (`server::chat_handlers`).
    ChatPresence: "chat:presence" => crate::backend::chat::ChatPresenceEvent,
    /// A block controller's runtime status (`publish_controller_status`).
    ControllerStatus: super::mps::EVENT_CONTROLLER_STATUS => crate::backend::blockcontroller::BlockControllerRuntimeStatus,
    /// One sysinfo sample for a connection (`sysinfo::run_sysinfo_loop`).
    SysInfo: super::mps::EVENT_SYS_INFO => crate::backend::rpc_types::TimeSeriesData,
    /// An agent's turn ledger changed (`blockcontroller::health::ledger_publisher`).
    AgentTurn: super::mps::EVENT_AGENT_TURN => crate::backend::blockcontroller::health::AgentTurnEvent,
    /// An agent failed, classified (`agents::failure`).
    AgentFailed: super::mps::EVENT_AGENT_FAILURE => crate::agents::failure::AgentFailure,
    /// What an agent process runs with, and whether a restart is pending.
    AgentRuntime: super::mps::EVENT_AGENT_RUNTIME => crate::backend::agent_runtime::AgentRuntimeEvent,
    /// Where an agent's CLI auto-compacts.
    AgentContextUsageChanged: super::mps::EVENT_AGENT_CONTEXT_USAGE => crate::backend::agent_context_usage::AgentContextUsageEvent,
    /// A queued message reached the agent.
    AgentMessageAccepted: super::mps::EVENT_AGENT_MESSAGE_ACCEPTED => crate::backend::blockcontroller::MessageAcceptedEvent,
    /// A message reached srv while the agent's process was still alive, so it waits for it to end.
    AgentMessageQueued: super::mps::EVENT_AGENT_MESSAGE_QUEUED => crate::backend::blockcontroller::MessageQueuedEvent,
    /// Messages the person typed in a pane its agent has left are in the agent's message box (`sagas::return_typed`).
    AgentWordsReturned: super::mps::EVENT_AGENT_WORDS_RETURNED => WordsReturnedEvent,
    /// A message between two agents was handled by this srv (`message_flow`): ids and times, never its text.
    MessageFlow: super::mps::EVENT_MESSAGE_FLOW => crate::backend::message_flow::MessageFlowEvent,
    /// One of this machine's agent containers changed (`container_status`): names and states, nothing from inside it.
    ContainerStatusChanged: super::mps::EVENT_CONTAINER_STATUS => crate::backend::container_status::ContainerStatus,
    /// The container runtime appeared, went away or changed (`container_status`).
    ContainerRuntimeChanged: super::mps::EVENT_CONTAINER_RUNTIME => crate::backend::container_status::ContainerRuntimeStatus,
    /// A task was filed, reassigned, started or handed back (`task_flow`): names and numbers, never its text.
    TaskFlow: super::mps::EVENT_TASK_FLOW => crate::backend::task_flow::TaskFlowEvent,
    /// A review of a PR reached the agent it belongs to (`pr_flow`): ids, a state and times, never its text.
    ReviewFlow: super::mps::EVENT_REVIEW_FLOW => crate::backend::pr_flow::ReviewFlowEvent,
    /// The checks of a PR's head commit passed or failed (`pr_flow`): ids, a state and times, never a log.
    ChecksFlow: super::mps::EVENT_CHECKS_FLOW => crate::backend::pr_flow::ChecksFlowEvent,
    /// A PR was merged (`pr_flow`): ids, a state and times.
    MergeFlow: super::mps::EVENT_MERGE_FLOW => crate::backend::pr_flow::MergeFlowEvent,
    /// A stale `--resume` is being retried, or the retry resolved.
    AgentResumeRetry: super::mps::EVENT_AGENT_RESUME_RETRY => ResumeRetryEvent,
    /// srv is panicking, or stopped (`panic_watch`): its level, counts and the places that panicked most; no message text.
    SrvPanics: super::mps::EVENT_SRV_PANICS => crate::backend::panic_watch::SrvPanicsEvent,
    /// What the record's rules have flagged and still say (`record_notice`): rules, keys and numbers; no text of anyone's.
    RecordFlags: super::mps::EVENT_RECORD_FLAGS => crate::backend::record_notice::RecordFlagsEvent,
    /// A Claude CLI request is being retried, or no longer is.
    AgentApiRetry: super::mps::EVENT_AGENT_API_RETRY => crate::backend::agent_api_retry::ApiRetryEvent,
    /// One line of a closing agent pane's shutdown log (`sagas::close_pane::publish_shutdown`).
    AgentShutdown: crate::backend::shutdown_events::EVENT_AGENT_SHUTDOWN => crate::backend::shutdown_events::ShutdownLineEvent,
    /// A call to action srv holds open started, or ended (`backend::user_attention`).
    UserAttention: super::mps::EVENT_USER_ATTENTION => crate::backend::user_attention::UserAttentionEvent,
    /// "Pause all agent browsing" was turned on or off (`browser_pause_all`).
    BrowserPauseAllChanged: super::mps::EVENT_BROWSER_PAUSE_ALL => crate::backend::rpc_types::BrowserPauseAll,
    /// New events from one subagent (`subagent_watcher`).
    SubagentActivity: "subagent:activity" => crate::backend::subagent_watcher::events::SubagentActivityEvent,
    /// A workflow dispatch's coalesced new events.
    DispatchActivity: "dispatch:activity" => crate::backend::subagent_watcher::events::DispatchActivityEvent,
    SubagentSpawned: "subagent:spawned" => crate::backend::subagent_watcher::events::SubagentSpawnedEvent,
    SubagentCompleted: "subagent:completed" => crate::backend::subagent_watcher::events::SubagentCompletedEvent,
    SubagentNamed: "subagent:named" => crate::backend::subagent_watcher::events::SubagentNamedEvent,
    SubagentUpdated: "subagent:updated" => crate::backend::subagent_watcher::events::SubagentUpdatedEvent,
    DispatchUpdated: "dispatch:updated" => crate::backend::subagent_watcher::events::DispatchUpdatedEvent,
    SubagentAbandoned: "subagent:abandoned" => crate::backend::subagent_watcher::events::SubagentAbandonedEvent,
    SubagentBlockPruned: "subagent:block_pruned" => crate::backend::subagent_watcher::events::SubagentBlockPrunedEvent,
    /// A resumed pane's subagent backfill started or finished.
    SubagentBackfillStatus: super::mps::EVENT_SUBAGENT_BACKFILL_STATUS => crate::backend::subagent_watcher::events::SubagentBackfillStatusEvent,
    /// A block file changed: terminal output, an agent transcript append (`blockcontroller`).
    BlockFile: super::mps::EVENT_BLOCK_FILE => super::mps::WSFileEventData,
    /// One pane's process-tree stats sample (`sysinfo`).
    BlockStats: super::mps::EVENT_BLOCK_STATS => crate::backend::rpc_types::TimeSeriesData,
    /// A wave object changed (`wcore::event`).
    MuxObjUpdated: super::mps::EVENT_MUX_OBJ_UPDATE => crate::backend::obj::MuxObjUpdate,
    /// A file an editor pane shows changed on disk.
    EditorFileChanged: crate::backend::editor_file_watcher::EVENT_EDITOR_FILE_CHANGED => PathChangedEvent,
    /// A file a media pane shows changed on disk.
    MediaFileChanged: crate::backend::media_file_watcher::EVENT_MEDIA_FILE_CHANGED => PathChangedEvent,
    /// A folder a Files pane lists changed.
    FilesChanged: crate::backend::files_watcher::EVENT_FILES_CHANGED => FilesChangedEvent,
    /// A copy/move/delete job's progress (`fs_ops::jobs`).
    FilesOp: crate::backend::fs_ops::jobs::EVENT_FILES_OP => crate::backend::rpc_types::FsOpEvent,
    /// A file or folder got a new name through `fs.rename`: documents open on it follow.
    FileRenamed: "fs:renamed" => FileRenamedEvent,
    /// One line of an install's output, or its end (`install.start`, `system.install`).
    InstallChunk: "install_chunk" => crate::backend::install_events::InstallChunkEvent,
    /// A Shell command started (`server::http_shell`).
    ShellNodeCreate: super::mps::EVENT_SHELL_NODE_CREATE => crate::backend::shell_node::ShellNodeCreateEvent,
    /// One line a Shell command wrote, or its exit (`backend::shell_node`).
    ShellChunk: super::mps::EVENT_SHELL_CHUNK => crate::backend::shell_node::ShellChunkEvent,
    /// An attachment batch's progress, per item (`backend::attachments`).
    AttachmentProgress: super::mps::EVENT_ATTACHMENT_PROGRESS => crate::backend::rpc_types::AttachmentProgressEvent,
    AttachmentReady: super::mps::EVENT_ATTACHMENT_READY => crate::backend::rpc_types::AttachmentReadyEvent,
    AttachmentFailed: super::mps::EVENT_ATTACHMENT_FAILED => crate::backend::rpc_types::AttachmentFailedEvent,
    AttachmentBatchDone: super::mps::EVENT_ATTACHMENT_BATCH_DONE => crate::backend::rpc_types::AttachmentBatchDoneEvent,
    /// A connection's status changed (`backend::remote::status`).
    ConnChange: super::mps::EVENT_CONN_CHANGE => crate::backend::rpc_types::ConnStatus,
    /// A pane's background tasks changed; the dashboard reads the list again.
    BackgroundTaskUpdated: "background-task-updated" => BlockRefEvent,
    /// A line of narration for an agent pane (the narrate route).
    AmbientNarration: "ambient-narration" => AmbientNarrationEvent,
    /// A pane's reported MCP servers changed (`mcp_observed`).
    McpObserved: "mcp:observed" => BlockRefEvent,
    /// What the notification tray shows (`notify::router`).
    NotificationState: crate::backend::notify::router::EVENT_NOTIFICATION_STATE => crate::backend::notify::policy::TrayState,
    /// An agent's checklist and current tool (`reactive::progress_watcher`).
    AgentProgress: crate::backend::reactive::progress_watcher::EVENT_AGENT_PROGRESS => AgentProgressEvent,
    /// The installed widget packages.
    WidgetPackages: super::mps::EVENT_WIDGET_PACKAGES => WidgetPackagesEvent,
    /// A widget package's storage changed: which keys, never their values.
    WidgetStorage: super::mps::EVENT_WIDGET_STORAGE => WidgetStorageEvent,
    /// The agents' widget install requests waiting for the user.
    WidgetRequests: super::mps::EVENT_WIDGET_REQUESTS => WidgetRequestsEvent,
    /// The packs changed, or what waits for the person did.
    PacksChanged: super::mps::EVENT_PACKS_CHANGED => PacksChangedEvent,
    /// The agents' asks for the person's go-ahead with a host agent that shares a folder with a container agent.
    FolderOverlapAsks: super::mps::EVENT_FOLDER_OVERLAP_ASKS => FolderOverlapAsksEvent,
    /// The agents' proposals to add a service to the Jekt registry, waiting for the person.
    ServiceAsks: super::mps::EVENT_SERVICE_ASKS => ServiceAsksEvent,
    /// The Vault changed, or its agents' requests did; never an entry or a value.
    Vault: super::mps::EVENT_VAULT => VaultEvent,
    /// A pane's process status changed (`broker::process`).
    ProcessStatusChanged: crate::broker::process::EVENT_STATUS_CHANGED => crate::broker::process::ProcessStatus,
    /// An agent instance's identity has no direct links (`identity::resolver::inject`); a diagnostic.
    IdentityNoDirectLinks: "identity:no-direct-links" => NoDirectLinksEvent,
    /// One streamed piece of a side question's answer (`agent_handlers::side_question`).
    BtwAnswerChunk: super::mps::EVENT_BTW_ANSWER_CHUNK => BtwAnswerChunkEvent,
    /// `muxspect dock clear` removed a node from a pane's dock.
    DockClear: super::mps::EVENT_DOCK_CLEAR => DockClearEvent,
    /// A reactive agent pane registered, or went (the Swarm refreshes).
    AgentReactiveRegistered: "agent:reactive-registered" => BlockRefEvent,
    AgentReactiveUnregistered: "agent:reactive-unregistered" => BlockRefEvent,
    /// One protocol frame from an app-server agent (`app_server_controller`).
    AppServerOutput: "output" => ProtocolFrame,
    /// srv's version and machine, sent once on every WebSocket connect.
    SrvInfo: "srvinfo" => crate::srv_info::SrvInfo,
    /// srv dropped events for this window (its WebSocket lane was full): it re-fetches what it shows.
    EventsDropped: "ws:eventsdropped" => super::eventbus::EventsDroppedEvent,
    /// The full config, redacted for the renderer: on connect, and when it changes.
    Config: super::mps::EVENT_CONFIG => ConfigEvent,
    /// An incident srv recorded (`backend::transcript::damage`): the window shows its notice now.
    IncidentRecorded: crate::backend::transcript::damage::EVENT_INCIDENT_RECORDED => IncidentEvent,
    /// What one ambient model call spent (`ambient::spend`).
    AmbientSpent: crate::ambient::spend::EVENT_AMBIENT_SPENT => crate::ambient::spend::AmbientSpentEvent,
    /// A process joined an agent pane's tree, or left it (`process_tracker::registry`).
    AgentProcessAdded: "agent:process-added" => ProcessAddedEvent,
    AgentProcessExited: "agent:process-exited" => ProcessExitedEvent,
    /// A shutdown waiting for the user to keep the agent, and its end (`sagas::pending_shutdown`).
    AgentShutdownPending: crate::backend::shutdown_events::EVENT_SHUTDOWN_PENDING => crate::backend::shutdown_events::PendingView,
    AgentShutdownPendingCleared: crate::backend::shutdown_events::EVENT_SHUTDOWN_PENDING_CLEARED => crate::backend::shutdown_events::PendingClearedEvent,
    /// A headless workspace will stop at a time, or will not after all (`server::host_control`).
    WorkspaceStop: crate::backend::shutdown_events::EVENT_WORKSPACE_STOP => crate::backend::shutdown_events::WorkspaceStopView,
    /// A sensitive request's countdown, and its end (`sagas::sensitive_window`).
    SensitivePending: crate::backend::prompt_events::EVENT_SENSITIVE_PENDING => crate::backend::prompt_events::SensitiveView,
    SensitiveCleared: crate::backend::prompt_events::EVENT_SENSITIVE_CLEARED => crate::backend::prompt_events::SensitiveClearedEvent,
    /// A request AgentMux can't say happened or not, for the person to look at, and the end of that (`backend::sensitive_restart`).
    SensitiveUnknown: crate::backend::prompt_events::EVENT_SENSITIVE_UNKNOWN => crate::backend::prompt_events::SensitiveUnknownEvent,
    /// An agent's start of an agent (or another act the person may stop): a one-line notice or a countdown card, and its end (`sagas::agent_notice`).
    AgentNotice: crate::backend::prompt_events::EVENT_AGENT_NOTICE => crate::backend::prompt_events::NoticeView,
    /// A question srv asks the person in a pane, as a modal over that pane, and its end (`sagas::pane_confirm`).
    PaneConfirm: crate::backend::prompt_events::EVENT_PANE_CONFIRM => crate::backend::prompt_events::PaneConfirmView,
    /// An agent that needs the person (a message AgentMux could not prove reached it) and the calls of it that wait for an answer, and its end (`turn_gate_panel`).
    TurnGate: crate::backend::turn_gate_panel::EVENT_TURN_GATE => crate::backend::turn_gate_panel::TurnGateView,
    /// What a pane says about the messages in its agent's lead's hands, and its end (`jekt_wait_panel`).
    JektWaiting: crate::backend::jekt_wait_panel::EVENT_JEKT_WAITING => crate::backend::jekt_wait_panel::JektWaitView,
    /// The agents the person said "Always" to, after a change (`backend::agent_grants`).
    AgentGrants: crate::backend::prompt_events::EVENT_AGENT_GRANTS => crate::backend::prompt_events::GrantsEvent,
    /// Who is one of your people, or what is shared with them, changed (`server::people`).
    PeopleChanged: crate::backend::people_events::EVENT_PEOPLE_CHANGED => crate::backend::people_events::PeopleChangedEvent,
    /// A pairing with another machine was made or ended (`server::lan_pairing`).
    LanPairing: crate::backend::lan::pairing::event::EVENT_LAN_PAIRING => crate::backend::lan::pairing::event::LanPairingEvent,
    /// A provider sign-in link to show as a notice with an Open action (`server::signin_notice`).
    SigninLink: "identity:signinlink" => crate::backend::signin_link_event::SigninLinkEvent,
    /// An OS notification to show, retract or act on (`notify::router`).
    Notification: crate::backend::notify::router::EVENT_NOTIFICATION => crate::backend::notify::policy::Notification,
    NotificationRetract: crate::backend::notify::router::EVENT_NOTIFICATION_RETRACT => crate::backend::notify::router::NotificationRetractEvent,
    NotificationActivate: crate::backend::notify::router::EVENT_NOTIFICATION_ACTIVATE => crate::backend::notify::router::NotificationActivateEvent,
    /// Ask one window to open a pane as its own floating OS window (`app_api::pane`).
    OpenFloatingPane: "openfloatingpane" => OpenFloatingPaneEvent,
    /// Ask a floating pane's own window to move, resize or report where it is (`server::pane_place`).
    PlaceFloatingPane: "placefloatingpane" => PlaceFloatingPaneEvent,
    /// Ask a window how big its docked panes are drawn, for `Pane layout` (`server::pane_measure`).
    MeasurePanes: "measurepanes" => MeasurePanesEvent,
    /// The LAN peers this instance sees (`lan::discovery`).
    LanInstances: "laninstances" => crate::backend::lan::discovery::LanInstanceList,
    /// LAN discovery couldn't start, or a daemon rebuild failed.
    LanInstancesError: "laninstances:error" => crate::backend::lan::discovery::LanDiscoveryError,
    /// Whether this instance is discoverable on every LAN interface (the mDNS watchdog).
    LanInstancesHealth: "laninstances:health" => crate::backend::lan::discovery::LanDiscoverability,
    /// The OS firewall's verdict on LAN peers reaching this machine (`lan::firewall`).
    LanInstancesFirewall: "laninstances:firewall" => crate::backend::lan::firewall::LanFirewall,
    /// Several object updates from one atomic transition, applied in one flush (`EventBus::broadcast_mux_obj_updates`).
    MuxObjBatchedUpdates: super::eventbus::WS_EVENT_MUX_OBJ_BATCHED_UPDATES => crate::backend::obj::MuxObjBatch,
    /// A line of an agent CLI's install progress, for its pane (`mps::publish_install_progress`).
    InstallProgress: super::mps::EVENT_INSTALL_PROGRESS => InstallProgressEvent,
    /// An agent pane's activity, from its terminal title (`mps::publish_block_activity`).
    BlockActivity: super::mps::EVENT_BLOCK_ACTIVITY => BlockActivityEvent,
    /// One message from a language server (`lsp::supervisor`).
    LspMessage: "lsp:message" => LspMessageEvent,
    /// A service's reachability changed (`connectivity`).
    ConnectivityChanged: crate::connectivity::EVENT_CONNECTIVITY_CHANGED => crate::connectivity::ConnectivityStatus,
    /// Cloud delivery's state changed (`muxbus::delivery_status`).
    MuxbusStatus: crate::muxbus::delivery_status::EVENT_MUXBUS_STATUS => crate::backend::rpc_types::MuxBusDeliveryStatus,
    /// A mobile viewer paired with this machine (`http_viewer`).
    ViewerPaired: "viewer:paired" => ViewerPairedEvent,
    /// An agent's input history or draft changed (`app_api::input_history`).
    AgentInputHistoryChanged: "agent:inputhistory" => crate::backend::rpc_types::InputHistoryChangedEvent,
    /// Agents' upgrade requests waiting for the user (`upgrade_request`).
    AppUpgradeRequests: "app:upgraderequests" => crate::backend::upgrade_request::UpgradeRequestsEvent,
    /// Agents' requests to drive a native app, and the grants in force (`desktop_gate`).
    AppDesktop: "app:desktop" => crate::backend::desktop_gate::DesktopEvent,
    /// What srv knows about newer releases changed (`update::check`).
    AppUpdateStatusChanged: crate::backend::update::check::EVENT_APP_UPDATE_STATUS => crate::backend::update::check::AppUpdateStatus,
    /// An account episode opened, changed or closed (`server::account_episodes`).
    AccountAvailability: crate::backend::account_availability::EVENT_ACCOUNT_AVAILABILITY => crate::backend::account_availability::AccountAvailabilityEvent,
    /// The messages held for agents changed in count (`server::jekt_held_summary`).
    JektHeld: crate::backend::jekt_held_summary::EVENT_JEKT_HELD => crate::backend::jekt_held_summary::JektHeldEvent,
    /// One more delivery of a paced broadcast has ended (`server::app_api::fleet_pacing`).
    FleetBroadcastProgress: crate::backend::rpc_types::EVENT_FLEET_BROADCAST_PROGRESS => crate::backend::rpc_types::FleetBroadcastProgressEvent,
    /// Tell a window's renderer to reveal a block (`notify::router`).
    BlockReveal: crate::backend::notify::router::EVENT_BLOCK_REVEAL => crate::backend::notify::router::BlockRevealEvent,
    /// An agent opened a pane; the person's active window offers to show it (`http_open`).
    PaneAgentOpened: "pane:agentopened" => PaneAgentOpenedEvent,
    /// An agent's deep-link open that srv's guard let through, for the window that holds the caller's tab to carry
    /// out; it answers with `deeplink.open.done` (`sagas::deeplink_open`).
    DeepLinkOpen: "deeplink:open" => DeepLinkOpenEvent,
    /// A `UI` window capture is about to take (`begin`) or has taken (`end`) its frame: every window answers with
    /// the rectangles of its private and secret panes, `capture.mask.report` (`sagas::capture_mask`).
    CaptureMask: "capture:mask" => CaptureMaskEvent,
    /// An agent's model server was changed through `Agents env_set`, or the change was undone: the agent's pane and
    /// My Agents say so, with an Undo for a short while (`backend::endpoint_notice`).
    AgentEndpointNotice: "agent:endpoint-notice" => crate::backend::endpoint_notice::EndpointNoticeEvent,
    /// The history of toasts changed (a row was kept, read, removed or cleared): every window sets its bell's badge from the
    /// unread count it carries, and reads the list itself only when its panel opens (`notifications_handlers`).
    NotificationsChanged: "notifications:changed" => crate::backend::rpc_types::NotificationsUnread,

    // Published by a client through the HTTP relay, which checks the payload (`client_events!`).
    /// A line of a Bash call's output, its exit, its pid or which call it is (`agentmux-bashwrap`).
    ToolChunk: "tool_chunk" => agentmux_common::client_events::ToolChunk,
    /// Claude Code began compacting (`agentmux-bashwrap precompact`).
    CompactionStarted: "compaction_started" => agentmux_common::client_events::CompactionStarted,
    /// A window claimed or released a singleton modal (`frontend/app/store/singleton-modal.ts`).
    SingletonClaim: "singleton:claim" => SingletonClaimEvent,

    // Signals with no payload: something changed, and a subscriber refetches what it shows.
    /// The agents list changed.
    AgentsChanged: "agents:changed" => (),
    /// A dream was queued or moved to another state: the status bar's dreaming count and the Dreams lists read again.
    DreamsChanged: "dreams:changed" => (),
    /// A Debug attach began or ended (the cap, Stop, a detach, the switch in Settings): the status bar's chip reads who is attached again.
    DebugAttachChanged: "debug:attach:changed" => (),
    /// An agent's stored content changed (`setagentcontent`).
    AgentContentChanged: "agentcontent:changed" => (),
    /// An entry was appended to an agent's history.
    AgentHistoryChanged: "agenthistory:changed" => (),
    /// The History pane's agent list may have changed: a transcript grew, a conversation was archived,
    /// or a fork took a copy of its parent's (at most one per two seconds; `backend/history_changed.rs`).
    HistorySessionsChanged: "history:sessions:changed" => (),
    /// A named agent was hidden.
    NamedAgentsChanged: "namedagents:changed" => (),
    /// An agent was hidden from, or shown to, the paired devices (`viewer.agent-hidden`).
    AgentHiddenChanged: "agenthidden:changed" => (),
    /// A paired device was revoked, or its send grant changed (pairing has `viewer:paired`).
    ViewerDevicesChanged: "viewerdevices:changed" => (),
    /// A paired device started or stopped watching an agent, or sent one a message (`viewer.watching`).
    ViewerWatchingChanged: "viewerwatching:changed" => (),
    /// A pinned sender was adopted or forgotten (`pins.adopt`, `pins.forget`).
    PinsChanged: "pins:changed" => (),
    /// A standing browser grant was added, changed or revoked.
    BrowserGrantsChanged: "browsergrants:changed" => (),
    /// A browser profile was created, changed or deleted.
    BrowserProfilesChanged: "browserprofiles:changed" => (),
    /// The skills installed for an agent changed.
    AgentSkillsChanged: "agentskills:changed" => (),
    /// Memory entries changed.
    MemoriesChanged: "memories:changed" => (),
    /// The skill library changed.
    SkillsChanged: "skills:changed" => (),
    /// The MCP servers changed.
    McpChanged: "mcp:changed" => (),
    /// The provider accounts changed.
    IdentityAccountsChanged: "identityaccounts:changed" => (),
    /// An agent changed a Google account (a grant, a disconnect): a notice naming it, asking nothing.
    GoogleNotice: "google:notice" => crate::identity::accounts_changed::GoogleNoticeEvent,
    /// Scheduled jobs changed.
    CronChanged: super::mps::EVENT_CRON_CHANGED => (),
    /// The run ledger, or Pause all, changed (the Warden Jobs tab).
    JobsChanged: "jobs:changed" => JobsChangedEvent,
    /// The drones changed.
    DronesChanged: "drones:changed" => (),
    /// The configured remotes changed.
    RemotesChanged: super::mps::EVENT_REMOTES_CHANGE => (),
    /// The process broker's set of tracked blocks changed.
    TrackedBlocksChanged: crate::broker::process::EVENT_TRACKED_BLOCKS_CHANGED => (),
    /// The work queue changed.
    WorkQueueChanged: "workqueue:changed" => (),
    /// A factory gate's mark changed: an agent marked a task passed or failed at it, or cleared it
    /// (the Factory MuxAPI spec 1.4).
    FactoryGate: "factory:gate" => FactoryGateEvent,
    /// A factory stage crossed its limit, or came back under it.
    FactoryLimit: "factory:limit" => FactoryLimitEvent,
    /// An Audit row was written (`audit_live`): at most one event per 100 ms; a pane asks `audit.query` for the newest rows.
    AuditChanged: "audit:changed" => (),
}

per_id_events! {
    /// An agent's native memory files changed (`agent:memory:changed:<agent id>`).
    AgentMemoryChanged: "agent:memory:changed:" => (),
    /// An agent's identity links changed (`agentidentities:changed:<agent id>`).
    AgentIdentitiesChanged: "agentidentities:changed:" => (),
    /// An agent's runtime state changed (`agentruntime:changed:<agent id>`), the whole row.
    AgentRuntimeChanged: "agentruntime:changed:" => crate::backend::agent_runtime_state::AgentRuntime,
    /// A definition's instances changed (`agentinstances:changed:<definition id>`).
    AgentInstancesChanged: "agentinstances:changed:" => (),
    /// An agent's provider login was unlinked (`agentcredentials:revoked:<agent id>`).
    AgentCredentialsRevoked: "agentcredentials:revoked:" => CredentialsRevokedEvent,
    /// One step of a drone run (`dronerun:<run id>`).
    DroneRun: "dronerun:" => crate::backend::drone_run_event::RunEvent,
    /// An agent pane's output, translated (`agent_event:<block id>`).
    AgentEventStream: "agent_event:" => crate::agents::types::AgentEvent,
    /// A change of a remote agent this computer shows (`remotepane:<computer id>:<agent>`).
    RemotePaneChanged: "remotepane:" => crate::backend::rpc_types::RemotePaneChange,
}

macro_rules! client_events {
    ($($marker:ident,)*) => {
        /// Publishes an event a process outside srv sent (`POST /agentmux/wps/publish`) if it is a
        /// client event: `None` if `name` isn't one, an error if `data` isn't its payload type.
        pub fn publish_client_event(
            broker: &super::mps::Broker,
            name: &str,
            data: &serde_json::Value,
            scopes: &[String],
            persist: usize,
        ) -> Option<Result<(), String>> {
            $(
                if name == <$marker as Event>::NAME {
                    return Some(match <<$marker as Event>::Payload as serde::Deserialize>::deserialize(data) {
                        Ok(payload) => {
                            broker.publish_event::<$marker>(&payload, scopes.to_vec(), persist);
                            Ok(())
                        }
                        Err(e) => Err(format!("{name}: {e}")),
                    });
                }
            )*
            None
        }
        /// Whether `name` is one of the client events.
        pub fn is_client_event(name: &str) -> bool {
            $(name == <$marker as Event>::NAME ||)* false
        }
    };
}

// The events, declared in `events!`, that a client publishes: the relay refuses one whose data
// isn't its payload. It refuses every other declared event too, since only srv publishes those
// (`is_srv_event`), and relays an undeclared one as sent.
client_events! {
    ToolChunk,
    CompactionStarted,
    SingletonClaim,
}

/// Whether only srv publishes `name`: a declared event, or a per-id one, that isn't a client event.
/// Its subscribers read it as its payload type, so the relay doesn't take it from outside.
pub fn is_srv_event(name: &str) -> bool {
    (is_typed_event(name) || is_per_id_event(name)) && !is_client_event(name)
}

/// An event's `data`: its payload as JSON, or none for an event that carries none (`()`, a
/// pure "something changed" signal), so such an event goes out with no `data` field at all.
pub fn payload_data<P: Serialize>(payload: &P) -> Option<serde_json::Value> {
    serde_json::to_value(payload).ok().filter(|v| !v.is_null())
}

/// `singleton:claim`, to `singleton:<kind>` with `persist: 1`: the latest one names the window
/// holding that kind of singleton modal.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SingletonClaimEvent {
    pub kind: String,
    /// The holding window's label, or `null` once released.
    pub holder: Option<String>,
    /// The publishing window's claim counter.
    #[ts(type = "number")]
    pub epoch: u64,
}

/// `editor:file_changed` / `media:file_changed`: the file that changed.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PathChangedEvent {
    pub path: String,
    /// `true` when the file is no longer there (editor only).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub removed: Option<bool>,
}

/// Publish a path-changed event of type `E` to every block in `block_ids`.
pub(crate) fn publish_path_changed<E: Event<Payload = PathChangedEvent>>(
    broker: &crate::backend::mps::Broker,
    path: &std::path::Path,
    block_ids: &[String],
    removed: bool,
) {
    broker.publish_event::<E>(
        &PathChangedEvent { path: path.to_string_lossy().into_owned(), removed: removed.then_some(true) },
        block_ids.iter().map(|id| format!("block:{id}")).collect(),
        0,
    );
}

/// `fs:renamed`: a file or folder renamed through `fs.rename`, whoever asked (a document tab, the Editor's
/// tree, the Files pane). Sent to every window, so each Editor moves its tabs on the old path to the new one.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FileRenamedEvent {
    /// The path before: resolved on this machine, as the caller gave it on a host.
    pub old_path: String,
    pub new_path: String,
    /// The SSH connection both paths are on, or `null` for this machine.
    pub connection: Option<String>,
}

/// An event about one pane: `background-task-updated`, `mcp:observed`, `agent:reactive-(un)registered`.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BlockRefEvent {
    pub block_id: String,
}

/// `factory:gate`: one gate of one task was marked. `state` is `passed`, `failed` or `cleared`; `task` is the board's ref
/// (`#12`, `work#12`). Counts and ids only: never a note or a person's words.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FactoryGateEvent {
    pub board: String,
    pub gate: String,
    pub task: String,
    pub state: String,
}

/// `factory:limit`: a stage crossed its work-in-progress or age limit (`over` true), or came back under it.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FactoryLimitEvent {
    pub board: String,
    pub stage: String,
    pub over: bool,
}

/// `jobs:changed`: the job whose runs changed, or `""` when every job may
/// have (Pause all), so an open history reloads only for its own job.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct JobsChangedEvent {
    pub job_id: String,
}

/// `ambient-narration`: a line to show in an agent pane.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AmbientNarrationEvent {
    pub block_id: String,
    pub kind: String,
    pub text: String,
}

/// `agent:progress`: an agent's checklist and the tool it is running.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct AgentProgressEvent {
    pub agent_id: String,
    pub block_id: String,
    pub todos: Vec<crate::backend::reactive::progress_watcher::TodoItem>,
    /// How many rows the cap dropped.
    pub todos_truncated: usize,
    pub todos_partial: bool,
    pub current_tool: Option<String>,
    #[ts(type = "number")]
    pub ts: u64,
}

/// `widgetpackages`: every installed widget package.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetPackagesEvent {
    pub packages: Vec<crate::backend::widget::packages::WidgetPackageInfo>,
}

/// `widgetstorage`: the keys of a widget package's storage that changed.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetStorageEvent {
    pub id: String,
    pub keys: Vec<String>,
}

/// `widgetrequests`: the install requests waiting for the user.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetRequestsEvent {
    pub requests: Vec<crate::backend::widget::requests::WidgetInstallRequest>,
}

/// `packs:changed`: the packs changed; `waiting` is what waits for the person now.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PacksChangedEvent {
    pub waiting: Vec<crate::backend::pack::store::PackAsk>,
}

/// `folderoverlapasks`: the asks now waiting for the person.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FolderOverlapAsksEvent {
    pub asks: Vec<crate::backend::folder_overlap_asks::FolderAsk>,
}

/// `serviceasks`: the proposals now waiting for the person.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ServiceAsksEvent {
    pub asks: Vec<crate::backend::service_asks::ServiceAsk>,
}

/// `vault`: the Vault changed (`changed_ms`), or its requests did. Any
/// subscriber may read it, agents included, so it carries no entry: the pane
/// asks the host for the list.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct VaultEvent {
    pub requests: Vec<crate::backend::vault::requests::VaultRequest>,
    /// Agents' uses of an entry waiting for the person to allow them.
    pub uses: Vec<crate::backend::vault::uses::UseRequest>,
    #[ts(type = "number")]
    pub changed_ms: u64,
}

/// `identity:no-direct-links`: the instance and the identity that has no direct links.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NoDirectLinksEvent {
    pub definition_id: String,
    pub identity_id: String,
}

/// `btw_answer_chunk`: one event of a side question's answer. `done` (not `event.type`) says
/// the answer is complete.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct BtwAnswerChunkEvent {
    pub block_id: String,
    pub request_id: String,
    pub event: crate::agents::types::AgentEvent,
    pub done: bool,
}

/// `dock:clear`: the dock node to remove.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DockClearEvent {
    pub node_id: String,
}

/// `config`: the full config, redacted for the renderer.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ConfigEvent {
    #[ts(type = "FullConfigType")]
    pub fullconfig: serde_json::Value,
}

/// `install_progress`: one line of install progress.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct InstallProgressEvent {
    pub message: String,
}

/// `block:activity`: what an agent pane is doing, from its terminal title.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct BlockActivityEvent {
    pub block_id: String,
    pub activity: String,
}

/// `lsp:message`: one JSON-RPC message from a language server, as it sent it.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LspMessageEvent {
    pub server_id: String,
    #[ts(type = "unknown")]
    pub message: serde_json::Value,
}

/// `viewer:paired`: the device that just paired.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ViewerPairedEvent {
    pub device_id: String,
    pub device_name: String,
}

/// `pane:agentopened`: an agent opened a pane without taking the person's tab, focus or window. The window
/// the person is in tells them, with a Show button (REPORT_ACTION_RESULTS_ALWAYS_VISIBLE_ACROSS_WINDOWS_2026_10_31.md §4, item 9).
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PaneAgentOpenedEvent {
    pub block_id: String,
    pub tab_id: String,
    pub view: String,
    /// The title the agent gave it, when it gave one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
}

/// `deeplink:open`: an agent, or the operating system, asked to open a deep link and srv's guard let it through
/// (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md §4.2). The window named by `window_id` (or, with none, the
/// one the person last used) carries it out with the app's executor and answers `deeplink.open.done`. Every field is
/// srv's own: the link is the canonical form srv parsed, never the agent's text.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DeepLinkOpenEvent {
    pub request_id: String,
    /// The canonical link (R7).
    pub link: String,
    /// The agent's id (its slug), for the record and the announcement; empty for an open from the operating system.
    pub agent_id: String,
    /// Who asked, when it is not an agent: `os`, a link another program handed to AgentMux (G4e). The window carries
    /// it out by the operating system's rules: in the window the person used last, replacing nothing, taking no
    /// field's focus.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = r#""os""#)]
    pub source: Option<String>,
    /// The caller's own conversation pane, when it has one: `beside` opens next to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub caller_block_id: Option<String>,
    /// The tab the open lands in: the caller's own, or one of its own (G3).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tab_id: Option<String>,
    /// The window that holds `tab_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub window_id: Option<String>,
    /// `beside`, `new` or `pane:<block id>`: srv resolved a tab or window target into `tab_id` already.
    pub target: String,
    /// After this the window must not carry it out (a window that connects late, a replayed event).
    pub expires_at_ms: i64,
}

/// `capture:mask`: a `UI` window capture asks every window for the rectangles of its private and secret panes, once
/// just before the frame (`begin`) and once just after (`end`) (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md
/// §7, G5). Each window answers `capture.mask.report`.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CaptureMaskEvent {
    pub capture_id: String,
    #[ts(type = r#""begin" | "end""#)]
    pub phase: String,
    /// After this an answer is too late.
    pub expires_at_ms: i64,
}

/// `openfloatingpane`: the pane to float, now alone in its own workspace.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct OpenFloatingPaneEvent {
    pub block_id: String,
    pub workspace_id: String,
    /// An agent's open: where the window goes and how it is shown. Absent for the person's own, which
    /// opens where it always did.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub place: Option<FloaterPlace>,
}

/// `placefloatingpane`: an agent's `resize`, `move` or `place` of a floating pane it opened, or `Pane layout`'s
/// question where the window is. Sent to the floating window itself, which answers with `pane.floatplaced`
/// (SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.2, §2.3, §3).
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PlaceFloatingPaneEvent {
    /// The id the window answers with.
    pub request_id: String,
    pub block_id: String,
    /// What the window keeps as it is: `position` (a resize) or `size` (a move). Absent for a place.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub keep: Option<String>,
    /// What to apply. Absent: change nothing and say where the window is.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub place: Option<FloaterPlace>,
}

/// `measurepanes`: `Pane layout`'s question how big a window draws its docked panes. Sent to that window, which answers
/// with `pane.floatplaced` and `sizes` (SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.3).
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MeasurePanesEvent {
    /// The id the window answers with.
    pub request_id: String,
    pub block_ids: Vec<String>,
}

/// What an agent asked for a floating pane (SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.1, §3). The
/// window resolves it against the work area of its own monitor and answers with `pane.floatplaced`.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FloaterPlace {
    /// The id the window answers with.
    pub request_id: String,
    /// CSS pixels (a number) or a share of the work area (`"60%"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number | string")]
    pub width: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number | string")]
    pub height: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub spot: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub y: Option<f64>,
    /// The largest share of the work area the window may take (a default size is held to it).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub max_share: Option<f64>,
    /// Floating panes this agent already has open: with no position asked for, the window is offset by
    /// 32 CSS pixels for each.
    pub cascade: u32,
    /// Whether the window may take the foreground. Always false for an agent's open.
    pub activate: bool,
    /// A background session's window: kept off every screen, not placed in the work area.
    pub background: bool,
}

/// `agent:process-added`: a process joined an agent pane's tree.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ProcessAddedEvent {
    pub block_id: String,
    pub process: crate::backend::process_tracker::TrackedProcess,
}

/// `agent:process-exited`: a process left an agent pane's tree.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ProcessExitedEvent {
    pub block_id: String,
    pub pid: u32,
}

/// `output`: one app-server protocol frame, as the agent sent it.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ProtocolFrame(#[ts(type = "unknown")] pub serde_json::Value);

/// `agentcredentials:revoked:<agent id>`: the agent still holds the provider's tokens until it restarts.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct CredentialsRevokedEvent {
    /// Always `true`.
    #[ts(type = "true")]
    pub credentials_revoked: bool,
    pub provider: String,
    /// The account unlinked, when one account was.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account_id: Option<String>,
}

/// `incident:recorded`: an incident, as `agentmux_common::incidents::Incident` and the window's notice carry it.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct IncidentEvent {
    pub id: String,
    /// Milliseconds since the epoch; a JSON number on the wire, as the window's incident record has it.
    #[ts(type = "number")]
    pub at_ms: u64,
    pub kind: String,
    pub what: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cause: Option<String>,
    pub did: Vec<String>,
    pub lost: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub evidence: Option<String>,
    /// When it was closed, for one that srv closed itself: the window takes its notice away.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub acknowledged_at_ms: Option<u64>,
}

impl From<&agentmux_common::incidents::Incident> for IncidentEvent {
    fn from(i: &agentmux_common::incidents::Incident) -> Self {
        IncidentEvent {
            id: i.id.clone(),
            at_ms: i.at_ms,
            kind: i.kind.clone(),
            what: i.what.clone(),
            cause: i.cause.clone(),
            did: i.did.clone(),
            lost: i.lost.clone(),
            evidence: i.evidence.clone(),
            acknowledged_at_ms: i.acknowledged_at_ms,
        }
    }
}

/// `files:changed`: the folder that changed, as the Files pane shows it.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FilesChangedEvent {
    pub dir: String,
}

/// The `agent-resume-retry` event's payload (`mps_events::AgentResumeRetry`).
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ResumeRetryEvent {
    #[ts(type = r#""retrying" | "resolved""#)]
    pub status: String,
    /// When the retry began; only on `retrying`.
    #[serde(rename = "startedAt", skip_serializing_if = "Option::is_none")]
    #[ts(rename = "startedAt", optional)]
    pub started_at: Option<String>,
}

/// A message the person typed that nothing had run, as they typed it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ReturnedMessage {
    pub text: String,
    pub files: Vec<crate::backend::rpc_types::AttachmentRef>,
    /// The pane held it for an outage, and holds it no more. Not set: it waited in the agent's queue.
    pub held: bool,
}

/// The `agent-words-returned` event's payload (`mps_events::AgentWordsReturned`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WordsReturnedEvent {
    /// The pane the messages waited in.
    pub from_block: String,
    /// The pane that has the agent now; the same one when the agent left this AgentMux.
    pub to_block: String,
    pub agent_id: String,
    /// In the order typed.
    pub messages: Vec<ReturnedMessage>,
    /// All of them are in the agent's stored draft too, which a message box reads when it opens.
    pub in_draft: bool,
    /// When the last of them was put there, in Unix ms: a message box that read a draft stored before this has not all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub draft_saved_at: Option<i64>,
    /// Held messages `from_block` was sending just then that had no room there, by their id in its held list: that send is
    /// over, and they are still held.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub still_held: Vec<String>,
}

/// `schema()` and `per_id_schema()` as the JSON the event-schema export writes: one row per event,
/// sorted by name. A per-id event's row names its prefix, with `perId: true`.
#[cfg(any(test, feature = "test-support"))]
pub fn schema_json() -> serde_json::Value {
    let mut rows: Vec<(&str, TsType, bool)> = schema().into_iter().map(|(n, t)| (n, t, false)).collect();
    rows.extend(per_id_schema().into_iter().map(|(n, t)| (n, t, true)));
    rows.sort_by(|a, b| a.0.cmp(b.0));
    serde_json::Value::Array(
        rows.into_iter()
            .map(|(name, ts, per_id)| {
                let mut row = serde_json::json!({ "event": name, "payloadTs": { "name": ts.name, "imports": ts.imports } });
                if per_id {
                    row["perId"] = true.into();
                }
                row
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_event_is_listed_once() {
        let names: Vec<&str> = schema().into_iter().chain(per_id_schema()).map(|(n, _)| n).collect();
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "an event listed twice: {names:?}");
    }

    #[test]
    fn payloads_that_replaced_json_serialize_the_same() {
        let progress = AgentProgressEvent {
            agent_id: "a1".into(),
            block_id: "b1".into(),
            todos: vec![],
            todos_truncated: 2,
            todos_partial: false,
            current_tool: None,
            ts: 5,
        };
        assert_eq!(
            serde_json::to_value(&progress).unwrap(),
            serde_json::json!({ "agentId": "a1", "blockId": "b1", "todos": [], "todosTruncated": 2, "todosPartial": false, "currentTool": null, "ts": 5 })
        );
        let chunk = BtwAnswerChunkEvent {
            block_id: "b1".into(),
            request_id: "r1".into(),
            event: crate::agents::types::AgentEvent::Error { message: "no".into() },
            done: true,
        };
        assert_eq!(
            serde_json::to_value(&chunk).unwrap(),
            serde_json::json!({ "blockId": "b1", "requestId": "r1", "event": { "type": "error", "message": "no" }, "done": true })
        );
        let frame = ProtocolFrame(serde_json::json!({ "method": "turn/started" }));
        assert_eq!(serde_json::to_value(&frame).unwrap(), serde_json::json!({ "method": "turn/started" }));
    }

    #[test]
    fn lan_payloads_serialize_as_the_json_they_replace() {
        use crate::backend::eventbus::EventBus;
        use crate::backend::lan::discovery::{LanDiscoverability, LanDiscoveryError, LanInstanceList};
        let empty = EventBus::typed_ws_event::<LanInstances>(&LanInstanceList(Vec::new()), String::new());
        assert_eq!((empty.eventtype.as_str(), empty.data), ("laninstances", Some(serde_json::json!([]))));
        let error = LanDiscoveryError { error: "bind failed".into() };
        assert_eq!(serde_json::to_value(&error).unwrap(), serde_json::json!({ "error": "bind failed" }));
        let health = LanDiscoverability { state: "degraded".into(), missing: vec!["192.0.2.7".into()], rebuilds: 1, blocked_by: None };
        assert_eq!(serde_json::to_value(&health).unwrap(), serde_json::json!({ "state": "degraded", "missing": ["192.0.2.7"], "rebuilds": 1 }));
    }

    #[test]
    fn raw_event_payloads_serialize_as_the_json_they_replace() {
        use crate::backend::eventbus::EventBus;
        let progress = EventBus::typed_ws_event::<InstallProgress>(&InstallProgressEvent { message: "npm i".into() }, "block:b1");
        assert_eq!((progress.eventtype.as_str(), progress.oref.as_str()), ("install_progress", "block:b1"));
        assert_eq!(progress.data, Some(serde_json::json!({ "message": "npm i" })));
        let activity = BlockActivityEvent { block_id: "b1".into(), activity: "auth refactor".into() };
        assert_eq!(serde_json::to_value(&activity).unwrap(), serde_json::json!({ "blockId": "b1", "activity": "auth refactor" }));
        let lsp = LspMessageEvent { server_id: "rust".into(), message: serde_json::json!({ "id": 1 }) };
        assert_eq!(serde_json::to_value(&lsp).unwrap(), serde_json::json!({ "server_id": "rust", "message": { "id": 1 } }));
        let paired = ViewerPairedEvent { device_id: "d1".into(), device_name: "Phone".into() };
        assert_eq!(serde_json::to_value(&paired).unwrap(), serde_json::json!({ "device_id": "d1", "device_name": "Phone" }));
        // The batch goes out as the bare array, as it did before.
        let update = crate::backend::obj::MuxObjUpdate { updatetype: "delete".into(), otype: "tab".into(), oid: "t1".into(), obj: None };
        let batch = EventBus::typed_ws_event::<MuxObjBatchedUpdates>(&crate::backend::obj::MuxObjBatch(vec![update]), String::new());
        assert_eq!(batch.eventtype, "waveobj:batchedupdates");
        assert_eq!(batch.data, Some(serde_json::json!([{ "updatetype": "delete", "otype": "tab", "oid": "t1" }])));
    }

    #[test]
    fn a_typed_frame_is_the_eventrecv_frame_srv_wrote_by_hand() {
        let frame = crate::backend::eventbus::EventBus::typed_frame::<Config>(&ConfigEvent { fullconfig: serde_json::json!({ "settings": {} }) });
        assert_eq!(
            frame,
            serde_json::json!({ "eventtype": "rpc", "data": { "command": "eventrecv", "data": { "event": "config", "data": { "fullconfig": { "settings": {} } } } } })
        );
        let activate = crate::backend::notify::router::NotificationActivateEvent {
            id: "n1".into(),
            block_id: "b1".into(),
            tab_id: "t1".into(),
            window_id: "w1".into(),
            workspace_id: None,
            at_ms: 7,
        };
        assert_eq!(
            serde_json::to_value(&activate).unwrap(),
            serde_json::json!({ "id": "n1", "block_id": "b1", "tab_id": "t1", "window_id": "w1", "workspace_id": null, "at_ms": 7 })
        );
    }

    #[test]
    fn a_client_event_is_published_only_with_its_payload() {
        use super::super::mps::Broker;
        use serde_json::json;
        let broker = Broker::new();
        let scopes = vec!["block:b1".to_string()];
        let chunk = json!({ "op": "chunk", "tool_id": "toolu_1", "kind": "stdout", "content": "hi\n", "timestamp": 5 });
        assert_eq!(publish_client_event(&broker, "tool_chunk", &chunk, &scopes, 8), Some(Ok(())));
        let stored = broker.read_event_history("tool_chunk", "block:b1", 8);
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].data, Some(chunk), "goes out as it came in");

        let wrong = json!({ "op": "chunk", "tool_id": "toolu_1", "kind": "tty", "content": "", "timestamp": 0 });
        let refused = publish_client_event(&broker, "tool_chunk", &wrong, &scopes, 8).expect("a client event");
        assert!(refused.unwrap_err().starts_with("tool_chunk: unknown variant `tty`"));
        let claim = json!({ "kind": "bundles", "holder": "main", "epoch": "1" });
        assert!(publish_client_event(&broker, "singleton:claim", &claim, &["singleton:bundles".to_string()], 1).unwrap().is_err());
        assert_eq!(broker.read_event_history("tool_chunk", "block:b1", 8).len(), 1, "a refused event isn't stored");

        assert_eq!(publish_client_event(&broker, "someones:event", &json!({ "any": 1 }), &scopes, 1), None, "not a client event");
    }

    #[test]
    fn srv_events_are_the_declared_ones_clients_dont_publish() {
        assert!(is_srv_event("controllerstatus"));
        assert!(is_srv_event("agents:changed"), "a signal with no payload too");
        assert!(is_srv_event("agent_event:b1"), "a per-id event, by its prefix");
        assert!(is_srv_event("dronerun:r1"));
        for client in ["tool_chunk", "compaction_started", "singleton:claim"] {
            assert!(is_typed_event(client) && !is_srv_event(client), "{client} is a client's");
        }
        assert!(!is_srv_event("someones:event"), "an undeclared event is relayed");
        assert!(!is_srv_event("agent_event"), "a prefix needs its id");
    }

    #[test]
    fn a_released_singleton_claim_names_no_holder() {
        let release = SingletonClaimEvent { kind: "bundles".into(), holder: None, epoch: 3 };
        assert_eq!(serde_json::to_value(&release).unwrap(), serde_json::json!({ "kind": "bundles", "holder": null, "epoch": 3 }));
    }

    #[test]
    fn payloads_name_their_generated_types() {
        let rows = schema();
        let sys = rows.iter().find(|(n, _)| *n == "sysinfo").expect("sysinfo");
        assert_eq!(sys.1.name, "TimeSeriesData");
        assert_eq!(sys.1.imports, vec!["TimeSeriesData".to_string()]);
    }
}
