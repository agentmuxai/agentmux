# Specs Index

Navigational index of authoritative specs by subsystem. For each area the most
recent or canonical spec is listed first; earlier specs are shown when they
document a different decision or design phase.

See also:
- [`docs/retro/`](../retro/) — incident retrospectives
- [`docs/architecture/`](../architecture/) — long-lived architecture docs

---

## Agent Pane

| Spec | Summary |
|---|---|
| [**TRACKING_AGENT_AVAILABILITY_AND_BACKGROUNDING_2026_09_17**](TRACKING_AGENT_AVAILABILITY_AND_BACKGROUNDING_2026_09_17.md) | **CANONICAL tracking doc** (issue #3338) for the dock / working-indicator / input-gate / auto-backgrounding family — read this before any of the ~22 docs it indexes |
| [SPEC_TAB_SWITCH_PER_PANE_PROGRESSIVE_REVEAL_2026_09_21](SPEC_TAB_SWITCH_PER_PANE_PROGRESSIVE_REVEAL_2026_09_21.md) | Per-pane progressive tab-switch reveal — replaces the global long-task-quiet signal (breaks down with several busy panes) with a per-pane structural readiness milestone |
| [SPEC_CONTEXT_DELIVERY_2026_09_30](SPEC_CONTEXT_DELIVERY_2026_09_30.md) | Context deliveries: everything the agent is given without the user typing it (memory, the compaction summary, the continuation packet) shown as one card with an expandable row per item; "ambient" kept for model calls only |
| [SPEC_LAUNCH_CONTEXT_WORKSPACE_RULE_AND_STARTUP_FILES_2026_09_30](SPEC_LAUNCH_CONTEXT_WORKSPACE_RULE_AND_STARTUP_FILES_2026_09_30.md) | Host agents are told to clone and work in their own workspace (a host-only Operator Config entry, `AGENTMUX_AGENT_WORKDIR`); the "Given to the agent" card lists every startup file the provider reads, with owner and size; duplicated Global Memory and skills removed; the pane shows when an agent's CLI is installed or comes back on a different version |
| [SPEC_AGENT_PANE_BASH_HIGHLIGHTING_2026_10_04](SPEC_AGENT_PANE_BASH_HIGHLIGHTING_2026_10_04.md) | Bash tool panels: tokenized, theme-aware command highlighting (heredoc and inline-script languages, PowerShell, cmd), ANSI and structured output, danger markers, command shown while streaming |
| [SPEC_AGENT_ARCHITECTURE_2026_05_27](SPEC_AGENT_ARCHITECTURE_2026_05_27.md) | Overall agent-pane component + state machine |
| [SPEC_AGENT_CONTROL_PROTOCOL_2026_06_15](SPEC_AGENT_CONTROL_PROTOCOL_2026_06_15.md) | ACP wire protocol (initialize / session_create / tool_result) |
| [SPEC_AGENT_PANE_STATE_MACHINE_2026_05_23](SPEC_AGENT_PANE_STATE_MACHINE_2026_05_23.md) | Pane lifecycle states and transitions |
| [SPEC_AGENT_PANE_STATE_PERSISTENCE_2026_05_15](SPEC_AGENT_PANE_STATE_PERSISTENCE_2026_05_15.md) | Cross-session state persistence |
| [SPEC_AGENT_STARTUP_SEQUENCE_2026_04_16](SPEC_AGENT_STARTUP_SEQUENCE_2026_04_16.md) | Launch + handshake sequence |
| [SPEC_AGENT_FAILURE_RECOVERY_UI_2026_06_16](SPEC_AGENT_FAILURE_RECOVERY_UI_2026_06_16.md) | UI behaviour on agent failure / crash |
| [SPEC_AGENT_FAILURE_DIAGNOSTICS_2026_06_11](SPEC_AGENT_FAILURE_DIAGNOSTICS_2026_06_11.md) | Failure diagnosis overlay |
| [SPEC_LIVE_LOG_PTY_REWORK_2026_05_16](SPEC_LIVE_LOG_PTY_REWORK_2026_05_16.md) | PTY-based live log streaming |
| [SPEC_AGENT_PANE_SESSION_REPLAY_2026_05_12](SPEC_AGENT_PANE_SESSION_REPLAY_2026_05_12.md) | Session-replay / history rehydration |
| [SPEC_AGENT_PANE_TAB_SWITCH_PERF_2026_05_27](SPEC_AGENT_PANE_TAB_SWITCH_PERF_2026_05_27.md) | Tab-switch paint performance |

## Agent Picker / Launch Modal

| Spec | Summary |
|---|---|
| [SPEC_AGENT_PICKER_TILE_GRID_2026_06_17](SPEC_AGENT_PICKER_TILE_GRID_2026_06_17.md) | Latest tile-grid picker design |
| [SPEC_AGENT_PICKER_TWO_TIER_2026_05_24](SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md) | Two-tier picker (provider → model) |
| [SPEC_LAUNCH_MODAL_STATE_MACHINE_2026_05_19](SPEC_LAUNCH_MODAL_STATE_MACHINE_2026_05_19.md) | Launch-modal state machine |
| [SPEC_AGENT_INSTALL_STAGE_2026_05_17](SPEC_AGENT_INSTALL_STAGE_2026_05_17.md) | Provider install / setup stage |

## Agent API surface

| Spec | Summary |
|---|---|
| [SPEC_AGENT_API_FIRST_CLASS_SURFACE_2026_06_17](SPEC_AGENT_API_FIRST_CLASS_SURFACE_2026_06_17.md) | App-API `agent.*` surface (open/fork/define) |
| [SPEC_APP_API_AGENT_DEFINE_2026_06_06](SPEC_APP_API_AGENT_DEFINE_2026_06_06.md) | `agent.define` RPC |
| [SPEC_MULTI_SESSION_AGENT_FORK_2026_06_06](SPEC_MULTI_SESSION_AGENT_FORK_2026_06_06.md) | Agent fork / continuation across sessions |
| [SPEC_AGENT_QUICK_FORK_NEW_TAB_2026_08_21](SPEC_AGENT_QUICK_FORK_NEW_TAB_2026_08_21.md) | Quick-fork an agent into a new tab (hot clone, full identity) |
| [SPEC_AGENT_NAMING_AND_ADDRESSING_HOST_LAN_WAN_2026_08_22](SPEC_AGENT_NAMING_AND_ADDRESSING_HOST_LAN_WAN_2026_08_22.md) | Display naming/addressing scheme shared by the fork and pane-mirror specs |
| [SPEC_AGENT_GLOBAL_PORTABILITY_2026-06-16](SPEC_AGENT_GLOBAL_PORTABILITY_2026-06-16.md) | Agent definitions shared across workspaces |
| [SPEC_CROSS_CHANNEL_AGENT_PERSISTENCE_2026-06-13](SPEC_CROSS_CHANNEL_AGENT_PERSISTENCE_2026-06-13.md) | Cross-channel conversation continuity |
| [SPEC_ASK_USER_QUESTION_2026_06_15](SPEC_ASK_USER_QUESTION_2026_06_15.md) | `ask_user_question` tool |
| [SPEC_ASK_USER_QUESTION_AUTO_TIMEOUT_2026_08_06](SPEC_ASK_USER_QUESTION_AUTO_TIMEOUT_2026_08_06.md) | 30s auto-timeout + countdown, auto-selects the recommended option |
| [SPEC_CONTEXT_VISIBILITY_2026_06_17](SPEC_CONTEXT_VISIBILITY_2026_06_17.md) | Context-meter / token-budget visibility |
| [SPEC_AGENT_SELF_QUIT_2026_09_24](SPEC_AGENT_SELF_QUIT_2026_09_24.md) | `/quit` for the user, `QuitSelf` tool for the agent — own tab only, graceful, gated to user-started turns |

## Shell / Terminal Pane

| Spec | Summary |
|---|---|
| [**TRACKING_TYPING_AND_TERMINAL_RESPONSIVENESS_2026_09_21**](TRACKING_TYPING_AND_TERMINAL_RESPONSIVENESS_2026_09_21.md) | **CANONICAL tracking doc** for typing/keystroke responsiveness across the terminal and agent pane (umbrella: Discussion #1161, live open work: issue #3361) — read this before any of the docs it indexes |
| [SPEC_BULLETPROOF_TERMINALS_2026_05_21](SPEC_BULLETPROOF_TERMINALS_2026_05_21.md) | Terminal resilience requirements |
| [SPEC_PERSISTENT_SHELL_NODE_2026_06_11](SPEC_PERSISTENT_SHELL_NODE_2026_06_11.md) | Long-lived shell nodes (persistent PTY) |
| [SPEC_PERSISTENT_SHELL_PHASE3_STOP_2026_06_14](SPEC_PERSISTENT_SHELL_PHASE3_STOP_2026_06_14.md) | Stop / teardown for persistent shells |
| [SPEC_INPUT_RESPONSIVENESS_TERMINAL_AND_AGENT_2026_05_29](SPEC_INPUT_RESPONSIVENESS_TERMINAL_AND_AGENT_2026_05_29.md) | Input-latency spec |
| [SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15](SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md) | `exit` doesn't close the pane — dead close-on-exit code + `resync_controller` respawns a `STATUS_DONE` shell |
| [SPEC_SHELL_INTEGRATION_PER_INSTANCE_ISOLATION_2026_09_17](SPEC_SHELL_INTEGRATION_PER_INSTANCE_ISOLATION_2026_09_17.md) | Shell-integration scripts deploy per instance — two running versions no longer overwrite each other's rcfiles (I6) |

## Browser Pane

| Spec | Summary |
|---|---|
| [SPEC_BROWSER_PANE_LIFECYCLE](SPEC_BROWSER_PANE_LIFECYCLE.md) | Lifecycle: mount, navigate, unmount |
| [SPEC_BROWSER_DOM_API](SPEC_BROWSER_DOM_API.md) | DOM injection / bridge API |
| [SPEC_BROWSER_PANE_FAVICON_TITLE_2026-05-15](SPEC_BROWSER_PANE_FAVICON_TITLE_2026-05-15.md) | Favicon + title propagation |
| [SPEC_MACOS_BROWSER_PANE_KEYBOARD_FOCUS_2026_09_24](SPEC_MACOS_BROWSER_PANE_KEYBOARD_FOCUS_2026_09_24.md) | macOS: typing reaches the page — the pane overlay can become key; `muxsh web` selects and focuses the new pane |
| [SPEC_MACOS_BROWSER_PANE_CONTEXT_MENU_2026_09_24](SPEC_MACOS_BROWSER_PANE_CONTEXT_MENU_2026_09_24.md) | macOS: the app's right-click menu draws behind the pane — register its rect for the hole punch (Windows parity) |

## Editor Pane

| Spec | Summary |
|---|---|
| [SPEC_EDITOR_WIDGET_DEFAULT_UX_2026_06_14](SPEC_EDITOR_WIDGET_DEFAULT_UX_2026_06_14.md) | Editor-widget default UX |
| [SPEC_EDITOR_AND_APP_FIND_2026_06_17](SPEC_EDITOR_AND_APP_FIND_2026_06_17.md) | Find / replace integration |
| [SPEC_EDITOR_FILE_ENCODINGS_2026_06_17](SPEC_EDITOR_FILE_ENCODINGS_2026_06_17.md) | File encoding handling |
| [SPEC_OPENEDITOR_FLOATING_AND_COLLAPSED_TREE_2026_06_16](SPEC_OPENEDITOR_FLOATING_AND_COLLAPSED_TREE_2026_06_16.md) | `openEditor` API + tree collapse |

## Floating Panes / Tear-off

| Spec | Summary |
|---|---|
| [SPEC_FLOATING_PANE_TEAROFF_2026_05_11](SPEC_FLOATING_PANE_TEAROFF_2026_05_11.md) | Tear-off design (all platforms) |
| [SPEC_FLOATING_PANE_TEAROFF_CROSS_PLATFORM_2026-05-26](SPEC_FLOATING_PANE_TEAROFF_CROSS_PLATFORM_2026-05-26.md) | Cross-platform specifics |
| [SPEC_MACOS_FLOATING_PANE_TEAROFF_2026_05_29](SPEC_MACOS_FLOATING_PANE_TEAROFF_2026_05_29.md) | macOS tear-off |
| [SPEC_LINUX_FLOATING_PANE_TEAROFF_2026_05_30](SPEC_LINUX_FLOATING_PANE_TEAROFF_2026_05_30.md) | Linux tear-off |
| [SPEC_FLOATING_PANE_REDOCK_2026-05-27](SPEC_FLOATING_PANE_REDOCK_2026-05-27.md) | Re-dock design |
| [SPEC_PANE_RESIZE_AND_FLOATER_DRAG_NATIVE_LOOP_2026_06_05](SPEC_PANE_RESIZE_AND_FLOATER_DRAG_NATIVE_LOOP_2026_06_05.md) | Native-loop drag + resize |

## Layout / Workspace

| Spec | Summary |
|---|---|
| [SPEC_PHASE_E4_LAYOUT_REDUCER_2026-05-01](SPEC_PHASE_E4_LAYOUT_REDUCER_2026-05-01.md) | Layout reducer architecture |
| [SPEC_HOST_REDUCER_PHASE_H_2026-05-02](SPEC_HOST_REDUCER_PHASE_H_2026-05-02.md) | Host-process reducer (phase H) |
| [SPEC_REACTIVE_WORKSPACE_SYNC_2026-05-14](SPEC_REACTIVE_WORKSPACE_SYNC_2026-05-14.md) | Workspace state sync to sidecar |
| [SPEC_MODAL_COMPACT_VARIANT_2026_05_25](SPEC_MODAL_COMPACT_VARIANT_2026_05_25.md) | Compact modal variant |
| [SPEC_PANE_OVERLAY_AUTO_CLIP_2026_05_11](SPEC_PANE_OVERLAY_AUTO_CLIP_2026_05_11.md) | Overlay clipping |
| [SPEC_TAB_CONTENT_REVEAL_GATE](SPEC_TAB_CONTENT_REVEAL_GATE.md) | Whole-tab-switch paint-cascade flicker fix (hide-until-settled gate) |
| [SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22](SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22.md) | Generalizes the reveal gate to leaf/pane scope — fixes flicker on "+", Quick Fork, Agent History |

## Authentication / OAuth

| Spec | Summary |
|---|---|
| [SPEC_PRE_LAUNCH_OAUTH_FLOW_2026_05_14](SPEC_PRE_LAUNCH_OAUTH_FLOW_2026_05_14.md) | Pre-launch OAuth flow |
| [SPEC_LAUNCH_AUTH_STATE_MACHINE_2026_05_14](SPEC_LAUNCH_AUTH_STATE_MACHINE_2026_05_14.md) | Auth state machine |
| [SPEC_OAUTH_IDENTITY_BUNDLES_2026_05_22](archive/SPEC_OAUTH_IDENTITY_BUNDLES_2026_05_22.md) | Identity bundles for multi-account (archived — see issue #2024) |
| [SPEC_PROVIDER_PINNED_AUTH_2026_06_05](SPEC_PROVIDER_PINNED_AUTH_2026_06_05.md) | Per-provider pinned credentials |

## Providers

| Spec | Summary |
|---|---|
| [SPEC_PROVIDER_MODELS_EFFORT_GENERALIZATION_2026-06-14](SPEC_PROVIDER_MODELS_EFFORT_GENERALIZATION_2026-06-14.md) | Unified model+effort abstraction |
| [SPEC_ADD_PROVIDERS_QWEN_AIDER_2026_06_02](SPEC_ADD_PROVIDERS_QWEN_AIDER_2026_06_02.md) | Qwen + Aider providers |
| [SPEC_PROVIDER_SYSTEM_PREREQS_2026_05_18](SPEC_PROVIDER_SYSTEM_PREREQS_2026_05_18.md) | System-level provider prereqs |

## Data / Storage

| Spec | Summary |
|---|---|
| [SPEC_DATA_DIR_UNIFICATION_2026-05-05](archive/SPEC_DATA_DIR_UNIFICATION_2026-05-05.md) | Data-dir unification (DataPaths) |
| [SPEC_PERSISTENCE_LAYER_ANALYSIS_2026-05-14](SPEC_PERSISTENCE_LAYER_ANALYSIS_2026-05-14.md) | Persistence-layer design |
| [SPEC_DATA_CHANNELS_2026_05_24](SPEC_DATA_CHANNELS_2026_05_24.md) | Data-channel multiplexing |

## Messaging / MuxBus

| Spec | Summary |
|---|---|
| [SPEC_MUXBUS_DELIVERY_HIERARCHY_2026_06_15](SPEC_MUXBUS_DELIVERY_HIERARCHY_2026_06_15.md) | MuxBus delivery hierarchy |
| [SPEC_MUXBUS_AGENT_DISCOVERY_AND_PERSISTENT_DELIVERY_2026_06_16](SPEC_MUXBUS_AGENT_DISCOVERY_AND_PERSISTENT_DELIVERY_2026_06_16.md) | Agent discovery + persistent delivery |
| [SPEC_OBJ_UPDATE_BRIDGE_2026-05-14](SPEC_OBJ_UPDATE_BRIDGE_2026-05-14.md) | Obj-update bridge (sidecar↔renderer) |
| [SPEC_CROSS_PROCESS_DISPATCH_2026-05-01](SPEC_CROSS_PROCESS_DISPATCH_2026-05-01.md) | Cross-process dispatch architecture |
| [SPEC_AGENT_PANE_CROSS_CHANNEL_LAN_WAN_SYNC_2026_08_21](SPEC_AGENT_PANE_CROSS_CHANNEL_LAN_WAN_SYNC_2026_08_21.md) | Mirrored agent panes across channels/LAN/WAN — reuses the jekt trust model for input authorization |

## Packaging / Build

| Spec | Summary |
|---|---|
| [SPEC_WINDOWS_PORTABLE_7Z_2026_10_11](SPEC_WINDOWS_PORTABLE_7Z_2026_10_11.md) | The Windows portable ships as a solid LZMA2 `.7z` instead of a Deflate `.zip` (205 → 127 MiB on 0.59.19): packager, CI upload and release allowlist, download page, docs |
| [SPEC_MSIX_PACKAGING_2026_05_30](SPEC_MSIX_PACKAGING_2026_05_30.md) | Windows MSIX packaging |
| [SPEC_MACOS_PACKAGING_2026_05_30](SPEC_MACOS_PACKAGING_2026_05_30.md) | macOS packaging + signing |
| [SPEC_LOCAL_BUILD_VERSIONING_2026_05_28](SPEC_LOCAL_BUILD_VERSIONING_2026_05_28.md) | Local-build version stamps |
| [SPEC_BUNDLE_MANAGEMENT_2026_05_22](archive/SPEC_BUNDLE_MANAGEMENT_2026_05_22.md) | Bundle lifecycle management (archived — see issue #2024) |
| [SPEC_PORTABLE_SOURCE_MAPS_2026_06_01](SPEC_PORTABLE_SOURCE_MAPS_2026_06_01.md) | Source-map shipping in portable builds |

## Platform-specific

| Spec | Summary |
|---|---|
| [SPEC_MACOS_NATIVE_MENU_BAR_2026-06-03](SPEC_MACOS_NATIVE_MENU_BAR_2026-06-03.md) | macOS native menu bar |
| [SPEC_MACOS_ACCESSIBILITY_ROBUSTNESS_2026-06-03](SPEC_MACOS_ACCESSIBILITY_ROBUSTNESS_2026-06-03.md) | macOS accessibility |
| [SPEC_MACOS_WINDOW_CLOSE_LIFECYCLE_2026-06-04](SPEC_MACOS_WINDOW_CLOSE_LIFECYCLE_2026-06-04.md) | macOS window-close flow |
| [SPEC_LINUX_GPU_BACKEND_PRECEDENCE_2026_06_13](SPEC_LINUX_GPU_BACKEND_PRECEDENCE_2026_06_13.md) | Linux GPU backend selection |
| [SPEC_LAUNCHER_LINUX_PACKAGED_AND_SPLASH_2026_06_05](SPEC_LAUNCHER_LINUX_PACKAGED_AND_SPLASH_2026_06_05.md) | Linux launcher + splash |
| [SPEC_MULTI_INSTANCE_ISOLATION_HARDENING_2026_06_03](SPEC_MULTI_INSTANCE_ISOLATION_HARDENING_2026_06_03.md) | Multi-instance isolation |

## Design System

| Spec | Summary |
|---|---|
| [SPEC_DESIGN_SYSTEM_2026_04_23](SPEC_DESIGN_SYSTEM_2026_04_23.md) | Design-system tokens + components |
| [SPEC_MOTION_TIERS_AND_STYLESHEET_DRY_2026_10_15](SPEC_MOTION_TIERS_AND_STYLESHEET_DRY_2026_10_15.md) | Two motion tiers (OS animations on / off), one category policy (everything runs in both today), one gate in CSS and JS with a CI check; motion tokens and keyframes; a ranked DRY plan for the stylesheets (approved; built in phases) |
| [SPEC_PERFORMANCE_INSTRUMENTATION_AND_OPTIMIZATION](SPEC_PERFORMANCE_INSTRUMENTATION_AND_OPTIMIZATION.md) | Perf instrumentation spec |
| [SPEC_MAGNIFY_ZOOM_IMPLEMENTATION_2026-05-21](SPEC_MAGNIFY_ZOOM_IMPLEMENTATION_2026-05-21.md) | Zoom / DPI implementation |

---

<!-- BEGIN GENERATED INDEX — edit scripts/gen-docs-index.sh, not this section -->

## All specs by area

Generated by `scripts/gen-docs-index.sh` — do not hand-edit. Covers
every spec directly in `docs/specs/`, which the curated sections
above deliberately do not. Each spec is listed once, under the area its
`**Area:**` line names, newest first. The Status column is its
`**Status:**` word; read it before trusting the spec. A spec's
`**Supersedes:**` and `**Superseded-by:**` lines show here as links in both
directions (`docs/specs/README.md`).

`archive/` is excluded on purpose — it means "not worth reading unless you
are doing history". Everything else is here; the completeness
assertion in the generator fails the build rather than emit a
partial list.

### agent lifecycle

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24`](SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md) | Spec: move an agent to another computer in one step, with its history and memory, and say where an agent runs as distinct from where it is viewed | active | 2026-11-24 |  |
| [`SPEC_LEADER_TOLD_WHEN_AN_AGENT_GOES_QUIET_2026_11_21`](SPEC_LEADER_TOLD_WHEN_AN_AGENT_GOES_QUIET_2026_11_21.md) | Spec: a leader is told when an agent that owes it work has gone quiet, in one grouped note | active | 2026-11-21 |  |
| [`SPEC_AGENT_PREP_BEFORE_SESSION_RESTART_2026_11_14`](SPEC_AGENT_PREP_BEFORE_SESSION_RESTART_2026_11_14.md) | Spec: prepare, then proceed. An agent gets a window to reach a safe point before a user action restarts its session | active | 2026-11-14 |  |

### agent pane

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_AGENT_PANE_JUMP_TO_LAST_MESSAGE_2026_12_19`](SPEC_AGENT_PANE_JUMP_TO_LAST_MESSAGE_2026_12_19.md) | Spec: jump between the person's messages in an agent pane | active | 2026-12-19 |  |
| [`SPEC_MESSAGES_CARRY_THE_RUNTIME_OF_THEIR_WRITER_2026_11_20`](SPEC_MESSAGES_CARRY_THE_RUNTIME_OF_THEIR_WRITER_2026_11_20.md) | Spec: a message carries the runtime of the agent that wrote it | active | 2026-11-20 |  |

### browser panes

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_BROWSER_PANE_SCRIPTS_TO_DEBUG_A_PAGE_2026_12_26`](SPEC_BROWSER_PANE_SCRIPTS_TO_DEBUG_A_PAGE_2026_12_26.md) | Spec: an agent looks inside a page with a script, to find what is wrong with it | living | 2026-12-26 |  |
| [`SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28`](SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md) | Spec: Background browser sessions: an agent drives a browser with no visible pane, with full-page and canvas access and the same approvals | active | 2026-11-28 |  |

### compaction

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_AGENT_SELF_COMPACTION_2026_10_23`](SPEC_AGENT_SELF_COMPACTION_2026_10_23.md) | Agent Self-Compaction: Context, Compact, Fresh Session, and a Lower Auto-Compact Backstop | implemented | 2026-10-23 |  |
| [`SPEC_COMPACTION_ESTIMATED_PROGRESS_AND_STREAM_FRAMES_2026_10_01`](SPEC_COMPACTION_ESTIMATED_PROGRESS_AND_STREAM_FRAMES_2026_10_01.md) | SPEC: compaction progress — what the CLI really emits, an estimated progress bar (Tier 4), and a stream-frame bug found on the way | active | 2026-10-01 |  |
| [`SPEC_HIDDEN_MEMORY_REINJECTION_AFTER_COMPACTION_2026_09_22`](SPEC_HIDDEN_MEMORY_REINJECTION_AFTER_COMPACTION_2026_09_22.md) | Spec: Hidden memory reinjection after compaction | superseded | 2026-09-22 | replaced by [`SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27`](SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md) |
| [`SPEC_COMPACTION_STARTED_RECONCILIATION_RACE_2026_09_02`](SPEC_COMPACTION_STARTED_RECONCILIATION_RACE_2026_09_02.md) | Spec: `compaction_started` Arriving Before Turn-Phase Reconciliation Drops the Ping Permanently | implemented | 2026-09-02 |  |
| [`SPEC_COMPACTION_DETECTION_AND_HANDLING_2026_07_31`](SPEC_COMPACTION_DETECTION_AND_HANDLING_2026_07_31.md) | Spec: Detecting and Handling Context Compaction in Agent Panes | none | 2026-07-31 |  |

### connectors

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_CONNECTORS_AGENTMUX_TILE_2026_12_28`](SPEC_CONNECTORS_AGENTMUX_TILE_2026_12_28.md) | Connectors: one AgentMux tile | implemented | 2026-12-28 |  |
| [`SPEC_CONNECTORS_ONE_TILE_PER_VENDOR_2026_12_27`](SPEC_CONNECTORS_ONE_TILE_PER_VENDOR_2026_12_27.md) | Connectors: one tile per vendor | active | 2026-12-27 |  |

### floating panes / drag-and-dock

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_FLOATING_PANE_REDOCK_DWELL_2026_09_09`](SPEC_FLOATING_PANE_REDOCK_DWELL_2026_09_09.md) | SPEC: Floating-pane redock — hover-intent dwell and a neutral parking zone | active | 2026-09-09 |  |

### history store

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23`](SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md) | Spec: AgentMux keeps conversation history in one lossless compact form | active | 2026-11-23 | replaces part of [`SPEC_HISTORY_STORE_COMPRESSION_AND_COMPACTION_2026_10_21`](SPEC_HISTORY_STORE_COMPRESSION_AND_COMPACTION_2026_10_21.md) |
| [`SPEC_TRANSCRIPT_RECOVERY_JOURNAL_2026_11_19`](SPEC_TRANSCRIPT_RECOVERY_JOURNAL_2026_11_19.md) | Spec: getting a conversation back after the history store is damaged | proposed | 2026-11-19 |  |
| [`SPEC_HISTORY_STORE_RECLAIM_SPACE_2026_10_23`](SPEC_HISTORY_STORE_RECLAIM_SPACE_2026_10_23.md) | SPEC: give disk space back after history compression | active | 2026-10-23 |  |
| [`SPEC_HISTORY_STORE_COMPRESSION_AND_COMPACTION_2026_10_21`](SPEC_HISTORY_STORE_COMPRESSION_AND_COMPACTION_2026_10_21.md) | Spec: the shared transcript store gets smaller: compressed frames, and the streaming deltas cleaned out | active | 2026-10-21 | partly replaced by [`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23`](SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md) |
| [`SPEC_AGENT_TRANSCRIPT_SINGLE_COPY_2026_10_19`](SPEC_AGENT_TRANSCRIPT_SINGLE_COPY_2026_10_19.md) | Spec: an agent's transcript is written once, to the agent's own zone | active | 2026-10-19 |  |
| [`SPEC_FILESTORE_RECEIVE_TIME_SIDECAR_THROTTLE_2026_10_19`](SPEC_FILESTORE_RECEIVE_TIME_SIDECAR_THROTTLE_2026_10_19.md) | Spec: the receive-time sidecar is written at most once a second per file | active | 2026-10-19 |  |
| [`SPEC_FILESTORE_STORE_CALLS_OFF_WORKERS_2026_10_19`](SPEC_FILESTORE_STORE_CALLS_OFF_WORKERS_2026_10_19.md) | Spec: store calls stop pinning tokio workers while they wait for the connection | active | 2026-10-19 |  |
| [`SPEC_FILESTORE_APPEND_WITHOUT_COPIES_2026_10_18`](SPEC_FILESTORE_APPEND_WITHOUT_COPIES_2026_10_18.md) | Spec: A transcript append without whole-part copies | active | 2026-10-18 |  |
| [`REPORT_AGENT_HISTORY_LOST_ON_NEW_BUILD_2026_09_25`](REPORT_AGENT_HISTORY_LOST_ON_NEW_BUILD_2026_09_25.md) | Why AgentA Started Blank on the v0.57.5 Build — Incident Report | analysis | 2026-09-25 |  |
| [`SPEC_CROSS_CHANNEL_AGENT_HISTORY_RESOLUTION_2026_09_21`](SPEC_CROSS_CHANNEL_AGENT_HISTORY_RESOLUTION_2026_09_21.md) | SPEC: cross-channel agent history resolution | active | 2026-09-21 |  |
| [`SPEC_AGENT_HISTORY_SEARCH_2026_09_17`](SPEC_AGENT_HISTORY_SEARCH_2026_09_17.md) | SPEC: agent-facing conversation history search | implemented | 2026-09-17 |  |
| [`REPORT_HISTORY_CONTINUITY_ACROSS_VERSION_UPGRADE_2026_08_17`](REPORT_HISTORY_CONTINUITY_ACROSS_VERSION_UPGRADE_2026_08_17.md) | Conversation Continuity Across a Version/Channel Switch — Verification Report | analysis | 2026-08-17 |  |
| [`REPORT_AGENT_IDENTITY_HISTORY_FRAGMENTATION_2026_08_16`](REPORT_AGENT_IDENTITY_HISTORY_FRAGMENTATION_2026_08_16.md) | Agent Identity/History Fragmentation Across Builds — Root Cause and a Fast-Lookup Design | historical | 2026-08-16 | partly replaced by [`SPEC_AGENT_IDENTITY_HISTORY_PERSISTENCE_PROTOCOL_2026_08_16`](SPEC_AGENT_IDENTITY_HISTORY_PERSISTENCE_PROTOCOL_2026_08_16.md) |
| [`SPEC_AGENT_IDENTITY_HISTORY_PERSISTENCE_PROTOCOL_2026_08_16`](SPEC_AGENT_IDENTITY_HISTORY_PERSISTENCE_PROTOCOL_2026_08_16.md) | Canonical Agent Identity/History Persistence Protocol — Synthesis with Mandatory ABF | active | 2026-08-16 | replaces part of [`REPORT_AGENT_IDENTITY_HISTORY_FRAGMENTATION_2026_08_16`](REPORT_AGENT_IDENTITY_HISTORY_FRAGMENTATION_2026_08_16.md) |
| [`SPEC_AGENT_HISTORY_AS_TAB_AND_DRAFT_PRESERVATION_2026_08_11`](SPEC_AGENT_HISTORY_AS_TAB_AND_DRAFT_PRESERVATION_2026_08_11.md) | SPEC: Agent History as a pane tab, composer draft preservation, and a scrolling link row | implemented | 2026-08-11 | replaces part of [`SPEC_AGENT_PANE_SESSION_SCOPED_SCROLLBACK_AND_AGENT_HISTORY_VIEW_2026_08_09`](SPEC_AGENT_PANE_SESSION_SCOPED_SCROLLBACK_AND_AGENT_HISTORY_VIEW_2026_08_09.md) |
| [`SPEC_AGENT_PANE_SESSION_SCOPED_SCROLLBACK_AND_AGENT_HISTORY_VIEW_2026_08_09`](SPEC_AGENT_PANE_SESSION_SCOPED_SCROLLBACK_AND_AGENT_HISTORY_VIEW_2026_08_09.md) | SPEC: Session-scoped pane scrollback + a full "Agent History" view | active | 2026-08-09 | partly replaced by [`SPEC_AGENT_HISTORY_AS_TAB_AND_DRAFT_PRESERVATION_2026_08_11`](SPEC_AGENT_HISTORY_AS_TAB_AND_DRAFT_PRESERVATION_2026_08_11.md) |
| [`SPEC_AGENT_PANE_HISTORY_ALIGNMENT_2026_08_05`](SPEC_AGENT_PANE_HISTORY_ALIGNMENT_2026_08_05.md) | SPEC: Align pane scrollback with actual model context, and make cross-instance opens honest | active | 2026-08-05 |  |
| [`SPEC_UNIFIED_AGENT_HISTORY_STORE_2026-06-10`](SPEC_UNIFIED_AGENT_HISTORY_STORE_2026-06-10.md) | SPEC: Unified Agent Conversation-History Store | draft |  |  |

### notifications / sound / agent pane

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_AGENT_WAITING_AMBIENT_SOUND_2026_06_19`](SPEC_AGENT_WAITING_AMBIENT_SOUND_2026_06_19.md) | SPEC: Agent Waiting Ambient Sound | proposed | 2026-06-19 |  |

### status bar

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_STATUS_BAR_SEPARATE_ITEMS_2026_12_17`](SPEC_STATUS_BAR_SEPARATE_ITEMS_2026_12_17.md) | Spec: each status-bar part is its own item, with its own panel | active | 2026-12-17 |  |

### themes

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_OMARCHY_THEMES_2026_12_04`](SPEC_OMARCHY_THEMES_2026_12_04.md) | SPEC: The Omarchy themes for AgentMux (2026-12-04) | implemented | 2026-12-04 |  |

### vault

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14`](SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md) | Spec: agents use a Vault secret without a person's approval; every use is recorded with its reason | active | 2026-12-14 |  |

### unsorted

No `**Area:**` line yet (or one that is not a short plain name), newest
first. Not a backlog to bulk-stamp — an area guessed from a title is worse
than none. Add the line when you touch one and know which area it belongs to.

| Spec | Title | Status | Date | Replaces / replaced by |
|---|---|---|---|---|
| [`SPEC_FRIENDLY_START_2026_12_31`](SPEC_FRIENDLY_START_2026_12_31.md) | SPEC: A friendlier start: the empty tab and the first start in one style | active | 2026-12-31 |  |
| [`SPEC_KANBAN_EPICS_2026_12_31`](SPEC_KANBAN_EPICS_2026_12_31.md) | Epics in the Kanban | active | 2026-12-31 |  |
| [`SPEC_ONE_RULE_EVERYTHING_ELSE_POINTS_TO_IT_2026_12_31`](SPEC_ONE_RULE_EVERYTHING_ELSE_POINTS_TO_IT_2026_12_31.md) | SPEC: Comments, specs, docs, tests and proofs stay in step: one rule, and everything else points to it | active | 2026-12-31 |  |
| [`SPEC_FACTORY_STATUS_BAR_PILL_2026_12_30`](SPEC_FACTORY_STATUS_BAR_PILL_2026_12_30.md) | Spec: a Factory pill in the status bar | living | 2026-12-30 |  |
| [`SPEC_RULES_IN_DOCS_ONE_LINE_IN_CODE_2026_12_30`](SPEC_RULES_IN_DOCS_ONE_LINE_IN_CODE_2026_12_30.md) | SPEC: A rule lives in a doc with its test, and the code has one line for it | active | 2026-12-30 |  |
| [`SPEC_FACTORY_TEMPLATE_TRY_AFTER_MERGE_2026_12_29`](SPEC_FACTORY_TEMPLATE_TRY_AFTER_MERGE_2026_12_29.md) | SPEC: a factory template that tries each change after it merges | living | 2026-12-29 |  |
| [`SPEC_FIRST_START_PROVIDER_THEN_FOREMAN_2026_12_28`](SPEC_FIRST_START_PROVIDER_THEN_FOREMAN_2026_12_28.md) | SPEC: First start: choose your AI, then the foreman is there and explains | active | 2026-12-28 |  |
| [`SPEC_MEMORY_SCORE_2026_12_28`](SPEC_MEMORY_SCORE_2026_12_28.md) | A memory score: how much of what agents wrote down can still be found and used, and whether dreaming and pollination make it better | active | 2026-12-28 |  |
| [`SPEC_FLEET_ROW_ONE_WRAPPING_LINE_2026_12_27`](SPEC_FLEET_ROW_ONE_WRAPPING_LINE_2026_12_27.md) | Spec: Fleet rows, one wrapping line for the icon, name and every tag | implemented | 2026-12-27 |  |
| [`SPEC_DEMO_MOCK_REPLIES_2026_12_26`](SPEC_DEMO_MOCK_REPLIES_2026_12_26.md) | Spec: the web demo answers you | living | 2026-12-26 |  |
| [`SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26`](SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md) | Spec: One LAN pairing that carries a list of what the other computer may do | active | 2026-12-26 |  |
| [`SPEC_PANE_TEAROFF_ACROSS_MONITORS_2026_12_26`](SPEC_PANE_TEAROFF_ACROSS_MONITORS_2026_12_26.md) | SPEC: A pane being torn off can be carried to another monitor | implemented | 2026-12-26 |  |
| [`SPEC_HISTORY_LARGE_FILE_COMPACTION_2026_12_25`](SPEC_HISTORY_LARGE_FILE_COMPACTION_2026_12_25.md) | Large conversations and the compaction pass | active | 2026-12-25 |  |
| [`SPEC_FACTORY_RULES_2026_12_24`](SPEC_FACTORY_RULES_2026_12_24.md) | SPEC: Factory rules: every agent knows its role and how work runs, without being reminded | living | 2026-12-24 |  |
| [`SPEC_RELEASE_FOLLOWERS_2026_12_24`](SPEC_RELEASE_FOLLOWERS_2026_12_24.md) | Spec: what follows a release by itself | active | 2026-12-24 |  |
| [`SPEC_SWARM_SUPERVISOR_INITIATIVES_2026_12_24`](SPEC_SWARM_SUPERVISOR_INITIATIVES_2026_12_24.md) | Spec: Supervisor initiatives | active | 2026-12-24 |  |
| [`SPEC_FACTORY_FROM_EXISTING_PARTS_2026_12_23`](SPEC_FACTORY_FROM_EXISTING_PARTS_2026_12_23.md) | Spec: a Factory built from the Kanban and the Drone, that works like the Drone | active | 2026-12-23 |  |
| [`SPEC_PACK_FILE_2026_12_23`](SPEC_PACK_FILE_2026_12_23.md) | The pack file: read, check, sign and install | active | 2026-12-23 |  |
| [`SPEC_KANBAN_DONE_MEANS_2026_12_22`](SPEC_KANBAN_DONE_MEANS_2026_12_22.md) | Spec: a Kanban task says what "done" means | living | 2026-12-22 |  |
| [`SPEC_SWARM_SUPERVISOR_REFINED_2026_12_22`](SPEC_SWARM_SUPERVISOR_REFINED_2026_12_22.md) | Spec: the Supervisor, refined from what it has actually done | active | 2026-12-22 |  |
| [`SPEC_VAULT_KEY_RESET_2026_12_22`](SPEC_VAULT_KEY_RESET_2026_12_22.md) | SPEC: A person can reset a lost Vault key | active | 2026-12-22 |  |
| [`SPEC_SWARM_PANE_RENAMED_FLEET_2026_12_21`](SPEC_SWARM_PANE_RENAMED_FLEET_2026_12_21.md) | Spec: Rename the Swarm pane to Fleet | active | 2026-12-21 |  |
| [`SPEC_TOOLCHAIN_UPDATES_WITHOUT_A_RELEASE_2026_12_21`](SPEC_TOOLCHAIN_UPDATES_WITHOUT_A_RELEASE_2026_12_21.md) | Spec: the Toolchain keeps models and provider tools current without a new release | active | 2026-12-21 |  |
| [`SPEC_AGENTS_WITH_MORE_THAN_ONE_LEAD_2026_12_20`](SPEC_AGENTS_WITH_MORE_THAN_ONE_LEAD_2026_12_20.md) | Spec: an agent can report to more than one lead | active | 2026-12-20 |  |
| [`SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL_2026_12_20`](SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL_2026_12_20.md) | SPEC: Dreams on any harness, model and credential, as drones: an Agents node, a Dream template and a Pollination template, recorded per pass | active | 2026-12-20 |  |
| [`SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20`](SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md) | Spec: Drones own "When to run"; Jobs becomes Runs; prompt-only jobs become one-step drones | active | 2026-12-20 |  |
| [`SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20`](SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md) | SPEC: Factories that agents set up and run: a Factory MuxAPI, factory templates, and a first-run offer | active | 2026-12-20 |  |
| [`SPEC_FACTORY_UPGRADES_CEF_LINE_2026_12_20`](SPEC_FACTORY_UPGRADES_CEF_LINE_2026_12_20.md) | Spec: the "Upgrades" factory, with CEF upgrades as its first line | active | 2026-12-20 |  |
| [`SPEC_KANBAN_SECTION_SORT_2026_12_20`](SPEC_KANBAN_SECTION_SORT_2026_12_20.md) | Spec: a sort button on each Kanban section (date, agent, task, state) | implemented | 2026-12-20 |  |
| [`SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20`](SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20.md) | Spec: a sensitive message from an unproven sender goes to the receiving agent's leader first | active | 2026-12-20 |  |
| [`SPEC_UNATTENDED_UPGRADES_NEVER_WAIT_ON_A_PERSON_2026_12_20`](SPEC_UNATTENDED_UPGRADES_NEVER_WAIT_ON_A_PERSON_2026_12_20.md) | Spec: an in-app upgrade on Windows never waits on a person | active | 2026-12-20 |  |
| [`SPEC_UNVOUCHED_PIN_CHANGES_REVIEWED_BY_THE_SUPER_AGENT_2026_12_20`](SPEC_UNVOUCHED_PIN_CHANGES_REVIEWED_BY_THE_SUPER_AGENT_2026_12_20.md) | Spec: a pin change nobody vouched for goes to the super agent, with a countdown and a veto for the person | active | 2026-12-20 |  |
| [`SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19`](SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md) | Spec: Attach to a live instance: agents safely observe, profile and benchmark the running AgentMux | active | 2026-12-19 |  |
| [`SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19`](SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md) | Spec: Factory flow — the whole workflow as a live, read-only graph | active | 2026-12-19 |  |
| [`SPEC_HEADLESS_TRAY_2026_12_19`](SPEC_HEADLESS_TRAY_2026_12_19.md) | Spec: Headless shows a system tray icon on every platform, with "Open in browser" | active | 2026-12-19 |  |
| [`SPEC_PRE_PUBLISH_UPGRADE_REHEARSAL_2026_12_19`](SPEC_PRE_PUBLISH_UPGRADE_REHEARSAL_2026_12_19.md) | Spec: Rehearse the real upgrade to the signed candidate before the release is published | active | 2026-12-19 |  |
| [`SPEC_RUNTIME_FOLDER_PER_VERSION_2026_12_19`](SPEC_RUNTIME_FOLDER_PER_VERSION_2026_12_19.md) | Spec: A setup.exe install keeps a program folder per version, so a running version's files are never replaced | implemented | 2026-12-19 |  |
| [`SPEC_ACCOUNT_MENU_ON_EVERY_HARNESS_2026_12_18`](SPEC_ACCOUNT_MENU_ON_EVERY_HARNESS_2026_12_18.md) | SPEC: one account menu on the agent pane's login chip for every harness that has accounts (Copilot first) | active | 2026-12-18 |  |
| [`SPEC_COMMAND_PALETTE_REACH_ANYTHING_2026_12_18`](SPEC_COMMAND_PALETTE_REACH_ANYTHING_2026_12_18.md) | SPEC: Command palette reaches anything — every menu item, settings, and global search | implemented | 2026-12-18 |  |
| [`SPEC_FOLD_JOBS_INTO_THE_DRONE_PANE_2026_12_18`](SPEC_FOLD_JOBS_INTO_THE_DRONE_PANE_2026_12_18.md) | Spec: one Drone pane: Jobs move into it, and the separate Jobs pane goes away | active | 2026-12-18 |  |
| [`SPEC_NEW_PANE_PLACEMENT_SPLIT_BEST_FIT_2026_12_18`](SPEC_NEW_PANE_PLACEMENT_SPLIT_BEST_FIT_2026_12_18.md) | Spec: New panes use the best-fit split | active | 2026-12-18 |  |
| [`SPEC_CHANNELS_FULLY_ISOLATED_2026_12_17`](SPEC_CHANNELS_FULLY_ISOLATED_2026_12_17.md) | SPEC: Channels fully isolated: nothing shared between channels, one explicit import instead | active | 2026-12-17 |  |
| [`SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17`](SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md) | Spec: a notifications item in the status bar: the history of every toast, and notices raised at start | active | 2026-12-17 |  |
| [`SPEC_WINDOWS_VAULT_KEY_ONLY_AGENTMUX_CAN_UNLOCK_2026_12_17`](SPEC_WINDOWS_VAULT_KEY_ONLY_AGENTMUX_CAN_UNLOCK_2026_12_17.md) | SPEC: Windows: the Vault key only AgentMux's own signed server can unlock | active | 2026-12-17 |  |
| [`SPEC_MOVE_IN_TEST_KIT_2026_12_16`](SPEC_MOVE_IN_TEST_KIT_2026_12_16.md) | Spec: Move in test kit — fake messy laptops with a known answer, fresh-user testbed runs, a persona agent, and scored runs | active | 2026-12-16 |  |
| [`SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16`](SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md) | Spec: Vault authenticator codes (bring them in every common way, generate them for use) and passkeys (a built-in authenticator in the Browser pane) | active | 2026-12-16 |  |
| [`SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15`](SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md) | SPEC: Connect an assistant: one remote MCP endpoint and one flow for any assistant a person uses (Claude Duet first), with Kanban tasks and dream passes | active | 2026-12-15 |  |
| [`SPEC_PRIVACY_LEVEL_PER_PROVIDER_2026_12_15`](SPEC_PRIVACY_LEVEL_PER_PROVIDER_2026_12_15.md) | Spec: a privacy level per provider and route, and a trimmed startup context for agents on providers we trust less | active | 2026-12-15 |  |
| [`SPEC_PROMPT_CARDS_COLOURED_BY_TYPE_2026_12_15`](SPEC_PROMPT_CARDS_COLOURED_BY_TYPE_2026_12_15.md) | Spec: prompt cards coloured by type, so what the person must do is clear at a glance | active | 2026-12-15 |  |
| [`SPEC_CONNECTOR_TOKENS_SEALED_AT_REST_2026_12_14`](SPEC_CONNECTOR_TOKENS_SEALED_AT_REST_2026_12_14.md) | SPEC: Connector OAuth tokens are sealed at rest with the Vault key | active | 2026-12-14 |  |
| [`SPEC_HEADLESS_VAULT_KEY_PROTECTED_BY_THE_MACHINE_2026_12_14`](SPEC_HEADLESS_VAULT_KEY_PROTECTED_BY_THE_MACHINE_2026_12_14.md) | SPEC: The headless Vault key is protected by the machine where it can be | active | 2026-12-14 |  |
| [`SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14`](SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md) | Pollination: knowledge moves from the agent that picked it up to the specialist who owns it, and a lost agent is pollinated, then retired | active | 2026-12-14 |  |
| [`SPEC_SIGNING_KEYS_SEALED_AT_REST_2026_12_14`](SPEC_SIGNING_KEYS_SEALED_AT_REST_2026_12_14.md) | SPEC: The machine's signing keys are sealed at rest | active | 2026-12-14 |  |
| [`SPEC_VAULT_KEY_AGAINST_OTHER_PROGRAMS_OF_THE_SAME_USER_2026_12_14`](SPEC_VAULT_KEY_AGAINST_OTHER_PROGRAMS_OF_THE_SAME_USER_2026_12_14.md) | SPEC: The Vault key against other programs of the same user | active | 2026-12-14 |  |
| [`SPEC_VAULT_KEY_BACKUP_AND_RESTORE_2026_12_14`](SPEC_VAULT_KEY_BACKUP_AND_RESTORE_2026_12_14.md) | SPEC: The Vault key has a backup and a restore | active | 2026-12-14 |  |
| [`SPEC_AGENT_ENV_SEALED_AT_REST_2026_12_13`](SPEC_AGENT_ENV_SEALED_AT_REST_2026_12_13.md) | SPEC: An agent's environment is sealed at rest | active | 2026-12-13 |  |
| [`SPEC_AGENT_IDENTITY_TOKEN_SEALED_AT_REST_2026_12_13`](SPEC_AGENT_IDENTITY_TOKEN_SEALED_AT_REST_2026_12_13.md) | SPEC: An agent's identity token is sealed at rest | active | 2026-12-13 |  |
| [`SPEC_CONTAINER_AGENT_MODEL_ENDPOINT_2026_12_13`](SPEC_CONTAINER_AGENT_MODEL_ENDPOINT_2026_12_13.md) | Spec: a container agent on a model server of its own | active | 2026-12-13 |  |
| [`SPEC_HARNESS_SIGN_IN_ENCRYPTED_AT_REST_2026_12_13`](SPEC_HARNESS_SIGN_IN_ENCRYPTED_AT_REST_2026_12_13.md) | SPEC: Every harness's sign-in is sealed at rest (Codex first) | active | 2026-12-13 |  |
| [`SPEC_KANBAN_PERFORMANCE_2026_12_13`](SPEC_KANBAN_PERFORMANCE_2026_12_13.md) | Spec: Kanban performance, very snappy, efficient, and no slowdown anywhere else | active | 2026-12-13 |  |
| [`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13`](SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md) | Spec: the Swarm Supervisor for every harness, with a MuxAPI interface and stuck-turn recovery | active | 2026-12-13 |  |
| [`SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12`](SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md) | Spec: agent sign-in autonomy: a built-in authenticator, leases for real accounts, and tests that sign in only through the AgentMux browser | active | 2026-12-12 |  |
| [`SPEC_AGENT_UNAVAILABLE_PANEL_2026_12_12`](SPEC_AGENT_UNAVAILABLE_PANEL_2026_12_12.md) | Spec: one "agent can't run" panel in the agent pane | active | 2026-12-12 |  |
| [`SPEC_AGY_MULTIPLE_ACCOUNTS_2026_12_12`](SPEC_AGY_MULTIPLE_ACCOUNTS_2026_12_12.md) | SPEC: Antigravity (agy) agents get accounts, as Claude Code's do | active | 2026-12-12 |  |
| [`SPEC_BUNDLES_BECOME_INSTRUCTION_SETS_IN_ADVANCED_2026_12_12`](SPEC_BUNDLES_BECOME_INSTRUCTION_SETS_IN_ADVANCED_2026_12_12.md) | Spec: "bundles" leave the everyday UI and become "Instruction sets" under Advanced | implemented | 2026-12-12 |  |
| [`SPEC_MOVE_IN_MIGRATION_2026_12_11`](SPEC_MOVE_IN_MIGRATION_2026_12_11.md) | Spec: Move in — bring a person's scattered agent history into AgentMux | active | 2026-12-11 |  |
| [`SPEC_HOST_GRANT_HOLDERS_2026_12_10`](SPEC_HOST_GRANT_HOLDERS_2026_12_10.md) | A host agent's credential works from that agent's processes | draft | 2026-12-10 |  |
| [`SPEC_INSTANT_THEME_SWITCH_2026_12_10`](SPEC_INSTANT_THEME_SWITCH_2026_12_10.md) | SPEC: A theme click paints the window at once; the rest of the theme work follows | active | 2026-12-10 |  |
| [`SPEC_SKILLS_FROM_COMPLETED_TASKS_2026_12_10`](SPEC_SKILLS_FROM_COMPLETED_TASKS_2026_12_10.md) | Skills from completed tasks: a learning loop built into AgentMux, for every harness | active | 2026-12-10 |  |
| [`SPEC_ACP_AGENTS_IN_CONTAINERS_2026_12_09`](SPEC_ACP_AGENTS_IN_CONTAINERS_2026_12_09.md) | Spec: ACP agents run in containers (Hermes first, then the other ACP harnesses) | active | 2026-12-09 |  |
| [`SPEC_AGENT_FIRST_REPLY_INTRODUCTION_2026_12_09`](SPEC_AGENT_FIRST_REPLY_INTRODUCTION_2026_12_09.md) | Spec: A new agent's first reply says it is an AgentMux agent and gives three or four pointers (task #49636) | active | 2026-12-09 |  |
| [`SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09`](SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md) | Dreams v2: autonomous passes with a cross-provider check, a layer over conversation history, and a private hosted model | active | 2026-12-09 |  |
| [`SPEC_HERMES_AGENT_HARNESS_2026_12_09`](SPEC_HERMES_AGENT_HARNESS_2026_12_09.md) | Spec: Hermes Agent (Nous Research) as an agent harness over ACP | active | 2026-12-09 |  |
| [`SPEC_MODEL_ROUTES_ON_EVERY_HARNESS_2026_12_09`](SPEC_MODEL_ROUTES_ON_EVERY_HARNESS_2026_12_09.md) | Spec: model routes (OpenRouter, Bedrock) on every harness that can use them | active | 2026-12-09 |  |
| [`SPEC_OMARCHY_NATIVE_AGENTS_2026_12_09`](SPEC_OMARCHY_NATIVE_AGENTS_2026_12_09.md) | Spec: Omarchy's own agents work inside AgentMux | active | 2026-12-09 |  |
| [`SPEC_VAULT_AGENTS_FIND_CREDENTIALS_SAVE_WITHOUT_CARDS_TIDY_AND_IN_PANE_CARDS_2026_12_09`](SPEC_VAULT_AGENTS_FIND_CREDENTIALS_SAVE_WITHOUT_CARDS_TIDY_AND_IN_PANE_CARDS_2026_12_09.md) | Spec: Vault: agents find credentials themselves, saving asks nobody, agents tidy the Vault, no full-window cards | active | 2026-12-09 |  |
| [`SPEC_PACMAN_REPOSITORY_FOR_ARCH_AND_OMARCHY_2026_12_08`](SPEC_PACMAN_REPOSITORY_FOR_ARCH_AND_OMARCHY_2026_12_08.md) | Spec: a signed pacman repository for Arch and Omarchy, next to apt and dnf | draft | 2026-12-08 |  |
| [`SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07`](SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md) | Spec: Chat, conversations in the People pane: channels, private messages and group messages | active | 2026-12-07 |  |
| [`SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07`](SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md) | Competitive benchmark: a standing harness for memory and load time, AgentMux against other agent apps, on Windows, macOS and Linux | active | 2026-12-07 |  |
| [`SPEC_DEPENDENCY_UPGRADES_BEFORE_BETA_2026_12_07`](SPEC_DEPENDENCY_UPGRADES_BEFORE_BETA_2026_12_07.md) | Dependency upgrades before beta: CEF, security libraries, toolchains, agent CLIs, and the majors | active | 2026-12-07 |  |
| [`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07`](SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md) | Spec: Several people on one LAN, and a pairing-code gate before another machine is trusted (task #2848; build #2849) | active | 2026-12-07 |  |
| [`SPEC_PANE_DROP_FULL_HEIGHT_SIDE_DOCKS_2026_12_07`](SPEC_PANE_DROP_FULL_HEIGHT_SIDE_DOCKS_2026_12_07.md) | Spec: Pane drop, full-height left and right docks | active | 2026-12-07 |  |
| [`SPEC_PEOPLE_2026_12_07`](SPEC_PEOPLE_2026_12_07.md) | Spec: People, one place for the people you know and what you share with each of them | active | 2026-12-07 |  |
| [`SPEC_DRONE_AGENT_FIRST_2026_12_05`](SPEC_DRONE_AGENT_FIRST_2026_12_05.md) | SPEC: Drone, agent-first: agents build, check, run and repair drones through MuxAPI | active | 2026-12-05 |  |
| [`SPEC_PANE_ATTACHED_PANEL_SIZE_TAG_2026_12_05`](SPEC_PANE_ATTACHED_PANEL_SIZE_TAG_2026_12_05.md) | A small panel over a browser page: the size tag, as a reusable "pane-attached panel" | active | 2026-12-05 |  |
| [`SPEC_TMUX_SUPPORT_2026_12_05`](SPEC_TMUX_SUPPORT_2026_12_05.md) | SPEC: tmux support: a durable-SSH fallback, tmux sessions as AgentMux tabs and panes, and messages for agents that live in tmux | active | 2026-12-05 |  |
| [`SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05`](SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md) | Spec: The Vault on Linux: a standard way to confirm it is you (Reveal, Copy, unencrypted export) and protected storage at rest | active | 2026-12-05 |  |
| [`SPEC_VAULT_PANE_READABILITY_COLOUR_ESSENTIALS_AND_INSTANT_DETAILS_2026_12_05`](SPEC_VAULT_PANE_READABILITY_COLOUR_ESSENTIALS_AND_INSTANT_DETAILS_2026_12_05.md) | Spec: The Vault pane is easy to scan: colour, only the essentials on a row, the rest in an instant panel, and a changes strip nobody misses | active | 2026-12-05 |  |
| [`SPEC_PANE_RESIZE_LIVE_CONTENT_2026_12_04`](SPEC_PANE_RESIZE_LIVE_CONTENT_2026_12_04.md) | Pane resize: content that follows the border | active | 2026-12-04 |  |
| [`SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04`](SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04.md) | Spec: Desktop, Headless and AgentMux Web: one table of where they differ, and one place in the code that decides it | active | 2026-12-04 |  |
| [`REPORT_APP_ICON_FINAL_2026_12_03`](REPORT_APP_ICON_FINAL_2026_12_03.md) | REPORT: the AgentMux app icon, final form (#49133, #49136, #49191) | implemented | 2026-12-03 |  |
| [`REPORT_TYPING_AT_THE_DISPLAY_FLOOR_2026_12_03`](REPORT_TYPING_AT_THE_DISPLAY_FLOOR_2026_12_03.md) | Report: typing at the display floor | analysis | 2026-12-03 |  |
| [`SPEC_ACP_INTELLIGENT_COMPACTION_2026_12_03`](SPEC_ACP_INTELLIGENT_COMPACTION_2026_12_03.md) | Spec: Intelligent compaction for ACP harnesses: the agent is told when and what to do, and `Agents compact` / `Agents fresh` work for every ACP agent | active | 2026-12-03 |  |
| [`SPEC_BUILD_SLOT_LIGHT_LANE_2026_12_03`](SPEC_BUILD_SLOT_LIGHT_LANE_2026_12_03.md) | Spec: Build slot — a light lane for short frontend runs, and a waiting run that says so | active | 2026-12-03 |  |
| [`SPEC_FIRST_RUN_GUIDED_SETUP_2026_12_03`](SPEC_FIRST_RUN_GUIDED_SETUP_2026_12_03.md) | SPEC: First run on a fresh machine: AgentMux is installed first and guides the person through everything else it needs | active | 2026-12-03 |  |
| [`SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03`](SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md) | Spec: AgentMux Headless upgrades itself, from its web page and from `agentmux update`, the way the desktop does (task #2793; build #2794) | active | 2026-12-03 |  |
| [`SPEC_INSTANT_TAB_SWITCH_FEEDBACK_2026_12_03`](SPEC_INSTANT_TAB_SWITCH_FEEDBACK_2026_12_03.md) | SPEC: Instant feedback on a window tab switch, cold or warm: show the destination in the click frame, finish the work after | active | 2026-12-03 |  |
| [`SPEC_ROBUST_CI_AND_RELEASE_2026_12_03`](SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md) | Spec: a release that reaches every channel by itself, and says when one is behind | active | 2026-12-03 |  |
| [`SPEC_TRANSCRIPT_STORE_COMPACT_PASS_HOLD_2026_12_03`](SPEC_TRANSCRIPT_STORE_COMPACT_PASS_HOLD_2026_12_03.md) | SPEC: the compact pass stops holding the transcript writer for seconds — flip or compact in place | implemented | 2026-12-03 |  |
| [`SPEC_MUXAPI_CALLER_MISTAKE_STATUSES_2026_12_02`](SPEC_MUXAPI_CALLER_MISTAKE_STATUSES_2026_12_02.md) | Spec: the HTTP status of a caller's mistake in MuxAPI | implemented | 2026-12-02 |  |
| [`SPEC_PIN_TRANSFORM_FACILITY_2026_12_02`](SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md) | SPEC: Pin as a layout transform: pinning changes nothing, other tabs lay out around the pane | active | 2026-12-02 | replaces [`SPEC_PIN_PANE_TO_WINDOW_2026_11_23`](SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md) |
| [`SPEC_SWARM_AGENT_ICON_HARNESS_AND_MODEL_2026_12_02`](SPEC_SWARM_AGENT_ICON_HARNESS_AND_MODEL_2026_12_02.md) | Spec: the Swarm's agent icon shows the harness and the model, as the pane tabs do | implemented | 2026-12-02 |  |
| [`SPEC_BEDROCK_MODEL_ROUTE_2026_12_01`](SPEC_BEDROCK_MODEL_ROUTE_2026_12_01.md) | Spec: Amazon Bedrock as a model route beside OpenRouter, with a Bedrock list in the model selector | active | 2026-12-01 |  |
| [`SPEC_AGENT_PANE_WATERMARK_2026_11_30`](SPEC_AGENT_PANE_WATERMARK_2026_11_30.md) | Spec: Agent pane watermark: the agent's name, faint, in its own colour | active | 2026-11-30 |  |
| [`SPEC_CONVERSATION_HISTORY_ONE_TOTAL_AND_COMPRESSION_AT_THE_BOUNDARY_2026_11_30`](SPEC_CONVERSATION_HISTORY_ONE_TOTAL_AND_COMPRESSION_AT_THE_BOUNDARY_2026_11_30.md) | SPEC: conversation history: one total, space that comes back by itself, compression at the boundary | active | 2026-11-30 |  |
| [`SPEC_DEEP_LINK_FOCUS_2026_11_30`](SPEC_DEEP_LINK_FOCUS_2026_11_30.md) | Deep links and a pane's default focus: one facility | active | 2026-11-30 |  |
| [`SPEC_STATUS_BAR_FLOATER_ICONS_2026_11_29`](SPEC_STATUS_BAR_FLOATER_ICONS_2026_11_29.md) | Spec: Status bar icons for floating panes | active | 2026-11-29 |  |
| [`SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27`](SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md) | Dreams: AgentMux organizes agents' memory in the background, and the Memory tab records every pass | active | 2026-11-27 |  |
| [`SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27`](SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27.md) | Minimize, maximize and close: one control path that paints first, with guards | active | 2026-11-27 |  |
| [`SPEC_BACK_FORWARD_FOLLOW_THE_WHOLE_TRAIL_2026_11_26`](SPEC_BACK_FORWARD_FOLLOW_THE_WHOLE_TRAIL_2026_11_26.md) | Back and Forward follow the whole trail: pane selections and link-driven moves, one history per window | active | 2026-11-26 |  |
| [`SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26`](SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md) | Spec: a turn marked by a message that needs the person cannot make dangerous calls until the person confirms | active | 2026-11-26 |  |
| [`SPEC_TEAROFF_HOST_ARMED_PICTURE_2026_11_25`](SPEC_TEAROFF_HOST_ARMED_PICTURE_2026_11_25.md) | Spec: tear-off, the host arms the pane's picture at the press (#48707) | active | 2026-11-25 |  |
| [`SPEC_VAULT_AGENT_ADDS_AND_EDITS_WITHOUT_ASKING_2026_11_25`](SPEC_VAULT_AGENT_ADDS_AND_EDITS_WITHOUT_ASKING_2026_11_25.md) | Spec: An agent adds or edits a Vault entry without asking the person; the history line is the record | active | 2026-11-25 |  |
| [`SPEC_WINDOW_OWN_CREDENTIAL_2026_11_25`](SPEC_WINDOW_OWN_CREDENTIAL_2026_11_25.md) | Spec: the window's channel has its own credential | active | 2026-11-25 |  |
| [`SPEC_AGENT_INPUT_ORIGIN_MARKS_2026_11_24`](SPEC_AGENT_INPUT_ORIGIN_MARKS_2026_11_24.md) | Spec: a message the person types reaches the agent marked as theirs; agent messages and notes are never presented as theirs | active | 2026-11-24 |  |
| [`SPEC_BROWSER_PANE_NOT_ON_SCREEN_2026_11_24`](SPEC_BROWSER_PANE_NOT_ON_SCREEN_2026_11_24.md) | Spec: a browser pane the agent opened that is not on screen, or too small to use | active | 2026-11-24 |  |
| [`SPEC_MUXAPI_ZOOM_2026_11_24`](SPEC_MUXAPI_ZOOM_2026_11_24.md) | Spec: MuxAPI zoom: an agent reads and sets pane and chrome zoom by value, fits a pane to its content, checks what is cut off, and does the same on another AgentMux instance | active | 2026-11-24 |  |
| [`SPEC_PIN_PANE_TO_WINDOW_2026_11_23`](SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md) | Spec: Pin a pane to the window: it stays on screen, in the same place, in every window tab | superseded | 2026-11-23 | replaced by [`SPEC_PIN_TRANSFORM_FACILITY_2026_12_02`](SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md) |
| [`SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22`](SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md) | Spec: Agents place their panes: open floating (browser included), with a size and position, then resize, move and dock them | active | 2026-11-22 |  |
| [`SPEC_FOLD_REVIEWS_INTO_THE_KANBAN_2026_11_22`](SPEC_FOLD_REVIEWS_INTO_THE_KANBAN_2026_11_22.md) | Spec: fold Reviews into the Kanban: a card shows what its pull requests wait on, and the Reviews pane goes away | active | 2026-11-22 |  |
| [`SPEC_ONE_AUDIT_PANE_HISTORY_SECTIONS_2026_11_22`](SPEC_ONE_AUDIT_PANE_HISTORY_SECTIONS_2026_11_22.md) | Spec: One Audit pane: History's three views become its sections, and the History pane name goes | active | 2026-11-22 |  |
| [`SPEC_SIGN_IN_BROWSER_PERSON_DRIVEN_SCREEN_MODE_2026_11_22`](SPEC_SIGN_IN_BROWSER_PERSON_DRIVEN_SCREEN_MODE_2026_11_22.md) | Spec: a sign-in browser a person drives (the Browser pane's screen mode), production build | active | 2026-11-22 |  |
| [`SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22`](SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md) | Spec: a token analysis on every Kanban task | active | 2026-11-22 |  |
| [`SPEC_KANBAN_PULL_REQUEST_ACTIONS_2026_11_21`](SPEC_KANBAN_PULL_REQUEST_ACTIONS_2026_11_21.md) | Spec: Kanban pull request actions: unlink, add by name, and pull requests not matched to a task | active | 2026-11-21 |  |
| [`SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21`](SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md) | Spec: Vault sync with the person's consent: LAN Vaults appear at once, a cloud sync stage, a change history | active | 2026-11-21 |  |
| [`SPEC_BUTTON_PRESSED_AND_PENDING_FEEDBACK_2026_11_20`](SPEC_BUTTON_PRESSED_AND_PENDING_FEEDBACK_2026_11_20.md) | Spec: Every button answers the press at once and shows a spinner while its action runs | implemented | 2026-11-20 |  |
| [`SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20`](SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md) | Deep links: one framework by which any view opens at a named place, in any pane | active | 2026-11-20 |  |
| [`SPEC_LINKS_ON_EVERYTHING_2026_11_20`](SPEC_LINKS_ON_EVERYTHING_2026_11_20.md) | Links on nearly everything: one recognition layer that turns agent names, task numbers, files, pull requests and URLs into correct links | active | 2026-11-20 |  |
| [`SPEC_MUXAPI_AGENT_LIVE_FACTS_2026_11_20`](SPEC_MUXAPI_AGENT_LIVE_FACTS_2026_11_20.md) | Spec: MuxAPI agent live facts (model and the rest), on this host and across the LAN | active | 2026-11-20 |  |
| [`SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20`](SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md) | SPEC: Remote panes: open an agent that runs on another computer, see the same conversation live, and drive it, under a red "Remote" banner | active | 2026-11-20 |  |
| [`SPEC_SETTINGS_WIDE_PANE_COLUMNS_2026_11_20`](SPEC_SETTINGS_WIDE_PANE_COLUMNS_2026_11_20.md) | SPEC: Settings fills a wide pane in several columns of readable width | implemented | 2026-11-20 |  |
| [`SPEC_SKILLS_B6_PORTABLE_SKILL_FILES_2026_11_20`](SPEC_SKILLS_B6_PORTABLE_SKILL_FILES_2026_11_20.md) | Spec: Skills B6, portable skill files for non-Claude agents | implemented | 2026-11-20 |  |
| [`SPEC_SWARM_MODEL_AND_SEAT_TAGS_2026_11_20`](SPEC_SWARM_MODEL_AND_SEAT_TAGS_2026_11_20.md) | Spec: Swarm, short colour-coded tags for each agent's model and seat | implemented | 2026-11-20 |  |
| [`SPEC_UPGRADE_FLOOR_IN_SIGNED_MANIFEST_2026_11_20`](SPEC_UPGRADE_FLOOR_IN_SIGNED_MANIFEST_2026_11_20.md) | Spec: the upgrade floor is carried in the release's signed manifest | active | 2026-11-20 |  |
| [`SPEC_WEBSITE_DOCS_MEDIA_REFRESH_2026_11_20`](SPEC_WEBSITE_DOCS_MEDIA_REFRESH_2026_11_20.md) | Spec: website and docs media refresh: crisp screenshots and workflow videos, shot together with the video series | active | 2026-11-20 |  |
| [`SPEC_WINDOWS_HEADLESS_AS_A_SERVICE_2026_11_20`](SPEC_WINDOWS_HEADLESS_AS_A_SERVICE_2026_11_20.md) | Spec: Windows Headless as a real service: starts at boot, survives sign-out, installed by one documented command | active | 2026-11-20 |  |
| [`SPEC_CONNECTORS_ONE_LIST_2026_11_19`](SPEC_CONNECTORS_ONE_LIST_2026_11_19.md) | Spec: Connectors is one list, one connector per line, details on click, open at startup | active | 2026-11-19 |  |
| [`SPEC_CONTAINER_AGENT_PERSISTENT_CONTROLLER_2026_11_19`](SPEC_CONTAINER_AGENT_PERSISTENT_CONTROLLER_2026_11_19.md) | Spec: a container agent runs as one long-lived process, like a native agent | draft | 2026-11-19 |  |
| [`SPEC_PICKED_COLOUR_IS_THE_COLOUR_SEEN_2026_11_18`](SPEC_PICKED_COLOUR_IS_THE_COLOUR_SEEN_2026_11_18.md) | SPEC: the colour you pick is the colour you see (tabs first), with the filters and overlays audited | active | 2026-11-18 |  |
| [`SPEC_COMMAND_PALETTE_TOP_CENTRE_2026_11_17`](SPEC_COMMAND_PALETTE_TOP_CENTRE_2026_11_17.md) | Command palette: top centre, plain rows, every shortcut shown | active | 2026-11-17 |  |
| [`SPEC_EDITOR_TAB_REVEAL_IN_FILE_MANAGER_2026_11_17`](SPEC_EDITOR_TAB_REVEAL_IN_FILE_MANAGER_2026_11_17.md) | SPEC: Right-click an Editor document tab to show the file in the computer's file manager | implemented | 2026-11-17 |  |
| [`SPEC_MEMORY_DELIVERY_INDEX_NOT_FULL_TEXT_2026_11_17`](SPEC_MEMORY_DELIVERY_INDEX_NOT_FULL_TEXT_2026_11_17.md) | Spec: Memory after a compaction or a rebuilt session: an index of Personal Memory, nothing sent twice, nothing cut silently | active | 2026-11-17 |  |
| [`SPEC_MENU_SURFACES_STAND_OUT_2026_11_17`](SPEC_MENU_SURFACES_STAND_OUT_2026_11_17.md) | Spec: menus that stand out from the background, in every theme | implemented | 2026-11-17 |  |
| [`SPEC_AGENT_PANE_API_KEY_ACCOUNT_SWITCH_2026_11_16`](SPEC_AGENT_PANE_API_KEY_ACCOUNT_SWITCH_2026_11_16.md) | Spec: an Anthropic API key as an account in the agent pane's menu (first slice) | active | 2026-11-16 |  |
| [`SPEC_EDITOR_TREE_AND_EDITOR_SEPARATE_ZOOM_2026_11_16`](SPEC_EDITOR_TREE_AND_EDITOR_SEPARATE_ZOOM_2026_11_16.md) | SPEC: the Editor's file tree and the editor zoom separately | active | 2026-11-16 |  |
| [`SPEC_HEADLESS_RENAME_AND_PER_PLATFORM_2026_11_16`](SPEC_HEADLESS_RENAME_AND_PER_PLATFORM_2026_11_16.md) | Spec: AgentMux Headless: one name for the server package, offered next to Standard on Windows, macOS and Linux (task #2598, build #2599) | active | 2026-11-16 |  |
| [`SPEC_KANBAN_CUSTOM_STAGES_2026_11_16`](SPEC_KANBAN_CUSTOM_STAGES_2026_11_16.md) | Spec: the person sets their own Kanban stages (number, names, colour) in Settings, opened from a cog on the board | active | 2026-11-16 |  |
| [`SPEC_LONG_RUNNING_ZERO_DEGRADATION_2026_11_16`](SPEC_LONG_RUNNING_ZERO_DEGRADATION_2026_11_16.md) | Spec: hour 2,000 is as fast as hour 1: no degradation over a session's life, with budgets and local telemetry that find a slow decline | active | 2026-11-16 |  |
| [`SPEC_SHARED_PALETTE_12_HUES_BLACK_WHITE_2026_11_16`](SPEC_SHARED_PALETTE_12_HUES_BLACK_WHITE_2026_11_16.md) | SPEC: the shared palette becomes 12 evenly spaced hues plus Black and White (14 slots, down from 16) | active | 2026-11-16 |  |
| [`SPEC_VAULT_AGENTS_ENTER_CREDENTIALS_WHEREVER_ASKED_2026_11_16`](SPEC_VAULT_AGENTS_ENTER_CREDENTIALS_WHEREVER_ASKED_2026_11_16.md) | Spec: an agent can have a Vault credential entered wherever one is asked for, and never sees it | active | 2026-11-16 |  |
| [`SPEC_PANE_BACKGROUND_THEMES_2026_11_15`](SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md) | Spec: Pane backdrops: a background that brings its own readable foreground | active | 2026-11-15 |  |
| [`SPEC_RELEASE_SSHSIG_SECOND_SIGNATURE_2026_11_15`](SPEC_RELEASE_SSHSIG_SECOND_SIGNATURE_2026_11_15.md) | Spec: a second signature of each release's envelope, in SSH signature form, so a stock Mac can check it | active | 2026-11-15 |  |
| [`SPEC_REVIEWS_PANE_2026_11_15`](SPEC_REVIEWS_PANE_2026_11_15.md) | Spec: a Reviews pane, every task's pull request and its review state in one viewer | active | 2026-11-15 |  |
| [`SPEC_STATUS_BAR_COMPACT_SUMMARY_AND_VAULT_REQUESTS_2026_11_15`](SPEC_STATUS_BAR_COMPACT_SUMMARY_AND_VAULT_REQUESTS_2026_11_15.md) | Spec: one compact status bar summary, and Vault requests that notify there | active | 2026-11-15 |  |
| [`SPEC_STATUS_BAR_GPU_PANEL_2026_11_15`](SPEC_STATUS_BAR_GPU_PANEL_2026_11_15.md) | Spec: the status bar's "GFX HW" item opens a GPU panel (use and memory, total and per process) | active | 2026-11-15 | replaces [`gpu-and-extended-system-metrics`](gpu-and-extended-system-metrics.md) |
| [`SPEC_STREAMED_BROWSER_PANE_DEMO_2026_11_15`](SPEC_STREAMED_BROWSER_PANE_DEMO_2026_11_15.md) | Spec: a streamed Browser pane in the web UI of a headless AgentMux server (task #18045, the demo) | active | 2026-11-15 |  |
| [`SPEC_VAULT_LINKED_ENTRIES_FLEET_VAULT_AND_BATCH_IMPORT_2026_11_15`](SPEC_VAULT_LINKED_ENTRIES_FLEET_VAULT_AND_BATCH_IMPORT_2026_11_15.md) | Spec: The Vault as the central index of keys: linked entries, a Fleet Vault, and bulk import with one approval per batch | active | 2026-11-15 |  |
| [`SPEC_CONNECTORS_EVERY_WAY_TO_CONNECT_2026_11_14`](SPEC_CONNECTORS_EVERY_WAY_TO_CONNECT_2026_11_14.md) | Spec: Connectors show every way to connect each provider, with plain explanations | active | 2026-11-14 |  |
| [`SPEC_CONTAINER_STATUS_IN_THE_FRONTEND_2026_11_14`](SPEC_CONTAINER_STATUS_IN_THE_FRONTEND_2026_11_14.md) | Spec: Container status in the frontend: each agent's runtime kind, and a live list of this machine's agent containers | draft | 2026-11-14 |  |
| [`SPEC_EDITOR_TAB_RENAME_2026_11_14`](SPEC_EDITOR_TAB_RENAME_2026_11_14.md) | SPEC: Rename a file from its Editor document tab | implemented | 2026-11-14 |  |
| [`SPEC_REVIEW_AND_CHECKS_FLOW_EVENTS_2026_11_14`](SPEC_REVIEW_AND_CHECKS_FLOW_EVENTS_2026_11_14.md) | Spec: review and checks flow, two events and a recent list (for the Atlas review bot and CI nodes) | implemented | 2026-11-14 |  |
| [`SPEC_SWARM_CLOUD_TIER_2026_11_14`](SPEC_SWARM_CLOUD_TIER_2026_11_14.md) | Spec: The cloud tier: agents on the account's other machines that are not on the LAN, listed by srv for the Swarm and Atlas | active | 2026-11-14 |  |
| [`SPEC_VAULT_AUTOFILL_IN_BROWSER_PANE_2026_11_14`](SPEC_VAULT_AUTOFILL_IN_BROWSER_PANE_2026_11_14.md) | SPEC: Vault autofill in the Browser pane: Chrome's password manager, recreated for our Vault | active | 2026-11-14 |  |
| [`SPEC_ATLAS_AGENT_MAP_2026_11_13`](SPEC_ATLAS_AGENT_MAP_2026_11_13.md) | Spec: Atlas, a map of every agent across machines and tiers | active | 2026-11-13 |  |
| [`SPEC_RELEASE_BUILD_BROWSER_PAGE_DIAGNOSTIC_2026_11_13`](SPEC_RELEASE_BUILD_BROWSER_PAGE_DIAGNOSTIC_2026_11_13.md) | Spec: `muxspect browsers`, the pages of a running release build with their CPU | active | 2026-11-13 |  |
| [`SPEC_BYO_HARNESS_CUSTOM_ACP_MANIFEST_2026_11_12`](SPEC_BYO_HARNESS_CUSTOM_ACP_MANIFEST_2026_11_12.md) | Spec: bring your own harness: a custom ACP harness registered by a manifest | active | 2026-11-12 |  |
| [`SPEC_HEADLESS_SERVER_PACKAGE_AND_LOCAL_WEB_UI_2026_11_12`](SPEC_HEADLESS_SERVER_PACKAGE_AND_LOCAL_WEB_UI_2026_11_12.md) | Spec: AgentMux as a server-only package, with a free local web UI (task #2522, build #2523) | active | 2026-11-12 |  |
| [`SPEC_WINDOW_TAB_SWITCH_DRAW_ON_INTENT_2026_11_12`](SPEC_WINDOW_TAB_SWITCH_DRAW_ON_INTENT_2026_11_12.md) | SPEC: A faster window-tab switch: draw a tab's agent panes while the pointer is on its pill, so every pane appears at once at its latest content | active | 2026-11-12 |  |
| [`SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11`](SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11.md) | SPEC: Drone as a general automation tool: loops, state, sub-drones, a Run step, durable waits | active | 2026-11-11 |  |
| [`SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11`](SPEC_DRONE_REAL_WORLD_JOBS_2026_11_11.md) | SPEC: Drone for real-world jobs: triggers across tiers, cloud nodes, and Drone as a job action | active | 2026-11-11 |  |
| [`SPEC_BROWSER_PANE_AGENT_ZOOM_2026_11_10`](SPEC_BROWSER_PANE_AGENT_ZOOM_2026_11_10.md) | Spec: an agent can zoom a browser pane it drives | active | 2026-11-10 |  |
| [`SPEC_CEF_156_UPGRADE_2026_11_10`](SPEC_CEF_156_UPGRADE_2026_11_10.md) | Spec: CEF milestone 156 | active | 2026-11-10 |  |
| [`SPEC_PANE_HEADER_SCROLL_RANGE_2026_11_10`](SPEC_PANE_HEADER_SCROLL_RANGE_2026_11_10.md) | SPEC: The pane header's horizontal scroll covers tabs, +, grip and aux controls (minimize stays pinned) | implemented | 2026-11-10 |  |
| [`SPEC_ROUTE_AGENT_BRAKES_2026_11_10`](SPEC_ROUTE_AGENT_BRAKES_2026_11_10.md) | Route agent brakes: a spend cap, budgeted compaction and loop detection | active | 2026-11-10 |  |
| [`SPEC_WAITING_CALLS_RETURN_AND_FREE_THE_TURN_2026_11_10`](SPEC_WAITING_CALLS_RETURN_AND_FREE_THE_TURN_2026_11_10.md) | Spec: a call that waits for the person returns "waiting" and frees the agent's turn | active | 2026-11-10 |  |
| [`SPEC_AGENT_MODEL_ENDPOINT_ENV_2026_11_08`](SPEC_AGENT_MODEL_ENDPOINT_ENV_2026_11_08.md) | SPEC: agents can point a Claude Code agent at another model server | implemented | 2026-11-08 |  |
| [`SPEC_AGENT_SPAWN_NOTICE_IN_THE_PANE_2026_11_08`](SPEC_AGENT_SPAWN_NOTICE_IN_THE_PANE_2026_11_08.md) | Spec: an agent starting agents is a notice in its pane with a veto, not an out-of-window approval | active | 2026-11-08 |  |
| [`SPEC_PANE_HEADER_TWO_MINIMIZE_BUTTONS_2026_11_08`](SPEC_PANE_HEADER_TWO_MINIMIZE_BUTTONS_2026_11_08.md) | Spec: the pane header's two stacked minimize buttons | historical | 2026-11-08 |  |
| [`SPEC_PANE_LOCATE_FLASH_ONE_FRAMEWORK_2026_11_08`](SPEC_PANE_LOCATE_FLASH_ONE_FRAMEWORK_2026_11_08.md) | Spec: the pane locate flash, one framework for every path that surfaces an existing pane | active | 2026-11-08 |  |
| [`SPEC_VAULT_CARD_ENTRIES_FULL_CARD_DATA_AND_AUTOFILL_2026_11_08`](SPEC_VAULT_CARD_ENTRIES_FULL_CARD_DATA_AND_AUTOFILL_2026_11_08.md) | SPEC: Vault card entries hold a full card (number, expiry month and year, CVC, name, billing ZIP) that people and agents can store and fill | active | 2026-11-08 |  |
| [`SPEC_AGENT_HARNESS_CURATION_FIRST_CLASS_AND_PREVIEW_2026_11_07`](SPEC_AGENT_HARNESS_CURATION_FIRST_CLASS_AND_PREVIEW_2026_11_07.md) | Spec: curate the agent-pane harnesses: eight first-class doors, everything else preview | active | 2026-11-07 |  |
| [`SPEC_AGENT_PANE_CPU_MEMORY_READOUT_IN_COMPOSER_STRIP_2026_11_07`](SPEC_AGENT_PANE_CPU_MEMORY_READOUT_IN_COMPOSER_STRIP_2026_11_07.md) | Spec: the agent pane's top band is a priority layout, and the CPU and memory readout moves from it into the composer strip | active | 2026-11-07 |  |
| [`SPEC_AGENT_MODEL_ROUTES_ANY_MODEL_SPAWN_AND_SWITCH_2026_11_06`](SPEC_AGENT_MODEL_ROUTES_ANY_MODEL_SPAWN_AND_SWITCH_2026_11_06.md) | Spec: an agent is a harness, a model route and a key: spawn on any model and switch the model in place | active | 2026-11-06 |  |
| [`SPEC_AGENT_PANE_IMAGE_ARROWS_2026_11_06`](SPEC_AGENT_PANE_IMAGE_ARROWS_2026_11_06.md) | Spec: an image opened from an agent message steps through that message's other images with the arrow keys | implemented | 2026-11-06 |  |
| [`SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE_2026_11_06`](SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE_2026_11_06.md) | Spec: search the agent pane, with a magnifier in the header, a dim mode and stepping through matches | active | 2026-11-06 |  |
| [`SPEC_KEYBOARD_SHORTCUTS_SETTINGS_2026_11_06`](SPEC_KEYBOARD_SHORTCUTS_SETTINGS_2026_11_06.md) | Spec: Settings > Keyboard shortcuts: rebind every shortcut, with Help and the rest following live (#1861) | active | 2026-11-06 |  |
| [`SPEC_LIVE_REFLOW_PANE_DRAG_2026_11_06`](SPEC_LIVE_REFLOW_PANE_DRAG_2026_11_06.md) | SPEC: Live reflow while dragging a pane or pane tab (the end state for pane drag and drop) | active | 2026-11-06 |  |
| [`SPEC_VAULT_PARITY_ENTRY_HISTORY_REASONS_AND_IMPORT_2026_11_06`](SPEC_VAULT_PARITY_ENTRY_HISTORY_REASONS_AND_IMPORT_2026_11_06.md) | SPEC: the Vault's feature set matches the secrets CLI: a reason and a history on every use and change, import from AWS Secrets Manager, verify and health | active | 2026-11-06 |  |
| [`SPEC_COMPUTER_USE_SKILLS_PRACTICE_VOICEMEETER_CANTABILE_2026_11_05`](SPEC_COMPUTER_USE_SKILLS_PRACTICE_VOICEMEETER_CANTABILE_2026_11_05.md) | SPEC: Practice time for building computer-use skills, and two new ones: Voicemeeter and Cantabile | draft | 2026-11-05 |  |
| [`SPEC_ISOLATED_INSTALL_FOR_NON_NPM_CLIS_2026_11_05`](SPEC_ISOLATED_INSTALL_FOR_NON_NPM_CLIS_2026_11_05.md) | Spec: AgentMux installs its own isolated, pinned copy of all 19 agent CLIs | active | 2026-11-05 |  |
| [`SPEC_PACKS_2026_11_05`](SPEC_PACKS_2026_11_05.md) | SPEC: Computer-use skills: per-application knowledge for computer use (Word, Excel, Ableton Live, WaveLab, Blender first) | active | 2026-11-05 |  |
| [`SPEC_SKILLS_REPOSITORY_2026_11_05`](SPEC_SKILLS_REPOSITORY_2026_11_05.md) | SPEC: A public computer-use skill repository, `agentmuxai/skills`, installed on demand | active | 2026-11-05 |  |
| [`SPEC_AGENT_OWN_BROWSER_PROFILE_2026_11_04`](SPEC_AGENT_OWN_BROWSER_PROFILE_2026_11_04.md) | SPEC: every agent browses with its own named, persistent profile (2026-11-04) | active | 2026-11-04 |  |
| [`SPEC_BROWSER_PANE_RECORDS_SURVIVE_RESTART_2026_11_04`](SPEC_BROWSER_PANE_RECORDS_SURVIVE_RESTART_2026_11_04.md) | SPEC: A limited, agent-owned browser pane keeps its limit and its owner across an srv restart | implemented | 2026-11-04 |  |
| [`SPEC_BROWSER_RETAKE_AND_COMMANDEER_2026_11_04`](SPEC_BROWSER_RETAKE_AND_COMMANDEER_2026_11_04.md) | SPEC: an agent retakes a browser pane, and takes one it did not open (2026-11-04) | active | 2026-11-04 |  |
| [`SPEC_JEKT_SIDE_PANEL_RESEARCH_AND_DESIGN_2026_11_04`](SPEC_JEKT_SIDE_PANEL_RESEARCH_AND_DESIGN_2026_11_04.md) | Report: incoming jekts in a collapsible panel on the right of the agent pane | active | 2026-11-04 |  |
| [`SPEC_AUDIT_LIVE_LOG_OF_EVERY_AGENT_ACTION_2026_11_03`](SPEC_AUDIT_LIVE_LOG_OF_EVERY_AGENT_ACTION_2026_11_03.md) | Spec: the Audit as a live log of every agent action | active | 2026-11-03 |  |
| [`SPEC_BACKGROUND_UPDATES_ONE_CLICK_RESTART_2026_11_03`](SPEC_BACKGROUND_UPDATES_ONE_CLICK_RESTART_2026_11_03.md) | Spec: background updates, one "Restart to update" click | active | 2026-11-03 |  |
| [`SPEC_FLOATING_PANE_REDOCK_TO_ORIGIN_2026_11_03`](SPEC_FLOATING_PANE_REDOCK_TO_ORIGIN_2026_11_03.md) | Spec: Redock puts a floating pane back where it was torn from (best effort), else to the right as today | implemented | 2026-11-03 |  |
| [`SPEC_MULTI_LANGUAGE_AGENTMUX_2026_11_03`](SPEC_MULTI_LANGUAGE_AGENTMUX_2026_11_03.md) | Spec: Multi-language AgentMux, for an international audience | active | 2026-11-03 |  |
| [`SPEC_ATTENTION_TOAST_WITH_LINK_TO_AGENT_2026_11_02`](SPEC_ATTENTION_TOAST_WITH_LINK_TO_AGENT_2026_11_02.md) | Spec: when something waits on you, you can see what, where, and one click takes you to it | active | 2026-11-02 |  |
| [`SPEC_LONG_RUNNING_ACTIVITY_ANIMATIONS_2026_11_02`](SPEC_LONG_RUNNING_ACTIVITY_ANIMATIONS_2026_11_02.md) | Spec: one ASCII animation per kind of long-running work | active | 2026-11-02 |  |
| [`SPEC_ONE_AUDIENCE_TAG_2026_11_02`](SPEC_ONE_AUDIENCE_TAG_2026_11_02.md) | SPEC: One audience tag for routes, MCP servers and Operator Config entries (one config, step 5, #13666) | implemented | 2026-11-02 |  |
| [`SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02`](SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md) | Spec: pane modals, not window modals, for sign-in and OAuth; an audit of every window modal (2026-11-02) | active | 2026-11-02 |  |
| [`SPEC_AGENTS_CONNECT_GOOGLE_END_TO_END_2026_11_01`](SPEC_AGENTS_CONNECT_GOOGLE_END_TO_END_2026_11_01.md) | SPEC: an agent connects Google end to end; a person only signs in and consents | superseded | 2026-11-01 | replaced by [`SPEC_GOOGLE_PHASE_B_AGENTMUXS_OWN_CLIENT_2026_11_01`](SPEC_GOOGLE_PHASE_B_AGENTMUXS_OWN_CLIENT_2026_11_01.md) |
| [`SPEC_AGENT_STATE_BACKGROUND_WORK_2026_11_01`](SPEC_AGENT_STATE_BACKGROUND_WORK_2026_11_01.md) | Spec: a new agent state beside Working and Idle: Background | active | 2026-11-01 |  |
| [`SPEC_ANIMATIONS_SETTINGS_PAGE_2026_11_01`](SPEC_ANIMATIONS_SETTINGS_PAGE_2026_11_01.md) | SPEC: an Animations page in Settings, with four presets that fill editable numbers | active | 2026-11-01 |  |
| [`SPEC_GOOGLE_PHASE_B_AGENTMUXS_OWN_CLIENT_2026_11_01`](SPEC_GOOGLE_PHASE_B_AGENTMUXS_OWN_CLIENT_2026_11_01.md) | SPEC: Google Phase B: AgentMux's own client, so a person clicks Connect, signs in and consents | active | 2026-11-01 | replaces [`SPEC_AGENTS_CONNECT_GOOGLE_END_TO_END_2026_11_01`](SPEC_AGENTS_CONNECT_GOOGLE_END_TO_END_2026_11_01.md) |
| [`SPEC_ONE_COMMAND_INSTALL_ALL_PLATFORMS_2026_11_01`](SPEC_ONE_COMMAND_INSTALL_ALL_PLATFORMS_2026_11_01.md) | Spec: install AgentMux with one copyable command on Windows, macOS and Linux | active | 2026-11-01 |  |
| [`SPEC_PANE_REFLOW_GLIDE_2026_11_01`](SPEC_PANE_REFLOW_GLIDE_2026_11_01.md) | SPEC: Panes glide into place when the layout changes (close first), like the My agents rows | implemented | 2026-11-01 |  |
| [`SPEC_SETTINGS_JSON_EVERY_KEY_ONE_TO_ONE_2026_11_01`](SPEC_SETTINGS_JSON_EVERY_KEY_ONE_TO_ONE_2026_11_01.md) | settings.json lists every setting with its default commented out, kept 1-to-1 by a guard, safe to copy and paste | active | 2026-11-01 |  |
| [`SPEC_SHARED_KANBAN_ACROSS_MACHINES_2026_11_01`](SPEC_SHARED_KANBAN_ACROSS_MACHINES_2026_11_01.md) | SPEC: Shared Kanban: one board across a user's machines, by LAN or AgentMux Cloud | active | 2026-11-01 |  |
| [`SPEC_SHARED_PERCEPTUAL_PALETTE_16_2026_11_01`](SPEC_SHARED_PERCEPTUAL_PALETTE_16_2026_11_01.md) | SPEC: one shared 16-colour palette, evenly spaced by human perception, for panes, agents, tabs, windows and browser profiles | active | 2026-11-01 |  |
| [`SPEC_USER_DATA_SYNC_LAYER_2026_11_01`](SPEC_USER_DATA_SYNC_LAYER_2026_11_01.md) | SPEC: one sync layer for a user's own data: Kanban boards and Vaults across their machines, by LAN or AgentMux Cloud | active | 2026-11-01 |  |
| [`SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01`](SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01.md) | SPEC: an agent's Vault and secrets requests ask inside its own pane, as a card with a 30-second veto, not as a window-wide modal | active | 2026-11-01 |  |
| [`SPEC_VAULT_SHARED_ACROSS_MACHINES_LAN_AND_CLOUD_2026_11_01`](SPEC_VAULT_SHARED_ACROSS_MACHINES_LAN_AND_CLOUD_2026_11_01.md) | SPEC: one Vault across a person's machines, by LAN or AgentMux Cloud, several Vaults per person, and the Vault's formal link to AWS Secrets Manager | active | 2026-11-01 |  |
| [`SPEC_AGENT_AVAILABILITY_EVERY_PATH_ONE_DECISION_2026_10_31`](SPEC_AGENT_AVAILABILITY_EVERY_PATH_ONE_DECISION_2026_10_31.md) | Spec: one availability state, one decision function, called by every path that sends something to an agent | active | 2026-10-31 |  |
| [`SPEC_CONTAINER_AGENT_AWS_CREDENTIALS_2026_10_31`](SPEC_CONTAINER_AGENT_AWS_CREDENTIALS_2026_10_31.md) | Spec: container agents get AWS credentials per use, brokered by srv (#13654; build #13655) | active | 2026-10-31 |  |
| [`SPEC_AGENTS_OPERATE_OTHER_MACHINES_2026_10_30`](SPEC_AGENTS_OPERATE_OTHER_MACHINES_2026_10_30.md) | SPEC: Agents operate other machines: typed remote operations between AgentMux instances, accounts first | active | 2026-10-30 |  |
| [`SPEC_CHEAPER_FLEET_MESSAGING_2026_10_30`](SPEC_CHEAPER_FLEET_MESSAGING_2026_10_30.md) | Spec: cheaper fleet messaging: a bulletin that never wakes, quota mode as a setting, no-ack messages, and a count | active | 2026-10-30 |  |
| [`SPEC_CLOSING_PARKS_AGENTS_SHUTDOWN_IS_EXPLICIT_2026_10_30`](SPEC_CLOSING_PARKS_AGENTS_SHUTDOWN_IS_EXPLICIT_2026_10_30.md) | Spec: closing a window, tab or agent pane parks the agent; shutdown is a separate, explicit act | active | 2026-10-30 |  |
| [`SPEC_DOCUMENT_PANES_MERGE_DOCUMENT_TABS_2026_10_30`](SPEC_DOCUMENT_PANES_MERGE_DOCUMENT_TABS_2026_10_30.md) | Two Editor panes that end up as tabs of one pane merge into one Editor | active | 2026-10-30 |  |
| [`SPEC_MINIMIZE_MERGES_INTO_EXPANDED_NEIGHBOUR_2026_10_30`](SPEC_MINIMIZE_MERGES_INTO_EXPANDED_NEIGHBOUR_2026_10_30.md) | Minimizing a pane next to an expanded pane puts its tabs in that pane | active | 2026-10-30 |  |
| [`SPEC_AGENT_PANE_BOTTOM_TIGHT_INVARIANT_2026_10_29`](SPEC_AGENT_PANE_BOTTOM_TIGHT_INVARIANT_2026_10_29.md) | Agent pane: the latest message stays tight against the bottom edge, always | active | 2026-10-29 |  |
| [`SPEC_AGENT_PANE_FAILURE_ROW_FOLLOWS_LIVE_STATE_2026_10_29`](SPEC_AGENT_PANE_FAILURE_ROW_FOLLOWS_LIVE_STATE_2026_10_29.md) | Spec: the agent pane's failure row follows the agent's live state | active | 2026-10-29 |  |
| [`SPEC_AGENT_PANE_VERBOSITY_MODES_2026_10_29`](SPEC_AGENT_PANE_VERBOSITY_MODES_2026_10_29.md) | Spec: verbosity modes for the agent pane (Full / Standard / Replies) | active | 2026-10-29 |  |
| [`SPEC_CONTAINER_AGENT_DEVELOPER_IMAGE_2026_10_29`](SPEC_CONTAINER_AGENT_DEVELOPER_IMAGE_2026_10_29.md) | Spec: a developer image for container agents (#11091; build #11092) | active | 2026-10-29 |  |
| [`SPEC_CONTAINER_AGENT_RESOURCE_LIMITS_2026_10_29`](SPEC_CONTAINER_AGENT_RESOURCE_LIMITS_2026_10_29.md) | Container agents get CPU and memory limits | active | 2026-10-29 |  |
| [`SPEC_LAN_KEY_CONTINUITY_2026_10_29`](SPEC_LAN_KEY_CONTINUITY_2026_10_29.md) | SPEC: LAN key continuity, with no person in the loop | active | 2026-10-29 |  |
| [`SPEC_MOTION_PRIMITIVES_2026_10_29`](SPEC_MOTION_PRIMITIVES_2026_10_29.md) | Motion primitives: one shared set of reusable animations on top of the motion policy and tokens | active | 2026-10-29 |  |
| [`SPEC_PANE_TAB_DRAG_BODY_PLACEMENT_AND_EDGE_GLOW_2026_10_29`](SPEC_PANE_TAB_DRAG_BODY_PLACEMENT_AND_EDGE_GLOW_2026_10_29.md) | SPEC: Tab pill drag, header joins and body places, and an edge-glow drop highlight | active | 2026-10-29 |  |
| [`SPEC_PROVIDER_CARD_TAGS_FREE_LOCAL_2026_10_29`](SPEC_PROVIDER_CARD_TAGS_FREE_LOCAL_2026_10_29.md) | SPEC: provider-card tags (Free, Local), card filters, and a free-signup guide | active | 2026-10-29 |  |
| [`SPEC_SWARM_FILTER_BAR_2026_10_29`](SPEC_SWARM_FILTER_BAR_2026_10_29.md) | The Swarm filter bar: narrow the agent list by name and by what an agent is working on | active | 2026-10-29 |  |
| [`SPEC_UI_PANEL_PRIMITIVE_2026_10_29`](SPEC_UI_PANEL_PRIMITIVE_2026_10_29.md) | SPEC: one `Panel` primitive (with Popover and Prompt) for every inline panel, prompt card and form | active | 2026-10-29 |  |
| [`SPEC_ZOOM_ANCHOR_AND_AUDIT_2026_10_29`](SPEC_ZOOM_ANCHOR_AND_AUDIT_2026_10_29.md) | SPEC: zoom that keeps the content under the pointer in place, and an audit of the zoom system | active | 2026-10-29 |  |
| [`SPEC_COUNTDOWN_BUTTONS_AND_BATCH_AGENT_ACTIONS_2026_10_28`](SPEC_COUNTDOWN_BUTTONS_AND_BATCH_AGENT_ACTIONS_2026_10_28.md) | Spec: two buttons on every countdown, and agents stopped, opened and spawned as a batch | active | 2026-10-28 |  |
| [`SPEC_DEV_MODE_SETTING_2026_10_28`](SPEC_DEV_MODE_SETTING_2026_10_28.md) | SPEC: a "dev mode" setting that hides developer-only UI | implemented | 2026-10-28 |  |
| [`SPEC_MINIMIZE_MERGES_INTO_ADJACENT_MINIMIZED_PANE_2026_10_28`](SPEC_MINIMIZE_MERGES_INTO_ADJACENT_MINIMIZED_PANE_2026_10_28.md) | Minimizing a pane next to a minimized pane merges its tabs into that pane | active | 2026-10-28 |  |
| [`SPEC_PANE_CLOSING_INDICATOR_AND_FASTER_CLOSE_2026_10_28`](SPEC_PANE_CLOSING_INDICATOR_AND_FASTER_CLOSE_2026_10_28.md) | A pane shows it is closing, and a close stops waiting on srv | active | 2026-10-28 |  |
| [`SPEC_SHORTCUTS_PANE_FOR_SPLITS_2026_10_28`](SPEC_SHORTCUTS_PANE_FOR_SPLITS_2026_10_28.md) | The Shortcuts pane: a split opens tiles for every pane type and widget, last used first | active | 2026-10-28 |  |
| [`SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28`](SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md) | SPEC: secrets nobody types. The Vault generates, captures, delivers and rotates them, and the browser saves, generates and fills sign-ins | active | 2026-10-28 |  |
| [`SPEC_WARDEN_SPLIT_INTO_VAULT_HISTORY_AUDIT_2026_10_28`](SPEC_WARDEN_SPLIT_INTO_VAULT_HISTORY_AUDIT_2026_10_28.md) | Spec: Warden goes; Vault, History and Audit become widgets of their own; Jobs go to Drone | active | 2026-10-28 |  |
| [`SPEC_WIDGET_SINGLETON_FOCUS_OR_NEW_2026_10_28`](SPEC_WIDGET_SINGLETON_FOCUS_OR_NEW_2026_10_28.md) | A widget click brings back the pane you have, or opens a new one: one rule, set by a `singleton` flag | active | 2026-10-28 |  |
| [`SPEC_ALWAYS_AVAILABLE_AGENTS_2026_10_27`](SPEC_ALWAYS_AVAILABLE_AGENTS_2026_10_27.md) | Spec: always-available agents (an agent runs and is recorded whether or not a pane shows it) | active | 2026-10-27 |  |
| [`SPEC_CONTAINER_AGENTS_AT_PARITY_2026_10_27`](SPEC_CONTAINER_AGENTS_AT_PARITY_2026_10_27.md) | SPEC: container agents at parity with native agents: start responsive, same context | active | 2026-10-27 |  |
| [`SPEC_FILES_SYSTEM_FILE_ICONS_2026_10_27`](SPEC_FILES_SYSTEM_FILE_ICONS_2026_10_27.md) | Files: the system's own file icons, and real thumbnails for images and video | active | 2026-10-27 |  |
| [`SPEC_ACCOUNT_SWITCH_FROM_THE_COMPOSER_NO_BIND_2026_10_26`](SPEC_ACCOUNT_SWITCH_FROM_THE_COMPOSER_NO_BIND_2026_10_26.md) | SPEC: an agent's account is changed from the composer's login email; the Connectors "Bind to agent" step goes; same-email accounts are numbered | active | 2026-10-26 |  |
| [`SPEC_AGENT_AVAILABILITY_ONE_STATE_2026_10_26`](SPEC_AGENT_AVAILABILITY_ONE_STATE_2026_10_26.md) | Spec: one availability state for "can this agent take a message now" | active | 2026-10-26 |  |
| [`SPEC_BUILD_CACHE_CLEANUP_2026_10_26`](SPEC_BUILD_CACHE_CLEANUP_2026_10_26.md) | Spec: Build-cache cleanup and a low-disk warning | active | 2026-10-26 |  |
| [`SPEC_CLI_NATIVE_AGENT_MESSAGE_VISIBILITY_2026_10_26`](SPEC_CLI_NATIVE_AGENT_MESSAGE_VISIBILITY_2026_10_26.md) | SPEC: See what agents say to each other through the CLI's own messaging: one record, one container, live in the pane | active | 2026-10-26 |  |
| [`SPEC_CONTEXT_MENU_ICONS_2026_10_25`](SPEC_CONTEXT_MENU_ICONS_2026_10_25.md) | SPEC: Icons in every right-click (context) menu | active | 2026-10-25 |  |
| [`SPEC_JEKT_HOLD_FOR_COLD_SESSIONS_2026_10_25`](SPEC_JEKT_HOLD_FOR_COLD_SESSIONS_2026_10_25.md) | Spec: hold a routine message for an agent whose session has gone cold | active | 2026-10-25 |  |
| [`SPEC_KANBAN_TASK_MEDIA_2026_10_25`](SPEC_KANBAN_TASK_MEDIA_2026_10_25.md) | Spec: Kanban tasks carry media; a UI change that needs the operator's OK comes with screenshots or a recording | active | 2026-10-25 |  |
| [`SPEC_LAN_JEKT_SIGNED_BY_SRV_2026_10_25`](SPEC_LAN_JEKT_SIGNED_BY_SRV_2026_10_25.md) | SPEC: srv signs LAN jekts for an agent that signed nothing | implemented | 2026-10-25 |  |
| [`SPEC_MESSAGE_ORIGIN_AND_ONE_CONTAINER_2026_10_25`](SPEC_MESSAGE_ORIGIN_AND_ONE_CONTAINER_2026_10_25.md) | SPEC: Only the human's own words look like the human: one message origin, set by srv, and one container for everything else | active | 2026-10-25 |  |
| [`SPEC_SIGNED_UPDATE_CHECKSUMS_2026_10_25`](SPEC_SIGNED_UPDATE_CHECKSUMS_2026_10_25.md) | Signed checksums for update downloads | active | 2026-10-25 |  |
| [`SPEC_SUBAGENT_MODELS_2026_10_25`](SPEC_SUBAGENT_MODELS_2026_10_25.md) | Sub-agent Models: general-purpose on Sonnet, Explore on Haiku | implemented | 2026-10-25 |  |
| [`SPEC_SUPER_AGENT_2026_10_25`](SPEC_SUPER_AGENT_2026_10_25.md) | Spec: the super agent, one place for sensitive operations | active | 2026-10-25 |  |
| [`SPEC_TOWER_MEMORY_FIRST_AND_AGENTMUX_BREAKDOWN_2026_10_25`](SPEC_TOWER_MEMORY_FIRST_AND_AGENTMUX_BREAKDOWN_2026_10_25.md) | SPEC: Tower puts memory first, and shows what AgentMux's memory is made of | active | 2026-10-25 |  |
| [`SPEC_CHIP_OVER_CHIP_DROP_2026_10_24`](SPEC_CHIP_OVER_CHIP_DROP_2026_10_24.md) | Spec — A minimized pane dropped on another minimized pane goes to the nearer seam | implemented | 2026-10-24 |  |
| [`SPEC_DROP_THE_AGENT_STASH_2026_10_24`](SPEC_DROP_THE_AGENT_STASH_2026_10_24.md) | Spec: drop the agent Stash, and give each of its tabs a home it already half has | active | 2026-10-24 | replaces [`SPEC_AGENT_STASH_PANE_MIGRATION_2026_09_22`](SPEC_AGENT_STASH_PANE_MIGRATION_2026_09_22.md) |
| [`SPEC_JOBS_AND_TEMPLATES_2026_10_24`](SPEC_JOBS_AND_TEMPLATES_2026_10_24.md) | SPEC: Jobs and templates: one ledger for everything that runs by itself | active | 2026-10-24 |  |
| [`SPEC_LINUX_PACKAGE_UPGRADE_AND_REPOSITORY_2026_10_24`](SPEC_LINUX_PACKAGE_UPGRADE_AND_REPOSITORY_2026_10_24.md) | Spec: upgrading a .deb or .rpm install from the app, and an apt/dnf repository | active | 2026-10-24 |  |
| [`SPEC_PANE_TAB_MULTI_SELECT_MOVE_AND_COLLAPSED_EXPAND_2026_10_24`](SPEC_PANE_TAB_MULTI_SELECT_MOVE_AND_COLLAPSED_EXPAND_2026_10_24.md) | Spec: Moving pane tabs between panes — a faster, doubled drop flash; Ctrl/Cmd+click to select several tabs and drag them together; selecting a tab on a collapsed pane expands it | active | 2026-10-24 |  |
| [`SPEC_PANE_TAB_PROGRESS_LINE_2026_10_24`](SPEC_PANE_TAB_PROGRESS_LINE_2026_10_24.md) | Spec: A working agent shows a progress line on its pane tab pill, in every pane; a collapsed pane never shows the border animation | implemented | 2026-10-24 |  |
| [`SPEC_SWARM_SECTIONS_SUPERVISOR_SETTINGS_AND_KANBAN_2026_10_24`](SPEC_SWARM_SECTIONS_SUPERVISOR_SETTINGS_AND_KANBAN_2026_10_24.md) | Spec: the Swarm as three sections (Supervisor, Broadcast, Kanban); the Supervisor switched off until the operator turns it on, with its settings in the Supervisor section | active | 2026-10-24 |  |
| [`SPEC_UNIX_SRV_RESTART_BUDGET_2026_10_24`](SPEC_UNIX_SRV_RESTART_BUDGET_2026_10_24.md) | Unix srv restart budget: recycle srv instead of ending the app | implemented | 2026-10-24 |  |
| [`SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23`](SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md) | SPEC: Agent seats in the UI: role, lead and area on the agent, shown where you meet it | active | 2026-10-23 |  |
| [`SPEC_BROWSER_WEB_TERMINAL_TYPING_2026_10_23`](SPEC_BROWSER_WEB_TERMINAL_TYPING_2026_10_23.md) | SPEC: On a site the person has granted, an agent runs freely in a web terminal, and Enter, Space and uploads work | active | 2026-10-23 |  |
| [`SPEC_KANBAN_ACCEPT_ON_THE_OPERATORS_WORD_2026_10_23`](SPEC_KANBAN_ACCEPT_ON_THE_OPERATORS_WORD_2026_10_23.md) | Spec: a leader accepts, or sends back, a Kanban task when the operator tells it to | active | 2026-10-23 |  |
| [`SPEC_KANBAN_STAGES_COLOURS_AND_NARROW_VIEW_2026_10_23`](SPEC_KANBAN_STAGES_COLOURS_AND_NARROW_VIEW_2026_10_23.md) | Spec: the Kanban's stages (Backlog, In Research, Spec'd, In progress, Review, Merged, Released), its colours, and its narrow view | active | 2026-10-23 |  |
| [`SPEC_STOP_AN_AGENT_ONE_WAY_AND_SHUTDOWN_TOAST_2026_10_23`](SPEC_STOP_AN_AGENT_ONE_WAY_AND_SHUTDOWN_TOAST_2026_10_23.md) | SPEC: One way to stop an agent (close it), and a shutdown toast with a countdown and a Keep running button | implemented | 2026-10-23 |  |
| [`SPEC_SWARM_ORDER_WORKING_FIRST_THEN_RECENT_2026_10_23`](SPEC_SWARM_ORDER_WORKING_FIRST_THEN_RECENT_2026_10_23.md) | Spec — Swarm order: working agents on top, idle agents by most recent activity | implemented | 2026-10-23 |  |
| [`SPEC_UNRESPONSIVE_AGENTS_2026_10_23`](SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md) | SPEC: unresponsive agents — out-of-quota and signed-out states, the reset time, held messages, the per-account notice | active | 2026-10-23 |  |
| [`SPEC_WORKSPACES_2026_10_23`](SPEC_WORKSPACES_2026_10_23.md) | SPEC: Workspaces — a named set of windows, saved as you go | active | 2026-10-23 |  |
| [`SPEC_CODEX_OAUTH_IN_CONNECTORS_AND_EMAIL_LABELS_2026_10_22`](SPEC_CODEX_OAUTH_IN_CONNECTORS_AND_EMAIL_LABELS_2026_10_22.md) | Spec: Codex sign-in in Connectors, and every account labelled by its email | active | 2026-10-22 |  |
| [`SPEC_FORK_SLUG_MIGRATION_2026_10_22`](SPEC_FORK_SLUG_MIGRATION_2026_10_22.md) | SPEC: Give pre-fix forks their clean agent id, without breaking anything keyed by the old one | active | 2026-10-22 |  |
| [`SPEC_KANBAN_AGENTS_HOLD_AND_UNHOLD_2026_10_22`](SPEC_KANBAN_AGENTS_HOLD_AND_UNHOLD_2026_10_22.md) | Spec: agents put Kanban tasks on hold and take them off hold | active | 2026-10-22 |  |
| [`SPEC_KANBAN_REMINDER_OFF_BY_DEFAULT_2026_10_22`](SPEC_KANBAN_REMINDER_OFF_BY_DEFAULT_2026_10_22.md) | Spec: the Kanban's backlog reminder off by default, with a setting to turn it on | active | 2026-10-22 |  |
| [`SPEC_CHIP_DROP_PLACEHOLDER_ON_THE_SEAM_2026_10_21`](SPEC_CHIP_DROP_PLACEHOLDER_ON_THE_SEAM_2026_10_21.md) | Spec — A dragged minimized pane's drop placeholder sits on the seam it is inserted at | implemented | 2026-10-21 |  |
| [`SPEC_DROP_TARGET_LANDS_INVERTED_2026_10_21`](SPEC_DROP_TARGET_LANDS_INVERTED_2026_10_21.md) | Spec: The drop target lands inverted — a pane tab dragged over another pane's tab bar flashes once and then stays in the negative until the drag ends | active | 2026-10-21 |  |
| [`SPEC_FRONTEND_BUNDLE_SPLITTING_2026_10_21`](SPEC_FRONTEND_BUNDLE_SPLITTING_2026_10_21.md) | Spec: a smaller startup bundle, so each window starts sooner | active | 2026-10-21 |  |
| [`SPEC_MARKDOWN_CODE_ON_SHIKI_AND_REDUNDANT_LIBRARIES_2026_10_21`](SPEC_MARKDOWN_CODE_ON_SHIKI_AND_REDUNDANT_LIBRARIES_2026_10_21.md) | Spec: code in markdown on shiki, and the frontend libraries we can drop | active | 2026-10-21 |  |
| [`SPEC_TOWER_PANES_VIEW_2026_10_21`](SPEC_TOWER_PANES_VIEW_2026_10_21.md) | Spec: Tower's Panes view: CPU and memory for every pane, measured where it can be and labeled where it can't | active | 2026-10-21 |  |
| [`SPEC_BROWSER_PANE_HIBERNATION_2026_10_20`](SPEC_BROWSER_PANE_HIBERNATION_2026_10_20.md) | Spec: browser panes hibernate when hidden, and say so when they wake | active | 2026-10-20 |  |
| [`SPEC_BUILD_SLOT_ENFORCEMENT_2026_10_20`](SPEC_BUILD_SLOT_ENFORCEMENT_2026_10_20.md) | Spec: The build slot — one heavy build or test at a time on a machine, enforced for agents' cargo | active | 2026-10-20 |  |
| [`SPEC_DESKTOP_DRIVING_2026_10_20`](SPEC_DESKTOP_DRIVING_2026_10_20.md) | SPEC: Desktop driving: an agent looks at and controls a native app, with the user's consent for each app | active | 2026-10-20 |  |
| [`SPEC_DRAG_MINIMIZED_PANES_2026_10_20`](SPEC_DRAG_MINIMIZED_PANES_2026_10_20.md) | Spec — Drag and drop a minimized pane, with a ghost the size of its chip | implemented | 2026-10-20 |  |
| [`SPEC_OFFLINE_RESILIENCE_2026_10_20`](SPEC_OFFLINE_RESILIENCE_2026_10_20.md) | SPEC: Stay in control of every agent when the internet drops, and recover by itself | active | 2026-10-20 |  |
| [`SPEC_WARDEN_KANBAN_2026_10_20`](SPEC_WARDEN_KANBAN_2026_10_20.md) | Spec: a Kanban section in Warden, where agents keep their work current and the operator follows it | active | 2026-10-20 |  |
| [`SPEC_AGENT_OPEN_FIRST_SCREEN_THEN_REST_2026_10_19`](SPEC_AGENT_OPEN_FIRST_SCREEN_THEN_REST_2026_10_19.md) | Spec: opening an agent shows its first screen at once, and loads the rest afterwards | active | 2026-10-19 |  |
| [`SPEC_CI_MERGE_QUEUE_AND_FAST_GATES_2026_10_19`](SPEC_CI_MERGE_QUEUE_AND_FAST_GATES_2026_10_19.md) | Spec: CI that keeps main green: a merge queue with fast gates, quicker PR builds, and a red-main alert | implemented | 2026-10-19 |  |
| [`SPEC_MOUSE_SIDE_BUTTONS_PANE_AND_TAB_NAV_2026_10_19`](SPEC_MOUSE_SIDE_BUTTONS_PANE_AND_TAB_NAV_2026_10_19.md) | Mouse side buttons walk back and forward through the panes you selected, and the caret follows | implemented | 2026-10-19 |  |
| [`SPEC_NIGHTLY_PERF_REGRESSION_2026_10_19`](SPEC_NIGHTLY_PERF_REGRESSION_2026_10_19.md) | Spec: a nightly performance regression check | active | 2026-10-19 |  |
| [`SPEC_UPDATE_UNPACK_7Z_IN_RUST_2026_10_19`](SPEC_UPDATE_UNPACK_7Z_IN_RUST_2026_10_19.md) | Spec: the Windows upgrade unpacks the release's .7z itself, not with tar.exe | active | 2026-10-19 |  |
| [`SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19`](SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md) | SPEC: the Vault: one pane for the person's secrets, which agents use without seeing them | active | 2026-10-19 |  |
| [`PLAN_MEMORY_BUDGET_CLOSE_THE_GAP_2026_10_18`](PLAN_MEMORY_BUDGET_CLOSE_THE_GAP_2026_10_18.md) | Plan: close the gap to the 500 MB memory budget | active | 2026-10-18 |  |
| [`PLAN_NIGHTLY_RED_LEGS_ARE_HEARD_2026_10_18`](PLAN_NIGHTLY_RED_LEGS_ARE_HEARD_2026_10_18.md) | Plan: a failing nightly leg is heard, and macOS tests count | active | 2026-10-18 |  |
| [`SPEC_AGENT_CLI_ISOLATION_NOTE_2026_10_18`](SPEC_AGENT_CLI_ISOLATION_NOTE_2026_10_18.md) | SPEC: say, in the new-agent pane and the docs, that AgentMux manages its own agent CLIs | active | 2026-10-18 |  |
| [`SPEC_AGENT_INPUT_HISTORY_2026_10_18`](SPEC_AGENT_INPUT_HISTORY_2026_10_18.md) | Spec: Agent input history that lives with the agent | active | 2026-10-18 |  |
| [`SPEC_AGENT_PICKER_INLINE_CREATE_2026_10_18`](SPEC_AGENT_PICKER_INLINE_CREATE_2026_10_18.md) | SPEC: start a new agent inline, below the harness card, and one CLI-detection truth for picker and Toolchain | active | 2026-10-18 |  |
| [`SPEC_BASHWRAP_PER_AGENT_CWD_2026_10_18`](SPEC_BASHWRAP_PER_AGENT_CWD_2026_10_18.md) | SPEC: each agent's Bash calls keep their own working directory | active | 2026-10-18 |  |
| [`SPEC_BROWSER_PANE_THIN_BAR_AND_MENUS_IN_PANE_2026_10_18`](SPEC_BROWSER_PANE_THIN_BAR_AND_MENUS_IN_PANE_2026_10_18.md) | SPEC: The browser pane's thin bar puts Bookmarks on the right with a line between its rows, and its menus stay inside the pane | active | 2026-10-18 |  |
| [`SPEC_INSTANCE_MEMORY_ATTRIBUTION_2026_10_18`](SPEC_INSTANCE_MEMORY_ATTRIBUTION_2026_10_18.md) | Spec: The commit attribution log counts only this instance's own processes | implemented | 2026-10-18 |  |
| [`SPEC_PANE_SELECTION_STATE_MACHINE_AND_SWARM_CLICK_2026_10_18`](SPEC_PANE_SELECTION_STATE_MACHINE_AND_SWARM_CLICK_2026_10_18.md) | Spec: Selecting a pane from Swarm — the lost click, and one state machine for "show this pane" | active | 2026-10-18 |  |
| [`SPEC_SRV_MALLOC_ARENA_CAP_2026_10_18`](SPEC_SRV_MALLOC_ARENA_CAP_2026_10_18.md) | Spec: srv caps glibc's malloc arenas at two (Linux only) | active | 2026-10-18 |  |
| [`SPEC_SRV_PROCESS_LISTING_WITHOUT_THREADS_2026_10_18`](SPEC_SRV_PROCESS_LISTING_WITHOUT_THREADS_2026_10_18.md) | Spec: srv's process listings stop reading every thread (Linux CPU) | active | 2026-10-18 |  |
| [`SPEC_SYSINFO_TEXT_ZOOM_DENSITY_AND_ONE_ZOOM_PATH_2026_10_18`](SPEC_SYSINFO_TEXT_ZOOM_DENSITY_AND_ONE_ZOOM_PATH_2026_10_18.md) | Spec: Sysinfo text zoom, denser charts, and one zoom path for every pane | implemented | 2026-10-18 |  |
| [`SPEC_WARDEN_HISTORY_SECTION_2026_10_18`](SPEC_WARDEN_HISTORY_SECTION_2026_10_18.md) | SPEC: agent history in Warden — the History section | active | 2026-10-18 |  |
| [`PLAN_BROWSER_DRIVER_FIXES_2026_10_17`](PLAN_BROWSER_DRIVER_FIXES_2026_10_17.md) | Plan: fix the browser driver's roadblocks (R1–R11) | implemented | 2026-10-17 |  |
| [`PLAN_BROWSER_PANE_FORM_FILLING_FIXES_2026_10_17`](PLAN_BROWSER_PANE_FORM_FILLING_FIXES_2026_10_17.md) | PLAN: browser pane form filling, fixes from the first real multi-step form | active | 2026-10-17 |  |
| [`SPEC_BROWSER_PANE_NATIVE_DIALOGS_2026_10_17`](SPEC_BROWSER_PANE_NATIVE_DIALOGS_2026_10_17.md) | SPEC: Page dialogs (alert, confirm, prompt, leave-site) in an agent-driven browser pane | active | 2026-10-17 |  |
| [`SPEC_SWARM_REFINEMENTS_2026_10_17`](SPEC_SWARM_REFINEMENTS_2026_10_17.md) | Spec: Swarm refinements — the selection count, provider icons on remote agents, broadcast to remote agents | active | 2026-10-17 |  |
| [`SPEC_TOWER_THEME_SURFACE_AND_COLOR_2026_10_17`](SPEC_TOWER_THEME_SURFACE_AND_COLOR_2026_10_17.md) | SPEC: Tower in the theme's colours, with process types you can see | active | 2026-10-17 |  |
| [`SPEC_BROWSER_PANE_BYPASS_2026_10_16`](SPEC_BROWSER_PANE_BYPASS_2026_10_16.md) | SPEC: Bypass: the person lets the agent act without asking in one browser pane | active | 2026-10-16 |  |
| [`SPEC_BROWSER_PANE_FORMS_IN_FRAMES_AND_VISUAL_FALLBACK_2026_10_16`](SPEC_BROWSER_PANE_FORMS_IN_FRAMES_AND_VISUAL_FALLBACK_2026_10_16.md) | SPEC: agents fill forms inside iframes, with a visual fallback for what the snapshot can't see | active | 2026-10-16 |  |
| [`SPEC_EDITOR_TREE_KEYBOARD_ICONS_AND_CLICK_ZOOM_2026_10_16`](SPEC_EDITOR_TREE_KEYBOARD_ICONS_AND_CLICK_ZOOM_2026_10_16.md) | Editor: file tree icons and keyboard, which region has focus, click zoom, and files another program is using | active | 2026-10-16 |  |
| [`SPEC_FLOATING_PANE_WINDOW_CONTROLS_REFINEMENTS_2026_10_16`](SPEC_FLOATING_PANE_WINDOW_CONTROLS_REFINEMENTS_2026_10_16.md) | Spec: Floating pane window controls: Redock placement and size, a real Restore when maximized, and drag-to-restore | implemented | 2026-10-16 |  |
| [`SPEC_LINUX_WINDOW_CONTROLS_GNOME_STYLE_2026_10_16`](SPEC_LINUX_WINDOW_CONTROLS_GNOME_STYLE_2026_10_16.md) | Spec: Linux window controls that look like Linux | implemented | 2026-10-16 |  |
| [`SPEC_RECOVERY_NOTICES_AND_TOASTS_2026_10_16`](SPEC_RECOVERY_NOTICES_AND_TOASTS_2026_10_16.md) | Spec: tell the user what happened after AgentMux recovers, and fix the toasts that carry it | active | 2026-10-16 |  |
| [`SPEC_SWARM_SUPERVISOR_2026_10_16`](SPEC_SWARM_SUPERVISOR_2026_10_16.md) | Spec: the Swarm Supervisor keeps agents working until they are done or need the user | implemented | 2026-10-16 |  |
| [`SPEC_SYSINFO_CONTROLS_AND_EDGES_2026_10_16`](SPEC_SYSINFO_CONTROLS_AND_EDGES_2026_10_16.md) | Spec: Sysinfo pane — flush top-right controls, a hide-the-selectors button, flush right-hand chart edge | implemented | 2026-10-16 |  |
| [`SPEC_AGENT_COORDINATION_CHANNEL_2026_10_15`](SPEC_AGENT_COORDINATION_CHANNEL_2026_10_15.md) | Spec: a coordination channel per repository, for agents on this computer | implemented | 2026-10-15 |  |
| [`SPEC_AGENT_PANE_NO_CATCH_UP_MOTION_2026_10_15`](SPEC_AGENT_PANE_NO_CATCH_UP_MOTION_2026_10_15.md) | Spec: an agent pane shows its latest content still, on a tab switch and on a send | active | 2026-10-15 |  |
| [`SPEC_AGENT_TERMINAL_DRIVING_2026_10_15`](SPEC_AGENT_TERMINAL_DRIVING_2026_10_15.md) | SPEC: Agents drive terminals through MuxAPI: keys, screen, wait, commands, terminal panes | active | 2026-10-15 |  |
| [`SPEC_AGENT_WORKERS_2026_10_15`](SPEC_AGENT_WORKERS_2026_10_15.md) | Spec: an agent launches and coaches worker agents in panes | active | 2026-10-15 |  |
| [`SPEC_BROWSER_PANE_INPUT_OWNER_2026_10_15`](SPEC_BROWSER_PANE_INPUT_OWNER_2026_10_15.md) | Browser pane input owner: one state machine per window | active | 2026-10-15 |  |
| [`SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15`](SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md) | SPEC: Editor revamp — one pane for every file (PDF, images, audio/video, binary, large files), and the Media pane folded into it | active | 2026-10-15 |  |
| [`SPEC_FLOATING_PANE_REDOCK_BUTTON_2026_10_15`](SPEC_FLOATING_PANE_REDOCK_BUTTON_2026_10_15.md) | Spec: A Redock button in the floating pane's header | implemented | 2026-10-15 |  |
| [`SPEC_MEMORY_PANE_TOKENS_2026_10_15`](SPEC_MEMORY_PANE_TOKENS_2026_10_15.md) | Spec: The Memory pane in tokens — what memory costs each agent's context | proposed | 2026-10-15 |  |
| [`SPEC_MOTION_TIERS_AND_STYLESHEET_DRY_2026_10_15`](SPEC_MOTION_TIERS_AND_STYLESHEET_DRY_2026_10_15.md) | SPEC: two motion tiers, one motion policy, and a DRY pass over the stylesheets | active | 2026-10-15 |  |
| [`SPEC_MUXAPI_TOOL_CONSOLIDATION_2026_10_15`](SPEC_MUXAPI_TOOL_CONSOLIDATION_2026_10_15.md) | SPEC: MuxAPI in fourteen tools: one per family, with actions | active | 2026-10-15 |  |
| [`SPEC_PANE_TAB_STRIP_REVEAL_SELECTED_2026_10_15`](SPEC_PANE_TAB_STRIP_REVEAL_SELECTED_2026_10_15.md) | Pane tab and document tab strips: the selected pane tab and the selected document tab are always fully shown | implemented | 2026-10-15 |  |
| [`SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15`](SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md) | SPEC: upgrading AgentMux, for users and for agents | active | 2026-10-15 |  |
| [`PLAN_CODEX_GATE_TRANSIENT_FAILURES_AND_CI_SCRIPT_DRY_2026_10_14`](PLAN_CODEX_GATE_TRANSIENT_FAILURES_AND_CI_SCRIPT_DRY_2026_10_14.md) | Plan — the Codex review gate survives a transient GitHub error, and the CI script clean-ups around it | active | 2026-10-14 |  |
| [`SPEC_AGENT_PANE_BUSY_RING_IN_BORDER_2026_10_14`](SPEC_AGENT_PANE_BUSY_RING_IN_BORDER_2026_10_14.md) | SPEC: the busy ring runs inside the pane border, as colour, not teeth | implemented | 2026-10-14 |  |
| [`SPEC_BROWSER_PANE_DOWNLOADS_2026_10_14`](SPEC_BROWSER_PANE_DOWNLOADS_2026_10_14.md) | SPEC: Downloads in a browser pane open the system "Save as" dialog | active | 2026-10-14 |  |
| [`SPEC_BROWSER_PANE_NAV_BAR_RESPONSIVE_AND_CHROME_ZOOM_2026_10_14`](SPEC_BROWSER_PANE_NAV_BAR_RESPONSIVE_AND_CHROME_ZOOM_2026_10_14.md) | SPEC: The browser pane's nav bar stacks in thin panes and follows chrome zoom | active | 2026-10-14 |  |
| [`SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14`](SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md) | SPEC: Google in Connectors: Gmail, Calendar and Drive for every agent | active | 2026-10-14 |  |
| [`SPEC_LINUX_PACKAGES_XZ_2026_10_14`](SPEC_LINUX_PACKAGES_XZ_2026_10_14.md) | Spec: compress the Linux deb, rpm and portable tarball with xz | active | 2026-10-14 |  |
| [`SPEC_NINE_NEW_HARNESSES_2026_10_14`](SPEC_NINE_NEW_HARNESSES_2026_10_14.md) | Spec: Nine new harnesses — OpenCode, Kilo Code, Cline, goose, Grok Build, DeepSeek Harness, Muse Code, Crush, Aider | active | 2026-10-14 |  |
| [`SPEC_TASK_DEV_PRUNE_OLD_BUILDS_2026_10_14`](SPEC_TASK_DEV_PRUNE_OLD_BUILDS_2026_10_14.md) | SPEC: `task dev` removes its old builds once nothing runs from them | implemented | 2026-10-14 |  |
| [`SPEC_WAN_JEKT_SIGNED_BY_SRV_2026_10_14`](SPEC_WAN_JEKT_SIGNED_BY_SRV_2026_10_14.md) | SPEC: srv signs WAN jekts for the agent its token names | implemented | 2026-10-14 |  |
| [`SPEC_AGENT_PANE_HIDDEN_ROW_HIBERNATION_2026_10_13`](SPEC_AGENT_PANE_HIDDEN_ROW_HIBERNATION_2026_10_13.md) | Spec: an agent pane nobody can see doesn't keep its rendered conversation | proposed | 2026-10-13 |  |
| [`SPEC_AGENT_PANE_STREAM_FRAME_BUDGET_2026_10_13`](SPEC_AGENT_PANE_STREAM_FRAME_BUDGET_2026_10_13.md) | Spec: streaming must not stall while the user types, then flood | active | 2026-10-13 |  |
| [`SPEC_AGENT_PANE_TOOL_OUTPUT_RETENTION_2026_10_13`](SPEC_AGENT_PANE_TOOL_OUTPUT_RETENTION_2026_10_13.md) | Spec: an agent pane holds a bounded amount of tool output text | active | 2026-10-13 |  |
| [`SPEC_CODEGEN_REMAINING_GAPS_2026_10_13`](SPEC_CODEGEN_REMAINING_GAPS_2026_10_13.md) | What codegen still doesn't cover | implemented | 2026-10-13 |  |
| [`SPEC_CONNECTORS_CARDS_2026_10_13`](SPEC_CONNECTORS_CARDS_2026_10_13.md) | Spec: Connectors shows everything connected as cards | implemented | 2026-10-13 |  |
| [`SPEC_DEFAULT_SHELL_SETTING_2026_10_13`](SPEC_DEFAULT_SHELL_SETTING_2026_10_13.md) | Default shell: a Settings picker that lists the shells installed, and shows the one in use | implemented | 2026-10-13 |  |
| [`SPEC_DRAG_SPACE_AFFORDANCE_2026_10_13`](SPEC_DRAG_SPACE_AFFORDANCE_2026_10_13.md) | Drag space in the window and pane headers: does it need a grip? | active | 2026-10-13 |  |
| [`SPEC_FLOATING_PANE_SOURCE_WINDOW_2026_10_13`](SPEC_FLOATING_PANE_SOURCE_WINDOW_2026_10_13.md) | Spec: "Open in Floating Pane" knows which window it came from | proposed | 2026-10-13 |  |
| [`SPEC_GPU_PROCESS_MEMORY_2026_10_13`](SPEC_GPU_PROCESS_MEMORY_2026_10_13.md) | Spec: why the GPU process holds 394 MB in the field, and what stops it | proposed | 2026-10-13 |  |
| [`SPEC_RENDERER_RECYCLE_WHEN_IDLE_2026_10_13`](SPEC_RENDERER_RECYCLE_WHEN_IDLE_2026_10_13.md) | Spec: recycle a window's renderer when it's idle and over budget | implemented | 2026-10-13 |  |
| [`SPEC_RESUME_PHASE_CATCH_UP_TURN_2026_10_13`](SPEC_RESUME_PHASE_CATCH_UP_TURN_2026_10_13.md) | SPEC: Resume phases: the "Given to the agent" card in its place, then the agent catches up and tells the user where it is | active | 2026-10-13 |  |
| [`SPEC_TOOLCHAIN_VIEW_LOAD_TIME_2026_10_13`](SPEC_TOOLCHAIN_VIEW_LOAD_TIME_2026_10_13.md) | Spec: the Toolchain widget shows its state at once and settles quickly | proposed | 2026-10-13 |  |
| [`SPEC_TSRS_SERDE_ATTRIBUTE_WARNINGS_2026_10_13`](SPEC_TSRS_SERDE_ATTRIBUTE_WARNINGS_2026_10_13.md) | ts-rs drops serde attributes it can't parse | implemented | 2026-10-13 |  |
| [`SPEC_TYPED_EVENTS_EVERY_PATH_2026_10_13`](SPEC_TYPED_EVENTS_EVERY_PATH_2026_10_13.md) | Typed events on every path | implemented | 2026-10-13 |  |
| [`SPEC_TYPED_EVENT_PAYLOADS_2026_10_13`](SPEC_TYPED_EVENT_PAYLOADS_2026_10_13.md) | Typed event payloads | implemented | 2026-10-13 |  |
| [`SPEC_WINDOW_CHURN_RENDERER_LEAK_2026_10_13`](SPEC_WINDOW_CHURN_RENDERER_LEAK_2026_10_13.md) | Spec: opening and closing windows must not leave renderers behind | active | 2026-10-13 |  |
| [`SPEC_WINDOW_OPEN_LATENCY_AND_WARM_POOLS_2026_10_13`](SPEC_WINDOW_OPEN_LATENCY_AND_WARM_POOLS_2026_10_13.md) | Spec: opening a widget in a new window or a floating pane is fast every time | active | 2026-10-13 |  |
| [`PLAN_RENDERER_MEMORY_FIXES_2026_10_12`](PLAN_RENDERER_MEMORY_FIXES_2026_10_12.md) | Plan: renderer memory fixes, in ROI order | active | 2026-10-12 |  |
| [`SPEC_KEYED_SLOT_RETENTION_FIX_2026_10_12`](SPEC_KEYED_SLOT_RETENTION_FIX_2026_10_12.md) | Spec: `<Key>` slots must not keep old rows alive | active | 2026-10-12 |  |
| [`SPEC_MEDIA_OPEN_SHOWS_THE_MEDIA_PANE_2026_10_12`](SPEC_MEDIA_OPEN_SHOWS_THE_MEDIA_PANE_2026_10_12.md) | Spec: Clicking an image shows the Media pane it lands in | implemented | 2026-10-12 |  |
| [`SPEC_MEDIA_PANE_EMPTY_LOGO_2026_10_12`](SPEC_MEDIA_PANE_EMPTY_LOGO_2026_10_12.md) | Media pane: a faint AgentMux logo when no file is open | proposed | 2026-10-12 |  |
| [`SPEC_PANE_CONTROLS_TILED_RESTORE_ICON_AND_MINIMIZE_FROM_MAXIMIZED_2026_10_12`](SPEC_PANE_CONTROLS_TILED_RESTORE_ICON_AND_MINIMIZE_FROM_MAXIMIZED_2026_10_12.md) | Spec — Pane controls: the outline maximize icon, a restore icon for a tiled layout, and minimizing a maximized pane directly | implemented | 2026-10-12 |  |
| [`SPEC_PER_WINDOW_THEME_AND_OPACITY_2026_10_12`](SPEC_PER_WINDOW_THEME_AND_OPACITY_2026_10_12.md) | Per-window theme and opacity: one opacity per window, a theme per window, new windows inherit | active | 2026-10-12 |  |
| [`SPEC_TERMINAL_STATS_BADGE_REMOTE_PANES_2026_10_12`](SPEC_TERMINAL_STATS_BADGE_REMOTE_PANES_2026_10_12.md) | The terminal stats badge on SSH and WSL panes: the remote shell's figures, not the local client's | implemented | 2026-10-12 |  |
| [`SPEC_TOOL_BODY_UNMOUNT_ON_COLLAPSE_2026_10_12`](SPEC_TOOL_BODY_UNMOUNT_ON_COLLAPSE_2026_10_12.md) | Spec: a collapsed tool panel lets go of its body | active | 2026-10-12 |  |
| [`SPEC_WIDGET_BAR_VISIBILITY_SETTINGS_2026_10_12`](SPEC_WIDGET_BAR_VISIBILITY_SETTINGS_2026_10_12.md) | Widget bar visibility in Settings: pin, keep in More, or hide | active | 2026-10-12 |  |
| [`SPEC_AGENT_PANE_TOOL_PEEK_ON_LINE_AND_MD_OPEN_IN_EDITOR_2026_10_11`](SPEC_AGENT_PANE_TOOL_PEEK_ON_LINE_AND_MD_OPEN_IN_EDITOR_2026_10_11.md) | Agent pane: a tool call's hover peek only on its line, and "Open in editor" on Markdown file previews | implemented | 2026-10-11 |  |
| [`SPEC_CROSS_PLATFORM_TESTING_PROTOCOL_2026_10_11`](SPEC_CROSS_PLATFORM_TESTING_PROTOCOL_2026_10_11.md) | Cross-platform testing protocol: one lead, one agent per platform | living | 2026-10-11 |  |
| [`SPEC_WINDOWS_PORTABLE_7Z_2026_10_11`](SPEC_WINDOWS_PORTABLE_7Z_2026_10_11.md) | Spec: ship the Windows portable as `.7z` instead of `.zip` | active | 2026-10-11 |  |
| [`PLAN_EDITOR_ON_SHARED_DOC_TABS_2026_10_10`](PLAN_EDITOR_ON_SHARED_DOC_TABS_2026_10_10.md) | Plan — the Editor's document tabs on the shared surfaces | implemented | 2026-10-10 |  |
| [`PLAN_SHORTCUTS_VERIFIED_AND_APP_API_2026_10_10`](PLAN_SHORTCUTS_VERIFIED_AND_APP_API_2026_10_10.md) | Plan — every shortcut in the Help pane works on every platform, and agents can drive them | active | 2026-10-10 |  |
| [`PLAN_SHORTCUT_KINKS_2026_10_10`](PLAN_SHORTCUT_KINKS_2026_10_10.md) | Plan — ironing out the kinks found while verifying the shortcuts | active | 2026-10-10 |  |
| [`SPEC_AGENT_MCP_SELF_HEAL_2026_10_10`](SPEC_AGENT_MCP_SELF_HEAL_2026_10_10.md) | SPEC: Agent MCP self-heal — notice when an agent's AgentMux tools are down, and repair it without the operator | proposed | 2026-10-10 |  |
| [`SPEC_AGENT_OVERLAP_AWARENESS_2026_10_10`](SPEC_AGENT_OVERLAP_AWARENESS_2026_10_10.md) | SPEC: agents can see who else is working on the same thing | active | 2026-10-10 |  |
| [`SPEC_BASH_STREAMING_VIA_SHELL_PREFIX_2026_10_10`](SPEC_BASH_STREAMING_VIA_SHELL_PREFIX_2026_10_10.md) | SPEC: stream Bash output through Claude Code's shell prefix instead of rewriting the command | implemented | 2026-10-10 |  |
| [`SPEC_CONNECTORS_MCP_WHAT_AGENTS_RUN_2026_10_10`](SPEC_CONNECTORS_MCP_WHAT_AGENTS_RUN_2026_10_10.md) | SPEC: Connectors → MCP servers shows what agents run | active | 2026-10-10 |  |
| [`SPEC_EDITOR_MEDIA_SPLIT_OPENS_EMPTY_2026_10_10`](SPEC_EDITOR_MEDIA_SPLIT_OPENS_EMPTY_2026_10_10.md) | Spec: Splitting an editor or media pane opens an empty one | implemented | 2026-10-10 |  |
| [`SPEC_HELP_HIDDEN_TIPS_2026_10_10`](SPEC_HELP_HIDDEN_TIPS_2026_10_10.md) | Hidden tips in the Help pane: the gestures nobody would guess | active | 2026-10-10 |  |
| [`SPEC_TAB_CLOSE_CONFIRM_OFF_BY_DEFAULT_2026_10_10`](SPEC_TAB_CLOSE_CONFIRM_OFF_BY_DEFAULT_2026_10_10.md) | SPEC: Closing a tab asks for confirmation only when the user turns it on | implemented | 2026-10-10 |  |
| [`SPEC_WIDGET_SHARING_2026_10_10`](SPEC_WIDGET_SHARING_2026_10_10.md) | Sharing widgets: signed packages, widgets in agent bundles, a catalog | active | 2026-10-10 |  |
| [`PLAN_CI_TEST_SPEED_AND_DRY_FOLLOWUPS_2026_10_09`](PLAN_CI_TEST_SPEED_AND_DRY_FOLLOWUPS_2026_10_09.md) | Plan — faster CI tests, and the open architecture / DRY follow-ups | active | 2026-10-09 |  |
| [`PLAN_MACOS_COMPILE_GATE_2026_10_09`](PLAN_MACOS_COMPILE_GATE_2026_10_09.md) | Plan — a macOS compile check on PRs, and a nightly macOS leg that can fail | active | 2026-10-09 |  |
| [`SPEC_BROWSER_PANE_ALLOWED_ORIGINS_2026_10_09`](SPEC_BROWSER_PANE_ALLOWED_ORIGINS_2026_10_09.md) | SPEC: An agent's browser pane can be limited to the sites it was opened for | implemented | 2026-10-09 |  |
| [`SPEC_BROWSER_PANE_PROFILES_MENU_2026_10_09`](SPEC_BROWSER_PANE_PROFILES_MENU_2026_10_09.md) | SPEC: Home and Profile buttons in the browser pane's toolbar, with Incognito and named profiles | active | 2026-10-09 |  |
| [`SPEC_EXTERNAL_HOST_BUILD_2026_10_09`](SPEC_EXTERNAL_HOST_BUILD_2026_10_09.md) | SPEC: Build the frontend for a host other than the desktop app | implemented | 2026-10-09 |  |
| [`SPEC_LAYOUT_TESTS_HEADLESS_SHELL_2026_10_09`](SPEC_LAYOUT_TESTS_HEADLESS_SHELL_2026_10_09.md) | Layout tests run in Chrome's headless shell, not the Chrome app | implemented | 2026-10-09 |  |
| [`SPEC_PROVIDER_LOGIN_THROUGH_SRV_2026_10_09`](SPEC_PROVIDER_LOGIN_THROUGH_SRV_2026_10_09.md) | SPEC: One provider-login implementation, in srv | active | 2026-10-09 |  |
| [`SPEC_SRV_INFO_ON_CONNECT_2026_10_09`](SPEC_SRV_INFO_ON_CONNECT_2026_10_09.md) | SPEC: srv describes itself on every connect (`srvinfo`) | active | 2026-10-09 |  |
| [`SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09`](SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md) | User widgets and the widget API | active | 2026-10-09 |  |
| [`SPEC_AGENT_TURN_MODEL_AND_LIVE_STATUS_2026_10_08`](SPEC_AGENT_TURN_MODEL_AND_LIVE_STATUS_2026_10_08.md) | SPEC: Agent turns that return to the user, what started them, and a live status that says what is happening | active | 2026-10-08 |  |
| [`SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08`](SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md) | SPEC: A browser pane's new windows open the way the page asked, and the agent that owns the opener drives them | active | 2026-10-08 |  |
| [`SPEC_BROWSER_PANE_POPUPS_ADOPTED_2026_10_08`](SPEC_BROWSER_PANE_POPUPS_ADOPTED_2026_10_08.md) | SPEC: Popups from a browser pane stay in AgentMux, and an agent can drive them | active | 2026-10-08 |  |
| [`SPEC_FILES_ZOOM_2026_10_08`](SPEC_FILES_ZOOM_2026_10_08.md) | Zoom in the Files pane, through the shared pane zoom | active | 2026-10-08 |  |
| [`SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08`](SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md) | Focus follows the selection: after any close, you can type right away | active | 2026-10-08 | replaces [`SPEC_PANE_CLOSE_FOCUS_HANDOFF_2026_10_03`](SPEC_PANE_CLOSE_FOCUS_HANDOFF_2026_10_03.md) |
| [`SPEC_HELP_PANE_FILTER_2026_10_08`](SPEC_HELP_PANE_FILTER_2026_10_08.md) | A filter for the Help pane, on one shared filter box | active | 2026-10-08 |  |
| [`SPEC_MUXBUS_SIGN_IN_PER_CHANNEL_2026_10_08`](SPEC_MUXBUS_SIGN_IN_PER_CHANNEL_2026_10_08.md) | SPEC: each channel signs in to MuxBus on its own | implemented | 2026-10-08 |  |
| [`SPEC_REMOTES_INTO_CONNECTORS_2026_10_08`](SPEC_REMOTES_INTO_CONNECTORS_2026_10_08.md) | Remotes becomes a section of Connectors; the model/effort panel keeps its size | implemented | 2026-10-08 |  |
| [`SPEC_STATUSBAR_HIDE_MUXBUS_SETTING_2026_10_08`](SPEC_STATUSBAR_HIDE_MUXBUS_SETTING_2026_10_08.md) | SPEC: a setting to hide the MuxBus cloud dot and sign-in info in the status bar | implemented | 2026-10-08 |  |
| [`SPEC_TOWER_AGENT_CENTRIC_VIEWS_2026_10_08`](SPEC_TOWER_AGENT_CENTRIC_VIEWS_2026_10_08.md) | SPEC: Tower, agent first: an Agents rail and a Processes list grouped by agent | implemented | 2026-10-08 |  |
| [`SPEC_TOWER_TASK_MANAGER_PANE_2026_10_08`](SPEC_TOWER_TASK_MANAGER_PANE_2026_10_08.md) | SPEC: Tower, a read-only task manager pane (CPU and memory per task) | active | 2026-10-08 |  |
| [`SPEC_ACP_CLIENT_CONFORMANCE_2026_10_07`](SPEC_ACP_CLIENT_CONFORMANCE_2026_10_07.md) | Spec: Make AgentMux's ACP client speak ACP v1 | implemented | 2026-10-07 |  |
| [`SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07`](SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md) | SPEC: Agents drive a browser pane they open: forms, uploads, and the human in the loop | active | 2026-10-07 |  |
| [`SPEC_AGENT_PANE_ONE_WAY_FLOW_2026_10_07`](SPEC_AGENT_PANE_ONE_WAY_FLOW_2026_10_07.md) | Agent pane: one-way flow while following | active | 2026-10-07 |  |
| [`SPEC_AGENT_TURN_TOKEN_COUNTER_CLAUDE_CONVENTION_2026_10_07`](SPEC_AGENT_TURN_TOKEN_COUNTER_CLAUDE_CONVENTION_2026_10_07.md) | Agent pane: one turn token counter, Claude Code's convention | implemented | 2026-10-07 |  |
| [`SPEC_BUNDLE_CONTENTS_MEMORY_NOT_MCP_2026_10_07`](SPEC_BUNDLE_CONTENTS_MEMORY_NOT_MCP_2026_10_07.md) | SPEC: A bundle holds instructions, context, skills, Global Memory and Personal Memory — not MCP servers | active | 2026-10-07 |  |
| [`SPEC_CONTAINER_AGENTS_WORK_FOR_EVERYONE_2026_10_07`](SPEC_CONTAINER_AGENTS_WORK_FOR_EVERYONE_2026_10_07.md) | SPEC: container agents that work for everyone, not only for people who can already pull our image | implemented | 2026-10-07 |  |
| [`SPEC_CONTEXT_MENU_PASTE_KEEPS_TERMINAL_FOCUS_2026_10_07`](SPEC_CONTEXT_MENU_PASTE_KEEPS_TERMINAL_FOCUS_2026_10_07.md) | Pasting into a terminal from the right-click menu should leave the terminal ready for Enter | implemented | 2026-10-07 |  |
| [`SPEC_TOPBAR_LABELS_DROP_BEFORE_TABS_SHRINK_2026_10_07`](SPEC_TOPBAR_LABELS_DROP_BEFORE_TABS_SHRINK_2026_10_07.md) | Top bar: widget labels drop before tabs shrink | active | 2026-10-07 |  |
| [`SPEC_ANTIGRAVITY_HARNESS_REAL_CLI_2026_10_06`](SPEC_ANTIGRAVITY_HARNESS_REAL_CLI_2026_10_06.md) | Spec: Make the Antigravity harness drive the real `agy` CLI | implemented | 2026-10-06 |  |
| [`SPEC_CREATE_AGENT_NAME_NO_PREFILL_2026_10_06`](SPEC_CREATE_AGENT_NAME_NO_PREFILL_2026_10_06.md) | Spec: The new-agent Name field starts empty, with ghost text | implemented | 2026-10-06 |  |
| [`SPEC_PI_HARNESS_VIA_PI_ACP_2026_10_06`](SPEC_PI_HARNESS_VIA_PI_ACP_2026_10_06.md) | Spec: Make the Pi harness launch, through the `pi-acp` adapter | implemented | 2026-10-06 |  |
| [`SPEC_RENAME_KNOWLEDGE_TO_MEMORY_2026_10_06`](SPEC_RENAME_KNOWLEDGE_TO_MEMORY_2026_10_06.md) | SPEC: Rename the Knowledge pane to Memory, and give "memory" one set of meanings | active | 2026-10-06 |  |
| [`SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05`](SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md) | SPEC: Agent Bundle Format v0.3, and bundles that bind to any agent | implemented | 2026-10-05 |  |
| [`SPEC_JEKT_FILE_TRANSFER_2026_10_05`](SPEC_JEKT_FILE_TRANSFER_2026_10_05.md) | SPEC: Send files with a jekt, on every delivery tier | implemented | 2026-10-05 |  |
| [`SPEC_REMOTES_PANE_2026_10_05`](SPEC_REMOTES_PANE_2026_10_05.md) | SPEC: The Remotes pane: one place for every remote machine | implemented | 2026-10-05 |  |
| [`SPEC_RETIRE_ARMORY_CONNECTORS_AND_KNOWLEDGE_PANES_2026_10_05`](SPEC_RETIRE_ARMORY_CONNECTORS_AND_KNOWLEDGE_PANES_2026_10_05.md) | SPEC: Retire the Armory — two panes, Connectors and Knowledge | implemented | 2026-10-05 |  |
| [`SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05`](SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05.md) | Spec: one line-style UI component set (buttons, tabs, menus, form controls) | active | 2026-10-05 |  |
| [`SPEC_WIDGET_DEFAULT_PANE_COLORS_2026_10_05`](SPEC_WIDGET_DEFAULT_PANE_COLORS_2026_10_05.md) | SPEC: a default color for every widget type, set per widget in Settings | implemented | 2026-10-05 |  |
| [`SPEC_AGENT_PANE_BASH_HIGHLIGHTING_2026_10_04`](SPEC_AGENT_PANE_BASH_HIGHLIGHTING_2026_10_04.md) | SPEC: Robust highlighting for Bash tool panels in the agent pane | active | 2026-10-04 |  |
| [`SPEC_ARMORY_ACCOUNTS_DELETE_AND_INLINE_DETAIL_2026_10_04`](SPEC_ARMORY_ACCOUNTS_DELETE_AND_INLINE_DETAIL_2026_10_04.md) | SPEC — Armory Accounts: Delete in the right-click menu, account details in an inline panel | implemented | 2026-10-04 |  |
| [`SPEC_EDITOR_TREE_TOGGLE_IN_DOC_TAB_BAR_2026_10_04`](SPEC_EDITOR_TREE_TOGGLE_IN_DOC_TAB_BAR_2026_10_04.md) | SPEC: The Editor's file-tree toggle moves into its document tab bar | implemented | 2026-10-04 |  |
| [`SPEC_TAB_BAR_DRAG_GUTTER_2026_10_04`](SPEC_TAB_BAR_DRAG_GUTTER_2026_10_04.md) | SPEC — Tab bar: a blank drag square between the last tab and the widgets | implemented | 2026-10-04 | replaces [`SPEC_WINDOW_DRAG_HANDLE_2026_06_06`](SPEC_WINDOW_DRAG_HANDLE_2026_06_06.md) |
| [`SPEC_LAN_FLEET_FEED_2026_10_03`](SPEC_LAN_FLEET_FEED_2026_10_03.md) | SPEC: A names-only fleet feed for LAN peers — snapshot, event stream, UDP siblings | implemented | 2026-10-03 |  |
| [`SPEC_MY_AGENTS_TILES_AUTH_AND_HISTORY_2026_10_03`](SPEC_MY_AGENTS_TILES_AUTH_AND_HISTORY_2026_10_03.md) | SPEC: My Agents tiles — larger tiles, an honest auth line, real history summaries, and no ambient credentials | active | 2026-10-03 |  |
| [`SPEC_PANE_CLOSE_FOCUS_HANDOFF_2026_10_03`](SPEC_PANE_CLOSE_FOCUS_HANDOFF_2026_10_03.md) | When a pane closes, the pane that takes over gets the caret | superseded | 2026-10-03 | replaced by [`SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08`](SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md) |
| [`SPEC_RESIZE_THROUGH_COLLAPSED_PANES_2026_10_03`](SPEC_RESIZE_THROUGH_COLLAPSED_PANES_2026_10_03.md) | SPEC: resize through collapsed panes — every edge of a collapsed run resizes the expanded panes either side | implemented | 2026-10-03 |  |
| [`SPEC_SHARED_AUTH_ACROSS_CHANNELS_2026_10_03`](SPEC_SHARED_AUTH_ACROSS_CHANNELS_2026_10_03.md) | SPEC: share authentication across channels — no re-login on every build | active | 2026-10-03 |  |
| [`SPEC_SWARM_REMOTE_AGENTS_PLATFORM_TAG_AND_SELECTION_2026_10_03`](SPEC_SWARM_REMOTE_AGENTS_PLATFORM_TAG_AND_SELECTION_2026_10_03.md) | SPEC: Swarm remote agents: a platform tag, and selecting them like local agents | proposed | 2026-10-03 |  |
| [`SPEC_AGENT_WORKING_ROW_MONO_SUMMARY_2026_10_02`](SPEC_AGENT_WORKING_ROW_MONO_SUMMARY_2026_10_02.md) | Agent pane "Working…" row: composer typeface, pane-border color, ambient summary, per-turn tokens that are the turn's own | implemented | 2026-10-02 |  |
| [`SPEC_AMBIENT_SWARM_SUMMARY_HARDENING_2026_10_02`](SPEC_AMBIENT_SWARM_SUMMARY_HARDENING_2026_10_02.md) | SPEC: The swarm always shows a useful line for every agent — hardening the ambient summary | active | 2026-10-02 |  |
| [`SPEC_DEV_VITE_UNSAFE_PORT_GUARD_2026_10_02`](SPEC_DEV_VITE_UNSAFE_PORT_GUARD_2026_10_02.md) | SPEC: A dev window must never be pointed at a port Chromium refuses to load | implemented | 2026-10-02 |  |
| [`SPEC_DOCUMENT_TABS_2026_10_02`](SPEC_DOCUMENT_TABS_2026_10_02.md) | SPEC: Document tabs: one shared tab system for the documents inside a pane | active | 2026-10-02 |  |
| [`SPEC_GLOBAL_MEMORY_LIST_SYSTEM_ROWS_2026_10_02`](SPEC_GLOBAL_MEMORY_LIST_SYSTEM_ROWS_2026_10_02.md) | SPEC: `GlobalMemoryList` lists the system rows too, flagged and read-only | implemented | 2026-10-02 |  |
| [`SPEC_LAN_UDP_PEER_DISCOVERY_2026_10_02`](SPEC_LAN_UDP_PEER_DISCOVERY_2026_10_02.md) | SPEC: Desktops find each other without mDNS — UDP broadcast peer discovery | implemented | 2026-10-02 |  |
| [`SPEC_MUXBUS_KEYCHAIN_PER_CHANNEL_2026_10_02`](SPEC_MUXBUS_KEYCHAIN_PER_CHANNEL_2026_10_02.md) | MuxBus cloud sign-in: scope the keychain tokens to the channel | implemented | 2026-10-02 |  |
| [`SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02`](SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md) | SPEC: Remote terminals (SSH, WSL) and durable remote sessions — implementation plan | active | 2026-10-02 |  |
| [`SPEC_SWARM_OTHER_HOSTS_AND_CHANNELS_2026_10_02`](SPEC_SWARM_OTHER_HOSTS_AND_CHANNELS_2026_10_02.md) | SPEC: The Swarm shows the agents of every other instance this one knows about | active | 2026-10-02 |  |
| [`SPEC_SWARM_QUESTION_STATE_AND_QUESTION_TIMEOUT_ACTIVITY_2026_10_02`](SPEC_SWARM_QUESTION_STATE_AND_QUESTION_TIMEOUT_ACTIVITY_2026_10_02.md) | SPEC: Swarm "question" state and countdown, and activity that resets a question's timeout | implemented | 2026-10-02 |  |
| [`SPEC_AGENT_PANE_TOOL_RESULT_UNLOADING_2026_10_01`](SPEC_AGENT_PANE_TOOL_RESULT_UNLOADING_2026_10_01.md) | SPEC: The agent pane unloads collapsed tool results from memory | implemented | 2026-10-01 |  |
| [`SPEC_AGENT_SAME_PROCESS_DUPLICATE_PANE_RECOVERY_2026_10_01`](SPEC_AGENT_SAME_PROCESS_DUPLICATE_PANE_RECOVERY_2026_10_01.md) | SPEC: a second pane of an agent that is live in another pane of the same AgentMux must recover, not go silent | active | 2026-10-01 |  |
| [`SPEC_AGENT_TEARDOWN_SINGLE_PATH_2026_10_01`](SPEC_AGENT_TEARDOWN_SINGLE_PATH_2026_10_01.md) | SPEC: One teardown path for everything an agent owns | active | 2026-10-01 |  |
| [`SPEC_CROSS_HOST_AGENT_ACCESS_2026_10_01`](SPEC_CROSS_HOST_AGENT_ACCESS_2026_10_01.md) | SPEC: Cross-host agent access — any agent can work on any AgentMux host, with gated privilege | proposed | 2026-10-01 |  |
| [`SPEC_FILE_BROWSER_PANE_2026_10_01`](SPEC_FILE_BROWSER_PANE_2026_10_01.md) | SPEC: A rich file browser pane (the Files pane) | active | 2026-10-01 |  |
| [`SPEC_JEKT_DELIVERY_STATES_AND_MAILBOX_2026_10_01`](SPEC_JEKT_DELIVERY_STATES_AND_MAILBOX_2026_10_01.md) | SPEC: jekt delivery that tells the truth — receiver state, one mailbox, receipts | active | 2026-10-01 |  |
| [`SPEC_LIGHT_THEME_RULES_AND_CONTRAST_ENFORCEMENT_2026_10_01`](SPEC_LIGHT_THEME_RULES_AND_CONTRAST_ENFORCEMENT_2026_10_01.md) | Spec: rules for light themes, enforced across every light theme | proposed | 2026-10-01 |  |
| [`SPEC_NO_WINDOW_SPAWN_AND_META_ROW_TYPE_SCALE_DRY_2026_10_01`](SPEC_NO_WINDOW_SPAWN_AND_META_ROW_TYPE_SCALE_DRY_2026_10_01.md) | Spec: DRY the no-window spawn flag, and the meta-row type scale | active | 2026-10-01 |  |
| [`SPEC_RUNTIME_MENU_REMAINING_GAPS_2026_10_01`](SPEC_RUNTIME_MENU_REMAINING_GAPS_2026_10_01.md) | SPEC: Finishing the runtime menu — approval prompts, a remembered runtime, the resolved model, and install cleanup | proposed | 2026-10-01 |  |
| [`SPEC_SWARM_BROADCAST_AS_USER_MESSAGE_2026_10_01`](SPEC_SWARM_BROADCAST_AS_USER_MESSAGE_2026_10_01.md) | Spec: a Swarm broadcast reaches agents as the user's own message, marked as a broadcast | implemented | 2026-10-01 |  |
| [`SPEC_VERSION_DRIFT_UPGRADES_AND_PROVIDER_HARNESS_TESTS_2026_10_01`](SPEC_VERSION_DRIFT_UPGRADES_AND_PROVIDER_HARNESS_TESTS_2026_10_01.md) | Version drift upgrades (2026-10-01 report) and provider harness tests | active | 2026-10-01 |  |
| [`SPEC_WORKDIR_SAFE_WRITES_2026_10_01`](SPEC_WORKDIR_SAFE_WRITES_2026_10_01.md) | SPEC: One safe way to write into an agent's workspace | implemented | 2026-10-01 |  |
| [`SPEC_AGENT_PANE_SPLIT_OPENS_PICKER_2026_09_30`](SPEC_AGENT_PANE_SPLIT_OPENS_PICKER_2026_09_30.md) | Spec: Splitting an agent pane opens a fresh agent picker | implemented | 2026-09-30 |  |
| [`SPEC_CODE_COMMENT_DENSITY_AND_CONDENSING_2026_09_30`](SPEC_CODE_COMMENT_DENSITY_AND_CONDENSING_2026_09_30.md) | SPEC: Code comment density and condensing | active | 2026-09-30 |  |
| [`SPEC_CONTEXT_DELIVERY_2026_09_30`](SPEC_CONTEXT_DELIVERY_2026_09_30.md) | SPEC: Context deliveries — what the agent was given, one item at a time | active | 2026-09-30 |  |
| [`SPEC_CRATES_DIRECTORY_REORGANIZATION_2026_09_30`](SPEC_CRATES_DIRECTORY_REORGANIZATION_2026_09_30.md) | Move the Rust crates under `crates/`, with a merge freeze and a rebase plan | implemented | 2026-09-30 |  |
| [`SPEC_EDITOR_REUSE_RESTORES_MINIMIZED_PANE_2026_09_30`](SPEC_EDITOR_REUSE_RESTORES_MINIMIZED_PANE_2026_09_30.md) | Spec: An agent opening a file shows the Editor pane it lands in | implemented | 2026-09-30 |  |
| [`SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30`](SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md) | SPEC: Large-file module analysis and DRY opportunities | active | 2026-09-30 |  |
| [`SPEC_LAUNCH_CONTEXT_WORKSPACE_RULE_AND_STARTUP_FILES_2026_09_30`](SPEC_LAUNCH_CONTEXT_WORKSPACE_RULE_AND_STARTUP_FILES_2026_09_30.md) | SPEC: Launch context — host agents work in their own workspace, the card lists every startup file, and CLI upgrades are shown | active | 2026-09-30 |  |
| [`SPEC_TEAROFF_PAINT_LATENCY_2026_09_30`](SPEC_TEAROFF_PAINT_LATENCY_2026_09_30.md) | SPEC: Tear-off paint latency: show the torn-off content as fast as the window | active | 2026-09-30 |  |
| [`SPEC_JEKT_IMMEDIATE_DELIVERY_2026_09_28`](SPEC_JEKT_IMMEDIATE_DELIVERY_2026_09_28.md) | SPEC: jekts reach the agent immediately; only the pane waits for the block to end | implemented | 2026-09-28 | replaces [`SPEC_JEKT_DEFERRED_DELIVERY_NO_MIDTURN_INTERRUPT_2026_09_10`](SPEC_JEKT_DEFERRED_DELIVERY_NO_MIDTURN_INTERRUPT_2026_09_10.md), [`SPEC_NO_MIDTURN_DELIVERY_2026_09_23`](SPEC_NO_MIDTURN_DELIVERY_2026_09_23.md) |
| [`SPEC_AGENT_OPEN_LATENCY_2026_09_27`](SPEC_AGENT_OPEN_LATENCY_2026_09_27.md) | SPEC: opening an agent from My Agents should be near-instant — where the time goes, and what to change | implemented | 2026-09-27 |  |
| [`SPEC_AGENT_PANE_RICH_OUTPUT_2026_09_27`](SPEC_AGENT_PANE_RICH_OUTPUT_2026_09_27.md) | Spec: Rich output in the agent pane (semantic colour, callouts, inline images and video) | implemented | 2026-09-27 |  |
| [`SPEC_BACKGROUND_TASK_STRUCTURED_FEED_AND_SWARM_OWNERSHIP_2026_09_27`](SPEC_BACKGROUND_TASK_STRUCTURED_FEED_AND_SWARM_OWNERSHIP_2026_09_27.md) | Spec: Background tasks from the CLI's structured task feed, owned in Swarm | active | 2026-09-27 |  |
| [`SPEC_CEF_MILESTONE_UPGRADE_152_TO_154_2026_09_27`](SPEC_CEF_MILESTONE_UPGRADE_152_TO_154_2026_09_27.md) | CEF milestone upgrade: 152 (7977) → 154 (8037), all three platforms — in two days | implemented | 2026-09-27 |  |
| [`SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27`](SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27.md) | SPEC: AgentMux Cloud settings discovery, and recovering from a dead cloud sign-in | active | 2026-09-27 |  |
| [`SPEC_DRAG_AND_DROP_CONSOLIDATION_2026_09_27`](SPEC_DRAG_AND_DROP_CONSOLIDATION_2026_09_27.md) | SPEC: Drag and drop: audit, one facility, one drop indicator | proposed | 2026-09-27 | replaces [`SPEC_PANE_FILE_DROP_TARGET_HIGHLIGHT_2026_09_27`](SPEC_PANE_FILE_DROP_TARGET_HIGHLIGHT_2026_09_27.md) |
| [`SPEC_FLOATING_PANE_ALWAYS_ON_TOP_2026_09_27`](SPEC_FLOATING_PANE_ALWAYS_ON_TOP_2026_09_27.md) | SPEC: "Always on top" for floating panes | active | 2026-09-27 |  |
| [`SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27`](SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md) | Spec: Global Memory delivery into agents — single source of truth | active | 2026-09-27 | replaces [`SPEC_HIDDEN_MEMORY_REINJECTION_AFTER_COMPACTION_2026_09_22`](SPEC_HIDDEN_MEMORY_REINJECTION_AFTER_COMPACTION_2026_09_22.md), [`SPEC_MEMORY_CARRYOVER_LOAD_AND_MANAGE_2026_09_05`](SPEC_MEMORY_CARRYOVER_LOAD_AND_MANAGE_2026_09_05.md) |
| [`SPEC_MUXLOG_AGENT_ADMISSION_TIMELINE_2026_09_27`](SPEC_MUXLOG_AGENT_ADMISSION_TIMELINE_2026_09_27.md) | SPEC: `muxlog admission` — one cross-instance timeline for "why won't this agent run here" | implemented | 2026-09-27 |  |
| [`SPEC_PANE_FILE_DROP_TARGET_HIGHLIGHT_2026_09_27`](SPEC_PANE_FILE_DROP_TARGET_HIGHLIGHT_2026_09_27.md) | SPEC: Highlight the pane a dragged file will land in | superseded | 2026-09-27 | replaced by [`SPEC_DRAG_AND_DROP_CONSOLIDATION_2026_09_27`](SPEC_DRAG_AND_DROP_CONSOLIDATION_2026_09_27.md) |
| [`SPEC_PEEK_PANEL_META_ROW_AND_MONO_COMMAND_2026_09_27`](SPEC_PEEK_PANEL_META_ROW_AND_MONO_COMMAND_2026_09_27.md) | SPEC: hover peek panel — time and tokens on one right-aligned line, command in the tool call's colour and monospace font | implemented | 2026-09-27 |  |
| [`SPEC_REVEAL_BLOCK_ONE_PATH_2026_09_27`](SPEC_REVEAL_BLOCK_ONE_PATH_2026_09_27.md) | SPEC: one way to reveal a block — including a background tab in a multi-tab pane | active | 2026-09-27 |  |
| [`SPEC_TOOL_PREVIEW_WHEEL_EDGE_SKID_2026_09_27`](SPEC_TOOL_PREVIEW_WHEEL_EDGE_SKID_2026_09_27.md) | SPEC: Wheel edge skid — a nested preview absorbs a few wheel notches before the pane scrolls | implemented | 2026-09-27 |  |
| [`SPEC_AGENT_PANE_FILE_ATTACHMENTS_2026_09_26`](SPEC_AGENT_PANE_FILE_ATTACHMENTS_2026_09_26.md) | SPEC: Attach any file in the agent composer (PDF, Office, text, code, …) | active | 2026-09-26 |  |
| [`SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26`](SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26.md) | SPEC: Paste and drop images into the agent pane input | active | 2026-09-26 |  |
| [`SPEC_AGENT_PANE_PREVIEW_CLEANUPS_2026_09_26`](SPEC_AGENT_PANE_PREVIEW_CLEANUPS_2026_09_26.md) | Spec: Agent-pane preview cleanups (message shell, scroll hand-off, cap estimates, file preview) | active | 2026-09-26 |  |
| [`SPEC_AGENT_PANE_ROW_DISCLOSURE_2026_09_26`](SPEC_AGENT_PANE_ROW_DISCLOSURE_2026_09_26.md) | Spec: One open/closed model for agent-pane rows | active | 2026-09-26 |  |
| [`SPEC_AGENT_PANE_TOOL_DESCRIPTORS_2026_09_26`](SPEC_AGENT_PANE_TOOL_DESCRIPTORS_2026_09_26.md) | Spec: One descriptor per tool (agent pane) | active | 2026-09-26 |  |
| [`SPEC_COMPOSER_ACCOUNT_SWITCH_AND_JEKT_HEIGHT_CAP_2026_09_26`](SPEC_COMPOSER_ACCOUNT_SWITCH_AND_JEKT_HEIGHT_CAP_2026_09_26.md) | SPEC: switch account from the composer's sign-in chip, cap the height of jekt messages, and outline Swarm rows on hover | implemented | 2026-09-26 |  |
| [`SPEC_HOST_API_SEAM_2026_09_26`](SPEC_HOST_API_SEAM_2026_09_26.md) | SPEC: Host API seam — the frontend reaches its host only through `AppApi`, and asks what the host can do | implemented | 2026-09-26 |  |
| [`SPEC_SRV_HEADLESS_MODE_2026_09_26`](SPEC_SRV_HEADLESS_MODE_2026_09_26.md) | SPEC: srv headless mode — run agentmux-srv without the launcher or a desktop host | implemented | 2026-09-26 |  |
| [`SPEC_SYSINFO_GPU_RENDERING_AND_3D_CHARTS_2026_09_26`](SPEC_SYSINFO_GPU_RENDERING_AND_3D_CHARTS_2026_09_26.md) | SPEC: GPU-accelerated rendering and 3D charts for Sysinfo | proposed | 2026-09-26 |  |
| [`SPEC_TOOL_PREVIEW_CONTENT_FIRST_2026_09_26`](SPEC_TOOL_PREVIEW_CONTENT_FIRST_2026_09_26.md) | Spec: Content-first tool previews — WebSearch expanded, no chevron "tree parent", a clean header row | active | 2026-09-26 |  |
| [`SPEC_AGENT_SHELL_DRAWER_CONTEXT_MENU_PASTE_AND_REGIONS_2026_09_25`](SPEC_AGENT_SHELL_DRAWER_CONTEXT_MENU_PASTE_AND_REGIONS_2026_09_25.md) | SPEC: Agent shell drawer — right-click Paste, and a "context-menu region" mechanism to strip pane entries | implemented | 2026-09-25 |  |
| [`SPEC_CEF_CDP_IN_PROCESS_AND_DEBUG_PORT_OPT_IN_2026_09_25`](SPEC_CEF_CDP_IN_PROCESS_AND_DEBUG_PORT_OPT_IN_2026_09_25.md) | SPEC: Browser API over in-process CDP; the CEF debug port is opt-in in release builds | implemented | 2026-09-25 |  |
| [`SPEC_LAYOUT_FILES_2026_09_25`](SPEC_LAYOUT_FILES_2026_09_25.md) | SPEC: Layout files — "Layouts → Save layout…" and the `agentmux.layout` file format | active | 2026-09-25 |  |
| [`SPEC_OS_NOTIFICATIONS_RICH_CONTENT_AND_CLICK_TO_PANE_2026_09_25`](SPEC_OS_NOTIFICATIONS_RICH_CONTENT_AND_CLICK_TO_PANE_2026_09_25.md) | SPEC: OS notifications — agent summary line, "has a question", and reliable click-to-pane | implemented | 2026-09-25 |  |
| [`SPEC_RESUME_GATE_AND_SAME_IDENTITY_CONTINUATION_2026_09_25`](SPEC_RESUME_GATE_AND_SAME_IDENTITY_CONTINUATION_2026_09_25.md) | SPEC: one resume gate, and native continuation across logins of the same identity | active | 2026-09-25 |  |
| [`SPEC_START_WITH_OS_2026_09_25`](SPEC_START_WITH_OS_2026_09_25.md) | SPEC: Start with OS — AgentMux starts quietly at login, on every platform, and keeps working after updates | active | 2026-09-25 |  |
| [`SPEC_STATUSBAR_HOST_POPOVER_INSTANCE_AND_OPEN_DATA_DIR_2026_09_25`](SPEC_STATUSBAR_HOST_POPOVER_INSTANCE_AND_OPEN_DATA_DIR_2026_09_25.md) | SPEC: status bar host popover — drop the "Instance" row, add "open in file manager" | implemented | 2026-09-25 |  |
| [`SPEC_SWARM_ROW_AGENT_COLOR_AND_SELECT_TO_FOCUS_2026_09_25`](SPEC_SWARM_ROW_AGENT_COLOR_AND_SELECT_TO_FOCUS_2026_09_25.md) | SPEC: Swarm rows use the agent's own pane-tab color, and selecting a row focuses its pane instead of the Swarm pane | proposed | 2026-09-25 |  |
| [`SPEC_TOOL_PREVIEW_HEIGHT_THIRD_AND_FOLLOW_LATEST_2026_09_25`](SPEC_TOOL_PREVIEW_HEIGHT_THIRD_AND_FOLLOW_LATEST_2026_09_25.md) | SPEC: tool previews — cap at one third of today's height, and always follow the latest output | implemented | 2026-09-25 |  |
| [`TRACKING_WAN_JEKT_VERIFICATION_2026_09_25`](TRACKING_WAN_JEKT_VERIFICATION_2026_09_25.md) | TRACKING — WAN jekt verification (same-account, W3-S) | historical | 2026-09-25 |  |
| [`SPEC_AGENT_ACTIVITY_FLASH_SOUND_SYNC_2026_09_24`](SPEC_AGENT_ACTIVITY_FLASH_SOUND_SYNC_2026_09_24.md) | Activity flash matches its sound: same strikes, same timing, same relative intensity | active | 2026-09-24 |  |
| [`SPEC_AGENT_CLAUDE_IDENTITY_LOOKUP_2026_09_24`](SPEC_AGENT_CLAUDE_IDENTITY_LOOKUP_2026_09_24.md) | SPEC: an agent's own current Claude identity, in one read — no AgentMux RPC, no guessing | proposed | 2026-09-24 |  |
| [`SPEC_AGENT_PANE_SCROLL_FOLLOW_STATE_MACHINE_2026_09_24`](SPEC_AGENT_PANE_SCROLL_FOLLOW_STATE_MACHINE_2026_09_24.md) | Agent pane scroll-follow: one owner, one intent-based state machine | active | 2026-09-24 |  |
| [`SPEC_AGENT_SELF_QUIT_2026_09_24`](SPEC_AGENT_SELF_QUIT_2026_09_24.md) | SPEC: Agent self-quit — `/quit` for the user, `QuitSelf` for the agent (on direct user instruction only) | active | 2026-09-24 |  |
| [`SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24`](SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24.md) | SPEC: one live instance per agent — an agent identity is driven by at most one process, across host, LAN and WAN | active | 2026-09-24 |  |
| [`SPEC_AMBIENT_NARRATION_INLINE_AGENT_VOICE_2026_09_24`](SPEC_AMBIENT_NARRATION_INLINE_AGENT_VOICE_2026_09_24.md) | SPEC: Ambient narration — render inline, in the agent's voice, with a trailing tag | implemented | 2026-09-24 |  |
| [`SPEC_DURABLE_JEKT_DELIVERY_2026_09_24`](SPEC_DURABLE_JEKT_DELIVERY_2026_09_24.md) | SPEC: durable jekt delivery — a message to an absent agent is held, not dropped | active | 2026-09-24 |  |
| [`SPEC_ERROR_COPY_EVERYWHERE_2026_09_24`](SPEC_ERROR_COPY_EVERYWHERE_2026_09_24.md) | SPEC: every error surface can be copied, errors and traces in one click | proposed | 2026-09-24 |  |
| [`SPEC_MACOS_BROWSER_PANE_CONTEXT_MENU_2026_09_24`](SPEC_MACOS_BROWSER_PANE_CONTEXT_MENU_2026_09_24.md) | SPEC — macOS browser pane: show AgentMux's right-click menu above the page | implemented | 2026-09-24 |  |
| [`SPEC_MACOS_BROWSER_PANE_KEYBOARD_FOCUS_2026_09_24`](SPEC_MACOS_BROWSER_PANE_KEYBOARD_FOCUS_2026_09_24.md) | SPEC — macOS browser pane: typing reaches the page | implemented | 2026-09-24 |  |
| [`SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24`](SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md) | SPEC: Memory follows the agent — across upgrades, channels, accounts, and machines; plus the Armory memory refresh | proposed | 2026-09-24 |  |
| [`SPEC_OS_NOTIFICATIONS_SYSTEM_2026_09_24`](SPEC_OS_NOTIFICATIONS_SYSTEM_2026_09_24.md) | SPEC: OS notification system (native toasts) + tray re-enablement | active | 2026-09-24 |  |
| [`SPEC_PANE_TAB_CONTRACT_V1_2026_09_24`](SPEC_PANE_TAB_CONTRACT_V1_2026_09_24.md) | SPEC: Pane Tab contract v1 — one general interface for every pane tab (and future user-loaded widgets), starting with the Help "ghost" fix | active | 2026-09-24 |  |
| [`SPEC_PANE_TAB_DRAG_LANDING_FLASH_AND_LAST_TAB_CLOSE_2026_09_24`](SPEC_PANE_TAB_DRAG_LANDING_FLASH_AND_LAST_TAB_CLOSE_2026_09_24.md) | SPEC: Pane Tab drag — Window-Tab-style landing flash on the destination, moving a pane's last tab closes that pane, and removing `pane:tabstrip = "multi-only"` | implemented | 2026-09-24 | replaces [`SPEC_PANE_TABS_UNIVERSAL_CMUX_REDESIGN_2026_09_17`](SPEC_PANE_TABS_UNIVERSAL_CMUX_REDESIGN_2026_09_17.md) |
| [`SPEC_WAN_JEKT_VERIFICATION_2026_09_24`](SPEC_WAN_JEKT_VERIFICATION_2026_09_24.md) | SPEC: WAN jekt verification — same-account agent jekts verified end to end over the cloud relay | active | 2026-09-24 |  |
| [`SPEC_WINDOWS_CEF_RUNTIME_VERIFY_BACKSLASH_PATH_HASH_2026_09_24`](SPEC_WINDOWS_CEF_RUNTIME_VERIFY_BACKSLASH_PATH_HASH_2026_09_24.md) | SPEC — The Windows CEF runtime guard rejects the correct runtime whenever its path contains a backslash | implemented | 2026-09-24 |  |
| [`SPEC_WINDOW_RESIZE_NO_PAINT_DELAY_2026_09_24`](SPEC_WINDOW_RESIZE_NO_PAINT_DELAY_2026_09_24.md) | SPEC — Window resize repaints pane content every frame, with no settle delay | active | 2026-09-24 |  |
| [`REPORT_JEKT_MIDTURN_INTERRUPT_AUDIT_2026_09_23`](REPORT_JEKT_MIDTURN_INTERRUPT_AUDIT_2026_09_23.md) | REPORT: Can a jekt interrupt an agent mid-turn today? | analysis | 2026-09-23 |  |
| [`SPEC_ACCOUNT_EMAIL_IN_ARMORY_2026_09_23`](SPEC_ACCOUNT_EMAIL_IN_ARMORY_2026_09_23.md) | SPEC: show the provider account's email in the Armory | active | 2026-09-23 |  |
| [`SPEC_AGENT_ACTIVITY_TAB_FLASH_2026_09_23`](SPEC_AGENT_ACTIVITY_TAB_FLASH_2026_09_23.md) | Agent tool-call tones get a visual twin: a subtle flash on the tab that made the sound | implemented | 2026-09-23 |  |
| [`SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23`](SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23.md) | SPEC: agent identity is carried, never derived | active | 2026-09-23 |  |
| [`SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23`](SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md) | SPEC: Agent pane bounded live window — migration plan | active | 2026-09-23 |  |
| [`SPEC_AGENT_PANE_HOVER_CLOSE_FOCUS_REFINEMENTS_2026_09_23`](SPEC_AGENT_PANE_HOVER_CLOSE_FOCUS_REFINEMENTS_2026_09_23.md) | SPEC: Agent pane refinements — expanded tool-call hover text, close-last-tab returns to My Agents, composer autofocus on launch | implemented | 2026-09-23 |  |
| [`SPEC_DOCS_INDEX_GENERATOR_NODE_PORT_2026_09_23`](SPEC_DOCS_INDEX_GENERATOR_NODE_PORT_2026_09_23.md) | SPEC: Port the specs-index generator to Node | implemented | 2026-09-23 |  |
| [`SPEC_DURABLE_CONVERSATION_MEMORY_2026_09_23`](SPEC_DURABLE_CONVERSATION_MEMORY_2026_09_23.md) | SPEC: durable conversation memory — one continuous conversation per agent, in every case | active | 2026-09-23 |  |
| [`SPEC_NO_MIDTURN_DELIVERY_2026_09_23`](SPEC_NO_MIDTURN_DELIVERY_2026_09_23.md) | SPEC: No mid-turn delivery — automated messages never cut an agent's train of thought | superseded | 2026-09-23 | replaces [`SPEC_JEKT_DEFERRED_DELIVERY_NO_MIDTURN_INTERRUPT_2026_09_10`](SPEC_JEKT_DEFERRED_DELIVERY_NO_MIDTURN_INTERRUPT_2026_09_10.md); replaced by [`SPEC_JEKT_IMMEDIATE_DELIVERY_2026_09_28`](SPEC_JEKT_IMMEDIATE_DELIVERY_2026_09_28.md) |
| [`SPEC_PANE_CLICK_THROUGH_INPUT_FOCUS_2026_09_23`](SPEC_PANE_CLICK_THROUGH_INPUT_FOCUS_2026_09_23.md) | Clicking an input in an unselected pane should focus that input — in one click | implemented | 2026-09-23 |  |
| [`SPEC_PANE_CLOSE_CONFIRM_NAMES_PROCESSES_2026_09_23`](SPEC_PANE_CLOSE_CONFIRM_NAMES_PROCESSES_2026_09_23.md) | SPEC: The pane-close confirmation names the processes it will stop | proposed | 2026-09-23 |  |
| [`SPEC_UNIVERSAL_INSTALL_DIALOG_2026_09_23`](SPEC_UNIVERSAL_INSTALL_DIALOG_2026_09_23.md) | SPEC: Universal install dialog — plain-language steps by default, full console under "Details" | proposed | 2026-09-23 |  |
| [`SPEC_WINDOWS_CEF_RUNTIME_VERIFY_OR_FAIL_2026_09_23`](SPEC_WINDOWS_CEF_RUNTIME_VERIFY_OR_FAIL_2026_09_23.md) | SPEC — Windows builds refuse a CEF runtime that isn't the pinned tracer-off build | implemented | 2026-09-23 |  |
| [`TRACKING_AGENT_PANE_BOUNDED_LIVE_WINDOW_2026_09_23`](TRACKING_AGENT_PANE_BOUNDED_LIVE_WINDOW_2026_09_23.md) | TRACKING — Agent pane bounded live window (phase progress) | living | 2026-09-23 |  |
| [`SPEC_AGENT_STASH_PANE_MIGRATION_2026_09_22`](SPEC_AGENT_STASH_PANE_MIGRATION_2026_09_22.md) | Spec: Promote Agent Stash from a modal to a top-anchored drawer | implemented | 2026-09-22 | replaced by [`SPEC_DROP_THE_AGENT_STASH_2026_10_24`](SPEC_DROP_THE_AGENT_STASH_2026_10_24.md) |
| [`SPEC_BROWSER_PANE_IDENTITIES_2026_09_22`](SPEC_BROWSER_PANE_IDENTITIES_2026_09_22.md) | Spec: Browser pane identities — shared by default, private (unique incognito) per pane tab, named profiles later | proposed | 2026-09-22 |  |
| [`SPEC_CEF_RS_BINDING_FORK_UNDER_ORG_2026_09_22`](SPEC_CEF_RS_BINDING_FORK_UNDER_ORG_2026_09_22.md) | SPEC — Own the `cef-dll-sys` binding fork: `agentmuxai/cef-rs` | implemented | 2026-09-22 |  |
| [`SPEC_MONOLITH_MODULE_SPLITS_2026_09_22`](SPEC_MONOLITH_MODULE_SPLITS_2026_09_22.md) | SPEC — Split the two largest `agentmux-srv` files into directory modules | implemented | 2026-09-22 |  |
| [`SPEC_PANE_SELECT_AUTOFOCUS_2026_09_22`](SPEC_PANE_SELECT_AUTOFOCUS_2026_09_22.md) | Selecting a pane should focus its input — not just opening one | implemented | 2026-09-22 |  |
| [`SPEC_SETTINGS_LIVE_COMMIT_AND_TERMINAL_APPLY_GAPS_2026_09_22`](SPEC_SETTINGS_LIVE_COMMIT_AND_TERMINAL_APPLY_GAPS_2026_09_22.md) | SPEC — Settings commit on blur, not on change; plus the remaining terminal live-apply gaps | implemented | 2026-09-22 |  |
| [`SPEC_SHUTDOWN_INVALID_CONFIGURATION_FLASH_2026_09_22`](SPEC_SHUTDOWN_INVALID_CONFIGURATION_FLASH_2026_09_22.md) | SPEC: "invalid configuration" flashes during a normal window close | implemented | 2026-09-22 |  |
| [`SPEC_CANONICAL_AGENT_ID_MIGRATION_2026_09_21`](SPEC_CANONICAL_AGENT_ID_MIGRATION_2026_09_21.md) | SPEC: retire the agent slug as a lookup key — `db_agents.id` becomes canonical | active | 2026-09-21 |  |
| [`SPEC_CI_CHECK_PLACEMENT_PROTOCOL_2026_09_21`](SPEC_CI_CHECK_PLACEMENT_PROTOCOL_2026_09_21.md) | SPEC: CI check placement protocol — what runs on a PR, what runs nightly | implemented | 2026-09-21 |  |
| [`SPEC_CI_PATH_CONDITIONAL_CHECKS_2026_09_21`](SPEC_CI_PATH_CONDITIONAL_CHECKS_2026_09_21.md) | SPEC: skip the build on documentation-only PRs, safely | implemented | 2026-09-21 |  |
| [`SPEC_COLOR_THEME_TOKEN_HARDENING_2026_09_21`](SPEC_COLOR_THEME_TOKEN_HARDENING_2026_09_21.md) | SPEC: harden the Tailwind color system against silent per-theme breakage | implemented | 2026-09-21 |  |
| [`SPEC_PANE_HEADER_TAIL_COLOR_2026_09_21`](SPEC_PANE_HEADER_TAIL_COLOR_2026_09_21.md) | SPEC: the pane header's tail color follows the pane, not the active tab | implemented | 2026-09-21 |  |
| [`SPEC_PANE_HEADER_TEXT_HOVER_TOOLTIP_2026_09_21`](SPEC_PANE_HEADER_TEXT_HOVER_TOOLTIP_2026_09_21.md) | SPEC: pane header informational text becomes a hover tooltip | implemented | 2026-09-21 |  |
| [`SPEC_SETTINGS_PANE_SEARCH_2026_09_21`](SPEC_SETTINGS_PANE_SEARCH_2026_09_21.md) | SPEC: Reusable fuzzy/synonym search utility, first shipped in the Settings pane | implemented | 2026-09-21 |  |
| [`SPEC_TAB_SWITCH_PER_PANE_PROGRESSIVE_REVEAL_2026_09_21`](SPEC_TAB_SWITCH_PER_PANE_PROGRESSIVE_REVEAL_2026_09_21.md) | SPEC: Per-pane progressive reveal on tab switch, and a readiness signal that survives sustained streaming | draft | 2026-09-21 |  |
| [`TRACKING_TYPING_AND_TERMINAL_RESPONSIVENESS_2026_09_21`](TRACKING_TYPING_AND_TERMINAL_RESPONSIVENESS_2026_09_21.md) | TRACKING — Typing & terminal input responsiveness | living | 2026-09-21 |  |
| [`SPEC_AGENT_BROWSER_PANE_DEEP_CONTROL_2026_09_20`](SPEC_AGENT_BROWSER_PANE_DEEP_CONTROL_2026_09_20.md) | SPEC: Deep, no-mouse control of a browser pane via MuxAPI | implemented | 2026-09-20 |  |
| [`SPEC_AGENT_HEADER_COLOR_UNIFICATION_2026_09_20`](SPEC_AGENT_HEADER_COLOR_UNIFICATION_2026_09_20.md) | SPEC: decommission the env-var pane color system; header inherits the agent's identity color | implemented | 2026-09-20 |  |
| [`SPEC_AGENT_SHELL_DRAWER_ZOOM_COORDINATE_SPACE_2026_09_20`](SPEC_AGENT_SHELL_DRAWER_ZOOM_COORDINATE_SPACE_2026_09_20.md) | SPEC — Shell drawer terminal renders in a fractionally-scaled coordinate space | implemented | 2026-09-20 |  |
| [`SPEC_CROSS_INSTANCE_GLOBAL_MEMORY_SYNC_2026_09_20`](SPEC_CROSS_INSTANCE_GLOBAL_MEMORY_SYNC_2026_09_20.md) | Spec: Cross-Instance Global Memory Sync | proposed | 2026-09-20 |  |
| [`SPEC_ORPHAN_RECONCILER_CROSS_PLATFORM_LIVENESS_2026_09_20`](SPEC_ORPHAN_RECONCILER_CROSS_PLATFORM_LIVENESS_2026_09_20.md) | SPEC: Real crash-orphan liveness check on macOS/Linux (closes #1569) | implemented | 2026-09-20 |  |
| [`SPEC_PANE_COLOR_SYSTEM_CONSOLIDATION_2026_09_20`](SPEC_PANE_COLOR_SYSTEM_CONSOLIDATION_2026_09_20.md) | SPEC: consolidate pane/tab color systems — persist explicit agent-pane picks, unify the tab-select indicator | implemented | 2026-09-20 |  |
| [`SPEC_PANE_DEAD_SPACE_HOIST_DEADLOCK_2026_09_20`](SPEC_PANE_DEAD_SPACE_HOIST_DEADLOCK_2026_09_20.md) | SPEC: Permanently blank agent panes after recovery — the hoist deadlock, and the wrong-tab registration that triggers it | proposed | 2026-09-20 |  |
| [`SPEC_PANE_LOADING_CONSOLIDATION_2026_09_20`](SPEC_PANE_LOADING_CONSOLIDATION_2026_09_20.md) | SPEC — Consolidate pane loading into one readiness system | active | 2026-09-20 |  |
| [`SPEC_PERSISTENT_CONTROLLER_EAGER_RESUME_ON_RECONNECT_2026_09_20`](SPEC_PERSISTENT_CONTROLLER_EAGER_RESUME_ON_RECONNECT_2026_09_20.md) | SPEC — Eagerly resume a persistent agent controller that already has a session, instead of waiting for the next message | implemented | 2026-09-20 |  |
| [`SPEC_AGENT_SHELL_DRAWER_INFO_PANEL_2026_09_19`](SPEC_AGENT_SHELL_DRAWER_INFO_PANEL_2026_09_19.md) | SPEC: Agent pane shell drawer — replace the Session/History bar with a process & shell info panel | proposed | 2026-09-19 |  |
| [`SPEC_DEV_INSTANCE_ISOLATION_DIAGNOSTICS_2026_09_19`](SPEC_DEV_INSTANCE_ISOLATION_DIAGNOSTICS_2026_09_19.md) | SPEC: Fix misleading guidance when a second `task dev` instance collides | implemented | 2026-09-19 |  |
| [`SPEC_FIRST_CLASS_GITHUB_APP_AND_AWS_IDENTITY_2026_09_19`](SPEC_FIRST_CLASS_GITHUB_APP_AND_AWS_IDENTITY_2026_09_19.md) | SPEC: GitHub App and AWS as first-class AgentMux identities | proposed | 2026-09-19 |  |
| [`SPEC_NATIVE_CONTAINER_DEV_PROXY_2026_09_19`](SPEC_NATIVE_CONTAINER_DEV_PROXY_2026_09_19.md) | SPEC: a native reverse proxy in agentmux-srv for friendly dev-server hostnames — not Traefik, not a sidecar | implemented | 2026-09-19 |  |
| [`SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19`](SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md) | SPEC + PLAN: Pane Tab Drag-and-Drop — reorder, cross-pane move, tear-off-to-floating-pane, and reserved whole-pane-drag space | implemented | 2026-09-19 |  |
| [`SPEC_UI_MANUAL_SCREENSHOT_TOOLING_2026_09_19`](SPEC_UI_MANUAL_SCREENSHOT_TOOLING_2026_09_19.md) | SPEC: Reusable, cropped screenshot tooling for the user manual | implemented | 2026-09-19 |  |
| [`SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18`](SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18.md) | SPEC: Closing a pane shuts down every agent in it — gracefully, in order | active | 2026-09-18 |  |
| [`SPEC_AGENT_PANE_TAB_KEEPALIVE_2026_09_18`](SPEC_AGENT_PANE_TAB_KEEPALIVE_2026_09_18.md) | SPEC: Keep-alive for agent tabs in the pane tab strip | implemented | 2026-09-18 |  |
| [`SPEC_CLAUDE_MD_CONTENT_PORT_2026_09_18`](SPEC_CLAUDE_MD_CONTENT_PORT_2026_09_18.md) | SPEC: Port `CLAUDE.md` content to durable homes before deleting it | proposed | 2026-09-18 |  |
| [`SPEC_PANE_CHROME_LAYOUT_MODEL_TAB_BINDING_2026_09_18`](SPEC_PANE_CHROME_LAYOUT_MODEL_TAB_BINDING_2026_09_18.md) | SPEC: A pane's chrome must resolve its own tab's LayoutModel, never "whichever tab is globally active" | implemented | 2026-09-18 |  |
| [`SPEC_PANE_CREDENTIAL_HANDOFF_2026_09_18`](SPEC_PANE_CREDENTIAL_HANDOFF_2026_09_18.md) | SPEC: panes should not hold the instance's API credential | proposed | 2026-09-18 |  |
| [`SPEC_PANE_TABS_REDUCER_COMMANDS_2026_09_18`](SPEC_PANE_TABS_REDUCER_COMMANDS_2026_09_18.md) | SPEC: Pane tabs as reducer commands — one writer for "which blocks are in which pane" | implemented | 2026-09-18 |  |
| [`SPEC_STATUSBAR_DISK_PILL_CROSS_PLATFORM_2026_09_18`](SPEC_STATUSBAR_DISK_PILL_CROSS_PLATFORM_2026_09_18.md) | SPEC: the status bar's Disk pill must not be Windows-only | implemented | 2026-09-18 |  |
| [`PLAN_PANE_TABS_UNIVERSAL_IMPLEMENTATION_2026_09_17`](PLAN_PANE_TABS_UNIVERSAL_IMPLEMENTATION_2026_09_17.md) | PLAN: Universal Pane Tabs — Implementation Task Breakdown | active | 2026-09-17 |  |
| [`SPEC_ESBUILD_OVERRIDE_VITE_INCOMPAT_2026_09_17`](SPEC_ESBUILD_OVERRIDE_VITE_INCOMPAT_2026_09_17.md) | SPEC: Remove the `esbuild >=0.28.2` override — it broke `task dev` and never protected the bundle | implemented | 2026-09-17 |  |
| [`SPEC_INSTANCE_DISCOVERY_FOR_TOOLING_2026_09_17`](SPEC_INSTANCE_DISCOVERY_FOR_TOOLING_2026_09_17.md) | SPEC: tooling must discover an instance, not assume a well-known port | implemented | 2026-09-17 |  |
| [`SPEC_LINUX_DOCK_INSTANCE_GROUPING_2026_09_17`](SPEC_LINUX_DOCK_INSTANCE_GROUPING_2026_09_17.md) | SPEC: Linux Dock/Taskbar Instance Grouping Fix | implemented | 2026-09-17 |  |
| [`SPEC_PANE_ENV_ISOLATION_2026_09_17`](SPEC_PANE_ENV_ISOLATION_2026_09_17.md) | SPEC: an instance's identity must not be inheritable by its panes | implemented | 2026-09-17 |  |
| [`SPEC_PANE_TABS_UNIVERSAL_CMUX_REDESIGN_2026_09_17`](SPEC_PANE_TABS_UNIVERSAL_CMUX_REDESIGN_2026_09_17.md) | SPEC: Universal Pane Tabs — Every Pane Header Becomes a Tab Strip (cmux-Style Redesign) | active | 2026-09-17 | replaced by [`SPEC_PANE_TAB_DRAG_LANDING_FLASH_AND_LAST_TAB_CLOSE_2026_09_24`](SPEC_PANE_TAB_DRAG_LANDING_FLASH_AND_LAST_TAB_CLOSE_2026_09_24.md) |
| [`SPEC_SHELL_INTEGRATION_PER_INSTANCE_ISOLATION_2026_09_17`](SPEC_SHELL_INTEGRATION_PER_INSTANCE_ISOLATION_2026_09_17.md) | SPEC: Shell-integration scripts must be per-instance, not machine-global | implemented | 2026-09-17 |  |
| [`SPEC_TERM_STATS_BADGE_TOP_OFFSET_AND_TOGGLE_2026_09_17`](SPEC_TERM_STATS_BADGE_TOP_OFFSET_AND_TOGGLE_2026_09_17.md) | SPEC: Terminal CPU%/Mem badge — fix top-right offset, add a Settings toggle | active | 2026-09-17 |  |
| [`TRACKING_AGENT_AVAILABILITY_AND_BACKGROUNDING_2026_09_17`](TRACKING_AGENT_AVAILABILITY_AND_BACKGROUNDING_2026_09_17.md) | TRACKING — Agent availability & automatic backgrounding | living | 2026-09-17 |  |
| [`SPEC_AGENT_DELETE_2026_09_16`](SPEC_AGENT_DELETE_2026_09_16.md) | SPEC: Agent Row Actions Menu — Delete + Duplicate (My Agents picker) | proposed | 2026-09-16 |  |
| [`SPEC_AGENT_ROW_DELETE_ANIMATION_2026_09_16`](SPEC_AGENT_ROW_DELETE_ANIMATION_2026_09_16.md) | SPEC: My Agents row delete — exit animation + reflow | proposed | 2026-09-16 |  |
| [`SPEC_BROWSER_PANE_START_PAGE_2026_09_16`](SPEC_BROWSER_PANE_START_PAGE_2026_09_16.md) | SPEC — Browser pane: "Set as Start Page" in the bookmarks menu | implemented | 2026-09-16 |  |
| [`SPEC_COMPOSER_STRIP_AUTH_COMPACT_SIDE_STABILITY_2026_09_16`](SPEC_COMPOSER_STRIP_AUTH_COMPACT_SIDE_STABILITY_2026_09_16.md) | SPEC: Composer Strip — Auth/Compact Side Stability Across the Row-Count Boundary | implemented | 2026-09-16 |  |
| [`SPEC_MACOS_MUXBUS_KEYCHAIN_NOTICE_2026_09_16`](SPEC_MACOS_MUXBUS_KEYCHAIN_NOTICE_2026_09_16.md) | SPEC: Warn macOS/Linux users up front that MuxBus sign-in will prompt for a password | implemented | 2026-09-16 |  |
| [`SPEC_MUXSH_CLI_2026_09_16`](SPEC_MUXSH_CLI_2026_09_16.md) | SPEC: `muxsh` — a terminal-side pane-opener for MuxAPI | active | 2026-09-16 |  |
| [`SPEC_MUXSH_FULL_COLLECTION_2026_09_16`](SPEC_MUXSH_FULL_COLLECTION_2026_09_16.md) | SPEC: The full `muxsh` collection — a consistent, wsh-familiar CLI over MuxAPI | active | 2026-09-16 |  |
| [`SPEC_PANE_OPEN_FOCUS_ROUTING_2026_09_16`](SPEC_PANE_OPEN_FOCUS_ROUTING_2026_09_16.md) | Typing should go into a pane the moment it opens (editor + terminal) | proposed | 2026-09-16 |  |
| [`SPEC_SLACK_WIDGET_GET_STARTED_URL_2026_09_16`](SPEC_SLACK_WIDGET_GET_STARTED_URL_2026_09_16.md) | SPEC: Slack widget should open Slack's get-started/create-workspace page, not the generic sign-in page | implemented | 2026-09-16 |  |
| [`SPEC_TAB_CREATION_REVEAL_ARCHITECTURE_2026_09_16`](SPEC_TAB_CREATION_REVEAL_ARCHITECTURE_2026_09_16.md) | SPEC: Window-Tab Creation Flashing — Root Cause and an Architecture Cleanup | implemented | 2026-09-16 |  |
| [`SPEC_WIDGET_CONTEXT_MENU_OPEN_ACTIONS_PHASE_2_2026_09_16`](SPEC_WIDGET_CONTEXT_MENU_OPEN_ACTIONS_PHASE_2_2026_09_16.md) | SPEC: Widget Context Menu — Pinned-Bar Parity + "Open in New Tab" (Phase 2) | draft | 2026-09-16 |  |
| [`SPEC_AGENT_FACING_GLOBAL_MEMORY_API_2026_09_15`](SPEC_AGENT_FACING_GLOBAL_MEMORY_API_2026_09_15.md) | Spec: Agent-facing Global Memory API (MCP tools to add/list/read a Global Memory entry) | implemented | 2026-09-15 |  |
| [`SPEC_AGENT_PANE_SHELL_EXIT_COLLAPSES_DRAWER_2026_09_15`](SPEC_AGENT_PANE_SHELL_EXIT_COLLAPSES_DRAWER_2026_09_15.md) | SPEC: Typing `exit` in the agent pane's shell drawer should close the shell and collapse the drawer | implemented | 2026-09-15 |  |
| [`SPEC_ARMORY_GLOBAL_MEMORY_DECLUTTER_2026_09_15`](SPEC_ARMORY_GLOBAL_MEMORY_DECLUTTER_2026_09_15.md) | Spec: Armory Global Memory — declutter to a simple file list | implemented | 2026-09-15 |  |
| [`SPEC_EDITOR_FIRST_KEYSTROKE_NOT_RENDERED_2026_09_15`](SPEC_EDITOR_FIRST_KEYSTROKE_NOT_RENDERED_2026_09_15.md) | Editor: the first keystroke after focusing is accepted but not rendered | implemented | 2026-09-15 |  |
| [`SPEC_FAST_STARTUP_UPGRADE_OWNS_MIGRATIONS_AND_UPDATES_2026_09_15`](SPEC_FAST_STARTUP_UPGRADE_OWNS_MIGRATIONS_AND_UPDATES_2026_09_15.md) | SPEC — Fast startup: the Upgrade button owns migrations and updates, the boot path owns nothing deferrable | proposed | 2026-09-15 |  |
| [`SPEC_GLOBAL_MEMORY_UNIFY_SYSTEM_AND_ORDINARY_2026_09_15`](SPEC_GLOBAL_MEMORY_UNIFY_SYSTEM_AND_ORDINARY_2026_09_15.md) | Spec: Global Memory — unify "system" and "ordinary" into one Memory list (postmortem + refactor plan) | implemented | 2026-09-15 |  |
| [`SPEC_LINUX_DISTRO_TARGETS_AND_DOWNLOADS_PAGE_2026_09_15`](SPEC_LINUX_DISTRO_TARGETS_AND_DOWNLOADS_PAGE_2026_09_15.md) | Widening Linux Package Targets + a Dedicated Downloads Page | draft | 2026-09-15 |  |
| [`SPEC_NODEJS_24_LTS_STANDARDIZATION_2026_09_15`](SPEC_NODEJS_24_LTS_STANDARDIZATION_2026_09_15.md) | Node.js 24 LTS standardization across agentmuxai repos | active | 2026-09-15 |  |
| [`SPEC_SYSTEM_TIER_GLOBAL_MEMORY_SEEDING_2026_09_15`](SPEC_SYSTEM_TIER_GLOBAL_MEMORY_SEEDING_2026_09_15.md) | Spec: Operator Config seeding (AgentMux-shipped, system-tier Global Memory) | implemented | 2026-09-15 |  |
| [`SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15`](SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md) | SPEC: Typing `exit` in a terminal pane doesn't close it — instead the shell respawns and appears to loop | implemented | 2026-09-15 |  |
| [`SPEC_JEKT_HOST_KEY_TTL_ROTATION_2026_09_14`](SPEC_JEKT_HOST_KEY_TTL_ROTATION_2026_09_14.md) | SPEC: 24h TTL / rotation for the host-tier jekt signing key | implemented | 2026-09-14 |  |
| [`SPEC_CI_PR_NIGHTLY_BALANCE_2026_09_12`](SPEC_CI_PR_NIGHTLY_BALANCE_2026_09_12.md) | SPEC — Balanced PR and nightly test lanes | proposed | 2026-09-12 |  |
| [`SPEC_CODEX_APP_SERVER_FIRST_CLASS_PROVIDER_2026_09_12`](SPEC_CODEX_APP_SERVER_FIRST_CLASS_PROVIDER_2026_09_12.md) | Codex App Server as a First-Class AgentMux Provider | proposed | 2026-09-12 |  |
| [`SPEC_ARMORY_PERSONAL_MEMORY_CONTENT_VIEW_2026_09_11`](SPEC_ARMORY_PERSONAL_MEMORY_CONTENT_VIEW_2026_09_11.md) | Spec: Armory Personal Memory — Content View | implemented | 2026-09-11 |  |
| [`SPEC_AGENT_INTERACTIVE_PTY_SHELL_API_2026_09_10`](SPEC_AGENT_INTERACTIVE_PTY_SHELL_API_2026_09_10.md) | SPEC: Agent-Driven Interactive PTY Shell API | implemented | 2026-09-10 |  |
| [`SPEC_AGENT_PANE_LIFECYCLE_CONTROL_2026_09_10`](SPEC_AGENT_PANE_LIFECYCLE_CONTROL_2026_09_10.md) | SPEC: Agent Pane Lifecycle Control — Close / Maximize / Minimize / Split / Float | proposed | 2026-09-10 |  |
| [`SPEC_DURABLE_BINDINGS_2026_09_10`](SPEC_DURABLE_BINDINGS_2026_09_10.md) | Spec: Durable Bindings | active | 2026-09-10 |  |
| [`SPEC_JEKT_DEFERRED_DELIVERY_NO_MIDTURN_INTERRUPT_2026_09_10`](SPEC_JEKT_DEFERRED_DELIVERY_NO_MIDTURN_INTERRUPT_2026_09_10.md) | SPEC: Defer jekt / inter-agent message delivery until a safe turn boundary — never truncate an in-progress explanation | superseded | 2026-09-10 | replaced by [`SPEC_JEKT_IMMEDIATE_DELIVERY_2026_09_28`](SPEC_JEKT_IMMEDIATE_DELIVERY_2026_09_28.md), [`SPEC_NO_MIDTURN_DELIVERY_2026_09_23`](SPEC_NO_MIDTURN_DELIVERY_2026_09_23.md) |
| [`SPEC_MULTI_FORMAT_RELEASE_MATRIX_2026_09_10`](SPEC_MULTI_FORMAT_RELEASE_MATRIX_2026_09_10.md) | Multi-Format, Multi-Arch Release Matrix | draft | 2026-09-10 |  |
| [`SPEC_SYSTEM_TOOL_INSTALL_DETAILS_AUTOSCROLL_2026_09_10`](SPEC_SYSTEM_TOOL_INSTALL_DETAILS_AUTOSCROLL_2026_09_10.md) | SPEC: Install-log "Details" panel — auto-scroll, provider-install parity, and brand icons | implemented | 2026-09-10 |  |
| [`SPEC_WINGET_PACKAGE_BOOTSTRAP_2026_09_10`](SPEC_WINGET_PACKAGE_BOOTSTRAP_2026_09_10.md) | WinGet package bootstrap: `AgentMux.AI` | active | 2026-09-10 |  |
| [`SPEC_ARMORY_NAMING_CONSOLIDATION_2026_09_09`](SPEC_ARMORY_NAMING_CONSOLIDATION_2026_09_09.md) | Spec: Armory Naming Consolidation — Bundle vs Memory | active | 2026-09-09 |  |
| [`SPEC_INSTRUCTION_AND_MEMORY_PORTABILITY_2026_09_09`](SPEC_INSTRUCTION_AND_MEMORY_PORTABILITY_2026_09_09.md) | Spec: Instruction and Memory Portability | active | 2026-09-09 |  |
| [`SPEC_AGENT_LAUNCH_NAME_NO_AUTOFILL_2026_09_08`](SPEC_AGENT_LAUNCH_NAME_NO_AUTOFILL_2026_09_08.md) | SPEC: Agent launch name — no autofill, ghost-text placeholder only | implemented | 2026-09-08 |  |
| [`SPEC_CONTINUOUS_SESSION_PERSISTENCE_2026_09_08`](SPEC_CONTINUOUS_SESSION_PERSISTENCE_2026_09_08.md) | SPEC: Continuous session persistence + trustworthy shutdown | proposed | 2026-09-08 |  |
| [`SPEC_CEF_MILESTONE_UPGRADE_148_TO_152_2026_09_07`](SPEC_CEF_MILESTONE_UPGRADE_148_TO_152_2026_09_07.md) | CEF milestone upgrade: 148 (7778) → 152 (7977), all three platforms | active | 2026-09-07 |  |
| [`SPEC_CTRL_SHIFT_SCROLL_ZOOM_ALL_PANES_2026_09_07`](SPEC_CTRL_SHIFT_SCROLL_ZOOM_ALL_PANES_2026_09_07.md) | Spec: Ctrl+Shift+Scroll zooms every pane in the window at once | implemented | 2026-09-07 |  |
| [`SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07`](SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md) | SPEC: Switching in-pane tabs must not repaint the pane header or tab bar | implemented | 2026-09-07 |  |
| [`SPEC_RPC_BINDINGS_CODEGEN_2026_09_07`](SPEC_RPC_BINDINGS_CODEGEN_2026_09_07.md) | SPEC: Generate the Rust ↔ TypeScript RPC bindings from srv | active | 2026-09-07 |  |
| [`SPEC_TERM_PANE_TAB_STRIP_TRAILING_BLUR_2026_09_07`](SPEC_TERM_PANE_TAB_STRIP_TRAILING_BLUR_2026_09_07.md) | SPEC: Frosted-glass backdrop for the terminal pane tab strip | implemented | 2026-09-07 |  |
| [`ARCHITECTURE_NETWORK_CREDENTIAL_MAP_2026_09_06`](ARCHITECTURE_NETWORK_CREDENTIAL_MAP_2026_09_06.md) | Architecture: network credential → route map | living | 2026-09-06 |  |
| [`SPEC_A6_AGENT_PANE_MIRROR_REMOVAL_2026_09_06`](SPEC_A6_AGENT_PANE_MIRROR_REMOVAL_2026_09_06.md) | SPEC: A6 — remove the agent-pane `AgentAtoms` mirror; render from the reducer stores | implemented | 2026-09-06 |  |
| [`SPEC_PROVIDER_CLI_VERSION_UPGRADE_2026_09_06`](SPEC_PROVIDER_CLI_VERSION_UPGRADE_2026_09_06.md) | Provider CLI version upgrade (2026-09-06 drift report) | proposed | 2026-09-06 |  |
| [`SPEC_ACTIVITY_DOCK_TITLE_WIDTH_AND_TAIL_GLYPH_2026_09_05`](SPEC_ACTIVITY_DOCK_TITLE_WIDTH_AND_TAIL_GLYPH_2026_09_05.md) | SPEC — Activity dock: title over-truncates; tail glyph renders wrong near the time | proposed | 2026-09-05 |  |
| [`SPEC_ARMORY_SHARED_PROVIDER_SETUP_2026_09_05`](SPEC_ARMORY_SHARED_PROVIDER_SETUP_2026_09_05.md) | SPEC: Global Memory is the only concept — remove shared provider config, materialize into the provider's file | draft | 2026-09-05 |  |
| [`SPEC_MEMORY_CARRYOVER_LOAD_AND_MANAGE_2026_09_05`](SPEC_MEMORY_CARRYOVER_LOAD_AND_MANAGE_2026_09_05.md) | Memory carry-over: loading and management across the three agent-awareness cases | superseded | 2026-09-05 | replaced by [`SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27`](SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md) |
| [`SPEC_AGENT_LOGIN_FLOW_TIGHTENING_2026_09_04`](SPEC_AGENT_LOGIN_FLOW_TIGHTENING_2026_09_04.md) | SPEC — Tighten the agent-pane login flow: auto-unblock on external bind, "Bind account" button | implemented | 2026-09-04 |  |
| [`SPEC_AGENT_WORKING_STATE_UNIFICATION_2026_09_04`](SPEC_AGENT_WORKING_STATE_UNIFICATION_2026_09_04.md) | Spec: unify the Working/Worked label with the long-running-process axis, and close the two live desync bugs | active | 2026-09-04 |  |
| [`SPEC_ARMORY_PERSONAL_MEMORY_FILE_TILES_2026_09_04`](SPEC_ARMORY_PERSONAL_MEMORY_FILE_TILES_2026_09_04.md) | Spec: Armory → Memory → Personal — file tiles, not a dropdown | implemented | 2026-09-04 |  |
| [`SPEC_SHUTDOWN_COUNTDOWN_MODAL_2026_09_04`](SPEC_SHUTDOWN_COUNTDOWN_MODAL_2026_09_04.md) | A formal shutdown sequence: countdown-confirm modal + splash-style progress | proposed | 2026-09-04 |  |
| [`SPEC_TAB_SWITCH_DECOUPLE_SELECT_FROM_PAINT_2026_09_04`](SPEC_TAB_SWITCH_DECOUPLE_SELECT_FROM_PAINT_2026_09_04.md) | Instant tab-bar selection, decoupled from destination-pane reveal cost (window-level tabs) | implemented | 2026-09-04 |  |
| [`SPEC_TRAY_OPTIONAL_BACKGROUND_SERVICE_2026_09_04`](SPEC_TRAY_OPTIONAL_BACKGROUND_SERVICE_2026_09_04.md) | Spec: optional system-tray + persistent background service, cross-platform | active | 2026-09-04 |  |
| [`SPEC_WINDOW_SNAP_MAXIMIZE_2026_09_04`](SPEC_WINDOW_SNAP_MAXIMIZE_2026_09_04.md) | SPEC — Chrome-style window snap: drag-to-top maximize, border-drag vertical snap | implemented | 2026-09-04 |  |
| [`SPEC_AGENT_WORKING_ROW_TYPOGRAPHY_REFRESH_2026_09_03`](SPEC_AGENT_WORKING_ROW_TYPOGRAPHY_REFRESH_2026_09_03.md) | SPEC: `AgentWorkingRow` typography refresh — drop the accent-color text, match the thinking-text font, go bold | proposed | 2026-09-03 |  |
| [`SPEC_ASK_USER_QUESTION_ACCEPT_RECOMMENDED_BUTTON_2026_09_03`](SPEC_ASK_USER_QUESTION_ACCEPT_RECOMMENDED_BUTTON_2026_09_03.md) | SPEC: "Accept Recommended" button for AskUserQuestion | implemented | 2026-09-03 |  |
| [`SPEC_PEEK_OVERLAY_MOUSE_Y_TRACKING_2026_09_03`](SPEC_PEEK_OVERLAY_MOUSE_Y_TRACKING_2026_09_03.md) | SPEC — Peek overlay: track mouse Y while pinned to the right | proposed | 2026-09-03 |  |
| [`PLAN_LOGIN_CTA_SURFACE_CONSOLIDATION_2026_09_02`](PLAN_LOGIN_CTA_SURFACE_CONSOLIDATION_2026_09_02.md) | Plan — consolidate the agent pane's two (really three) separate login CTAs | implemented | 2026-09-02 |  |
| [`SPEC_ARMORY_PERSONAL_MEMORY_FILTER_AND_SORT_2026_09_02`](SPEC_ARMORY_PERSONAL_MEMORY_FILTER_AND_SORT_2026_09_02.md) | Spec: find/filter and sort for Armory → Memory → Personal | implemented | 2026-09-02 |  |
| [`SPEC_ARMORY_REACTIVE_UPDATES_2026_09_02`](SPEC_ARMORY_REACTIVE_UPDATES_2026_09_02.md) | Spec: reactive updates across the Armory | implemented | 2026-09-02 |  |
| [`SPEC_DEFAULT_TAB_NAME_TAB_N_2026_09_02`](SPEC_DEFAULT_TAB_NAME_TAB_N_2026_09_02.md) | Spec: default tab names — "Tab N", not "tabN" | proposed | 2026-09-02 |  |
| [`SPEC_JEKT_CROSS_CHANNEL_TRUST_2026_09_02`](SPEC_JEKT_CROSS_CHANNEL_TRUST_2026_09_02.md) | SPEC: Cross-channel jekt trust — closing the last unverifiable same-machine tier | active | 2026-09-02 |  |
| [`SPEC_MEMORY_RPC_HANDLERS_BLANK_WORKDIR_2026_09_02`](SPEC_MEMORY_RPC_HANDLERS_BLANK_WORKDIR_2026_09_02.md) | Spec: fix agent:memory:{list,read_file,write_file,revert} for a blank working_directory | proposed | 2026-09-02 |  |
| [`SPEC_MUXSPECT_CROSS_TIER_INSTANCE_INSPECTION_2026_09_02`](SPEC_MUXSPECT_CROSS_TIER_INSTANCE_INSPECTION_2026_09_02.md) | muxspect Phase 2: cross-tier instance inspection (same-host channels + LAN) | active | 2026-09-02 |  |
| [`SPIKE_OPENROUTER_ORI_HARNESS_2026_09_02`](SPIKE_OPENROUTER_ORI_HARNESS_2026_09_02.md) | Spike: OpenRouter's Ori harness — does it change our integration story? | proposed | 2026-09-02 |  |
| [`PLAN_DOCS_CLEANUP_EXECUTION_2026_09_01`](PLAN_DOCS_CLEANUP_EXECUTION_2026_09_01.md) | Docs cleanup — execution plan | implemented | 2026-09-01 |  |
| [`SPEC_AGENT_WORKING_ROW_ABOVE_COMPOSER_2026_09_01`](SPEC_AGENT_WORKING_ROW_ABOVE_COMPOSER_2026_09_01.md) | Working row: stand down on promotion, and sit above the composer | implemented | 2026-09-01 | replaces [`SPEC_AGENT_WORKING_ROW_SCROLLBAR_GAP_2026_08_06`](SPEC_AGENT_WORKING_ROW_SCROLLBAR_GAP_2026_08_06.md) |
| [`SPEC_ARMORY_DROP_HOST_CLI_CONFIG_BLOCK_2026_09_01`](SPEC_ARMORY_DROP_HOST_CLI_CONFIG_BLOCK_2026_09_01.md) | Spec: Drop the "Claude Code — host CLI config" block from Armory Global Memory | proposed | 2026-09-01 |  |
| [`SPEC_ARMORY_PERSONAL_MEMORY_AGENT_BLOCKS_2026_09_01`](SPEC_ARMORY_PERSONAL_MEMORY_AGENT_BLOCKS_2026_09_01.md) | Spec: Armory → Memory → Personal — browse by agent block, not a dropdown | implemented | 2026-09-01 |  |
| [`SPEC_BROWSER_PANE_CAMERA_ACCESS_2026_09_01`](SPEC_BROWSER_PANE_CAMERA_ACCESS_2026_09_01.md) | Browser pane — camera (getUserMedia video) access | implemented | 2026-09-01 |  |
| [`SPEC_FIX_PERSONAL_MEMORY_EMPTY_WORKDIR_2026_09_01`](SPEC_FIX_PERSONAL_MEMORY_EMPTY_WORKDIR_2026_09_01.md) | Spec: Personal Memory is empty for any agent with a blank `working_directory` | proposed | 2026-09-01 |  |
| [`SPEC_COMPOSER_STRIP_DROP_CENTER_STATS_2026_08_31`](SPEC_COMPOSER_STRIP_DROP_CENTER_STATS_2026_08_31.md) | Spec: Drop the composer strip's centered token/elapsed stats | proposed | 2026-08-31 |  |
| [`SPEC_CONTENT_RESIZE_CONTRACT_2026_08_31`](SPEC_CONTENT_RESIZE_CONTRACT_2026_08_31.md) | SPEC: A single content-resize contract for the agent pane | active | 2026-08-31 |  |
| [`SPEC_HEADLESS_TRANSIENT_RETRY_2026_08_31`](SPEC_HEADLESS_TRANSIENT_RETRY_2026_08_31.md) | Transient-failure retry for turns with no rendered pane | active | 2026-08-31 |  |
| [`SPEC_ISOLATE_HOST_CLAUDE_MD_2026_08_31`](SPEC_ISOLATE_HOST_CLAUDE_MD_2026_08_31.md) | Spec: Stop the isolated Claude Code config dir from falling back to the host's `~/.claude/CLAUDE.md` | implemented | 2026-08-31 |  |
| [`SPEC_TAB_WINDOW_RENDER_ARCHITECTURE_2026_08_31`](SPEC_TAB_WINDOW_RENDER_ARCHITECTURE_2026_08_31.md) | Tab / window render architecture — coherent-frame design | proposed | 2026-08-31 |  |
| [`SPEC_TERMINAL_SCROLL_SENSITIVITY_SETTING_2026_08_31`](SPEC_TERMINAL_SCROLL_SENSITIVITY_SETTING_2026_08_31.md) | SPEC — Terminal scroll wheel sensitivity setting | proposed | 2026-08-31 |  |
| [`SPEC_AGENT_UNRESTRICTED_CAPTURE_WITH_ACCOUNTABILITY_2026_08_30`](SPEC_AGENT_UNRESTRICTED_CAPTURE_WITH_ACCOUNTABILITY_2026_08_30.md) | SPEC: Safe unrestricted screen capture for agents | active | 2026-08-30 |  |
| [`SPEC_ARMORY_MEMORY_TAB_MERGE_2026_08_30`](SPEC_ARMORY_MEMORY_TAB_MERGE_2026_08_30.md) | Spec: Armory rail — merge "Global Memory" + "Personal Memory" into one "Memory" tab | implemented | 2026-08-30 |  |
| [`SPEC_STATUSBAR_TOKEN_PANEL_BY_AGENT_2026_08_30`](SPEC_STATUSBAR_TOKEN_PANEL_BY_AGENT_2026_08_30.md) | Spec: Token stats panel — break out by agent + value-add details | implemented | 2026-08-30 |  |
| [`SPEC_AGENT_PANE_FIRST_OVERFLOW_SCROLL_PIN_FIX_2026_08_29`](SPEC_AGENT_PANE_FIRST_OVERFLOW_SCROLL_PIN_FIX_2026_08_29.md) | Spec: force stick-to-bottom on an agent pane's first-ever overflow | implemented | 2026-08-29 |  |
| [`SPEC_DEPENDENCY_UPGRADE_PROCESS_2026_08_27`](SPEC_DEPENDENCY_UPGRADE_PROCESS_2026_08_27.md) | SPEC — A repeatable process for Claude model catalog + CLI version upgrades | proposed | 2026-08-27 |  |
| [`SPEC_COMPOSER_STRIP_ROW_BASED_LAYOUT_2026_08_26`](SPEC_COMPOSER_STRIP_ROW_BASED_LAYOUT_2026_08_26.md) | SPEC: Composer Strip — Row-Based Layout (Rev 7) | proposed | 2026-08-26 |  |
| [`SPEC_RESIZE_DEFAULT_FLIP_AND_WINDOW_EDGE_SHIFT_2026_08_26`](SPEC_RESIZE_DEFAULT_FLIP_AND_WINDOW_EDGE_SHIFT_2026_08_26.md) | SPEC: Resize refinements — flip group/direct defaults, and Shift+window-resize feeding only the edge panes | implemented | 2026-08-26 |  |
| [`SPEC_AGENT_PANE_PROGRESS_BAR_OVERLAY_NO_GAP_2026_08_25`](SPEC_AGENT_PANE_PROGRESS_BAR_OVERLAY_NO_GAP_2026_08_25.md) | SPEC — Agent pane: remove the reserved-space gap above the tab strip; progress bar overlays instead | draft | 2026-08-25 |  |
| [`SPEC_ASK_USER_QUESTION_PANEL_SCROLL_2026_08_25`](SPEC_ASK_USER_QUESTION_PANEL_SCROLL_2026_08_25.md) | SPEC: Scrolling for the AskUserQuestion panel | implemented | 2026-08-25 |  |
| [`SPEC_BLOCK_AMBIENT_HOME_DIR_IDENTITY_BINDING_2026_08_25`](SPEC_BLOCK_AMBIENT_HOME_DIR_IDENTITY_BINDING_2026_08_25.md) | SPEC: Block identity bindings from resolving to a provider's ambient home dir | implemented | 2026-08-25 |  |
| [`SPEC_DEFAULT_WIDGETS_REORDER_2026_08_25`](SPEC_DEFAULT_WIDGETS_REORDER_2026_08_25.md) | SPEC: Default fresh-start widgets — Agent, Swarm, Armory, Sysinfo | proposed | 2026-08-25 |  |
| [`SPEC_REMOVE_AGENT_UNRESPONSIVE_DETECTION_2026_08_25`](SPEC_REMOVE_AGENT_UNRESPONSIVE_DETECTION_2026_08_25.md) | SPEC: Agent-pane status cleanup — remove "unresponsive" detection, consolidate Reconnecting/Compacting/Working | implemented | 2026-08-25 |  |
| [`SPEC_SPLASH_SCREEN_BORDER_2026_08_25`](SPEC_SPLASH_SCREEN_BORDER_2026_08_25.md) | SPEC — Splash screen: add a darkened 2px border, across all 3 platforms | draft | 2026-08-25 |  |
| [`SPEC_TAB_CLOSE_BUTTON_SELECT_FLASH_2026_08_25`](SPEC_TAB_CLOSE_BUTTON_SELECT_FLASH_2026_08_25.md) | Tab close (X) button — spurious select flash | implemented | 2026-08-25 |  |
| [`SPEC_TRANSCRIPT_NODE_HOVER_PEEK_ALL_KINDS_2026_08_25`](SPEC_TRANSCRIPT_NODE_HOVER_PEEK_ALL_KINDS_2026_08_25.md) | Spec: hover-to-peek on EVERY transcript node kind, 50ms delay | implemented | 2026-08-25 |  |
| [`SPEC_AGENT_APP_API_WINDOW_CONTROL_ROBUSTNESS_2026_08_24`](SPEC_AGENT_APP_API_WINDOW_CONTROL_ROBUSTNESS_2026_08_24.md) | SPEC: Robust cross-instance window discovery, capture, and naming | draft | 2026-08-24 |  |
| [`SPEC_COMPOSER_STRIP_DYNAMIC_BALANCE_2026_08_24`](SPEC_COMPOSER_STRIP_DYNAMIC_BALANCE_2026_08_24.md) | SPEC: Composer strip — dynamic left/right slot pooling | implemented | 2026-08-24 | replaces [`SPEC_COMPOSER_STRIP_LEFT_RIGHT_BALANCE_2026_08_24`](SPEC_COMPOSER_STRIP_LEFT_RIGHT_BALANCE_2026_08_24.md) |
| [`SPEC_COMPOSER_STRIP_LEFT_RIGHT_BALANCE_2026_08_24`](SPEC_COMPOSER_STRIP_LEFT_RIGHT_BALANCE_2026_08_24.md) | SPEC: Composer strip — balance misc elements across left/right zones | superseded | 2026-08-24 | replaced by [`SPEC_COMPOSER_STRIP_DYNAMIC_BALANCE_2026_08_24`](SPEC_COMPOSER_STRIP_DYNAMIC_BALANCE_2026_08_24.md) |
| [`SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24`](SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md) | SPEC: Global Memory "system" tier — an AgentMux-controlled, highest-priority entry | implemented | 2026-08-24 |  |
| [`SPEC_MACOS_DMG_PER_BUILD_CHANNEL_2026_08_24`](SPEC_MACOS_DMG_PER_BUILD_CHANNEL_2026_08_24.md) | SPEC: macOS DMG Per-Build Channel Isolation | implemented | 2026-08-24 |  |
| [`SPEC_PROVIDER_AWARE_STARTUP_INSTRUCTIONS_2026_08_24`](SPEC_PROVIDER_AWARE_STARTUP_INSTRUCTIONS_2026_08_24.md) | SPEC: Provider-aware startup instructions filename + visibility in Global Memory | implemented | 2026-08-24 |  |
| [`SPEC_RESPONSIVE_TAB_BAR_TOP_POSITION_2026_08_24`](SPEC_RESPONSIVE_TAB_BAR_TOP_POSITION_2026_08_24.md) | SPEC: Move the narrow-width responsive tab bar to the top (from the bottom) | implemented | 2026-08-24 |  |
| [`SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24`](SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24.md) | SPEC: Surface `~/.claude/CLAUDE.md` (read-only) in Global Memory | implemented | 2026-08-24 |  |
| [`SPEC_SYSTEM_TOOLCHAIN_INSTALLER_2026_08_24`](SPEC_SYSTEM_TOOLCHAIN_INSTALLER_2026_08_24.md) | SPEC: One-click system-toolchain installer (git, Node/npm, and friends) across Windows/macOS/Linux | implemented | 2026-08-24 |  |
| [`SPEC_ACTIVITY_DOCK_REFRESH_COALESCING_2026_08_23`](SPEC_ACTIVITY_DOCK_REFRESH_COALESCING_2026_08_23.md) | Activity Dock: coalesce event-triggered refreshes on pane reopen | implemented | 2026-08-23 |  |
| [`SPEC_LINUX_SANDBOX_APPARMOR_USERNS_2026_08_23`](SPEC_LINUX_SANDBOX_APPARMOR_USERNS_2026_08_23.md) | SPEC: Linux Sandbox — Recover From AppArmor's Unprivileged-Userns Restriction | draft | 2026-08-23 |  |
| [`SPEC_NIGHTLY_RELEASE_CHANNEL_2026_08_23`](SPEC_NIGHTLY_RELEASE_CHANNEL_2026_08_23.md) | Nightly Release Automation — Auto-Publish the Latest Pending Version Bump | draft | 2026-08-23 |  |
| [`SPEC_AGENT_NAMING_AND_ADDRESSING_HOST_LAN_WAN_2026_08_22`](SPEC_AGENT_NAMING_AND_ADDRESSING_HOST_LAN_WAN_2026_08_22.md) | SPEC: Agent display naming & addressing across host, LAN, and WAN | draft | 2026-08-22 |  |
| [`SPEC_AGENT_PICKER_TEMPLATE_SECTION_CLEANUP_2026_08_22`](SPEC_AGENT_PICKER_TEMPLATE_SECTION_CLEANUP_2026_08_22.md) | Spec: "New Agent" heading + harness-only icons in the template section | draft | 2026-08-22 |  |
| [`SPEC_ARMORY_MEMORY_GLOBAL_PERSONAL_RENAME_2026_08_22`](SPEC_ARMORY_MEMORY_GLOBAL_PERSONAL_RENAME_2026_08_22.md) | Spec: Armory rail — "Global Memory" / "Personal Memory" rename + reposition | implemented | 2026-08-22 |  |
| [`SPEC_BROWSER_PANE_BOOKMARKS_AND_GO_ICON_2026_08_22`](SPEC_BROWSER_PANE_BOOKMARKS_AND_GO_ICON_2026_08_22.md) | SPEC — Browser pane: bookmarks (design exploration) + Go-button icon (quick tweak) | implemented | 2026-08-22 |  |
| [`SPEC_CLAUDE_MD_OWNERSHIP_PROTECTION_2026_08_22`](SPEC_CLAUDE_MD_OWNERSHIP_PROTECTION_2026_08_22.md) | Spec: protect a pre-existing project `CLAUDE.md` from AgentMux's overwrite | implemented | 2026-08-22 |  |
| [`SPEC_DOCS_CLEANUP_AUDIT_2026_08_22`](SPEC_DOCS_CLEANUP_AUDIT_2026_08_22.md) | SPEC — Docs cleanup audit: what's stale, duplicated, or mis-shelved | proposed | 2026-08-22 |  |
| [`SPEC_EDITOR_MARKDOWN_PREVIEW_SCROLLBAR_ALIGNMENT_2026_08_22`](SPEC_EDITOR_MARKDOWN_PREVIEW_SCROLLBAR_ALIGNMENT_2026_08_22.md) | SPEC: Editor pane — align markdown preview's scrollbar with source mode | implemented | 2026-08-22 |  |
| [`SPEC_FLEET_BROADCAST_CROSS_TIER_TARGETING_2026_08_22`](SPEC_FLEET_BROADCAST_CROSS_TIER_TARGETING_2026_08_22.md) | SPEC: `FleetBroadcast` reaches cross-channel/LAN/WAN targets | implemented | 2026-08-22 |  |
| [`SPEC_FLEET_BULK_STOP_CROSS_CHANNEL_2026_08_22`](SPEC_FLEET_BULK_STOP_CROSS_CHANNEL_2026_08_22.md) | SPEC: `FleetBulkStop` reaches cross-channel targets; LAN/WAN deliberately deferred | implemented | 2026-08-22 |  |
| [`SPEC_JEKT_TRANSCRIPT_REQUEST_TIER_RULES_2026_08_22`](SPEC_JEKT_TRANSCRIPT_REQUEST_TIER_RULES_2026_08_22.md) | SPEC: `transcript_request` jekt tier rules — repo-owner confirmation | implemented | 2026-08-22 |  |
| [`SPEC_MUXLOG_SWARM_DISPATCH_VERDICT_2026_08_22`](SPEC_MUXLOG_SWARM_DISPATCH_VERDICT_2026_08_22.md) | SPEC: `muxlog swarm -d/--dispatch` — a correlated dispatch-lifecycle verdict | implemented | 2026-08-22 |  |
| [`SPEC_MUXSPECT_CROSS_INSTANCE_FIND_2026_08_22`](SPEC_MUXSPECT_CROSS_INSTANCE_FIND_2026_08_22.md) | SPEC: `muxspect find` — cross-instance block/agent lookup | implemented | 2026-08-22 |  |
| [`SPEC_MUXSPECT_PHASE_B_POLICY_AND_TIER_ENFORCEMENT_2026_08_22`](SPEC_MUXSPECT_PHASE_B_POLICY_AND_TIER_ENFORCEMENT_2026_08_22.md) | SPEC: `muxspect` Phase B — policy infrastructure + jekt tier enforcement | implemented | 2026-08-22 |  |
| [`SPEC_MUXSPECT_PHASE_C_WAN_TIER_ENFORCEMENT_2026_08_22`](SPEC_MUXSPECT_PHASE_C_WAN_TIER_ENFORCEMENT_2026_08_22.md) | SPEC: `muxspect` Phase C — WAN tier enforcement | implemented | 2026-08-22 |  |
| [`SPEC_MUXSPECT_SRV_VERSION_HEADER_2026_08_22`](SPEC_MUXSPECT_SRV_VERSION_HEADER_2026_08_22.md) | SPEC: `x-agentmux-srv-version` response header | implemented | 2026-08-22 |  |
| [`SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22`](SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22.md) | Pane block-stack mount flicker — root causes + reveal-gate generalization | implemented | 2026-08-22 |  |
| [`SPEC_PR_TITLE_AGENT_HOST_PREFIX_2026_08_22`](SPEC_PR_TITLE_AGENT_HOST_PREFIX_2026_08_22.md) | SPEC: PR title `Agent@host` prefix for shared-identity agents | implemented | 2026-08-22 |  |
| [`SPEC_SETTINGS_MESSAGING_BRIDGES_SECTION_2026_08_22`](SPEC_SETTINGS_MESSAGING_BRIDGES_SECTION_2026_08_22.md) | SPEC — Settings: new "Integrations" section (Discord / Telegram / Slack / WhatsApp bridges) | draft | 2026-08-22 |  |
| [`SPEC_STATUS_BAR_POPOVER_DOUBLE_ZOOM_OFFSET_2026_08_22`](SPEC_STATUS_BAR_POPOVER_DOUBLE_ZOOM_OFFSET_2026_08_22.md) | SPEC — Status bar popovers render offset (and undersized) under Chrome zoom | resolved | 2026-08-22 |  |
| [`SPEC_SUBAGENT_WATCHER_IDENTITY_BOUND_CONFIG_DIR_2026_08_22`](SPEC_SUBAGENT_WATCHER_IDENTITY_BOUND_CONFIG_DIR_2026_08_22.md) | SPEC: subagent_watcher watches the identity-bound Claude config dir, not a stale spawn-time snapshot | implemented | 2026-08-22 |  |
| [`SPEC_AGENT_GENERIC_PANE_OPEN_TOOL_2026_08_21`](SPEC_AGENT_GENERIC_PANE_OPEN_TOOL_2026_08_21.md) | Spec: `OpenPane` — a general-purpose, agent-facing "open any pane" MCP tool | proposed | 2026-08-21 |  |
| [`SPEC_AGENT_PANE_CROSS_CHANNEL_LAN_WAN_SYNC_2026_08_21`](SPEC_AGENT_PANE_CROSS_CHANNEL_LAN_WAN_SYNC_2026_08_21.md) | SPEC: Cross-channel / LAN / WAN agent pane sync (mirrored panes) | draft | 2026-08-21 |  |
| [`SPEC_AGENT_QUICK_FORK_NEW_TAB_2026_08_21`](SPEC_AGENT_QUICK_FORK_NEW_TAB_2026_08_21.md) | SPEC: Quick-fork an agent into a new pane-stack tab (hot clone, full identity) | implemented | 2026-08-21 |  |
| [`SPEC_AGENT_WORKING_ROW_TOOL_BURST_REVEAL_INTERRUPT_2026_08_21`](SPEC_AGENT_WORKING_ROW_TOOL_BURST_REVEAL_INTERRUPT_2026_08_21.md) | SPEC: Tool-call bursts restart the agent-pane "Working…" row's type-out reveal | proposed | 2026-08-21 |  |
| [`SPEC_MUXSPECT_CROSS_TIER_CONVERSATION_VISIBILITY_2026_08_21`](SPEC_MUXSPECT_CROSS_TIER_CONVERSATION_VISIBILITY_2026_08_21.md) | Spec: Cross-tier conversation visibility for `muxspect` (host / cross-channel / LAN / WAN) | active | 2026-08-21 |  |
| [`SPEC_MUXSPECT_VERIFY_SENDER_2026_08_21`](SPEC_MUXSPECT_VERIFY_SENDER_2026_08_21.md) | Spec: `muxspect verify-sender` — fast JEKT-sender liveness lookup | implemented | 2026-08-21 |  |
| [`SPEC_ASK_USER_QUESTION_TIMEOUT_KEYBOARD_PAUSE_2026_08_20`](SPEC_ASK_USER_QUESTION_TIMEOUT_KEYBOARD_PAUSE_2026_08_20.md) | SPEC: Keyboard-driven pause for the AskUserQuestion auto-timeout countdown | proposed | 2026-08-20 |  |
| [`SPEC_BACKGROUND_TASK_DASHBOARD_INTELLIGENCE_2026_08_20`](SPEC_BACKGROUND_TASK_DASHBOARD_INTELLIGENCE_2026_08_20.md) | Spec: Intelligent Long-Running-Task Dashboard (Phase C) | implemented | 2026-08-20 |  |
| [`SPEC_BACKGROUND_TASK_PID_CAPTURE_2026_08_20`](SPEC_BACKGROUND_TASK_PID_CAPTURE_2026_08_20.md) | Spec: Background Task PID Capture (Phase A) | implemented | 2026-08-20 |  |
| [`SPEC_BACKGROUND_TASK_TEARDOWN_SURVIVAL_2026_08_20`](SPEC_BACKGROUND_TASK_TEARDOWN_SURVIVAL_2026_08_20.md) | Spec: Background Task Teardown Survival (Phase B) | implemented | 2026-08-20 |  |
| [`SPEC_FOREGROUND_BACKGROUND_PROCESS_ABSTRACTION_2026_08_20`](SPEC_FOREGROUND_BACKGROUND_PROCESS_ABSTRACTION_2026_08_20.md) | Spec: Foreground/Background Process Abstraction for Agent-Run Commands | proposed | 2026-08-20 |  |
| [`SPEC_MULTI_AGENT_FLEET_CONTROL_2026_08_20`](SPEC_MULTI_AGENT_FLEET_CONTROL_2026_08_20.md) | SPEC: Multi-Agent Fleet Control — Select, Broadcast, and Bulk-Act on Many Agents at Once | implemented | 2026-08-20 |  |
| [`SPEC_WIDGET_BAR_HOVER_CLICK_PREMATURE_CLOSE_2026_08_20`](SPEC_WIDGET_BAR_HOVER_CLICK_PREMATURE_CLOSE_2026_08_20.md) | SPEC: Widget bar "More" / pinned-parent flyout closes on its first click when hover already opened it | proposed | 2026-08-20 |  |
| [`ARCHITECTURE_ARMORY_FOUNDATION_CONSOLIDATION_2026_08_19`](ARCHITECTURE_ARMORY_FOUNDATION_CONSOLIDATION_2026_08_19.md) | Architecture: Armory/Stash Foundation Consolidation (North Star) | proposed | 2026-08-19 |  |
| [`SPEC_MEMORY_VERSION_CONTROL_AND_ARMORY_AUDIT_2026_08_19`](SPEC_MEMORY_VERSION_CONTROL_AND_ARMORY_AUDIT_2026_08_19.md) | Spec: Native Memory Version Control — Single Source of Truth, Two Views (Stash + Armory) | implemented | 2026-08-19 |  |
| [`SPEC_SETTINGS_AUDIT_GOOD_PICKINGS_2026_08_19`](SPEC_SETTINGS_AUDIT_GOOD_PICKINGS_2026_08_19.md) | SPEC — Settings pane audit: ranked candidates for new sections/controls | draft | 2026-08-19 |  |
| [`SPEC_SETTINGS_ISOLATED_BY_CHANNEL_2026_08_19`](SPEC_SETTINGS_ISOLATED_BY_CHANNEL_2026_08_19.md) | Spec: Make `settings.json` isolated-by-default for every non-`stable` channel | implemented | 2026-08-19 |  |
| [`SPEC_SETTINGS_RECORDING_INPUT_SECTION_2026_08_19`](SPEC_SETTINGS_RECORDING_INPUT_SECTION_2026_08_19.md) | SPEC — Settings: new "Recording / Input" section (mic setup, engine config, test-your-mic) | implemented | 2026-08-19 |  |
| [`SPEC_SWARM_DISPATCH_ATTRIBUTION_AND_LIFECYCLE_2026_08_19`](SPEC_SWARM_DISPATCH_ATTRIBUTION_AND_LIFECYCLE_2026_08_19.md) | SPEC: Robust dispatch attribution + formalized session lifecycle for Swarm | implemented | 2026-08-19 |  |
| [`SPEC_AGENT_TURN_PHASE_TIMELINE_LOGGING_2026_08_18`](SPEC_AGENT_TURN_PHASE_TIMELINE_LOGGING_2026_08_18.md) | SPEC: Agent turn-phase timeline — unified, replayable phase-history logging + `muxlog phases` | implemented | 2026-08-18 |  |
| [`SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18`](SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18.md) | SPEC: Agent UI Automation (Click + Screenshot) as a First-Class MuxAPI Capability | none | 2026-08-18 |  |
| [`CHECKLIST_AGENT_DATA_SCOPE_ROUTING_2026_08_17`](CHECKLIST_AGENT_DATA_SCOPE_ROUTING_2026_08_17.md) | PR Checklist: Agent Credential / Definition / Portable-Config / History Routing | living | 2026-08-17 |  |
| [`PLAN_MACOS_CLAUDE_KEYCHAIN_CREDENTIAL_ISOLATION_2026_08_17`](PLAN_MACOS_CLAUDE_KEYCHAIN_CREDENTIAL_ISOLATION_2026_08_17.md) | Plan — enforce the same per-agent Claude auth isolation on macOS that already holds on Windows | proposed | 2026-08-17 |  |
| [`SPEC_AGENT_PICKER_FILTER_SEARCH_2026_08_17`](SPEC_AGENT_PICKER_FILTER_SEARCH_2026_08_17.md) | SPEC: Filter/search box atop the AgentPicker | implemented | 2026-08-17 |  |
| [`SPEC_AMBIENT_PANE_TITLE_OVERALL_GOAL_TRACKING_2026_08_17`](SPEC_AMBIENT_PANE_TITLE_OVERALL_GOAL_TRACKING_2026_08_17.md) | SPEC: Pane title tracks the session's overall goal, not the latest micro-step | implemented | 2026-08-17 |  |
| [`SPEC_ASK_USER_QUESTION_HISTORY_STYLING_2026_08_17`](SPEC_ASK_USER_QUESTION_HISTORY_STYLING_2026_08_17.md) | SPEC: Answered questions render as user input + inverted user-input surface | implemented | 2026-08-17 |  |
| [`SPEC_BROWSER_PANE_LOADING_INDICATOR_FLICKER_2026_08_17`](SPEC_BROWSER_PANE_LOADING_INDICATOR_FLICKER_2026_08_17.md) | SPEC — Browser pane: stop the loading-brain flicker / page-hide flashing | implemented | 2026-08-17 |  |
| [`SPEC_BUNDLE_AS_CONTAINER_V2_2026_08_17`](SPEC_BUNDLE_AS_CONTAINER_V2_2026_08_17.md) | SPEC: Bundle-as-container v2 (GH issue #2024, item 3) | none | 2026-08-17 |  |
| [`SPEC_IDENTITY_STORE_SPLIT_2026_08_17`](SPEC_IDENTITY_STORE_SPLIT_2026_08_17.md) | SPEC: Split the multi-concern shared store — permanent global identity data vs. explicitly-disposable Armory test accounts | active | 2026-08-17 |  |
| [`SPEC_JEKT_SENSITIVE_TIER_VERIFIED_SENDER_NO_STOP_2026_08_17`](SPEC_JEKT_SENSITIVE_TIER_VERIFIED_SENDER_NO_STOP_2026_08_17.md) | SPEC: TIER=sensitive no longer STOPs work for a cryptographically verified sender | implemented | 2026-08-17 |  |
| [`SPEC_SHIFT_DRAG_GROUP_RESIZE_DIRECTION_FIX_2026_08_17`](SPEC_SHIFT_DRAG_GROUP_RESIZE_DIRECTION_FIX_2026_08_17.md) | SPEC: Shift+drag group resize — fix borders that move opposite the drag direction | implemented | 2026-08-17 |  |
| [`SPEC_STATUS_BAR_POPOVER_AIRSPACE_CLIP_2026_08_17`](SPEC_STATUS_BAR_POPOVER_AIRSPACE_CLIP_2026_08_17.md) | SPEC — Status bar popovers: fix native browser-pane airspace occlusion | draft | 2026-08-17 |  |
| [`REPORT_JEKT_SIGNING_KEY_INJECTION_GAP_2026_08_16`](REPORT_JEKT_SIGNING_KEY_INJECTION_GAP_2026_08_16.md) | Jekt Signing-Key Injection Gap — Normal-Launch Agents Never Got a Verified Identity | analysis | 2026-08-16 |  |
| [`SPEC_CI_COMPLETION_NOTIFICATIONS_2026_08_16`](SPEC_CI_COMPLETION_NOTIFICATIONS_2026_08_16.md) | SPEC: jekt notification when a PR's CI run completes (pass or fail) | implemented | 2026-08-16 |  |
| [`SPEC_BROWSER_PANE_CLICK_DISMISSES_MENUS_2026_08_15`](SPEC_BROWSER_PANE_CLICK_DISMISSES_MENUS_2026_08_15.md) | SPEC — Browser pane: clicking inside it should dismiss open menus/popovers | draft | 2026-08-15 |  |
| [`SPEC_BROWSER_PANE_UNIFIED_CONTEXT_MENU_2026_08_15`](SPEC_BROWSER_PANE_UNIFIED_CONTEXT_MENU_2026_08_15.md) | SPEC — Browser pane: replace Chromium's native right-click menu with the app's own | implemented | 2026-08-15 |  |
| [`SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15`](SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15.md) | SPEC: LAN-tier Ed25519 jekt signing | implemented | 2026-08-15 |  |
| [`SPEC_JEKT_SENSITIVE_TIER_NARROWING_2026_08_15`](SPEC_JEKT_SENSITIVE_TIER_NARROWING_2026_08_15.md) | SPEC: Narrow TIER=sensitive to real red flags only | implemented | 2026-08-15 |  |
| [`SPEC_MUXBUS_CLOUD_RELAYED_LOGIN_CALLBACK_2026_08_15`](SPEC_MUXBUS_CLOUD_RELAYED_LOGIN_CALLBACK_2026_08_15.md) | SPEC: MuxBus cloud-relayed login callback (no loopback listener) | proposed | 2026-08-15 |  |
| [`ARCHITECTURE_MANDATORY_ABF_RETHINK_2026_08_14`](ARCHITECTURE_MANDATORY_ABF_RETHINK_2026_08_14.md) | Architecture rethink: making ABF mandatory ("every agent must have an ABF") | active | 2026-08-14 |  |
| [`SPEC_COMPOSER_STRIP_CENTERED_SMART_SPLIT_2026_08_14`](SPEC_COMPOSER_STRIP_CENTERED_SMART_SPLIT_2026_08_14.md) | SPEC — Composer strip: stable width + deliberate edge-split tiers | implemented | 2026-08-14 |  |
| [`SPEC_FLEETWIDE_CRASH_HANG_FORENSICS_2026_08_14`](SPEC_FLEETWIDE_CRASH_HANG_FORENSICS_2026_08_14.md) | SPEC: Fleet-wide crash & hang forensic logging — implementation plan | proposed | 2026-08-14 |  |
| [`SPEC_HOST_UI_THREAD_HANG_WATCHDOG_2026_08_14`](SPEC_HOST_UI_THREAD_HANG_WATCHDOG_2026_08_14.md) | SPEC: Host UI-thread hang detection, forensic dump, and auto-recovery | active | 2026-08-14 |  |
| [`SPEC_JEKT_REAGENT_TRUST_RELAXATION_2026_08_14`](SPEC_JEKT_REAGENT_TRUST_RELAXATION_2026_08_14.md) | SPEC — Relax TIER=sensitive for cryptographically-verified WAN jekts | historical | 2026-08-14 |  |
| [`PLAN_WINDOWS_CI_SUBPROCESS_IO_FLAKE_FIX_2026_08_13`](PLAN_WINDOWS_CI_SUBPROCESS_IO_FLAKE_FIX_2026_08_13.md) | Plan — fix the recurring `create_no_window_flag_set` flake on Windows nightly CI | active | 2026-08-13 |  |
| [`SPEC_JEKT_TRUST_LAYER_COMPLETION_2026_08_13`](SPEC_JEKT_TRUST_LAYER_COMPLETION_2026_08_13.md) | Spec: Completing the jekt sender-trust layer (host-tier signing + WAN binding enforcement) | implemented | 2026-08-13 |  |
| [`SPEC_SESSION_RESTORE_AND_SAVED_LAYOUTS_2026_08_13`](SPEC_SESSION_RESTORE_AND_SAVED_LAYOUTS_2026_08_13.md) | Spec: Restore-on-relaunch + named, reloadable "Layouts" | active | 2026-08-13 |  |
| [`SPEC_TAB_COLOR_DESATURATION_2026_08_13`](SPEC_TAB_COLOR_DESATURATION_2026_08_13.md) | Spec: Desaturate tab colors, keep agent pane border colors as-is | implemented | 2026-08-13 |  |
| [`SPEC_WEBSEARCH_CARD_FULL_CONTENT_AND_STYLING_2026_08_13`](SPEC_WEBSEARCH_CARD_FULL_CONTENT_AND_STYLING_2026_08_13.md) | Spec: WebSearch tool-card — full (unclamped) content + styling fixes | proposed | 2026-08-13 |  |
| [`SPEC_DIVIDER_PILL_RULE_MISALIGNMENT_2026_08_12`](SPEC_DIVIDER_PILL_RULE_MISALIGNMENT_2026_08_12.md) | SPEC: Divider-Pill Rule Misalignment Fix | implemented | 2026-08-12 |  |
| [`SPEC_PANE_TAB_STRIP_CHROME_ZOOM_AND_SCROLL_CLEARANCE_2026_08_12`](SPEC_PANE_TAB_STRIP_CHROME_ZOOM_AND_SCROLL_CLEARANCE_2026_08_12.md) | SPEC: Bind the pane tab strip to its own pane's zoom, and fix top scroll-clearance for short agent conversations | implemented | 2026-08-12 |  |
| [`SPEC_PANE_TAB_STRIP_TRAILING_BLUR_2026_08_12`](SPEC_PANE_TAB_STRIP_TRAILING_BLUR_2026_08_12.md) | SPEC: Frosted-glass backdrop for the agent pane tab strip's trailing space | implemented | 2026-08-12 |  |
| [`SPEC_SECTIONED_PANE_DYNAMIC_TITLE_2026_08_12`](SPEC_SECTIONED_PANE_DYNAMIC_TITLE_2026_08_12.md) | SPEC: Dynamic pane titles for rail/section panes (Armory, Warden, Settings) | draft | 2026-08-12 |  |
| [`SPEC_WIDGET_BAR_PARENT_SUBMENUS_2026_08_12`](SPEC_WIDGET_BAR_PARENT_SUBMENUS_2026_08_12.md) | SPEC: Widget bar parent widgets (grouped submenus) | implemented | 2026-08-12 |  |
| [`SPEC_ABF_V0_2_PROVIDER_AWARE_COMPONENTS_AND_NATIVE_MEMORY_2026_08_10`](SPEC_ABF_V0_2_PROVIDER_AWARE_COMPONENTS_AND_NATIVE_MEMORY_2026_08_10.md) | Spec: ABF v0.2 — Provider-Aware Components + Native Memory | active | 2026-08-10 |  |
| [`SPEC_AGENT_PANE_PROGRESS_BAR_ABOVE_TAB_STRIP_2026_08_10`](SPEC_AGENT_PANE_PROGRESS_BAR_ABOVE_TAB_STRIP_2026_08_10.md) | SPEC: Move the agent pane's marching-ants progress bar above the tab strip | implemented | 2026-08-10 |  |
| [`SPEC_AGENT_PANE_TAB_STRIP_OVERLAY_2026_08_10`](SPEC_AGENT_PANE_TAB_STRIP_OVERLAY_2026_08_10.md) | SPEC: Agent pane tab strip floats over the conversation, doesn't reserve a row | implemented | 2026-08-10 |  |
| [`SPEC_ASK_USER_QUESTION_TIMEOUT_HOVER_PAUSE_2026_08_10`](SPEC_ASK_USER_QUESTION_TIMEOUT_HOVER_PAUSE_2026_08_10.md) | SPEC: Hover-pause for the AskUserQuestion auto-timeout countdown | implemented | 2026-08-10 |  |
| [`SPEC_COPY_BUTTON_FALSE_POSITIVE_FIX_2026_08_10`](SPEC_COPY_BUTTON_FALSE_POSITIVE_FIX_2026_08_10.md) | SPEC: Copy Button Silently Failing (Three Stacked Bugs) | implemented | 2026-08-10 |  |
| [`SPEC_NEXT_PROMPT_SUGGESTION_RESTORE_ON_CLEAR_2026_08_10`](SPEC_NEXT_PROMPT_SUGGESTION_RESTORE_ON_CLEAR_2026_08_10.md) | SPEC: Restore the ghost-text suggestion when the composer is cleared back to empty | implemented | 2026-08-10 |  |
| [`SPEC_SUBMENU_POSITIONING_AND_HOVER_TIMING_2026_08_10`](SPEC_SUBMENU_POSITIONING_AND_HOVER_TIMING_2026_08_10.md) | SPEC: Submenu positioning flash + hover-intent (safe-triangle) timing | draft | 2026-08-10 |  |
| [`SPEC_ACCOUNT_ADOPTION_PIGGYBACK_LOGIN_2026_08_09`](SPEC_ACCOUNT_ADOPTION_PIGGYBACK_LOGIN_2026_08_09.md) | SPEC — Account adoption: piggyback an unlinked agent onto an existing login | superseded | 2026-08-09 | replaced by [`SPEC_ARMORY_BIND_TO_AGENT_CONTEXT_MENU_2026_08_09`](SPEC_ARMORY_BIND_TO_AGENT_CONTEXT_MENU_2026_08_09.md) |
| [`SPEC_ARMORY_BIND_TO_AGENT_CONTEXT_MENU_2026_08_09`](SPEC_ARMORY_BIND_TO_AGENT_CONTEXT_MENU_2026_08_09.md) | SPEC — Armory "Bind to Agent" context menu on account rows | implemented | 2026-08-09 | replaces [`SPEC_ACCOUNT_ADOPTION_PIGGYBACK_LOGIN_2026_08_09`](SPEC_ACCOUNT_ADOPTION_PIGGYBACK_LOGIN_2026_08_09.md) |
| [`SPEC_PERSISTENT_SPAWN_GENERATION_AND_MESSAGE_IDENTITY_2026_08_09`](SPEC_PERSISTENT_SPAWN_GENERATION_AND_MESSAGE_IDENTITY_2026_08_09.md) | SPEC — Persistent controller race cluster: gap audit + remaining fixes | implemented | 2026-08-09 |  |
| [`SPEC_AGENT_COLOR_2026_08_08`](SPEC_AGENT_COLOR_2026_08_08.md) | SPEC: Per-agent color — assign at creation, backfill existing, show on the pane frame | implemented | 2026-08-08 |  |
| [`SPEC_AGENT_SHELL_BELOW_COMPOSER_2026_08_08`](SPEC_AGENT_SHELL_BELOW_COMPOSER_2026_08_08.md) | SPEC: Open the agent-pane Shell drawer below the composer, not above it | implemented | 2026-08-08 |  |
| [`SPEC_CODEX_JSONL_CONTRACT_2026_08_08`](SPEC_CODEX_JSONL_CONTRACT_2026_08_08.md) | Codex CLI JSONL Adapter Contract | implemented | 2026-08-08 |  |
| [`SPEC_CODEX_PROVIDER_INTEGRATION_2026_08_08`](SPEC_CODEX_PROVIDER_INTEGRATION_2026_08_08.md) | Codex Provider Integration: Claude-Parity Lifecycle | active | 2026-08-08 |  |
| [`SPEC_TOOL_PREVIEW_DEDENT_2026_08_08`](SPEC_TOOL_PREVIEW_DEDENT_2026_08_08.md) | SPEC: Tool preview common-indentation stripping (dedent) | implemented | 2026-08-08 |  |
| [`SPEC_TOOL_PREVIEW_SCROLLBAR_EDGE_PADDING_2026_08_08`](SPEC_TOOL_PREVIEW_SCROLLBAR_EDGE_PADDING_2026_08_08.md) | SPEC: Tool preview scrollbar-to-edge padding removal | implemented | 2026-08-08 |  |
| [`SPEC_WINDOW_NAME_API_HARDENING_2026_08_08`](SPEC_WINDOW_NAME_API_HARDENING_2026_08_08.md) | SPEC: Window-name MuxAPI hardening (phantom-id success + status codes) | active | 2026-08-08 |  |
| [`REPORT_CONTEXT_MENU_GAP_AUDIT_2026_08_07`](REPORT_CONTEXT_MENU_GAP_AUDIT_2026_08_07.md) | REPORT — context-menu gap audit: Swarm copy, agent-pane paste, and beyond | historical | 2026-08-07 |  |
| [`REPORT_NPM_CI_EMNAPI_LOCKFILE_RETRO_2026_08_07`](REPORT_NPM_CI_EMNAPI_LOCKFILE_RETRO_2026_08_07.md) | REPORT — retro: the `npm ci` / `@emnapi` lockfile EUSAGE failure | historical | 2026-08-07 |  |
| [`SPEC_AGENT_RUNTIME_DROPUP_CLOSE_BUTTON_2026_08_07`](SPEC_AGENT_RUNTIME_DROPUP_CLOSE_BUTTON_2026_08_07.md) | SPEC: Explicit close button on the Runtime (Mode/Model/Effort) dropup | implemented | 2026-08-07 |  |
| [`SPEC_NATIVE_MEMORY_DURABLE_SYNC_2026_08_07`](SPEC_NATIVE_MEMORY_DURABLE_SYNC_2026_08_07.md) | SPEC: Durable, location-consistent, transparent native memory | implemented | 2026-08-07 |  |
| [`SPEC_RAM_PAGEFILE_PRESSURE_SPLIT_2026_08_07`](SPEC_RAM_PAGEFILE_PRESSURE_SPLIT_2026_08_07.md) | Split the low-memory banner into independent RAM and Page File warnings | implemented | 2026-08-07 |  |
| [`SPEC_SHARED_FS_WATCHER_FRAMEWORK_2026_08_07`](SPEC_SHARED_FS_WATCHER_FRAMEWORK_2026_08_07.md) | SPEC: Shared filesystem-watcher framework — audit + design | implemented | 2026-08-07 |  |
| [`REPORT_AGENT_PANE_SYNTHESIZED_TEXT_AUDIT_2026_08_06`](REPORT_AGENT_PANE_SYNTHESIZED_TEXT_AUDIT_2026_08_06.md) | Report: Audit of AgentMux-Synthesized Text in the Agent Pane | draft | 2026-08-06 |  |
| [`SPEC_AGENT_WORKING_ROW_SCROLLBAR_GAP_2026_08_06`](SPEC_AGENT_WORKING_ROW_SCROLLBAR_GAP_2026_08_06.md) | Spec: Continuous AgentWorkingRow background through the scrollbar gutter | superseded | 2026-08-06 | replaced by [`SPEC_AGENT_WORKING_ROW_ABOVE_COMPOSER_2026_09_01`](SPEC_AGENT_WORKING_ROW_ABOVE_COMPOSER_2026_09_01.md) |
| [`SPEC_ASK_USER_QUESTION_AUTO_TIMEOUT_2026_08_06`](SPEC_ASK_USER_QUESTION_AUTO_TIMEOUT_2026_08_06.md) | SPEC: Auto-timeout for AskUserQuestion — 30s countdown, auto-select the recommended option | implemented | 2026-08-06 |  |
| [`SPEC_ISOLATED_AUTH_DEFAULT_BY_CHANNEL_2026_08_06`](SPEC_ISOLATED_AUTH_DEFAULT_BY_CHANNEL_2026_08_06.md) | Spec: Make isolated auth the default for every non-`stable` channel | proposed | 2026-08-06 |  |
| [`SPEC_MUXSPECT_DOCK_DIAGNOSIS_AND_REMEDIATION_2026_08_06`](SPEC_MUXSPECT_DOCK_DIAGNOSIS_AND_REMEDIATION_2026_08_06.md) | SPEC — `muxspect dock`: diagnose and clear stuck Activity Dock entries | implemented | 2026-08-06 |  |
| [`SPEC_SWARM_ROW_AUTO_LINGER_COUNTDOWN_2026_08_06`](SPEC_SWARM_ROW_AUTO_LINGER_COUNTDOWN_2026_08_06.md) | SPEC — Swarm Row Auto-Linger Countdown on Completion | implemented | 2026-08-06 |  |
| [`PLAN_AGENT_PANE_RESIZE_SCROLL_PIN_2026_08_05`](PLAN_AGENT_PANE_RESIZE_SCROLL_PIN_2026_08_05.md) | Fix Plan: Agent Pane Loses Bottom-Pin on Pane Resize | draft | 2026-08-05 |  |
| [`SPEC_AGENT_POLLING_AND_WAKEUP_HARDENING_2026_08_04`](SPEC_AGENT_POLLING_AND_WAKEUP_HARDENING_2026_08_04.md) | Agent Recurring-Task / Polling Primitives — Design Hardening | implemented | 2026-08-04 |  |
| [`SPEC_PERSISTENT_CONTROLLER_FAILURE_CLASSIFICATION_2026_08_04`](SPEC_PERSISTENT_CONTROLLER_FAILURE_CLASSIFICATION_2026_08_04.md) | SPEC — Wire failure classification + auto-retry into the persistent controller (Claude 429/overloaded) | implemented | 2026-08-04 |  |
| [`PLAN_MUXBUS_KEYCHAIN_WINDOWS_BLOB_LIMIT_2026_08_03`](PLAN_MUXBUS_KEYCHAIN_WINDOWS_BLOB_LIMIT_2026_08_03.md) | Plan — fix MuxBus token persistence on Windows (Credential Manager 2560-byte cap) | implemented | 2026-08-03 |  |
| [`SPEC_COMPOSER_STRIP_LEFT_JUSTIFIED_TIERED_WRAP_2026_08_03`](SPEC_COMPOSER_STRIP_LEFT_JUSTIFIED_TIERED_WRAP_2026_08_03.md) | SPEC — Composer strip: left-justified, tiered wrap (up to 3 levels) | implemented | 2026-08-03 |  |
| [`SPEC_DOCS_LIFECYCLE_HARDENING_2026_08_03`](SPEC_DOCS_LIFECYCLE_HARDENING_2026_08_03.md) | Docs Lifecycle Audit & Hardening Plan | active | 2026-08-03 |  |
| [`SPEC_EDITOR_MCP_OPEN_BLANK_PREVIEW_AND_PANE_REUSE_2026_08_03`](SPEC_EDITOR_MCP_OPEN_BLANK_PREVIEW_AND_PANE_REUSE_2026_08_03.md) | Plan: MCP-opened markdown blank-preview investigation + Editor-pane reuse | active | 2026-08-03 |  |
| [`SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03`](SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md) | SPEC — In-app (no-shell) Claude OAuth login, revived, at all three auth surfaces | implemented | 2026-08-03 |  |
| [`SPEC_MEDIA_PANE_V4_MCP_OPEN_TOOL_2026_08_03`](SPEC_MEDIA_PANE_V4_MCP_OPEN_TOOL_2026_08_03.md) | Spec: Media pane v4 — agent-facing `OpenMedia` MCP tool | implemented | 2026-08-03 |  |
| [`SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03`](SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03.md) | Migration System Audit & Hardening Plan | active | 2026-08-03 |  |
| [`SPEC_PER_NODE_TOKEN_ACCOUNTING_2026_08_03`](SPEC_PER_NODE_TOKEN_ACCOUNTING_2026_08_03.md) | Spec: true per-node token accounting | proposed | 2026-08-03 |  |
| [`SPEC_SHIFT_DRAG_GROUP_RESIZE_2026_08_03`](SPEC_SHIFT_DRAG_GROUP_RESIZE_2026_08_03.md) | SPEC: Shift+drag group resize — move all sibling panes together on one splitter drag | implemented | 2026-08-03 |  |
| [`SPEC_SRV_HANG_WHILE_ALIVE_DETECTION_2026_08_03`](SPEC_SRV_HANG_WHILE_ALIVE_DETECTION_2026_08_03.md) | SPEC: srv hang-while-alive detection (#942 family) | implemented | 2026-08-03 |  |
| [`SPEC_TRANSCRIPT_NODE_HOVER_PEEK_2026_08_03`](SPEC_TRANSCRIPT_NODE_HOVER_PEEK_2026_08_03.md) | Spec: hover-to-peek on tool calls and thinking clumps | implemented | 2026-08-03 |  |
| [`SPEC_ABF_IMPORT_UI_PHASE3_2026_08_02`](SPEC_ABF_IMPORT_UI_PHASE3_2026_08_02.md) | Spec: ABF Import UI (Phase 3) — Selective Import + Collision Handling | implemented | 2026-08-02 |  |
| [`SPEC_ATTACHED_TASK_STATUS_AXIS_2026_08_02`](SPEC_ATTACHED_TASK_STATUS_AXIS_2026_08_02.md) | Spec: an orthogonal "attached task" status axis, sibling to `TurnPhase` | active | 2026-08-02 |  |
| [`SPEC_TOKEN_STATS_NUMBER_FORMATTING_2026_08_02`](SPEC_TOKEN_STATS_NUMBER_FORMATTING_2026_08_02.md) | Plan: consolidate duplicated display-formatting utilities into `frontend/util/` | implemented | 2026-08-02 |  |
| [`SPEC_ABF_V0_1_SINGLE_FILE_AND_IMPORTER_2026_08_01`](SPEC_ABF_V0_1_SINGLE_FILE_AND_IMPORTER_2026_08_01.md) | Spec: ABF v0.1 — Single-File Format + Importer (Phase 2) | implemented | 2026-08-01 |  |
| [`SPEC_MUXSPECT_LIVE_INTROSPECTION_TOOL_2026_08_01`](SPEC_MUXSPECT_LIVE_INTROSPECTION_TOOL_2026_08_01.md) | SPEC — "muxspect": a live-state introspection tool for running AgentMux instances | implemented | 2026-08-01 |  |
| [`REPORT_AGENT_PANE_ARCHITECTURE_MODULARIZATION_ANALYSIS_2026_07_31`](REPORT_AGENT_PANE_ARCHITECTURE_MODULARIZATION_ANALYSIS_2026_07_31.md) | REPORT — Agent Pane Architecture: Full Inventory & Modularization Analysis | historical | 2026-07-31 |  |
| [`SPEC_AGENT_PANE_MOUNT_AUTH_CHECK_WRONG_DIR_2026_07_31`](SPEC_AGENT_PANE_MOUNT_AUTH_CHECK_WRONG_DIR_2026_07_31.md) | SPEC — Agent-pane mount-time auth check validates the wrong directory | implemented | 2026-07-31 |  |
| [`SPEC_PROCESS_AND_TURN_STATE_TRACKING_CONSOLIDATION_2026_07_31`](SPEC_PROCESS_AND_TURN_STATE_TRACKING_CONSOLIDATION_2026_07_31.md) | SPEC — Process & Turn-State Tracking: This Session's Findings, and the Case for a Unified State Machine | active | 2026-07-31 |  |
| [`SPEC_PROCESS_BROKER_PHASE_B_SHELL_ACP_REGISTRATION_2026_07_31`](SPEC_PROCESS_BROKER_PHASE_B_SHELL_ACP_REGISTRATION_2026_07_31.md) | SPEC — Process Broker Phase B: register `ShellController`/`AcpController` spawns with `process_tracker::registry` | implemented | 2026-07-31 |  |
| [`REPORT_AGENT_PANE_SCROLL_PIN_FLICKER_AUDIT_2026_07_30`](REPORT_AGENT_PANE_SCROLL_PIN_FLICKER_AUDIT_2026_07_30.md) | Report: why the message-list scrollbar still visibly drifts up before snapping to bottom, and how to make it pin unconditionally | historical | 2026-07-30 |  |
| [`SPEC_COMPOSER_STRIP_TWO_LINE_RESPONSIVE_2026_07_30`](SPEC_COMPOSER_STRIP_TWO_LINE_RESPONSIVE_2026_07_30.md) | SPEC — Composer strip: two-line wrap when the pane narrows | implemented | 2026-07-30 |  |
| [`SPEC_PERSISTENT_TURN_END_TEXT_GATE_2026_07_30`](SPEC_PERSISTENT_TURN_END_TEXT_GATE_2026_07_30.md) | SPEC — Require real explanation text before declaring a persistent-mode turn done | implemented | 2026-07-30 |  |
| [`SPEC_MEDIA_PANE_V3_BROWSER_AND_CUSTOM_TRANSPORT_2026_07_29`](SPEC_MEDIA_PANE_V3_BROWSER_AND_CUSTOM_TRANSPORT_2026_07_29.md) | Spec: Media pane v3 — persistent browser + custom playback/scrub UI | proposed | 2026-07-29 |  |
| [`SPEC_MUXBUS_MULTI_TIER_DISCOVERY_AND_REMOTE_INVOCATION_2026_07_29`](SPEC_MUXBUS_MULTI_TIER_DISCOVERY_AND_REMOTE_INVOCATION_2026_07_29.md) | Spec: multi-tier discovery + remote API invocation over muxbus | active | 2026-07-29 |  |
| [`SPEC_MEDIA_PANE_V2_AGENT_WORKFLOW_GAPS_2026_07_28`](SPEC_MEDIA_PANE_V2_AGENT_WORKFLOW_GAPS_2026_07_28.md) | Spec: Media pane v2 — gaps found running a real agent video-editing workflow through it | proposed | 2026-07-28 |  |
| [`SPEC_NATIVE_POINTER_DRAG_TEAROFF_2026_07_28`](SPEC_NATIVE_POINTER_DRAG_TEAROFF_2026_07_28.md) | Spec: replace HTML5/OLE drag with a native pointer-capture drag loop for tab + pane tear-off (Windows) | attempted | 2026-07-28 |  |
| [`REPORT_AGENT_DEFINITION_DB_GAP_2026_07_27`](REPORT_AGENT_DEFINITION_DB_GAP_2026_07_27.md) | Cross-Branch Agent-Definition Gap — Why "Existing" Agents Fail Auth on a Fresh Dev Database | report | 2026-07-27 |  |
| [`REPORT_LOGIN_PERSIST_FAILURE_AND_STUCK_WORKING_2026_07_27`](REPORT_LOGIN_PERSIST_FAILURE_AND_STUCK_WORKING_2026_07_27.md) | Report: "Error: not logged in" after a successful login, and two stuck-"Working…" states | fixes | 2026-07-27 |  |
| [`SPEC_CEF_PROPRIETARY_CODECS_MACOS_BUILD_2026_07_27`](SPEC_CEF_PROPRIETARY_CODECS_MACOS_BUILD_2026_07_27.md) | Spec: Execute the macOS leg of issue #2311 (codec-enabled patched CEF) | implemented | 2026-07-27 |  |
| [`SPEC_CEF_WINDOWS_PR_FINALIZATION_2026_07_27`](SPEC_CEF_WINDOWS_PR_FINALIZATION_2026_07_27.md) | Spec: Finalize Media pane + CEF Windows codec PRs, confirm CI pulls the real build | none | 2026-07-27 |  |
| [`SPEC_FLOATING_PANE_MULTI_MONITOR_TASKBAR_2026_07_27`](SPEC_FLOATING_PANE_MULTI_MONITOR_TASKBAR_2026_07_27.md) | Spec: taskbar/Dock presence for floating panes dragged to another monitor | none | 2026-07-27 |  |
| [`SPEC_ISOLATED_AUTH_DEV_TESTING_2026_07_27`](SPEC_ISOLATED_AUTH_DEV_TESTING_2026_07_27.md) | Spec: Opt-in isolated auth for `task dev` testing | implemented | 2026-07-27 |  |
| [`SPEC_PANE_CLOSE_REOPEN_CONTINUITY_GUARANTEE_2026_07_27`](SPEC_PANE_CLOSE_REOPEN_CONTINUITY_GUARANTEE_2026_07_27.md) | Spec: pane close/reopen must guarantee conversation continuity, or say so | implemented | 2026-07-27 |  |
| [`SPEC_REDOCK_FRAMEWORK_HARDENING_2026_07_27`](SPEC_REDOCK_FRAMEWORK_HARDENING_2026_07_27.md) | Spec: schedule the deferred redock/floating-pane structural fixes (P3, P6) | none | 2026-07-27 |  |
| [`SPEC_TOOL_LOG_UNIVERSAL_ANIMATION_COLLAPSE_2026_07_27`](SPEC_TOOL_LOG_UNIVERSAL_ANIMATION_COLLAPSE_2026_07_27.md) | SPEC_TOOL_LOG_UNIVERSAL_ANIMATION_COLLAPSE_2026_07_27 | none | 2026-07-27 |  |
| [`SPEC_WORKING_STATE_AND_SCROLL_FOLLOW_HARDENING_2026_07_27`](SPEC_WORKING_STATE_AND_SCROLL_FOLLOW_HARDENING_2026_07_27.md) | SPEC: Harden the "Working…" indicator and message-list auto-follow against four related recurring bugs | implemented | 2026-07-27 |  |
| [`STATUS_CEF_PROPRIETARY_CODECS_MACOS_2026_07_27`](STATUS_CEF_PROPRIETARY_CODECS_MACOS_2026_07_27.md) | Status: macOS codec-enabled patched CEF rebuild (issue #2311) | none | 2026-07-27 |  |
| [`REPORT_BASHWRAP_LONGRUNNING_PROCESS_DETERMINISM_2026_07_26`](REPORT_BASHWRAP_LONGRUNNING_PROCESS_DETERMINISM_2026_07_26.md) | Bashwrap, the Dock, and the Process Broker — a Seventh Mechanism Nobody Wired Up | proposed | 2026-07-26 |  |
| [`REPORT_LONGRUNNING_TOOLCALL_AUTODETECT_STATUS_2026_07_26`](REPORT_LONGRUNNING_TOOLCALL_AUTODETECT_STATUS_2026_07_26.md) | Report: auto-detecting long-running tool calls (sleep and beyond) and docking them — status refresh, 2026-07-26 | implemented | 2026-07-26 | replaces [`REPORT_LONGRUNNING_TOOLCALL_DOCK_VISIBILITY_2026_07_16`](REPORT_LONGRUNNING_TOOLCALL_DOCK_VISIBILITY_2026_07_16.md) |
| [`REPORT_REDUCER_STACK_AUDIT_2026_07_26`](REPORT_REDUCER_STACK_AUDIT_2026_07_26.md) | Reducer Stack Audit — Post-Mortem on Duplication, Coupling, and Modularization | historical | 2026-07-26 |  |
| [`SPEC_AGENT_PANE_AUTH_NOTIFICATIONS_2026_07_26`](SPEC_AGENT_PANE_AUTH_NOTIFICATIONS_2026_07_26.md) | Agent Pane Mount/Auth Notifications & Launch-Auth Reducer | implemented | 2026-07-26 |  |
| [`SPEC_CEF_PROPRIETARY_CODECS_ALL_PLATFORMS_2026_07_26`](SPEC_CEF_PROPRIETARY_CODECS_ALL_PLATFORMS_2026_07_26.md) | Spec: CEF proprietary codec support (H.264/AAC) across Windows/macOS/Linux | implemented | 2026-07-26 |  |
| [`SPEC_MEDIA_PANE_2026_07_26`](SPEC_MEDIA_PANE_2026_07_26.md) | Spec: Media pane — live-updating image/video viewer for agent-generated files | implemented | 2026-07-26 |  |
| [`SPEC_AGENT_PANE_SCROLL_FOLLOW_AND_STATUS_OVERLAY_2026_07_24`](SPEC_AGENT_PANE_SCROLL_FOLLOW_AND_STATUS_OVERLAY_2026_07_24.md) | SPEC: Agent pane — fix silent auto-scroll-follow drops, extend the message-list scrollbar past the Working/Host status rows | implemented | 2026-07-24 |  |
| [`SPEC_GPU_MEMORY_TRACING_SCAFFOLDING_2026_07_24`](SPEC_GPU_MEMORY_TRACING_SCAFFOLDING_2026_07_24.md) | Spec: GPU Memory Tracing Scaffolding — a real trace, not another process-level guess | active | 2026-07-24 |  |
| [`SPEC_MACOS_TAB_REDOCK_PARITY_2026_07_24`](SPEC_MACOS_TAB_REDOCK_PARITY_2026_07_24.md) | macOS Tab Redock Parity — Implementation Scoping | implemented | 2026-07-24 |  |
| [`SPEC_TERMINAL_SCROLLBACK_PERSISTENCE_2026_07_23`](SPEC_TERMINAL_SCROLLBACK_PERSISTENCE_2026_07_23.md) | SPEC: Terminal scrollback doesn't survive reconnect (all `view:"term"` panes) | implemented | 2026-07-23 |  |
| [`PLAN_SPLASH_TELEMETRY_OPEN_ITEMS_2026_07_22`](PLAN_SPLASH_TELEMETRY_OPEN_ITEMS_2026_07_22.md) | PLAN: Splash telemetry — consolidated open-items tracker | none | 2026-07-22 |  |
| [`REPORT_PROCESS_ARCHITECTURE_STATE_AND_RETHINK_2026_07_22`](REPORT_PROCESS_ARCHITECTURE_STATE_AND_RETHINK_2026_07_22.md) | AgentMux Process Architecture — Current State & Rethink | historical | 2026-07-22 |  |
| [`SPEC_PANE_TAB_STRIP_COMPACT_SIZING_AND_RENAME_2026_07_22`](SPEC_PANE_TAB_STRIP_COMPACT_SIZING_AND_RENAME_2026_07_22.md) | SPEC: Pane tab strip — compact (shrink-to-fit) sizing + double-click rename | implemented | 2026-07-22 |  |
| [`REPORT_AUTH_ARCHITECTURE_STATE_AND_RETHINK_2026_07_21`](REPORT_AUTH_ARCHITECTURE_STATE_AND_RETHINK_2026_07_21.md) | AgentMux Auth Architecture — Current State & Rethink | historical | 2026-07-21 |  |
| [`ARCHITECTURE_ARMORY_2026_07_20`](ARCHITECTURE_ARMORY_2026_07_20.md) | Armory Architecture | living | 2026-07-20 |  |
| [`PLAN_LOGIN_SINGLE_PATH_CONSOLIDATION_2026_07_20`](PLAN_LOGIN_SINGLE_PATH_CONSOLIDATION_2026_07_20.md) | Plan — collapse every provider-login code path onto one | active | 2026-07-20 |  |
| [`REPORT_AMBIENT_SUMMARY_OVERTRIGGER_2026_07_20`](REPORT_AMBIENT_SUMMARY_OVERTRIGGER_2026_07_20.md) | Report: Haiku ambient-summary ghost text populates outside genuine turn completion | historical | 2026-07-20 |  |
| [`REPORT_ARMORY_ZOOM_AND_PER_PANE_BROWSER_ZOOM_2026_07_20`](REPORT_ARMORY_ZOOM_AND_PER_PANE_BROWSER_ZOOM_2026_07_20.md) | Report — Armory Ctrl+Wheel Zoom (missing) + Browser Pane Zoom (not per-instance) | historical | 2026-07-20 |  |
| [`REPORT_SWARM_SUBAGENT_INTERRUPTED_STATUS_2026_07_20`](REPORT_SWARM_SUBAGENT_INTERRUPTED_STATUS_2026_07_20.md) | REPORT — why every subagent under a long-running pane shows "Interrupted" | historical | 2026-07-20 |  |
| [`SPEC_AGENT_PANE_ARMORY_HEADER_ICON_2026_07_20`](SPEC_AGENT_PANE_ARMORY_HEADER_ICON_2026_07_20.md) | SPEC: Vault Icon on the Agent-Setup Button + Responsive Tabs in the Per-Agent "Armory" | implemented | 2026-07-20 |  |
| [`SPEC_PANE_TAB_STRIP_AGENT_TERMINAL_2026_07_20`](SPEC_PANE_TAB_STRIP_AGENT_TERMINAL_2026_07_20.md) | SPEC: Pane tab strip — editor-style in-pane tabs for agent and terminal panes | implemented | 2026-07-20 |  |
| [`SPEC_SUBAGENT_LIVE_RECONCILIATION_AND_RETIRE_2026_07_20`](SPEC_SUBAGENT_LIVE_RECONCILIATION_AND_RETIRE_2026_07_20.md) | SPEC — live subagent reconciliation + Retire action (best-practices plan) | active | 2026-07-20 |  |
| [`SPEC_SWARM_DISPATCH_NAMING_AND_ROW_MODEL_2026_07_19`](SPEC_SWARM_DISPATCH_NAMING_AND_ROW_MODEL_2026_07_19.md) | SPEC: eager per-dispatch naming + two-bucket swarm row model | implemented | 2026-07-19 |  |
| [`SPEC_EDITOR_LIVE_FILE_RELOAD_2026_07_18`](SPEC_EDITOR_LIVE_FILE_RELOAD_2026_07_18.md) | Spec: live-reload for editor/preview panes on external file changes | draft | 2026-07-18 |  |
| [`SPEC_AGENT_DISPATCH_SUBAGENT_HIERARCHY_2026_07_17`](SPEC_AGENT_DISPATCH_SUBAGENT_HIERARCHY_2026_07_17.md) | SPEC: two-level dispatch/member schema for subagents and workflows | implemented | 2026-07-17 |  |
| [`REPORT_ARMORY_BUNDLE_STANDARD_RESEARCH_2026_07_16`](REPORT_ARMORY_BUNDLE_STANDARD_RESEARCH_2026_07_16.md) | Report: Is there a standard for Armory-style agent capability bundles? Research + proposal (2026-07-16) | draft | 2026-07-16 |  |
| [`REPORT_LONGRUNNING_SUBAGENT_SWARM_CONSOLIDATION_2026_07_16`](REPORT_LONGRUNNING_SUBAGENT_SWARM_CONSOLIDATION_2026_07_16.md) | Report: long-running processes, subagents, and the Swarm pane — consolidated state (2026-07-16) | historical | 2026-07-16 |  |
| [`REPORT_LONGRUNNING_TOOLCALL_DOCK_VISIBILITY_2026_07_16`](REPORT_LONGRUNNING_TOOLCALL_DOCK_VISIBILITY_2026_07_16.md) | Report: detecting blocking/long-running tool calls (sleep and beyond), returning the pane to the user, and dock lifecycle — 2026-07-16 | superseded | 2026-07-16 | replaced by [`REPORT_LONGRUNNING_TOOLCALL_AUTODETECT_STATUS_2026_07_26`](REPORT_LONGRUNNING_TOOLCALL_AUTODETECT_STATUS_2026_07_26.md) |
| [`SPEC_ARMORY_ACCOUNTS_NO_MODALS_2026_07_16`](SPEC_ARMORY_ACCOUNTS_NO_MODALS_2026_07_16.md) | SPEC — Armory Accounts: AgentMux icon (already correct) + remove modals, match single-pane page dynamics | draft | 2026-07-16 |  |
| [`SPEC_LAYOUT_MINIMIZE_LOCKED_STATE_REDESIGN_2026_07_16`](SPEC_LAYOUT_MINIMIZE_LOCKED_STATE_REDESIGN_2026_07_16.md) | Spec — Pane Minimize as a Locked State (redesign) | implemented | 2026-07-16 |  |
| [`SPEC_PILLAR1_STEP6_SAGA_COLLAPSE_2026_07_16`](SPEC_PILLAR1_STEP6_SAGA_COLLAPSE_2026_07_16.md) | SPEC: Pillar 1 Step 6 — collapse launcher saga durability to an in-memory registry | implemented | 2026-07-16 | replaces [`SPEC_LAUNCHER_SAGA_DURABILITY_2026-05-01`](SPEC_LAUNCHER_SAGA_DURABILITY_2026-05-01.md) |
| [`SPEC_ARMORY_RESPONSIVE_SINGLE_PANE_LAYOUT_2026_07_15`](SPEC_ARMORY_RESPONSIVE_SINGLE_PANE_LAYOUT_2026_07_15.md) | SPEC — Armory: eliminate split-screen list+detail layouts, single-pane at every width | implemented | 2026-07-15 |  |
| [`REPORT_NEW_WINDOW_STARTUP_COLOR_FLASH_2026_07_14`](REPORT_NEW_WINDOW_STARTUP_COLOR_FLASH_2026_07_14.md) | Report: "New Window" startup color-flash sequence | historical | 2026-07-14 |  |
| [`SPEC_ACCOUNT_DELETE_DEAUTH_LAYERS_2_4_2026_07_14`](SPEC_ACCOUNT_DELETE_DEAUTH_LAYERS_2_4_2026_07_14.md) | SPEC — honest account-delete semantics: spawn gating, agent reconciliation, Armory truthfulness | implemented | 2026-07-14 |  |
| [`SPEC_CLAUDE_CLI_PIN_CONTRACT_TESTS_2026_07_14`](SPEC_CLAUDE_CLI_PIN_CONTRACT_TESTS_2026_07_14.md) | SPEC — CLI pin consolidation + contract tests against the pinned Claude CLI | active | 2026-07-14 |  |
| [`SPEC_SETTINGS_PANE_COMPLETION_2026_07_14`](SPEC_SETTINGS_PANE_COMPLETION_2026_07_14.md) | SPEC — Settings pane: fill out the remaining sections (completes SPEC_SETTINGS_PANE_2026_06_25) | implemented | 2026-07-14 |  |
| [`SPEC_ACTIVE_TAB_COLOR_LINE_STOP_AT_TAB_STRIP_2026_07_13`](SPEC_ACTIVE_TAB_COLOR_LINE_STOP_AT_TAB_STRIP_2026_07_13.md) | SPEC — active-tab color line: stop at the tab strip's right edge, not the viewport edge | historical | 2026-07-13 |  |
| [`SPEC_ARMORY_MCP_SERVER_DEFAULT_SEED_CATALOG_2026_07_13`](SPEC_ARMORY_MCP_SERVER_DEFAULT_SEED_CATALOG_2026_07_13.md) | Spec: Default Seed Catalog for the Armory's MCP Servers Tab | none | 2026-07-13 |  |
| [`SPEC_ARMORY_PHASE5_CONSOLIDATION_AND_SKILL_SEEDING_2026_07_13`](SPEC_ARMORY_PHASE5_CONSOLIDATION_AND_SKILL_SEEDING_2026_07_13.md) | SPEC — Armory Phase 5: drop Identities, rename/reorder tabs, seed a starter Skill catalog | draft | 2026-07-13 |  |
| [`SPEC_LIGHT_THEME_DEPTH_AND_MORE_THEMES_2026_07_13`](SPEC_LIGHT_THEME_DEPTH_AND_MORE_THEMES_2026_07_13.md) | Spec: Light Theme — Header/Status-Bar Depth Fixes + 3 New Light Themes | implemented | 2026-07-13 |  |
| [`SPEC_TAB_WINDOW_DRAG_CONSOLIDATION_2026_07_13`](SPEC_TAB_WINDOW_DRAG_CONSOLIDATION_2026_07_13.md) | Spec: Tab / Window / Pane Drag — Consolidated Status & Roadmap | analysis | 2026-07-13 |  |
| [`SPEC_ARMORY_PHASE4_STORAGE_RENAME_COMPLETION_2026_07_12`](SPEC_ARMORY_PHASE4_STORAGE_RENAME_COMPLETION_2026_07_12.md) | Spec: Completing Armory Phase 4 — the Storage Rename | none | 2026-07-12 |  |
| [`SPEC_EDITOR_FILE_TREE_OPEN_ACTIONS_2026_07_12`](SPEC_EDITOR_FILE_TREE_OPEN_ACTIONS_2026_07_12.md) | SPEC: Editor File-Tree "Open" Actions (Open to the Side / Open in New Tab) | draft | 2026-07-12 |  |
| [`SPEC_SUBAGENT_LIFECYCLE_RECONCILIATION_2026_07_12`](SPEC_SUBAGENT_LIFECYCLE_RECONCILIATION_2026_07_12.md) | SPEC — subagent lifecycle: no reducer, no liveness, "working" forever | implemented | 2026-07-12 |  |
| [`SPEC_BROWSER_PANE_LOADING_BRAIN_INDICATOR_2026_07_11`](SPEC_BROWSER_PANE_LOADING_BRAIN_INDICATOR_2026_07_11.md) | Spec: Loading-Brain Indicator for Browser Panes (Messenger Widgets) | none | 2026-07-11 |  |
| [`SPEC_CROSS_WINDOW_TAB_REMOUNT_2026_07_11`](SPEC_CROSS_WINDOW_TAB_REMOUNT_2026_07_11.md) | Spec: Cross-Window Tab Remount (Drag a Tab onto Another Window's Header) | draft | 2026-07-11 |  |
| [`SPEC_DRAG_SESSION_ARCHITECTURE_REFACTOR_2026_07_11`](SPEC_DRAG_SESSION_ARCHITECTURE_REFACTOR_2026_07_11.md) | Spec: Drag-Session Architecture Refactor (Cross-Tab/Cross-Window Drag, Layout Persistence, Block Registry) | draft | 2026-07-11 |  |
| [`SPEC_LAUNCHER_TEARDOWN_BACKSTOP_2026_07_11`](SPEC_LAUNCHER_TEARDOWN_BACKSTOP_2026_07_11.md) | SPEC: Launcher-side teardown backstop (UI-thread liveness probe + armed J0 teardown) | active | 2026-07-11 |  |
| [`SPEC_LIGHT_THEME_AND_DEPTH_FIXES_2026_07_11`](SPEC_LIGHT_THEME_AND_DEPTH_FIXES_2026_07_11.md) | Spec: Light theme + theme-system depth fixes | implemented | 2026-07-11 |  |
| [`SPEC_PILLAR2_SANITIZE_THEN_DECIDE_2026_07_11`](SPEC_PILLAR2_SANITIZE_THEN_DECIDE_2026_07_11.md) | Pillar 2 — Sanitize-Then-Decide: Retiring the Last Two Independent Quit Authorities | implemented | 2026-07-11 |  |
| [`SPEC_POOL_ADOPTION_AND_WINDOW_ROW_CRUMB_2026_07_11`](SPEC_POOL_ADOPTION_AND_WINDOW_ROW_CRUMB_2026_07_11.md) | SPEC: Pool adoption for foreign labels + srv window-row label crumb + non-Windows close verification | active | 2026-07-11 |  |
| [`SPEC_SRV_SUPERVISION_RECYCLE_2026_07_11`](SPEC_SRV_SUPERVISION_RECYCLE_2026_07_11.md) | SPEC: srv supervision via host recycle (#942 Phase 2) | proposed | 2026-07-11 |  |
| [`SPEC_TEST_SRV_SPAWN_GUARDS_2026_07_11`](SPEC_TEST_SRV_SPAWN_GUARDS_2026_07_11.md) | SPEC: Guard integration-test srv spawns (kill_on_drop / Job Object) | proposed | 2026-07-11 |  |
| [`SPEC_ARMORY_PRELOADED_CREATIVE_MCP_CONNECTORS_2026_07_10`](SPEC_ARMORY_PRELOADED_CREATIVE_MCP_CONNECTORS_2026_07_10.md) | Spec: Preloaded MCP Server Connectors for Creative Apps (Ableton Live, TouchDesigner, and Others) | none | 2026-07-10 |  |
| [`SPEC_COMPOSER_STRIP_LAYOUT_MIC_CENTER_MODEL_DEFAULTS_2026_07_10`](SPEC_COMPOSER_STRIP_LAYOUT_MIC_CENTER_MODEL_DEFAULTS_2026_07_10.md) | SPEC: Composer-strip layout fixes, mic vertical centering, curated model defaults | draft | 2026-07-10 |  |
| [`SPEC_IDENTITY_DIRECT_LINKS_PHASE3_PRC_2026_07_10`](SPEC_IDENTITY_DIRECT_LINKS_PHASE3_PRC_2026_07_10.md) | Spec: Identity direct-links, PR-C (Armory read-only view + bundle-free agent creation) | none | 2026-07-10 |  |
| [`SPEC_PANE_DRAG_TO_TAB_2026_07_10`](SPEC_PANE_DRAG_TO_TAB_2026_07_10.md) | Spec: Pane Drag-to-Tab (Cross-Tab Pane Relocation via Drag & Drop) | implemented | 2026-07-10 |  |
| [`SPEC_AGENT_RUNTIME_DROPUP_2026_07_09`](SPEC_AGENT_RUNTIME_DROPUP_2026_07_09.md) | SPEC: Consolidate Mode / Model / Effort into a single Runtime dropup | proposed | 2026-07-09 |  |
| [`SPEC_PARK_AND_BLANK_CLOSE_2026_07_09`](SPEC_PARK_AND_BLANK_CLOSE_2026_07_09.md) | SPEC — Park-and-blank for non-demotable window closes (renderer-zombie commit leak) | none | 2026-07-09 |  |
| [`SPEC_AGENT_WORKING_INDICATOR_SHIMMER_AND_MIC_RELOCATION_2026_07_08`](SPEC_AGENT_WORKING_INDICATOR_SHIMMER_AND_MIC_RELOCATION_2026_07_08.md) | SPEC: Working-Indicator Shimmer + Mic Button Relocation | draft | 2026-07-08 |  |
| [`SPEC_AMBIENT_SUMMARY_SANITIZATION_AND_TERSENESS_2026_07_08`](SPEC_AMBIENT_SUMMARY_SANITIZATION_AND_TERSENESS_2026_07_08.md) | SPEC: Ambient Haiku-Summary Sanitization + Terseness Pass | draft | 2026-07-08 |  |
| [`SPEC_MCP_INTEGRATION_PARITY_ABLETON_PILOT_2026_07_08`](SPEC_MCP_INTEGRATION_PARITY_ABLETON_PILOT_2026_07_08.md) | Spec: MCP integration parity with Claude Desktop / Cursor, piloted on Ableton MCP | active | 2026-07-08 |  |
| [`SPEC_WRR_QUIT_FALSE_POSITIVE_2026_07_08`](SPEC_WRR_QUIT_FALSE_POSITIVE_2026_07_08.md) | SPEC — WRR quit gate fires on a live window (false exit on non-last window close) | none | 2026-07-08 |  |
| [`REPORT_AGENT_PANE_STATE_RECONCILIATION_2026_07_07`](REPORT_AGENT_PANE_STATE_RECONCILIATION_2026_07_07.md) | Report: agent/swarm pane loading, ambient-call flood, and stale status | active | 2026-07-07 |  |
| [`SPEC_BROWSER_PANE_CLICK_TO_SELECT_2026_07_07`](SPEC_BROWSER_PANE_CLICK_TO_SELECT_2026_07_07.md) | SPEC — Browser pane: clicking the body selects the pane (macOS) | implemented | 2026-07-07 |  |
| [`SPEC_MESSAGING_INTEGRATION_SLACK_2026_07_07`](SPEC_MESSAGING_INTEGRATION_SLACK_2026_07_07.md) | Spec: Messaging App Integration — Slack | draft | 2026-07-07 |  |
| [`SPEC_MESSAGING_INTEGRATION_TEAMS_2026_07_07`](SPEC_MESSAGING_INTEGRATION_TEAMS_2026_07_07.md) | Spec: Messaging App Integration — Microsoft Teams | draft | 2026-07-07 |  |
| [`SPEC_MESSAGING_INTEGRATION_TELEGRAM_2026_07_07`](SPEC_MESSAGING_INTEGRATION_TELEGRAM_2026_07_07.md) | Spec: Messaging App Integration — Telegram | draft | 2026-07-07 |  |
| [`SPEC_MESSAGING_INTEGRATION_WHATSAPP_2026_07_07`](SPEC_MESSAGING_INTEGRATION_WHATSAPP_2026_07_07.md) | Spec: Messaging App Integration — WhatsApp | draft | 2026-07-07 |  |
| [`SPEC_PILLAR1_STEP3_WINDOW_TOPOLOGY_2026_07_07`](SPEC_PILLAR1_STEP3_WINDOW_TOPOLOGY_2026_07_07.md) | Pillar 1 Step 3 — Persist Window Kind + Parent Linkage to srv | proposed | 2026-07-07 |  |
| [`SPEC_PILLAR1_STEP4_CRASH_REPROJECT_2026_07_07`](SPEC_PILLAR1_STEP4_CRASH_REPROJECT_2026_07_07.md) | Pillar 1 Step 4 — Crash Reproject: Automatic Multi-Window Reconstruction | proposed | 2026-07-07 |  |
| [`SPEC_AGENT_ESCAPE_STEER_QUEUED_MESSAGE_2026_07_06`](SPEC_AGENT_ESCAPE_STEER_QUEUED_MESSAGE_2026_07_06.md) | SPEC — Escape delivers a queued message immediately (mimic Claude CLI's interrupt-and-steer) | draft | 2026-07-06 |  |
| [`SPEC_AGENT_PANE_UNIFIED_FAILURE_REDUCER_2026_07_06`](SPEC_AGENT_PANE_UNIFIED_FAILURE_REDUCER_2026_07_06.md) | SPEC — agent-pane failure state: fold `useAgentFailure` into the turn-phase reducer | implemented | 2026-07-06 |  |
| [`SPEC_PILLAR1_STEP2_WINDOW_TOPOLOGY_PERSISTENCE_2026_07_06`](SPEC_PILLAR1_STEP2_WINDOW_TOPOLOGY_PERSISTENCE_2026_07_06.md) | Pillar 1 Step 2 — Persist the Two Host-Only Topology Facts to srv | proposed | 2026-07-06 |  |
| [`SPEC_SWARM_LIVE_FEED_BINDINGS_2026_07_05`](SPEC_SWARM_LIVE_FEED_BINDINGS_2026_07_05.md) | SPEC: Swarm Live Feed — backend code bindings | draft | 2026-07-05 |  |
| [`SPEC_SWARM_LIVE_FEED_UI_2026_07_05`](SPEC_SWARM_LIVE_FEED_UI_2026_07_05.md) | SPEC: Swarm Live Feed — UI | draft | 2026-07-05 |  |
| [`REPORT_AGENT_PANE_BLANK_LOAD_BRAIN_INDICATOR_2026_07_04`](REPORT_AGENT_PANE_BLANK_LOAD_BRAIN_INDICATOR_2026_07_04.md) | Report: agent pane blank-load period + brain-logo loading indicator | proposed | 2026-07-04 |  |
| [`SPEC_AGENT_SYSTEM_MANAGEMENT_API_2026_07_04`](SPEC_AGENT_SYSTEM_MANAGEMENT_API_2026_07_04.md) | Agent API: System Management Surface (reload, process/render diagnostics, saga health) | draft | 2026-07-04 |  |
| [`SPEC_MUXBUS_CROSS_CHANNEL_DUPLICATE_DELIVERY_2026_07_04`](SPEC_MUXBUS_CROSS_CHANNEL_DUPLICATE_DELIVERY_2026_07_04.md) | Plan: muxbus cross-channel duplicate delivery | implemented | 2026-07-04 |  |
| [`SPEC_WINDOW_LIFECYCLE_CLOSE_RELIABILITY_2026_07_04`](SPEC_WINDOW_LIFECYCLE_CLOSE_RELIABILITY_2026_07_04.md) | SPEC: Window-close reliability — fix the `backend_window_id` race | implemented | 2026-07-04 |  |
| [`SPEC_AMBIENT_GHOST_TEXT_NEXT_PROMPT_2026_07_03`](SPEC_AMBIENT_GHOST_TEXT_NEXT_PROMPT_2026_07_03.md) | SPEC: Ghost-Text Next-Prompt Suggestion — a Second Ambient Model Call Gateway Bind Point | implemented | 2026-07-03 |  |
| [`SPEC_AMBIENT_MODEL_CALLS_FRAMEWORK_2026_07_03`](SPEC_AMBIENT_MODEL_CALLS_FRAMEWORK_2026_07_03.md) | SPEC: A Unified Framework for Ambient (Non-User-Driven) Model Calls | implemented | 2026-07-03 |  |
| [`SPEC_BROWSER_PANE_WINDOWS_TEARDOWN_SPIKE_2026_07_03`](SPEC_BROWSER_PANE_WINDOWS_TEARDOWN_SPIKE_2026_07_03.md) | SPEC: Windows browser-pane renderer teardown — Phase-0 spike scope | draft | 2026-07-03 |  |
| [`SPEC_EXTERNAL_APP_DRIVING_BLENDER_2026_07_03`](SPEC_EXTERNAL_APP_DRIVING_BLENDER_2026_07_03.md) | Spec: Integrated External App Driving — Blender as the Flagship Case | proposed | 2026-07-03 |  |
| [`SPEC_TOOL_PREVIEW_SCROLL_CHAINING_2026_07_03`](SPEC_TOOL_PREVIEW_SCROLL_CHAINING_2026_07_03.md) | Spec: Scroll Chaining for Nested Tool-Preview Regions | active | 2026-07-03 |  |
| [`SPEC_AGENT_MODEL_DROPDOWN_CLI_PIN_LOG_2026_07_02`](SPEC_AGENT_MODEL_DROPDOWN_CLI_PIN_LOG_2026_07_02.md) | SPEC — Versioned model dropdowns (CLI-aware), Claude CLI pin-to-latest, single-toggle Log | proposed | 2026-07-02 |  |
| [`SPEC_AGENT_SESSION_COST_TOTALS_2026_07_02`](SPEC_AGENT_SESSION_COST_TOTALS_2026_07_02.md) | SPEC: Agent Pane Session Cost/Token Totals | implemented | 2026-07-02 |  |
| [`SPEC_COMPOSER_STRIP_MODE_TOPLEVEL_2026_07_02`](SPEC_COMPOSER_STRIP_MODE_TOPLEVEL_2026_07_02.md) | SPEC — Promote Mode to the composer strip; retire the nested "Controls" panel under Log | implemented | 2026-07-02 |  |
| [`SPEC_COMPOSER_STRIP_RESPONSIVE_ARCHITECTURE_2026_07_02`](SPEC_COMPOSER_STRIP_RESPONSIVE_ARCHITECTURE_2026_07_02.md) | SPEC — Composer strip responsive architecture: stop hiding the runtime controls | rootcaused | 2026-07-02 |  |
| [`SPEC_LARGE_TIER_MODULARIZATION_INDEX_2026_07_02`](SPEC_LARGE_TIER_MODULARIZATION_INDEX_2026_07_02.md) | Large-Tier Modularization — Index & Sequencing | none | 2026-07-02 |  |
| [`SPEC_MACOS_LAUNCH_SPEED_AND_SPLASH_TELEMETRY_2026_07_02`](SPEC_MACOS_LAUNCH_SPEED_AND_SPLASH_TELEMETRY_2026_07_02.md) | SPEC: macOS Launch Speed + Splash Load-Time Telemetry | proposed | 2026-07-02 |  |
| [`SPEC_MEMORY_COMMIT_ATTRIBUTION_CORRECTION_2026_07_02`](SPEC_MEMORY_COMMIT_ATTRIBUTION_CORRECTION_2026_07_02.md) | SPEC — Commit-attribution correction + genuine AgentMux memory-hygiene fixes | proposed | 2026-07-02 |  |
| [`SPEC_MODEL_CATALOG_REFRESH_2026_07_02`](SPEC_MODEL_CATALOG_REFRESH_2026_07_02.md) | SPEC — API-sourced model catalog: keep the agent-pane model dropdown current | proposed | 2026-07-02 |  |
| [`SPEC_MODEL_EFFORT_CAPABILITY_VALIDATION_2026_07_02`](SPEC_MODEL_EFFORT_CAPABILITY_VALIDATION_2026_07_02.md) | SPEC — Per-model effort-capability validation for the composer strip | proposed | 2026-07-02 |  |
| [`SPEC_MODULARIZE_AGENT_SESSION_2026_07_02`](SPEC_MODULARIZE_AGENT_SESSION_2026_07_02.md) | Spec: Modularize `agent_session.rs` | none | 2026-07-02 |  |
| [`SPEC_MODULARIZE_CEF_CLIENT_2026_07_02`](SPEC_MODULARIZE_CEF_CLIENT_2026_07_02.md) | Spec: Modularize `agentmux-cef/src/client/mod.rs` | none | 2026-07-02 |  |
| [`SPEC_MODULARIZE_LAUNCHER_MAIN_2026_07_02`](SPEC_MODULARIZE_LAUNCHER_MAIN_2026_07_02.md) | Spec: Modularize `agentmux-launcher/src/main.rs` | none | 2026-07-02 |  |
| [`SPEC_MODULARIZE_SHELL_2026_07_02`](SPEC_MODULARIZE_SHELL_2026_07_02.md) | Spec: Modularize `blockcontroller/shell.rs` | none | 2026-07-02 |  |
| [`SPEC_PRESET_TO_BUNDLE_REFACTOR_2026_07_02`](SPEC_PRESET_TO_BUNDLE_REFACTOR_2026_07_02.md) | Spec: Preset → Bundle internal refactor (Composable Agent Model, Phases 2–4) | none | 2026-07-02 |  |
| [`SPEC_JEKT_SECURITY_AND_VISIBILITY_2026_07_01`](SPEC_JEKT_SECURITY_AND_VISIBILITY_2026_07_01.md) | Spec: Jekt Security & Visibility | historical | 2026-07-01 |  |
| [`SPEC_TRANSPARENCY_MACOS_LINUX_2026_07_01`](SPEC_TRANSPARENCY_MACOS_LINUX_2026_07_01.md) | SPEC: Window Transparency on macOS and Linux | proposed | 2026-07-01 |  |
| [`PROPOSAL_COMPOSABLE_AGENT_MODEL_2026_06_30`](PROPOSAL_COMPOSABLE_AGENT_MODEL_2026_06_30.md) | Proposal: A Composable Agent Model for the Armory | proposed | 2026-06-30 |  |
| [`SPEC_864_LAYOUT_SINGLE_WRITER_2026_06_30`](SPEC_864_LAYOUT_SINGLE_WRITER_2026_06_30.md) | SPEC #864 — Collapse the Layout Split-Brain to a Single Writer | proposed | 2026-06-30 |  |
| [`SPEC_COLOR_PALETTE_EXPANSION_REUSE_2026_06_30`](SPEC_COLOR_PALETTE_EXPANSION_REUSE_2026_06_30.md) | SPEC: Color Palette Expansion & Reuse | none | 2026-06-30 |  |
| [`SPEC_FLOATING_PANE_POOL_RELABEL_2026_06_30`](SPEC_FLOATING_PANE_POOL_RELABEL_2026_06_30.md) | SPEC — Rename Pool-Promoted Floating Panes to `floating-<uuid>` (Option A) | proposed | 2026-06-30 |  |
| [`SPEC_PILLAR1_HOST_REPROJECT_DESIGN_2026_06_30`](SPEC_PILLAR1_HOST_REPROJECT_DESIGN_2026_06_30.md) | Pillar 1 — Host Reproject: Open-Question Resolutions & Design Foundation | conclusions | 2026-06-30 |  |
| [`SPEC_RELEASE_CICD_CORRECTION_2026_06_30`](SPEC_RELEASE_CICD_CORRECTION_2026_06_30.md) | Release CI/CD Correction — remove the `dl.agentmux.ai` fabrication | proposed | 2026-06-30 | replaces part of [`SPEC_UNIFIED_RELEASE_CICD_2026_06_29`](SPEC_UNIFIED_RELEASE_CICD_2026_06_29.md) |
| [`SPEC_STRONG_REDUCER_AUTHORITY_LAYOUT_2026_06_30`](SPEC_STRONG_REDUCER_AUTHORITY_LAYOUT_2026_06_30.md) | SPEC — Strong Reducer-Authority for Layout (Intent-Driven srv Reducer) | implemented | 2026-06-30 |  |
| [`SPEC_V1_MCP_SKILLS_PRIMITIVES_2026_06_30`](SPEC_V1_MCP_SKILLS_PRIMITIVES_2026_06_30.md) | SPEC: v1 — MCP Servers & Skills as first-class primitives | draft | 2026-06-30 |  |
| [`SPEC_AGENT_PANE_HEADER_NAME_PRECEDENCE_2026_06_29`](SPEC_AGENT_PANE_HEADER_NAME_PRECEDENCE_2026_06_29.md) | SPEC: Agent Pane Header — Name Precedence + Drop "continued" Chip | draft | 2026-06-29 |  |
| [`SPEC_ARCHITECTURE_HEALTH_AND_REFACTOR_2026_06_29`](SPEC_ARCHITECTURE_HEALTH_AND_REFACTOR_2026_06_29.md) | Architecture Health Assessment & Refactor Proposal | assessment | 2026-06-29 |  |
| [`SPEC_GRACEFUL_OOM_EXIT_2026_06_29`](SPEC_GRACEFUL_OOM_EXIT_2026_06_29.md) | Graceful OOM Exit — Own the Death, Explain the Reason | draft | 2026-06-29 |  |
| [`SPEC_MSSTORE_AUTOMATED_RELEASE_2026_06_29`](SPEC_MSSTORE_AUTOMATED_RELEASE_2026_06_29.md) | SPEC: Automated Microsoft Store Release (msstore CLI + GitHub Actions) | draft | 2026-06-29 |  |
| [`SPEC_PATCHED_MACOS_CEF_FRAMEWORK_RELEASE_2026_06_29`](SPEC_PATCHED_MACOS_CEF_FRAMEWORK_RELEASE_2026_06_29.md) | SPEC: Patched macOS CEF Framework — Release Pipeline + CI Wiring | proposed | 2026-06-29 |  |
| [`SPEC_PILLAR2_WIRE_RECONCILE_QUIT_2026_06_29`](SPEC_PILLAR2_WIRE_RECONCILE_QUIT_2026_06_29.md) | Pillar 2 — Wire `reconcile_quit` as the Single Lifecycle Authority | implementation | 2026-06-29 |  |
| [`SPEC_UNIFIED_RELEASE_CICD_2026_06_29`](SPEC_UNIFIED_RELEASE_CICD_2026_06_29.md) | Unified Release CI/CD — agentmux + MS Store + Landing Page | draft | 2026-06-29 | partly replaced by [`SPEC_RELEASE_CICD_CORRECTION_2026_06_30`](SPEC_RELEASE_CICD_CORRECTION_2026_06_30.md) |
| [`SPEC_WIN10_PAGEFILE_OOM_CRASH_2026_06_29`](SPEC_WIN10_PAGEFILE_OOM_CRASH_2026_06_29.md) | Win10 Commit-Limit OOM — Addendum: Free-Disk Regression & the 0xE0000008 Crash Class | addendum | 2026-06-29 |  |
| [`SPEC_WORKING_STATE_LIVENESS_MODEL_2026_06_29`](SPEC_WORKING_STATE_LIVENESS_MODEL_2026_06_29.md) | SPEC: "Working…" State — Liveness Model (rethink, not rewrite) | draft | 2026-06-29 |  |
| [`SPEC_AGENT_APP_API_MCP_BINDINGS_2026_06_28`](SPEC_AGENT_APP_API_MCP_BINDINGS_2026_06_28.md) | SPEC: MuxAPI — MCP is the Agent Entry Point | draft | 2026-06-28 |  |
| [`SPEC_AGENT_STATUS_LABELS_2026_06_27`](SPEC_AGENT_STATUS_LABELS_2026_06_27.md) | Agent Status Labels — Richer Working State UX | draft | 2026-06-27 |  |
| [`SPEC_PANE_MINIMIZE_COLUMN_DISSOLVE_2026_06_27`](SPEC_PANE_MINIMIZE_COLUMN_DISSOLVE_2026_06_27.md) | SPEC — Pane Minimize: Column Dissolve on Full-Column Collapse | proposed | 2026-06-27 |  |
| [`SPEC_SPLASH_TELEMETRY_LINUX_2026_06_27`](SPEC_SPLASH_TELEMETRY_LINUX_2026_06_27.md) | SPEC: Splash Startup Telemetry — Linux | proposed | 2026-06-27 |  |
| [`SPEC_TOOL_BLOCK_SINGLE_LEFT_BAR_2026_06_27`](SPEC_TOOL_BLOCK_SINGLE_LEFT_BAR_2026_06_27.md) | SPEC: Tool Block Single Left Bar | proposed | 2026-06-27 |  |
| [`SPEC_UPGRADE_PANEL_2026_06_27`](SPEC_UPGRADE_PANEL_2026_06_27.md) | Maintenance Section in InstancePanel | proposed | 2026-06-27 |  |
| [`SPEC_MEMORY_ANALYSIS_2026_06_26`](SPEC_MEMORY_ANALYSIS_2026_06_26.md) | Memory Analysis — AgentMux Long-Running Stability | none | 2026-06-26 |  |
| [`SPEC_STATUSBAR_POPOVER_POSITION_WIN10_2026_06_26`](SPEC_STATUSBAR_POPOVER_POSITION_WIN10_2026_06_26.md) | SPEC: Status-Bar Popover Position Bug (Windows — browser pane open) | rootcause | 2026-06-26 |  |
| [`SPEC_TOOL_PREVIEW_REFINEMENTS_2026_06_26`](SPEC_TOOL_PREVIEW_REFINEMENTS_2026_06_26.md) | SPEC — Tool Preview Refinements: Word-wrap + Independent Zoom | implemented | 2026-06-26 |  |
| [`SPEC_WINDOWS_LIFECYCLE_ROBUSTNESS_2026_06_26`](SPEC_WINDOWS_LIFECYCLE_ROBUSTNESS_2026_06_26.md) | Windows Lifecycle Robustness — Surviving External Termination | active | 2026-06-26 |  |
| [`REPORT_AUTH_ARCHITECTURE_2026_06_25`](REPORT_AUTH_ARCHITECTURE_2026_06_25.md) | Auth Architecture Report — AgentMux | historical | 2026-06-25 |  |
| [`SPEC_COMPOSER_STRIP_AND_HOST_POLISH_2026_06_25`](SPEC_COMPOSER_STRIP_AND_HOST_POLISH_2026_06_25.md) | Spec: Composer Strip Polish + Context Compaction Indicator + Host Type Coloring | draft | 2026-06-25 |  |
| [`SPEC_CRON_LOOP_ROBUSTNESS_2026_06_25`](SPEC_CRON_LOOP_ROBUSTNESS_2026_06_25.md) | Cron & Loop Robustness — Research + Design | draft | 2026-06-25 |  |
| [`SPEC_DEV_WINDOW_TITLE_ARG_2026_06_25`](SPEC_DEV_WINDOW_TITLE_ARG_2026_06_25.md) | Spec: `task dev TITLE="..."` — per-session window title for dev builds | implemented | 2026-06-25 |  |
| [`SPEC_INSTALL_MODAL_VERSION_DISPLAY_2026_06_25`](SPEC_INSTALL_MODAL_VERSION_DISPLAY_2026_06_25.md) | SPEC: Show CLI Version in Agent Install Modal | draft | 2026-06-25 |  |
| [`SPEC_LINUX_APPIMAGE_PER_BUILD_CHANNEL_2026_06_25`](SPEC_LINUX_APPIMAGE_PER_BUILD_CHANNEL_2026_06_25.md) | SPEC: Linux AppImage Per-Build Channel Isolation | proposed | 2026-06-25 |  |
| [`SPEC_LOCAL_CHANNEL_PRUNER_2026_06_25`](SPEC_LOCAL_CHANNEL_PRUNER_2026_06_25.md) | Spec: Local Build Channel Pruner | draft | 2026-06-25 |  |
| [`SPEC_README_AUDIT_2026_06_25`](SPEC_README_AUDIT_2026_06_25.md) | README Audit — 2026-06-25 | none | 2026-06-25 |  |
| [`SPEC_SETTINGS_PANE_2026_06_25`](SPEC_SETTINGS_PANE_2026_06_25.md) | Spec: Settings → Widget Pane with UI Form | draft | 2026-06-25 |  |
| [`SPEC_SLASH_TERMINAL_COMMAND_2026_06_25`](SPEC_SLASH_TERMINAL_COMMAND_2026_06_25.md) | SPEC: `/terminal` Slash Command — Open Agent CWD in New Terminal Pane | draft | 2026-06-25 |  |
| [`SPEC_SPLASH_STARTUP_TELEMETRY_2026_06_25`](SPEC_SPLASH_STARTUP_TELEMETRY_2026_06_25.md) | Spec: Splash Screen Startup Telemetry | draft | 2026-06-25 |  |
| [`SPEC_BUILDER_MACOS_LINUX_CI_2026_06_24`](SPEC_BUILDER_MACOS_LINUX_CI_2026_06_24.md) | SPEC: agentmux-builder — macOS + Linux CI Release Workflows | draft | 2026-06-24 |  |
| [`SPEC_GLOBAL_IDENTITY_MEMORY_DRONE_2026_06_24`](SPEC_GLOBAL_IDENTITY_MEMORY_DRONE_2026_06_24.md) | SPEC — Global Identity, Memory, and Drone Definitions | proposed | 2026-06-24 |  |
| [`SPEC_INSTANCE_PANEL_FLOATING_PANES_SECTION_2026_06_24`](SPEC_INSTANCE_PANEL_FLOATING_PANES_SECTION_2026_06_24.md) | Spec: Floating Panes Section in Instance Panel | draft | 2026-06-24 |  |
| [`SPEC_LONG_RUNNING_PROCESS_UX_2026_06_24`](SPEC_LONG_RUNNING_PROCESS_UX_2026_06_24.md) | SPEC — Long-Running Process UX: Working Stuck + Red X | proposed | 2026-06-24 |  |
| [`SPEC_MESSAGING_INTEGRATIONS_PLAN_2026_06_24`](SPEC_MESSAGING_INTEGRATIONS_PLAN_2026_06_24.md) | Spec: Messaging App Integrations — Unified Plan | draft | 2026-06-24 |  |
| [`SPEC_MESSAGING_INTEGRATION_DISCORD_POC_2026_06_24`](SPEC_MESSAGING_INTEGRATION_DISCORD_POC_2026_06_24.md) | Spec: Messaging App Integration — Discord POC | draft | 2026-06-24 |  |
| [`SPEC_MIGRATION_FRAMEWORK_2026_06_24`](SPEC_MIGRATION_FRAMEWORK_2026_06_24.md) | Migration Framework Spec | implemented | 2026-06-24 |  |
| [`SPEC_PANE_MINIMIZE_CARET_BUG_2026_06_24`](SPEC_PANE_MINIMIZE_CARET_BUG_2026_06_24.md) | SPEC — Pane Minimize Caret Not Flipping | proposed | 2026-06-24 |  |
| [`SPEC_PANE_MINIMIZE_REFINEMENTS_2026_06_24`](SPEC_PANE_MINIMIZE_REFINEMENTS_2026_06_24.md) | SPEC — Pane Minimize Refinements | proposed | 2026-06-24 |  |
| [`SPEC_WIDGET_CONTEXT_MENU_OPEN_ACTIONS_2026_06_24`](SPEC_WIDGET_CONTEXT_MENU_OPEN_ACTIONS_2026_06_24.md) | SPEC: Widget Context Menu — "Open in New Window" + "Open in Floating Pane" | draft | 2026-06-24 |  |
| [`SPEC_AGENT_COMPOSER_STRIP_REDESIGN_2026_06_23`](SPEC_AGENT_COMPOSER_STRIP_REDESIGN_2026_06_23.md) | SPEC: Agent Composer Strip Redesign — Model/Effort Dropdowns + Shell History + Context Text | draft | 2026-06-23 |  |
| [`SPEC_AGENT_PANE_HEADER_COLOR_THEME_2026_06_23`](SPEC_AGENT_PANE_HEADER_COLOR_THEME_2026_06_23.md) | SPEC: Agent Pane Header Color Theme (Right-Click Picker) | draft | 2026-06-23 |  |
| [`SPEC_NIGHTLY_CROSS_PLATFORM_BUILDS_2026_06_23`](SPEC_NIGHTLY_CROSS_PLATFORM_BUILDS_2026_06_23.md) | SPEC — Nightly cross-platform CI builds | none | 2026-06-23 |  |
| [`SPEC_WRITE_TOOL_MD_RENDER_2026_06_23`](SPEC_WRITE_TOOL_MD_RENDER_2026_06_23.md) | SPEC: Render `.md` content as markdown in the Write tool overlay | implemented | 2026-06-23 |  |
| [`SPEC_AGENT_BUSY_ANTS_REFINEMENT_2026_06_22`](SPEC_AGENT_BUSY_ANTS_REFINEMENT_2026_06_22.md) | Agent Busy Bar (Marching Ants) Refinement | proposed | 2026-06-22 |  |
| [`SPEC_AGENT_ZOOM_PERSISTENCE_2026_06_22`](SPEC_AGENT_ZOOM_PERSISTENCE_2026_06_22.md) | Per-agent zoom persistence | proposed | 2026-06-22 |  |
| [`SPEC_CI_TEST_RUNNER_2026_06_22`](SPEC_CI_TEST_RUNNER_2026_06_22.md) | SPEC — CI test runner on public GitHub-hosted runners | none | 2026-06-22 |  |
| [`SPEC_FLOATING_PANE_DND_RETHINK_2026_06_22`](SPEC_FLOATING_PANE_DND_RETHINK_2026_06_22.md) | Floating-pane DnD lifecycle — architecture rethink | proposed | 2026-06-22 |  |
| [`SPEC_MACOS_REOPEN_NEW_WINDOW_2026_06_22`](SPEC_MACOS_REOPEN_NEW_WINDOW_2026_06_22.md) | SPEC: macOS reopen → open a new window (kill "AgentMux is not responding") | none | 2026-06-22 |  |
| [`SPEC_REDUCER_SSOT_CONSOLIDATION_2026_06_22`](SPEC_REDUCER_SSOT_CONSOLIDATION_2026_06_22.md) | SPEC — Reducer single-source-of-truth (SSOT) consolidation | none | 2026-06-22 |  |
| [`SPEC_TOOLCHAIN_MANAGER_EXTERNAL_WIDGETS_2026_06_22`](SPEC_TOOLCHAIN_MANAGER_EXTERNAL_WIDGETS_2026_06_22.md) | Toolchain Manager — External Widgets Extension | proposed | 2026-06-22 |  |
| [`SPEC_TOOL_LOG_INPLACE_ANIMATION_2026_06_22`](SPEC_TOOL_LOG_INPLACE_ANIMATION_2026_06_22.md) | SPEC_TOOL_LOG_INPLACE_ANIMATION_2026_06_22 | none | 2026-06-22 |  |
| [`SPEC_WEBFETCH_CONTENT_VIEW_2026_06_22`](SPEC_WEBFETCH_CONTENT_VIEW_2026_06_22.md) | SPEC: WebFetch content view | implemented | 2026-06-22 |  |
| [`SPEC_WINDOW_COUNT_STALE_ON_VIEWS_CLOSE_2026_06_22`](SPEC_WINDOW_COUNT_STALE_ON_VIEWS_CLOSE_2026_06_22.md) | SPEC — Stale window count "(N)" after closing a Views window | none | 2026-06-22 |  |
| [`SPEC_AGENT_BUSY_ANIMATION_2026_06_21`](SPEC_AGENT_BUSY_ANIMATION_2026_06_21.md) | Agent Busy Animation — Aurora Bar | none | 2026-06-21 |  |
| [`SPEC_EDITOR_MD_PREVIEW_PANEL_2026_06_21`](SPEC_EDITOR_MD_PREVIEW_PANEL_2026_06_21.md) | SPEC — Editor Markdown Live Preview Panel | proposed | 2026-06-21 |  |
| [`SPEC_INSTANCE_LIFECYCLE_CONSOLIDATION_2026_06_21`](SPEC_INSTANCE_LIFECYCLE_CONSOLIDATION_2026_06_21.md) | SPEC — Instance Lifecycle Consolidation | none | 2026-06-21 |  |
| [`SPEC_PANE_MINIMIZE_AND_TOOLCALL_FAILCOLLAPSE_2026_06_21`](SPEC_PANE_MINIMIZE_AND_TOOLCALL_FAILCOLLAPSE_2026_06_21.md) | SPEC — Pane Minimize Button + Failed Tool Call Immediate Collapse | proposed | 2026-06-21 |  |
| [`SPEC_SPLASH_USERINFO_AND_DISABLE_2026_06_21`](SPEC_SPLASH_USERINFO_AND_DISABLE_2026_06_21.md) | SPEC: Splash user-info footer + "disable splash" setting | draft | 2026-06-21 |  |
| [`SPEC_SYSINFO_CHART_ROBUSTNESS_2026_06_21`](SPEC_SYSINFO_CHART_ROBUSTNESS_2026_06_21.md) | Spec: Sysinfo CPU Chart Robustness | proposed | 2026-06-21 |  |
| [`BUG_MACOS26_DUAL_DOCK_ICON_2026_06_20`](BUG_MACOS26_DUAL_DOCK_ICON_2026_06_20.md) | BUG: Dual Dock Icon on macOS 26 Tahoe | none | 2026-06-20 |  |
| [`SPEC_ACTIVITY_DOCK_BOTTOM_MOVE_2026_06_20`](SPEC_ACTIVITY_DOCK_BOTTOM_MOVE_2026_06_20.md) | SPEC: Move Activity Dock to Bottom of Agent Pane | draft | 2026-06-20 |  |
| [`SPEC_AGENT_ERROR_FRAMEWORK_2026_06_20`](SPEC_AGENT_ERROR_FRAMEWORK_2026_06_20.md) | SPEC: Agent Error Framework — Durable Error State + Global Error Surface | none | 2026-06-20 |  |
| [`SPEC_AGENT_PANE_HYPERLINKS_2026_06_20`](SPEC_AGENT_PANE_HYPERLINKS_2026_06_20.md) | SPEC: Aggressive Hyperlink Detection in Agent Pane | draft | 2026-06-20 |  |
| [`SPEC_CEF_LOG_ROBUSTNESS_2026_06_20`](SPEC_CEF_LOG_ROBUSTNESS_2026_06_20.md) | SPEC: Harden two CEF-init log errors (cache_path + debug-port bind) | draft | 2026-06-20 |  |
| [`SPEC_CEF_SANDBOX_2026_06_20`](SPEC_CEF_SANDBOX_2026_06_20.md) | SPEC: Enable CEF Renderer Sandbox | proposed | 2026-06-20 |  |
| [`SPEC_CEF_SANDBOX_WIN_PHASE3_2026_06_20`](SPEC_CEF_SANDBOX_WIN_PHASE3_2026_06_20.md) | SPEC: CEF Windows Renderer Sandbox — Phase 3 | proposed | 2026-06-20 |  |
| [`SPEC_CONTEXT_COMPACTION_NOTIFICATION_2026_06_20`](SPEC_CONTEXT_COMPACTION_NOTIFICATION_2026_06_20.md) | SPEC: Context Compaction Notification | implementation | 2026-06-20 |  |
| [`SPEC_ELIMINATE_BASHWRAP_CONSOLE_WINDOWS_2026_06_20`](SPEC_ELIMINATE_BASHWRAP_CONSOLE_WINDOWS_2026_06_20.md) | SPEC: Eliminate Transparent Console Windows on Windows | draft | 2026-06-20 |  |
| [`SPEC_HOST_CLI_LOGIN_CAPTURE_2026_06_20`](SPEC_HOST_CLI_LOGIN_CAPTURE_2026_06_20.md) | SPEC: Host-side CLI login capture is broken for Claude Code v2.1.183 | draft | 2026-06-20 |  |
| [`SPEC_LINUX_SPLASH_POLISH_2026_06_20`](SPEC_LINUX_SPLASH_POLISH_2026_06_20.md) | SPEC: Linux splash polish (fade-out, multi-monitor centering, rounded corners) | draft | 2026-06-20 |  |
| [`SPEC_LINUX_SPLASH_SESSION_AWARE_2026_06_20`](SPEC_LINUX_SPLASH_SESSION_AWARE_2026_06_20.md) | SPEC: Session-aware Linux startup splash (X11 + Wayland) | draft | 2026-06-20 |  |
| [`SPEC_MUXBUS_GITHUB_REVIEW_NOTIFICATIONS_2026_06_20`](SPEC_MUXBUS_GITHUB_REVIEW_NOTIFICATIONS_2026_06_20.md) | SPEC: MuxBus — GitHub PR review notifications (end-to-end MVP) | historical | 2026-06-20 |  |
| [`SPEC_PANE_TEAROFF_MOTHER_RESIZE_2026_06_20`](SPEC_PANE_TEAROFF_MOTHER_RESIZE_2026_06_20.md) | Pane Tear-Off — Mother Window Resize | historical | 2026-06-20 |  |
| [`SPEC_POOL_COVERAGE_AND_ROADMAP_2026_06_20`](SPEC_POOL_COVERAGE_AND_ROADMAP_2026_06_20.md) | Pre-warmed Window Pool — Coverage Map and Implementation Roadmap | living | 2026-06-20 |  |
| [`SPEC_PROVIDER_ISOLATION_2026_06_20`](SPEC_PROVIDER_ISOLATION_2026_06_20.md) | SPEC: Provider environment isolation — never touch the user's `~/.claude` or global CLI | proposed | 2026-06-20 |  |
| [`SPEC_REAUTH_FROM_AUTH_ERROR_2026_06_20`](SPEC_REAUTH_FROM_AUTH_ERROR_2026_06_20.md) | SPEC: Re-authentication from Agent Auth Failure | active | 2026-06-20 |  |
| [`SPEC_TAB_UI_REFINEMENTS_2026_06_20`](SPEC_TAB_UI_REFINEMENTS_2026_06_20.md) | SPEC: Tab UI Refinements | proposed | 2026-06-20 |  |
| [`SPEC_VOICE_STT_ENGINE_2026_06_20`](SPEC_VOICE_STT_ENGINE_2026_06_20.md) | SPEC: Voice STT engine — capture-and-send to Whisper | draft | 2026-06-20 |  |
| [`SPEC_AGENT_PANE_MEMORY_IDENTITY_MODALS_2026_06_19`](SPEC_AGENT_PANE_MEMORY_IDENTITY_MODALS_2026_06_19.md) | Agent Pane Memory & Identity Modals | draft | 2026-06-19 |  |
| [`SPEC_MCP_SETNAME_TARGET_ID_2026_06_19`](SPEC_MCP_SETNAME_TARGET_ID_2026_06_19.md) | SPEC: `SetName` explicit target-id parameter | implementing | 2026-06-19 |  |
| [`SPEC_POOL_PHASE7_MACOS_LINUX_2026_06_19`](SPEC_POOL_PHASE7_MACOS_LINUX_2026_06_19.md) | Phase 7 — Pre-warmed Window Pool for macOS and Linux | implemented | 2026-06-19 |  |
| [`SPEC_SWARM_TREE_REDESIGN_2026_06_19`](SPEC_SWARM_TREE_REDESIGN_2026_06_19.md) | Swarm View Tree Redesign | draft | 2026-06-19 |  |
| [`SPEC_TITLEBAR_CONTEXTMENU_REWORK_2026_06_19`](SPEC_TITLEBAR_CONTEXTMENU_REWORK_2026_06_19.md) | Spec: Title Bar Context Menu Rework & Reusable PopoverMenu | proposed | 2026-06-19 |  |
| [`SPEC_WEBSEARCH_RICH_VIEW_2026_06_19`](SPEC_WEBSEARCH_RICH_VIEW_2026_06_19.md) | SPEC: Web-search rich result view | proposed | 2026-06-19 |  |
| [`SPEC_WRITE_TOOL_CONTENT_VIEW_2026_06_19`](SPEC_WRITE_TOOL_CONTENT_VIEW_2026_06_19.md) | SPEC: Write tool expanded content view | implemented | 2026-06-19 |  |
| [`SPEC_AGENT_OSC_TITLE_ACTIVITY_2026_06_18`](SPEC_AGENT_OSC_TITLE_ACTIVITY_2026_06_18.md) | SPEC: Agent Pane Activity Label from Claude CLI OSC Window-Title Sequences | draft | 2026-06-18 |  |
| [`SPEC_HOST_VS_CONTAINER_AGENTS_2026_06_18`](SPEC_HOST_VS_CONTAINER_AGENTS_2026_06_18.md) | Spec: Host vs Container Agent Differentiation | proposed | 2026-06-18 |  |
| [`SPEC_MACOS_LAUNCH_COHERENCE_2026_06_18`](SPEC_MACOS_LAUNCH_COHERENCE_2026_06_18.md) | SPEC: macOS Launch Coherence — Per-Version Bundle ID, Reopen Handler, Unix Window Forward | none | 2026-06-18 |  |
| [`SPEC_AGENT_API_FIRST_CLASS_SURFACE_2026_06_17`](SPEC_AGENT_API_FIRST_CLASS_SURFACE_2026_06_17.md) | Agent API: First-Class Surface (naming, layout, identity, introspection) | draft | 2026-06-17 |  |
| [`SPEC_AGENT_PICKER_TILE_GRID_2026_06_17`](SPEC_AGENT_PICKER_TILE_GRID_2026_06_17.md) | Agent picker: tile-grid layout | draft | 2026-06-17 |  |
| [`SPEC_CONTEXT_VISIBILITY_2026_06_17`](SPEC_CONTEXT_VISIBILITY_2026_06_17.md) | SPEC: Context & Token Visibility — what we can show the user, and how | draft | 2026-06-17 |  |
| [`SPEC_EDITOR_AND_APP_FIND_2026_06_17`](SPEC_EDITOR_AND_APP_FIND_2026_06_17.md) | Find: in-editor & app-wide | draft | 2026-06-17 |  |
| [`SPEC_EDITOR_FILE_ENCODINGS_2026_06_17`](SPEC_EDITOR_FILE_ENCODINGS_2026_06_17.md) | Editor file encodings (beyond UTF-8) | draft | 2026-06-17 |  |
| [`SPEC_HELP_EXTERNAL_LINKS_AND_RESTORE_2026_06_17`](SPEC_HELP_EXTERNAL_LINKS_AND_RESTORE_2026_06_17.md) | SPEC: External-link routing + single robust "Restore" recovery | implemented | 2026-06-17 |  |
| [`SPEC_TOOL_OUTPUT_TEE_AND_TERMINAL_RENDER_2026_06_17`](SPEC_TOOL_OUTPUT_TEE_AND_TERMINAL_RENDER_2026_06_17.md) | SPEC: Tee redirected tool output to the feed + render tool output as a terminal | implemented | 2026-06-17 |  |
| [`SPEC_TOOL_RESULT_RENDERER_REGISTRY_2026_06_17`](SPEC_TOOL_RESULT_RENDERER_REGISTRY_2026_06_17.md) | SPEC: Tool-result renderer registry (rich, per-tool result UIs that scale) | implemented | 2026-06-17 |  |
| [`PLAN_TOOL_BLOCK_SCROLL_DRIVEN_COLLAPSE_2026_06_16`](PLAN_TOOL_BLOCK_SCROLL_DRIVEN_COLLAPSE_2026_06_16.md) | Implementation Plan: Scroll-Driven Tool-Block Collapse | draft | 2026-06-16 |  |
| [`SPEC_AGENT_FAILURE_RECOVERY_UI_2026_06_16`](SPEC_AGENT_FAILURE_RECOVERY_UI_2026_06_16.md) | SPEC: Agent Failure Recovery UI (per-error-class actions) | none | 2026-06-16 |  |
| [`SPEC_INJECT_AT_TOOL_BOUNDARY_2026_06_16`](SPEC_INJECT_AT_TOOL_BOUNDARY_2026_06_16.md) | SPEC: Deliver a queued message mid-turn (at the next tool-call boundary) instead of waiting for idle | implemented | 2026-06-16 |  |
| [`SPEC_MCP_LOOP_TOOL_2026_06_16`](SPEC_MCP_LOOP_TOOL_2026_06_16.md) | SPEC: MCP `Loop` / `LoopStop` tools — recurring prompt injection | implemented | 2026-06-16 |  |
| [`SPEC_MEMORY_PRESSURE_SUPERVISION_2026_06_16`](SPEC_MEMORY_PRESSURE_SUPERVISION_2026_06_16.md) | Memory-Pressure Supervision & Graceful Degradation (host / instance level) | active | 2026-06-16 |  |
| [`SPEC_MUXBUS_AGENT_DISCOVERY_AND_PERSISTENT_DELIVERY_2026_06_16`](SPEC_MUXBUS_AGENT_DISCOVERY_AND_PERSISTENT_DELIVERY_2026_06_16.md) | MuxBus — Persistent-Agent Delivery & Unified Agent Discovery | implemented | 2026-06-16 |  |
| [`SPEC_OPENEDITOR_FLOATING_AND_COLLAPSED_TREE_2026_06_16`](SPEC_OPENEDITOR_FLOATING_AND_COLLAPSED_TREE_2026_06_16.md) | SPEC: OpenEditor — collapsed file-tree + floating-pane support | draft | 2026-06-16 |  |
| [`SPEC_TERMINAL_INPUT_PRIORITY_OVER_SYSINFO_2026_06_16`](SPEC_TERMINAL_INPUT_PRIORITY_OVER_SYSINFO_2026_06_16.md) | SPEC: Terminal I/O Has Complete Priority Over Perf Monitoring | active | 2026-06-16 |  |
| [`SPEC_AGENT_CONTROL_PROTOCOL_2026_06_15`](SPEC_AGENT_CONTROL_PROTOCOL_2026_06_15.md) | SPEC: Agent Control Protocol — fix AskUserQuestion (+ unblock tool-permission UI) and align muxbus delivery | active | 2026-06-15 |  |
| [`SPEC_AGENT_PANE_FORKS_AND_AUX_PINS_2026_06_15`](SPEC_AGENT_PANE_FORKS_AND_AUX_PINS_2026_06_15.md) | SPEC: Agent pane forks + a cohesive auxiliary-pins architecture | implemented | 2026-06-15 |  |
| [`SPEC_ASK_USER_QUESTION_2026_06_15`](SPEC_ASK_USER_QUESTION_2026_06_15.md) | SPEC: AskUserQuestion — interactive agent questions in the agent pane | active | 2026-06-15 |  |
| [`SPEC_BRIDGE_INIT_RECOVERY_2026_06_15`](SPEC_BRIDGE_INIT_RECOVERY_2026_06_15.md) | SPEC: Host-Bridge Init Failure — Self-Heal + Recovery UI | implemented | 2026-06-15 |  |
| [`SPEC_LONG_RUNNING_SHELL_PINNED_DOCK_2026_06_15`](SPEC_LONG_RUNNING_SHELL_PINNED_DOCK_2026_06_15.md) | SPEC: Pinned Activity Dock — Unified Long-Running Activities | active | 2026-06-15 |  |
| [`SPEC_MUXBUS_DELIVERY_HIERARCHY_2026_06_15`](SPEC_MUXBUS_DELIVERY_HIERARCHY_2026_06_15.md) | MuxBus Delivery Hierarchy | historical | 2026-06-15 |  |
| [`SPEC_REMOVE_NODE_HOVER_STRIP_2026_06_15`](SPEC_REMOVE_NODE_HOVER_STRIP_2026_06_15.md) | SPEC: Remove the per-row hover strip (`NodeHoverStrip`) | draft | 2026-06-15 |  |
| [`SPEC_SESSION_DIGEST_AS_PANE_ACCESSORY_2026_06_15`](SPEC_SESSION_DIGEST_AS_PANE_ACCESSORY_2026_06_15.md) | SPEC: Session digest as a Pane Accessory | draft | 2026-06-15 |  |
| [`SPEC_STATUSBAR_CPU_CORES_PANEL_2026_06_15`](SPEC_STATUSBAR_CPU_CORES_PANEL_2026_06_15.md) | SPEC: Status-bar CPU → per-core panel | draft | 2026-06-15 |  |
| [`SPEC_WIDGET_PINBAR_DND_STATE_2026_06_15`](SPEC_WIDGET_PINBAR_DND_STATE_2026_06_15.md) | Spec: Widget Pin-Bar DnD State Machine — Robustness Rethink | proposed | 2026-06-15 |  |
| [`SPEC_AGENT_PANE_STATUS_GRADIENT_2026_06_14`](SPEC_AGENT_PANE_STATUS_GRADIENT_2026_06_14.md) | SPEC: Agent Pane — Status Zones Reorganization + Gradient Progress Bar | draft | 2026-06-14 |  |
| [`SPEC_EDITOR_WIDGET_DEFAULT_UX_2026_06_14`](SPEC_EDITOR_WIDGET_DEFAULT_UX_2026_06_14.md) | SPEC: Editor Widget Default UX — Scratch File + Collapsed Tree | draft | 2026-06-14 |  |
| [`SPEC_FILE_TREE_CONTEXT_MENU_2026_06_14`](SPEC_FILE_TREE_CONTEXT_MENU_2026_06_14.md) | SPEC: File Tree Right-Click Context Menu | draft | 2026-06-14 |  |
| [`SPEC_PERSISTENT_SHELL_PHASE3_STOP_2026_06_14`](SPEC_PERSISTENT_SHELL_PHASE3_STOP_2026_06_14.md) | SPEC: Persistent Shell Node — Phase 3 (Stop / Lifecycle) | draft | 2026-06-14 |  |
| [`SPEC_LINUX_GPU_BACKEND_PRECEDENCE_2026_06_13`](SPEC_LINUX_GPU_BACKEND_PRECEDENCE_2026_06_13.md) | SPEC: Linux GPU Backend Precedence (capability-probed ANGLE selection) | implemented | 2026-06-13 |  |
| [`SPEC_DEV_BADGE_RUNTIME_MODE_2026_06_12`](SPEC_DEV_BADGE_RUNTIME_MODE_2026_06_12.md) | SPEC: "DEV" Badge Shows on Every Build — Runtime-Mode Self-Identification | none | 2026-06-12 |  |
| [`SPEC_WRITE_STATE_NDJSON_RESTORE_2026_06_12`](SPEC_WRITE_STATE_NDJSON_RESTORE_2026_06_12.md) | SPEC: write_state Option 4 — NDJSON-Reconstructed Snapshot (Schema v2) | draft | 2026-06-12 |  |
| [`SPEC_XTERM_PASTE_TRUNCATION_2026_06_12`](SPEC_XTERM_PASTE_TRUNCATION_2026_06_12.md) | SPEC: xterm Terminal Paste Truncation Fix | proposed | 2026-06-12 |  |
| [`SPEC_AGENT_FAILURE_DIAGNOSTICS_2026_06_11`](SPEC_AGENT_FAILURE_DIAGNOSTICS_2026_06_11.md) | SPEC: Agent Failure Diagnostics — Surfacing the "Why" Behind a Non-Zero Exit | none | 2026-06-11 |  |
| [`SPEC_CONTAINER_PANE_SUPPORT_2026_06_11`](SPEC_CONTAINER_PANE_SUPPORT_2026_06_11.md) | SPEC: Container Pane Support | draft | 2026-06-11 |  |
| [`SPEC_PERSISTENT_SHELL_NODE_2026_06_11`](SPEC_PERSISTENT_SHELL_NODE_2026_06_11.md) | SPEC: Persistent Shell Node in the Agent Pane | draft | 2026-06-11 |  |
| [`SPEC_REMOVE_BOOKMARKS_2026_06_11`](SPEC_REMOVE_BOOKMARKS_2026_06_11.md) | SPEC: Remove Bookmark Feature — 2026-06-11 | none | 2026-06-11 |  |
| [`SPEC_TERM_SCROLLBAR_ZERO_GAP_2026_06_10`](SPEC_TERM_SCROLLBAR_ZERO_GAP_2026_06_10.md) | SPEC: Zero-Width Terminal Gap at All Zoom Levels | draft | 2026-06-10 |  |
| [`SPEC_AGENT_PANE_COLORIZATION_2026_06_09`](SPEC_AGENT_PANE_COLORIZATION_2026_06_09.md) | SPEC: Agent Pane Output Colorization | draft | 2026-06-09 |  |
| [`SPEC_AGENT_PANE_RESPONSIVE_AUX_INFO_2026_06_09`](SPEC_AGENT_PANE_RESPONSIVE_AUX_INFO_2026_06_09.md) | SPEC: Responsive Aux Info + Color System for Agent Pane Tool Blocks | proposed | 2026-06-09 |  |
| [`SPEC_TOOL_BLOCK_INTERACTION_HOLD_AND_GLOB_EXPAND_2026_06_09`](SPEC_TOOL_BLOCK_INTERACTION_HOLD_AND_GLOB_EXPAND_2026_06_09.md) | SPEC: Tool Block Interaction Hold + Glob Auto-Expand | implemented | 2026-06-09 |  |
| [`SPEC_APP_API_AGENT_DEFINE_2026_06_06`](SPEC_APP_API_AGENT_DEFINE_2026_06_06.md) | SPEC: MuxAPI — `agent.define` (Import / Upsert Agent Definition) | draft | 2026-06-06 |  |
| [`SPEC_LINUX_DOCS_UPDATE_2026_06_06`](SPEC_LINUX_DOCS_UPDATE_2026_06_06.md) | SPEC — Linux documentation catch-up | proposed | 2026-06-06 |  |
| [`SPEC_MULTI_SESSION_AGENT_FORK_2026_06_06`](SPEC_MULTI_SESSION_AGENT_FORK_2026_06_06.md) | SPEC: Multi-Session Agent Fork | draft | 2026-06-06 |  |
| [`SPEC_WINDOW_DRAG_HANDLE_2026_06_06`](SPEC_WINDOW_DRAG_HANDLE_2026_06_06.md) | SPEC: Always-visible window drag handle (grip) in the tab bar | superseded | 2026-06-06 | replaced by [`SPEC_TAB_BAR_DRAG_GUTTER_2026_10_04`](SPEC_TAB_BAR_DRAG_GUTTER_2026_10_04.md) |
| [`SPEC_AGENT_TOOL_CALL_TONES_2026_06_05`](SPEC_AGENT_TOOL_CALL_TONES_2026_06_05.md) | SPEC — Agent tool-call tones (subliminal "talking" voice) | implemented | 2026-06-05 |  |
| [`SPEC_DRONE_CANVAS_NODE_EDITOR_2026_06_05`](SPEC_DRONE_CANVAS_NODE_EDITOR_2026_06_05.md) | SPEC — Drone Canvas: Expansive Node-Graph Editor | none | 2026-06-05 |  |
| [`SPEC_DRONE_INLINE_NODE_PARAMS_2026_06_05`](SPEC_DRONE_INLINE_NODE_PARAMS_2026_06_05.md) | SPEC — Drone: Inline In-Node Parameter Editing | none | 2026-06-05 |  |
| [`SPEC_EARLY_ALPHA_WARNING_2026_06_05`](SPEC_EARLY_ALPHA_WARNING_2026_06_05.md) | SPEC: Early Alpha Warning — README & Microsoft Store Partner Center | proposed | 2026-06-05 |  |
| [`SPEC_FLOATER_DRAG_FIX_PLAN_2026_06_05`](SPEC_FLOATER_DRAG_FIX_PLAN_2026_06_05.md) | Fix Plan — Floater Drag Remaining Issues | none | 2026-06-05 |  |
| [`SPEC_LAUNCHER_LINUX_PACKAGED_AND_SPLASH_2026_06_05`](SPEC_LAUNCHER_LINUX_PACKAGED_AND_SPLASH_2026_06_05.md) | SPEC: Launcher + reducer/saga parity on Linux + Linux splash | proposed | 2026-06-05 |  |
| [`SPEC_PANE_RESIZE_AND_FLOATER_DRAG_NATIVE_LOOP_2026_06_05`](SPEC_PANE_RESIZE_AND_FLOATER_DRAG_NATIVE_LOOP_2026_06_05.md) | Spec (v2) — Floating-pane drag — host-side manual loop | draft | 2026-06-05 |  |
| [`SPEC_PROVIDER_PINNED_AUTH_2026_06_05`](SPEC_PROVIDER_PINNED_AUTH_2026_06_05.md) | Spec: Provider-Pinned, Instance-Independent Auth | implementing | 2026-06-05 | replaces [`provider-auth-isolation`](provider-auth-isolation.md) |
| [`SPEC_SOUND_NOTIFICATIONS_2026_06_05`](SPEC_SOUND_NOTIFICATIONS_2026_06_05.md) | SPEC — Sound notifications subsystem | implemented | 2026-06-05 |  |
| [`SPEC_TOPBAR_PROGRESSIVE_COLLAPSE_2026_06_05`](SPEC_TOPBAR_PROGRESSIVE_COLLAPSE_2026_06_05.md) | SPEC — Top Bar Progressive Collapse (3-tier widget + tab responsive system) | none | 2026-06-05 |  |
| [`SPEC_CEF_148_LINUX_FORWARD_PORT_2026_06_04`](SPEC_CEF_148_LINUX_FORWARD_PORT_2026_06_04.md) | CEF 148 — Linux Drag/Right-Click/Transparency Forward-Port | proposed | 2026-06-04 |  |
| [`SPEC_MULTI_INSTANCE_ISOLATION_HARDENING_2026_06_03`](SPEC_MULTI_INSTANCE_ISOLATION_HARDENING_2026_06_03.md) | SPEC: Multi-Instance Isolation Hardening & Crash-Safety Verification | draft | 2026-06-03 |  |
| [`SPEC_TAB_CONTENT_FOLDER_SURFACE_2026_06_03`](SPEC_TAB_CONTENT_FOLDER_SURFACE_2026_06_03.md) | SPEC — Workspace tabs as a continuous surface with their content ("folder" model) | draft | 2026-06-03 |  |
| [`SPEC_WINDOWS_CEF_BUNDLE_VERSION_INTEGRITY_2026_06_03`](SPEC_WINDOWS_CEF_BUNDLE_VERSION_INTEGRITY_2026_06_03.md) | SPEC: Windows CEF Bundle Version Integrity & Loud Startup Failure | draft | 2026-06-03 |  |
| [`SPEC_ADD_PROVIDERS_QWEN_AIDER_2026_06_02`](SPEC_ADD_PROVIDERS_QWEN_AIDER_2026_06_02.md) | SPEC: Add Qwen Code & aider as agent providers | draft | 2026-06-02 |  |
| [`SPEC_AGENT_PANE_LAYOUT_REDUCER_2026_06_02`](SPEC_AGENT_PANE_LAYOUT_REDUCER_2026_06_02.md) | Agent-Pane Layout State Machine — unify zoom + virtualization + tool-expansion into one reducer | implemented | 2026-06-02 |  |
| [`SPEC_TOOL_BLOCK_COLLAPSED_OVERLAY_LAYOUT_2026_06_02`](SPEC_TOOL_BLOCK_COLLAPSED_OVERLAY_LAYOUT_2026_06_02.md) | Collapsed Tool Overlays Are Laid Out While Hidden → Slow Zoom/Scroll | fix | 2026-06-02 |  |
| [`SPEC_AGENT_PANE_VIRTUALIZATION_ZOOM_OVERLAP_2026_06_01`](SPEC_AGENT_PANE_VIRTUALIZATION_ZOOM_OVERLAP_2026_06_01.md) | Agent-Pane Virtualization Overlap Under Zoom | active | 2026-06-01 |  |
| [`SPEC_GATED_RENDERER_RECOVERY_2026_06_01`](SPEC_GATED_RENDERER_RECOVERY_2026_06_01.md) | Gated Renderer Recovery — Memory-Aware Crash Handling | active | 2026-06-01 |  |
| [`SPEC_PORTABLE_SOURCE_MAPS_2026_06_01`](SPEC_PORTABLE_SOURCE_MAPS_2026_06_01.md) | Source Maps in Portable Builds | implemented | 2026-06-01 |  |
| [`SPEC_VERSION_ISOLATION_2026_06_01`](SPEC_VERSION_ISOLATION_2026_06_01.md) | Version Isolation — Spec & Fix Plan | p | 2026-06-01 |  |
| [`SPEC_LAUNCHER_MACOS_PACKAGED_AND_SPLASH_2026_05_31`](SPEC_LAUNCHER_MACOS_PACKAGED_AND_SPLASH_2026_05_31.md) | SPEC: Launcher in packaged macOS builds + restore the splash + tear-off crash | proposed | 2026-05-31 |  |
| [`SPEC_TERMINAL_PREDICTIVE_LOCAL_ECHO_2026_05_31`](SPEC_TERMINAL_PREDICTIVE_LOCAL_ECHO_2026_05_31.md) | SPEC: Terminal Predictive Local Echo | draft | 2026-05-31 |  |
| [`SPEC_AGENT_PANE_MESSAGE_ENTER_ANIMATION_2026_05_30`](SPEC_AGENT_PANE_MESSAGE_ENTER_ANIMATION_2026_05_30.md) | SPEC: Agent Pane — New Message Enter Animation | proposed | 2026-05-30 |  |
| [`SPEC_LAUNCHER_MACOS_DEV_INTEGRATION_2026_05_30`](SPEC_LAUNCHER_MACOS_DEV_INTEGRATION_2026_05_30.md) | SPEC: Integrating `agentmux-launcher` into macOS / Linux `task dev` | proposed | 2026-05-30 |  |
| [`SPEC_LINUX_FLOATING_PANE_TEAROFF_2026_05_30`](SPEC_LINUX_FLOATING_PANE_TEAROFF_2026_05_30.md) | Linux floating-pane tear-off — implementation spec | proposed | 2026-05-30 |  |
| [`SPEC_MACOS_PACKAGING_2026_05_30`](SPEC_MACOS_PACKAGING_2026_05_30.md) | Spec: macOS packaging — signed, launchable `AgentMux.app` / `.dmg` | proposed | 2026-05-30 |  |
| [`SPEC_MSIX_PACKAGING_2026_05_30`](SPEC_MSIX_PACKAGING_2026_05_30.md) | SPEC: MSIX Packaging for the Microsoft Store | none | 2026-05-30 |  |
| [`SPEC_PANE_FILE_DROP_2026_05_30`](SPEC_PANE_FILE_DROP_2026_05_30.md) | SPEC: Drag-and-drop files into Terminal and Agent panes | implemented | 2026-05-30 |  |
| [`SPEC_PANE_ICON_AND_TEXT_VISIBILITY_2026_05_30`](SPEC_PANE_ICON_AND_TEXT_VISIBILITY_2026_05_30.md) | SPEC: Pane Icon and Text Visibility Pass | draft | 2026-05-30 |  |
| [`SPEC_SUPPRESS_OS_CREDENTIAL_PROMPTS_2026_05_30`](SPEC_SUPPRESS_OS_CREDENTIAL_PROMPTS_2026_05_30.md) | Spec: Never request OS credential / keychain access (all runtime modes) | proposed | 2026-05-30 |  |
| [`SPEC_TERMINAL_FLOW_CONTROL_2026_05_30`](SPEC_TERMINAL_FLOW_CONTROL_2026_05_30.md) | SPEC: Terminal flow control (PTY backpressure) | draft | 2026-05-30 |  |
| [`SPEC_TERM_DOUBLE_RAF_TEAROUT_2026_05_30`](SPEC_TERM_DOUBLE_RAF_TEAROUT_2026_05_30.md) | SPEC: Remove the terminal Stage-1 RAF write-coalescer (double-rAF) | implemented | 2026-05-30 |  |
| [`SPEC_TOOL_OUTPUT_CAP_2026_05_30`](SPEC_TOOL_OUTPUT_CAP_2026_05_30.md) | SPEC: Tool-Output Render Cap — interim DOM-bloat mitigation | none | 2026-05-30 |  |
| [`PLAN_INPUT_RESPONSIVENESS_EXECUTION_2026_05_29`](PLAN_INPUT_RESPONSIVENESS_EXECUTION_2026_05_29.md) | PLAN: Execute SPEC_INPUT_RESPONSIVENESS — terminal + agent pane | draft | 2026-05-29 |  |
| [`SPEC_FLOATING_PANE_EDGE_RESIZE_2026_05_29`](SPEC_FLOATING_PANE_EDGE_RESIZE_2026_05_29.md) | SPEC: Floating-pane edge-resize (Win32) | implemented | 2026-05-29 |  |
| [`SPEC_INPUT_RESPONSIVENESS_TERMINAL_AND_AGENT_2026_05_29`](SPEC_INPUT_RESPONSIVENESS_TERMINAL_AND_AGENT_2026_05_29.md) | SPEC: Input Responsiveness — Terminal and Agent Pane | draft | 2026-05-29 |  |
| [`SPEC_MACOS_FLOATING_PANE_TEAROFF_2026_05_29`](SPEC_MACOS_FLOATING_PANE_TEAROFF_2026_05_29.md) | macOS floating-pane tear-off — implementation spec | proposed | 2026-05-29 |  |
| [`SPEC_MACOS_TEAROFF_STABILITY_2026_05_29`](SPEC_MACOS_TEAROFF_STABILITY_2026_05_29.md) | macOS Tear-off Stability — implementation spec | proposed | 2026-05-29 |  |
| [`SPEC_PANE_REFLOW_ANIMATION_2026_05_29`](SPEC_PANE_REFLOW_ANIMATION_2026_05_29.md) | SPEC: Coordinated Pane Reflow Animation (DOM + native browser panes) | none | 2026-05-29 |  |
| [`SPEC_UPDATEAGENTINSTANCE_PARTIAL_UPDATE_2026_05_29`](SPEC_UPDATEAGENTINSTANCE_PARTIAL_UPDATE_2026_05_29.md) | SPEC: `updateagentinstance` partial-update refactor (2026-05-29) | scope | 2026-05-29 |  |
| [`SPEC_WINDOW_DRAG_MANUAL_MOVE_LOOP_2026_05_29`](SPEC_WINDOW_DRAG_MANUAL_MOVE_LOOP_2026_05_29.md) | Window drag — host-side manual native move loop (Windows) | none | 2026-05-29 |  |
| [`SPEC_WINDOW_DRAG_NATIVE_MOVE_LOOP_2026_05_29`](SPEC_WINDOW_DRAG_NATIVE_MOVE_LOOP_2026_05_29.md) | Window drag → OS native move loop (Windows) | none | 2026-05-29 |  |
| [`SPEC_LOCAL_BUILD_VERSIONING_2026_05_28`](SPEC_LOCAL_BUILD_VERSIONING_2026_05_28.md) | SPEC: Local-build versioning — stop committing bumps for smoke builds (2026-05-28) | proposed | 2026-05-28 |  |
| [`SPEC_MACOS_CEF_FRAMEWORK_BUNDLING_2026_05_28`](SPEC_MACOS_CEF_FRAMEWORK_BUNDLING_2026_05_28.md) | macOS CEF Framework Bundling for `task dev` and `task package:macos` | proposed | 2026-05-28 |  |
| [`SPEC_TOOL_HOVER_CONSOLIDATION_2026_05_28`](SPEC_TOOL_HOVER_CONSOLIDATION_2026_05_28.md) | SPEC: Tool-hover consolidation (2026-05-28) | none | 2026-05-28 |  |
| [`SPEC_WINDOW_HWND_CACHE_STALE_FIX_2026_05_28`](SPEC_WINDOW_HWND_CACHE_STALE_FIX_2026_05_28.md) | SPEC: window_hwnds cache stale-HWND fix | implementation | 2026-05-28 |  |
| [`SPEC_AGENT_ARCHITECTURE_2026_05_27`](SPEC_AGENT_ARCHITECTURE_2026_05_27.md) | SPEC: Agent data-model architecture — consolidation plan & status | active | 2026-05-27 |  |
| [`SPEC_AGENT_PANE_TAB_SWITCH_PERF_2026_05_27`](SPEC_AGENT_PANE_TAB_SWITCH_PERF_2026_05_27.md) | SPEC: Agent pane tab-switch perf | active | 2026-05-27 |  |
| [`SPEC_FE_SOURCE_MAP_RESOLVER_2026_05_27`](SPEC_FE_SOURCE_MAP_RESOLVER_2026_05_27.md) | SPEC: Frontend source-map resolver for piped error stacks | draft | 2026-05-27 |  |
| [`SPEC_ORPHAN_THINKING_NODES_2026_05_27`](SPEC_ORPHAN_THINKING_NODES_2026_05_27.md) | SPEC: Orphan in-progress nodes — cancel + collapse on session reopen | proposed | 2026-05-27 |  |
| [`SPEC_STORE_MODULARIZATION_2026_05_27`](SPEC_STORE_MODULARIZATION_2026_05_27.md) | SPEC: `wstore` → `store` rename + modularization | implemented | 2026-05-27 |  |
| [`SPEC_AGENT_COMPOSER_SLIM_STATUS_2026_05_26`](SPEC_AGENT_COMPOSER_SLIM_STATUS_2026_05_26.md) | SPEC: Slim composer status strip + expandable details panel | draft | 2026-05-26 |  |
| [`SPEC_HARD_CORNERS_2026_05_26`](SPEC_HARD_CORNERS_2026_05_26.md) | SPEC: Hard corners on buttons and modals | none | 2026-05-26 |  |
| [`SPEC_PANE_RESIZE_DIMENSION_OVERLAY_2026_05_26`](SPEC_PANE_RESIZE_DIMENSION_OVERLAY_2026_05_26.md) | SPEC: Pane resize dimension overlay (WxH badge) | implemented | 2026-05-26 |  |
| [`SPEC_LAUNCH_MODAL_PANE_SCOPE_2026_05_25`](SPEC_LAUNCH_MODAL_PANE_SCOPE_2026_05_25.md) | SPEC: Move launch modal from tab-scope to pane-scope lock | none | 2026-05-25 |  |
| [`SPEC_MODAL_COMPACT_VARIANT_2026_05_25`](SPEC_MODAL_COMPACT_VARIANT_2026_05_25.md) | SPEC: Compact modal variant — auto-trigger for narrow lock regions | none | 2026-05-25 |  |
| [`SPEC_AGENT_CONCEPT_CONSOLIDATION_2026_05_24`](SPEC_AGENT_CONCEPT_CONSOLIDATION_2026_05_24.md) | SPEC: Agent concept consolidation — DRY rethink | proposed | 2026-05-24 |  |
| [`SPEC_AGENT_PICKER_TWO_TIER_2026_05_24`](SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md) | SPEC: Two-tier agent picker — "My Agents" + "Templates" | implemented | 2026-05-24 |  |
| [`SPEC_DATA_CHANNELS_2026_05_24`](SPEC_DATA_CHANNELS_2026_05_24.md) | SPEC: Data channels — version-spanning data isolation for AgentMux | none | 2026-05-24 |  |
| [`SPEC_STARTUP_HOVER_EXPANSION_ANCHOR_2026_05_24`](SPEC_STARTUP_HOVER_EXPANSION_ANCHOR_2026_05_24.md) | SPEC: Anchor the startup-injection summary at the cursor during hover-expand | draft | 2026-05-24 |  |
| [`SPEC_USER_INPUT_VISIBILITY_AND_STARTUP_COLLAPSE_2026_05_24`](SPEC_USER_INPUT_VISIBILITY_AND_STARTUP_COLLAPSE_2026_05_24.md) | SPEC: User input visibility + startup-injection collapse | implemented | 2026-05-24 |  |
| [`SPEC_AGENT_PANE_STATE_MACHINE_2026_05_23`](SPEC_AGENT_PANE_STATE_MACHINE_2026_05_23.md) | SPEC — agent-pane turn-phase: discriminated union evolution | implemented | 2026-05-23 |  |
| [`SPEC_OS_TASKBAR_AGENT_ACTIVITY_INDICATOR_2026_05_23`](SPEC_OS_TASKBAR_AGENT_ACTIVITY_INDICATOR_2026_05_23.md) | SPEC: OS-level activity indicator when an agent is busy | draft | 2026-05-23 |  |
| [`SPEC_TOOL_BLOCK_UX_POLISH_2026_05_23`](SPEC_TOOL_BLOCK_UX_POLISH_2026_05_23.md) | SPEC: Tool Block UX Polish — Hover Delay, Collapse Animation, Post-Completion Hold, Thinking Label, Scroll Isolation | proposed | 2026-05-23 |  |
| [`SPEC_WINDOW_REACTIVATE_FOCUS_RESTORE_2026_05_23`](SPEC_WINDOW_REACTIVATE_FOCUS_RESTORE_2026_05_23.md) | SPEC: Restore keyboard focus to the active pane on window re-activation (Windows) | draft | 2026-05-23 |  |
| [`SPEC_AGENT_LAUNCH_AND_MODAL_DISMISSAL_2026_05_21`](SPEC_AGENT_LAUNCH_AND_MODAL_DISMISSAL_2026_05_21.md) | SPEC — Agent-launch default view + modal-dismissal discipline | draft | 2026-05-21 |  |
| [`SPEC_BULLETPROOF_TERMINALS_2026_05_21`](SPEC_BULLETPROOF_TERMINALS_2026_05_21.md) | SPEC_BULLETPROOF_TERMINALS_2026_05_21.md | none | 2026-05-21 |  |
| [`SPEC_DEV_VERSION_BADGE_2026_05_21`](SPEC_DEV_VERSION_BADGE_2026_05_21.md) | SPEC — Build identification in the status bar | draft | 2026-05-21 |  |
| [`SPEC_UNIFIED_MODAL_SYSTEM_2026_05_21`](SPEC_UNIFIED_MODAL_SYSTEM_2026_05_21.md) | SPEC — Unified modal system (scope-based) | draft | 2026-05-21 |  |
| [`SPEC_WINDOW_OPACITY_GPU_2026_05_21`](SPEC_WINDOW_OPACITY_GPU_2026_05_21.md) | SPEC — Window transparency: one cross-platform problem (GPU-composited Chromium) | analysis | 2026-05-21 |  |
| [`SPEC_BENCHMARK_PORTABLE_DISCOVERY_2026_05_20`](SPEC_BENCHMARK_PORTABLE_DISCOVERY_2026_05_20.md) | SPEC: Benchmark Auth-File Discovery — Dev and Portable Instances | implemented | 2026-05-20 |  |
| [`SPEC_MENU_PAINTABLE_AREA_GUARD_2026_05_20`](SPEC_MENU_PAINTABLE_AREA_GUARD_2026_05_20.md) | SPEC: Menu positioning framework — offset every menu into the paintable area | draft | 2026-05-20 |  |
| [`SPEC_SERVICE_SUPERVISION_AND_RECOVERY_2026_05_20`](SPEC_SERVICE_SUPERVISION_AND_RECOVERY_2026_05_20.md) | SPEC — Service Supervision & Recovery | draft | 2026-05-20 |  |
| [`AUDIT_SQLITE_SYSTEMS_2026_05_19`](AUDIT_SQLITE_SYSTEMS_2026_05_19.md) | AUDIT: SQLite Systems in AgentMux | living | 2026-05-19 |  |
| [`SPEC_LAUNCH_MODAL_INTEGRATION_TESTS_2026_05_19`](SPEC_LAUNCH_MODAL_INTEGRATION_TESTS_2026_05_19.md) | SPEC: Launch Modal — Integration Tests (jsdom-based) | draft | 2026-05-19 |  |
| [`SPEC_LAUNCH_MODAL_STATE_MACHINE_2026_05_19`](SPEC_LAUNCH_MODAL_STATE_MACHINE_2026_05_19.md) | SPEC: Launch Modal — State Machine Hardening | implemented | 2026-05-19 |  |
| [`SPEC_SCHEMA_FLATTENING_2026_05_19`](SPEC_SCHEMA_FLATTENING_2026_05_19.md) | SPEC: objects.db Schema Flattening + De-Forge Rename | draft | 2026-05-19 |  |
| [`SPEC_TERMINAL_LATENCY_BENCHMARK_2026_05_19`](SPEC_TERMINAL_LATENCY_BENCHMARK_2026_05_19.md) | SPEC: Terminal Input Echo-Latency Benchmark | implemented | 2026-05-19 |  |
| [`SPEC_VOICE_INPUT_PER_PANE_2026_05_19`](SPEC_VOICE_INPUT_PER_PANE_2026_05_19.md) | SPEC: Voice input — per-pane, header button near pane controls, Terminal + Agent | draft | 2026-05-19 |  |
| [`SPEC_BROWSER_PANE_HTTP_BASIC_AUTH_2026_05_18`](SPEC_BROWSER_PANE_HTTP_BASIC_AUTH_2026_05_18.md) | SPEC: Browser Pane HTTP Basic / Digest Auth | implemented | 2026-05-18 |  |
| [`SPEC_BROWSER_PANE_OPTIMISTIC_HEADER_2026_05_18`](SPEC_BROWSER_PANE_OPTIMISTIC_HEADER_2026_05_18.md) | SPEC: Optimistic Browser-Pane Header on Navigation | draft | 2026-05-18 |  |
| [`SPEC_INSTALL_MODAL_TERM_THEME_BINDING_2026_05_18`](SPEC_INSTALL_MODAL_TERM_THEME_BINDING_2026_05_18.md) | SPEC: Install-Modal xterm Theme Binding | draft | 2026-05-18 |  |
| [`SPEC_LAUNCH_MODAL_PROFILE_SECTION_2026_05_18`](SPEC_LAUNCH_MODAL_PROFILE_SECTION_2026_05_18.md) | SPEC: Launch Modal — Profile Section + New Identity/Memory Modals | draft | 2026-05-18 |  |
| [`SPEC_MODAL_PAINT_GATE_2026_05_18`](SPEC_MODAL_PAINT_GATE_2026_05_18.md) | SPEC: Modal Paint Gate | draft | 2026-05-18 |  |
| [`SPEC_MODAL_TRANSITIONS_2026_05_18`](SPEC_MODAL_TRANSITIONS_2026_05_18.md) | SPEC: Modal Transitions & Chained-Flow Crossfades | draft | 2026-05-18 |  |
| [`SPEC_PROVIDER_SYSTEM_PREREQS_2026_05_18`](SPEC_PROVIDER_SYSTEM_PREREQS_2026_05_18.md) | SPEC: Provider System-Tool Prerequisites | implemented | 2026-05-18 |  |
| [`SPEC_UNIFIED_CLIPBOARD_2026_05_18`](SPEC_UNIFIED_CLIPBOARD_2026_05_18.md) | SPEC: Unified Copy/Paste + Export | draft | 2026-05-18 |  |
| [`SPEC_AGENT_INSTALL_STAGE_2026_05_17`](SPEC_AGENT_INSTALL_STAGE_2026_05_17.md) | SPEC: Agent Install Stage | active | 2026-05-17 |  |
| [`SPEC_ERROR_CATALOG_2026_05_17`](SPEC_ERROR_CATALOG_2026_05_17.md) | SPEC: Global Error Code/Message Catalog | draft | 2026-05-17 |  |
| [`SPEC_OPENCLAW_AGENT_2026_05_17`](SPEC_OPENCLAW_AGENT_2026_05_17.md) | SPEC: OpenClaw integration — shared interfaces, distinct flavor | draft | 2026-05-17 |  |
| [`SPEC_DEV_MODE_LAUNCHER_IPC_2026_05_16`](SPEC_DEV_MODE_LAUNCHER_IPC_2026_05_16.md) | SPEC: Restore Launcher IPC in `task dev` Mode | implemented | 2026-05-16 |  |
| [`SPEC_LIVE_LOG_PTY_REWORK_2026_05_16`](SPEC_LIVE_LOG_PTY_REWORK_2026_05_16.md) | SPEC: Live-Log PTY Rework | draft | 2026-05-16 |  |
| [`SPEC_STATUS_BAR_WINDOW_COUNT_2026_05_16`](SPEC_STATUS_BAR_WINDOW_COUNT_2026_05_16.md) | SPEC: Status-Bar Window-Count Display | draft | 2026-05-16 |  |
| [`SPEC_TOOL_AUTO_EXPAND_PANEL_2026_05_16`](SPEC_TOOL_AUTO_EXPAND_PANEL_2026_05_16.md) | SPEC: Tool Auto-Expand Panel (Replace Portal Overlay) | draft | 2026-05-16 |  |
| [`SPEC_AGENT_PANE_STATE_PERSISTENCE_2026_05_15`](SPEC_AGENT_PANE_STATE_PERSISTENCE_2026_05_15.md) | SPEC: Agent-Pane Reducer State Persistence | implemented | 2026-05-15 |  |
| [`SPEC_MULTI_AGENT_VERSION_COORDINATION_2026_05_15`](SPEC_MULTI_AGENT_VERSION_COORDINATION_2026_05_15.md) | SPEC: Multi-Agent Version Coordination | draft | 2026-05-15 |  |
| [`SPEC_RUNTIME_IDENTITY_AUTOBIND_2026_05_15`](SPEC_RUNTIME_IDENTITY_AUTOBIND_2026_05_15.md) | SPEC: Runtime Identity Auto-Bind & Named-Agent Display Fix | draft | 2026-05-15 |  |
| [`OAUTH_FLOW_SMOKE_DIAGNOSTIC_2026_05_14`](OAUTH_FLOW_SMOKE_DIAGNOSTIC_2026_05_14.md) | OAuth Pre-Launch Smoke-Test Diagnostic — 2026-05-14 | none | 2026-05-14 |  |
| [`OAUTH_RESUME_AFTER_REBOOT_2026_05_14`](OAUTH_RESUME_AFTER_REBOOT_2026_05_14.md) | OAuth pre-launch — resume notes after PC reboot (2026-05-14) | none | 2026-05-14 |  |
| [`SPEC_LAUNCH_AUTH_STATE_MACHINE_2026_05_14`](SPEC_LAUNCH_AUTH_STATE_MACHINE_2026_05_14.md) | Pre-launch auth — complete user stories + state machine | historical | 2026-05-14 |  |
| [`SPEC_PRE_LAUNCH_OAUTH_FLOW_2026_05_14`](SPEC_PRE_LAUNCH_OAUTH_FLOW_2026_05_14.md) | Spec: Pre-launch OAuth flow — identity-first agent setup | implemented | 2026-05-14 |  |
| [`SPEC_UNIFIED_TOOL_HOVER_OVERLAY_2026_05_13`](SPEC_UNIFIED_TOOL_HOVER_OVERLAY_2026_05_13.md) | Spec: Unified tool-block hover overlay (no double-popup) | proposed | 2026-05-13 |  |
| [`SPEC_AGENT_PANE_SESSION_REPLAY_2026_05_12`](SPEC_AGENT_PANE_SESSION_REPLAY_2026_05_12.md) | Spec: Agent pane session-replay framework | proposed | 2026-05-12 |  |
| [`SPEC_NAMED_AGENT_CONTINUATION_2026_05_12`](SPEC_NAMED_AGENT_CONTINUATION_2026_05_12.md) | Spec: Named agent continuation — launch modal dropdown of existing agents | proposed | 2026-05-12 |  |
| [`SPEC_SHARED_AGENT_REGISTRY_2026_05_12`](SPEC_SHARED_AGENT_REGISTRY_2026_05_12.md) | Spec: Shared agent registry — cross-version "Continue agent" dropdown | proposed | 2026-05-12 |  |
| [`SPEC_FLOATING_PANE_TEAROFF_2026_05_11`](SPEC_FLOATING_PANE_TEAROFF_2026_05_11.md) | Floating pane tear-off (subordinate window, owned by mother instance) | proposed | 2026-05-11 |  |
| [`SPEC_PANE_OVERLAY_AUTO_CLIP_2026_05_11`](SPEC_PANE_OVERLAY_AUTO_CLIP_2026_05_11.md) | Auto-discovery pane-overlay clipping (declarative `data-pane-overlay`) | proposed | 2026-05-11 |  |
| [`SPEC_STREAMING_BASH_RUNNER_2026_05_11`](SPEC_STREAMING_BASH_RUNNER_2026_05_11.md) | Streaming bash runner — PreToolUse command rewrite | active | 2026-05-11 |  |
| [`SPEC_TOOL_BLOCK_LIVE_LOG_2026_05_11`](SPEC_TOOL_BLOCK_LIVE_LOG_2026_05_11.md) | Tool block: live log popout + bottom action bar | implemented | 2026-05-11 |  |
| [`SPEC_UNIFIED_MENU_SYSTEM_2026_05_11`](SPEC_UNIFIED_MENU_SYSTEM_2026_05_11.md) | Unified menu system | proposed | 2026-05-11 |  |
| [`SPEC_AGENT_PANE_STATE_MACHINE_2026_05_07`](SPEC_AGENT_PANE_STATE_MACHINE_2026_05_07.md) | Spec: Agent Pane State Machine Refinement | implemented | 2026-05-07 |  |
| [`SPEC_TABLE_FORMATTER_2026_05_07`](SPEC_TABLE_FORMATTER_2026_05_07.md) | Spec: Refined Table Formatter for Presentation Layer | draft | 2026-05-07 |  |
| [`SPEC_POOL_WINDOW_HWND_NULL_2026_05_06`](SPEC_POOL_WINDOW_HWND_NULL_2026_05_06.md) | Pool window HWND-null at promote time | proposed | 2026-05-06 |  |
| [`SPEC_TASK_DEV_LAUNCHER_GAPS_2026_05_06`](SPEC_TASK_DEV_LAUNCHER_GAPS_2026_05_06.md) | task dev — launcher-driven shutdown gaps | proposed | 2026-05-06 |  |
| [`SPEC_TEAR_OFF_POOL_PATH_2026_05_06`](SPEC_TEAR_OFF_POOL_PATH_2026_05_06.md) | Tab Tear-Off — Always Use Warm Pool + Source-Side Renderer Crash | proposed | 2026-05-06 |  |
| [`SPEC_AGENT_ACTIVITY_LOG_NO_AUTO_OPEN_2026_05_05`](SPEC_AGENT_ACTIVITY_LOG_NO_AUTO_OPEN_2026_05_05.md) | Agent Activity Log — kill auto-open + drop label | proposed | 2026-05-05 |  |
| [`SPEC_HOST_ORPHAN_RECONCILIATION_2026_05_05`](SPEC_HOST_ORPHAN_RECONCILIATION_2026_05_05.md) | Host Orphan-Instance Reconciliation — 2026-05-05 | implemented | 2026-05-05 |  |
| [`SPEC_B_7_3_LAUNCHER_EVENTS_TO_RENDERER_2026_04_29`](SPEC_B_7_3_LAUNCHER_EVENTS_TO_RENDERER_2026_04_29.md) | B.7.3 — launcher events to renderer via CEF JS bridge | implementation | 2026-04-29 |  |
| [`SPEC_PHASE_E_SRV_REDUCER_2026_04_29`](SPEC_PHASE_E_SRV_REDUCER_2026_04_29.md) | SPEC: Phase E — srv reducer + saga coordinator (first multi-reducer validation) | implemented | 2026-04-29 | partly replaced by [`SPEC_PHASE_F_HOST_REDUCER_2026-05-01`](SPEC_PHASE_F_HOST_REDUCER_2026-05-01.md) |
| [`ANALYSIS_MULTI_PROCESS_BEST_PRACTICES_2026_04_27`](ANALYSIS_MULTI_PROCESS_BEST_PRACTICES_2026_04_27.md) | ANALYSIS: Multi-Process Desktop App State Management — Best Practices | historical | 2026-04-27 |  |
| [`ANALYSIS_WINDOW_PROCESS_STATE_INVENTORY_2026_04_27`](ANALYSIS_WINDOW_PROCESS_STATE_INVENTORY_2026_04_27.md) | ANALYSIS: AgentMux Window/Process State Inventory | historical | 2026-04-27 |  |
| [`SPEC_WINDOW_PROCESS_STATE_MACHINE_2026_04_27`](SPEC_WINDOW_PROCESS_STATE_MACHINE_2026_04_27.md) | SPEC: AgentMux Window & Process State Machine | implemented | 2026-04-27 |  |
| [`SPEC_WINDOW_RENAME_2026_04_27`](SPEC_WINDOW_RENAME_2026_04_27.md) | Window Rename + Click Behaviors in InstancePanel | draft | 2026-04-27 |  |
| [`SPEC_TAB_TEAR_OFF_SIZE_PRESERVATION_2026_04_26`](SPEC_TAB_TEAR_OFF_SIZE_PRESERVATION_2026_04_26.md) | Tab Tear-Off — Chrome-Faithful Window-Move Architecture | spec | 2026-04-26 |  |
| [`SPEC_DECISION_PROMPT_DESIGN_2026_04_25`](SPEC_DECISION_PROMPT_DESIGN_2026_04_25.md) | Decision Prompt — Cohesive Design (Step-Back Doc) | living | 2026-04-25 |  |
| [`SPEC_TAB_BAR_FIRST_PRINCIPLES_2026_04_25`](SPEC_TAB_BAR_FIRST_PRINCIPLES_2026_04_25.md) | Spec: Tab Bar — Designed From First Principles | draft | 2026-04-25 | replaces [`SPEC_TAB_GAPS_AND_NAMING_2026_04_25`](SPEC_TAB_GAPS_AND_NAMING_2026_04_25.md) |
| [`SPEC_TAB_GAPS_AND_NAMING_2026_04_25`](SPEC_TAB_GAPS_AND_NAMING_2026_04_25.md) | Spec: Constant Tab Gaps + Plain-Language Default Names | draft | 2026-04-25 | replaced by [`SPEC_TAB_BAR_FIRST_PRINCIPLES_2026_04_25`](SPEC_TAB_BAR_FIRST_PRINCIPLES_2026_04_25.md) |
| [`SPEC_VERSION_INSTANCE_PANEL_2026_04_25`](SPEC_VERSION_INSTANCE_PANEL_2026_04_25.md) | Spec: Version-Click Instance Panel | draft | 2026-04-25 |  |
| [`SPEC_AGENT_PANE_ZONE_ORDER_WORKED_FOOTER_2026_04_24`](SPEC_AGENT_PANE_ZONE_ORDER_WORKED_FOOTER_2026_04_24.md) | Spec: Agent Pane Zone Reorder + Enriched "Worked" Footer | implemented | 2026-04-24 |  |
| [`SPEC_AGENT_VIEW_SCSS_SPLIT_2026_04_24`](SPEC_AGENT_VIEW_SCSS_SPLIT_2026_04_24.md) | Spec: agent-view.scss Decomposition | implemented | 2026-04-24 |  |
| [`SPEC_DECISION_PROMPT_2026_04_24`](SPEC_DECISION_PROMPT_2026_04_24.md) | Spec: Per-Tool-Call Permission Decision Prompt | active | 2026-04-24 |  |
| [`SPEC_LAUNCH_MODAL_PLAIN_LANGUAGE_2026_04_24`](SPEC_LAUNCH_MODAL_PLAIN_LANGUAGE_2026_04_24.md) | Spec: Launch Modal Plain-Language Rewrite | draft | 2026-04-24 |  |
| [`SPEC_MODAL_PANE_CLIP_2026_04_24`](SPEC_MODAL_PANE_CLIP_2026_04_24.md) | Spec: Modal-v2 ↔ Native Pane Airspace Clipping | proposed | 2026-04-24 |  |
| [`SPEC_STATUSBAR_TOKEN_USAGE_2026_04_24`](SPEC_STATUSBAR_TOKEN_USAGE_2026_04_24.md) | Spec: Status-Bar Token Usage Indicator + Per-Service Breakdown | implemented | 2026-04-24 |  |
| [`SPEC_AGENT_DEFINITIONS_MODAL_2026_04_23`](SPEC_AGENT_DEFINITIONS_MODAL_2026_04_23.md) | Spec: Agent Pane — Definition Cards + Launch Modal | draft | 2026-04-23 |  |
| [`SPEC_DESIGN_SYSTEM_2026_04_23`](SPEC_DESIGN_SYSTEM_2026_04_23.md) | Spec: Cohesive Design System | draft | 2026-04-23 |  |
| [`SPEC_ROBUST_MODAL_SYSTEM_2026_04_23`](SPEC_ROBUST_MODAL_SYSTEM_2026_04_23.md) | Spec: Robust Modal System | draft | 2026-04-23 |  |
| [`SPEC_AGENT_PANE_BOTTOM_BUTTONS_2026_04_22`](SPEC_AGENT_PANE_BOTTOM_BUTTONS_2026_04_22.md) | Spec: Agent Pane Bottom Action Bar | draft | 2026-04-22 |  |
| [`SPEC_BROWSER_PANE_DEFAULT_URL_AND_POPUP_2026_04_21`](SPEC_BROWSER_PANE_DEFAULT_URL_AND_POPUP_2026_04_21.md) | Spec: Browser pane default URL + in-pane popup redirect | draft | 2026-04-21 |  |
| [`SPEC_BROWSER_PANE_Z_ORDER_2026_04_21`](SPEC_BROWSER_PANE_Z_ORDER_2026_04_21.md) | Spec: Browser pane Z-order fixes | draft | 2026-04-21 |  |
| [`SPEC_FORGE_IDENTITY_AGENT_INSTANCES_2026_04_20`](SPEC_FORGE_IDENTITY_AGENT_INSTANCES_2026_04_20.md) | Spec: Forge + Identity + Agent Instances Refinement | draft | 2026-04-20 |  |
| [`SPEC_PANE_HEADER_HEIGHT_TAB_INDICATOR_2026_04_19`](SPEC_PANE_HEADER_HEIGHT_TAB_INDICATOR_2026_04_19.md) | SPEC: Pane Header Height + Tab Active Indicator Edge-to-Edge | implemented | 2026-04-19 |  |
| [`SPEC_AGENT_BROWSER_CONTROL_2026_04_17`](SPEC_AGENT_BROWSER_CONTROL_2026_04_17.md) | SPEC: Agent Browser Control | draft | 2026-04-17 |  |
| [`SPEC_NATIVE_BROWSER_PANE_2026_04_17`](SPEC_NATIVE_BROWSER_PANE_2026_04_17.md) | SPEC: Native Browser Pane via CefBrowserView | draft | 2026-04-17 |  |
| [`SPEC_RENAME_WSH_TO_RPC_2026_04_17`](SPEC_RENAME_WSH_TO_RPC_2026_04_17.md) | SPEC: Rename WSH Files to RPC | draft | 2026-04-17 |  |
| [`SPEC_WAVE_TS_CLEANUP_2026_04_17`](SPEC_WAVE_TS_CLEANUP_2026_04_17.md) | SPEC: wave.ts Cleanup and Modularization | draft | 2026-04-17 |  |
| [`SPEC_WIDGET_OPEN_IN_NEW_WINDOW_2026_04_17`](SPEC_WIDGET_OPEN_IN_NEW_WINDOW_2026_04_17.md) | SPEC: Widget "Open in New Window" Context Menu | draft | 2026-04-17 |  |
| [`SPEC_ACP_CONTROLLER_2026_04_16`](SPEC_ACP_CONTROLLER_2026_04_16.md) | SPEC: ACP Controller — Universal Agent Client Protocol Support | draft | 2026-04-16 | replaces [`openclaw-agent-runtime`](openclaw-agent-runtime.md) |
| [`SPEC_AGENT_STARTUP_SEQUENCE_2026_04_16`](SPEC_AGENT_STARTUP_SEQUENCE_2026_04_16.md) | SPEC: Agent Startup Sequence | implemented | 2026-04-16 |  |
| [`SPEC_AGENT_VERIFICATION_ROUND_2026_04_16`](SPEC_AGENT_VERIFICATION_ROUND_2026_04_16.md) | SPEC: Agent Startup Verification Round | draft | 2026-04-16 |  |
| [`SPEC_BROWSER_AND_EDITOR_PANES_2026_04_16`](SPEC_BROWSER_AND_EDITOR_PANES_2026_04_16.md) | SPEC: Browser and Editor Panes | active | 2026-04-16 |  |
| [`SPEC_DECOUPLE_AGENT_CONFIG_FROM_SEED_2026_04_16`](SPEC_DECOUPLE_AGENT_CONFIG_FROM_SEED_2026_04_16.md) | SPEC: Decouple Agent Type and Provider from Seed Manifest | draft | 2026-04-16 |  |
| [`SPEC_SUBPROCESS_INTEGRATION_TESTS_2026_04_16`](SPEC_SUBPROCESS_INTEGRATION_TESTS_2026_04_16.md) | SPEC: Subprocess Integration Tests | draft | 2026-04-16 |  |
| [`SPEC_AGENT_TOOL_STORE_2026_04_15`](SPEC_AGENT_TOOL_STORE_2026_04_15.md) | Spec: Agent Tool Store — managed CLI tool availability for agent panes | draft | 2026-04-15 |  |
| [`SPEC_AGENT_UX_STREAMING_SCROLL_OVERLAY_2026_04_15`](SPEC_AGENT_UX_STREAMING_SCROLL_OVERLAY_2026_04_15.md) | SPEC: Agent Pane — Status Line, Auto-Scroll, and Tool Overlay | draft | 2026-04-15 |  |
| [`SPEC_ALWAYS_RESPOND_TO_USER_ACTIONS_2026_04_15`](SPEC_ALWAYS_RESPOND_TO_USER_ACTIONS_2026_04_15.md) | SPEC: Always Respond to User Actions | draft | 2026-04-15 |  |
| [`SPEC_AUTH_CHECK_FALSE_POSITIVE_2026_04_15`](SPEC_AUTH_CHECK_FALSE_POSITIVE_2026_04_15.md) | SPEC: Auth Check False Positive — "authenticated as max" on Load | proposed | 2026-04-15 |  |
| [`SPEC_COMPOSER_UX_POLISH_2026_04_15`](SPEC_COMPOSER_UX_POLISH_2026_04_15.md) | Spec: Composer UX Polish — controls above input, Claude-style status line | draft | 2026-04-15 |  |
| [`ANALYSIS_ARTIFACT_NAMING_2026_04_14`](ANALYSIS_ARTIFACT_NAMING_2026_04_14.md) | Artifact Naming Analysis — Remove "cef" from Release Artifact Names | historical | 2026-04-14 |  |
| [`SPEC_AGENT_HOST_CONTEXT_2026_04_14`](SPEC_AGENT_HOST_CONTEXT_2026_04_14.md) | Spec: Agent host context — machine binding, agentbus addressing, status bar integration, service attribution | draft | 2026-04-14 |  |
| [`SPEC_AGENT_IDENTITY_RESTRUCTURE_2026_04_14`](SPEC_AGENT_IDENTITY_RESTRUCTURE_2026_04_14.md) | Spec: Agent identity restructure — two names, easy rename, external usernames | draft | 2026-04-14 |  |
| [`SPEC_SLASH_COMMAND_ARCHITECTURE_2026_04_14`](SPEC_SLASH_COMMAND_ARCHITECTURE_2026_04_14.md) | SPEC — Slash Command Architecture | implemented | 2026-04-14 |  |
| [`SPEC_TOOL_OVERLAY_CODE_HIGHLIGHTING_2026_04_14`](SPEC_TOOL_OVERLAY_CODE_HIGHLIGHTING_2026_04_14.md) | Spec: Syntax highlighting inside the tool hover overlay | implemented | 2026-04-14 |  |
| [`SPEC_AGENT_PANE_FOLLOWUPS_2026_04_13`](SPEC_AGENT_PANE_FOLLOWUPS_2026_04_13.md) | SPEC — Agent Pane Follow-ups (post-consolidation) | draft | 2026-04-13 |  |
| [`SPEC_AGENT_VIEW_MODULARIZATION_2026_04_13`](SPEC_AGENT_VIEW_MODULARIZATION_2026_04_13.md) | Spec: Modularize `frontend/app/view/agent/agent-view.tsx` | active | 2026-04-13 |  |
| [`SPEC_CONSOLIDATE_FORGE_IDENTITY_INTO_AGENT_2026_04_13`](SPEC_CONSOLIDATE_FORGE_IDENTITY_INTO_AGENT_2026_04_13.md) | SPEC — Consolidate Forge + Identity into the Agent Pane | draft | 2026-04-13 |  |
| [`SPEC_FORGE_AGENT_IDENTITY_2026_04_13`](SPEC_FORGE_AGENT_IDENTITY_2026_04_13.md) | Spec: Forge Agent Identity — GitHub + AWS + Git | draft | 2026-04-13 |  |
| [`SPEC_GRACEFUL_CRASH_HANDLING_2026_04_13`](SPEC_GRACEFUL_CRASH_HANDLING_2026_04_13.md) | SPEC — Graceful Crash Handling | draft | 2026-04-13 |  |
| [`SPEC_TOOL_OVERLAY_AND_SCROLL_ON_TYPE_2026_04_13`](SPEC_TOOL_OVERLAY_AND_SCROLL_ON_TYPE_2026_04_13.md) | Spec: Tool Hover Overlay + Scroll-on-Type | draft | 2026-04-13 |  |
| [`SPEC_RETRO_FOLLOWUPS_2026_04_12`](SPEC_RETRO_FOLLOWUPS_2026_04_12.md) | Spec: Retro Follow-ups — 2026-04-12 | draft | 2026-04-12 |  |
| [`ANALYSIS_DRIFT_STORM_RENDERER_CRASH_2026-05-06`](ANALYSIS_DRIFT_STORM_RENDERER_CRASH_2026-05-06.md) | Drift-storm renderer crash (post-PR #706 smoke) — architectural analysis | historical |  |  |
| [`CLEANUP_LEGACY_REMNANTS`](CLEANUP_LEGACY_REMNANTS.md) | Cleanup Spec: Remove Legacy Remnants | none |  |  |
| [`KIMI_PROVIDER_INTEGRATION_SPEC`](KIMI_PROVIDER_INTEGRATION_SPEC.md) | Kimi Code CLI Provider Integration Spec | draft |  |  |
| [`MASTER_REDUCER_STACK_STATUS_2026-05-05`](MASTER_REDUCER_STACK_STATUS_2026-05-05.md) | Master Reducer-Stack Status — 2026-05-05 | historical |  |  |
| [`PHASE_E_SAGAS_EXECUTION_PLAN_2026-04-30`](PHASE_E_SAGAS_EXECUTION_PLAN_2026-04-30.md) | Phase E.5 Sagas — Execution Plan | historical |  |  |
| [`PLAN_BROWSER_DOM_API`](PLAN_BROWSER_DOM_API.md) | PLAN: Browser-pane DOM API implementation | none |  |  |
| [`PLAN_SRV_REDUCER_MODULARIZATION_2026-05-07`](PLAN_SRV_REDUCER_MODULARIZATION_2026-05-07.md) | Plan: srv reducer modularization | implemented |  |  |
| [`PLAN_TAB_TEAROFF_PHASE1_WIN32_2026-05-07`](PLAN_TAB_TEAROFF_PHASE1_WIN32_2026-05-07.md) | Tab tear-off Phase 1 — Win32 native drag loop | proposed |  |  |
| [`RESEARCH_TAB_TEAROFF_CROSS_PLATFORM_2026-05-07`](RESEARCH_TAB_TEAROFF_CROSS_PLATFORM_2026-05-07.md) | Tab tear-off — research report on cross-platform best practices | none |  |  |
| [`SAGA_ARCHITECTURE_EXECUTION_PLAN_2026-05-01`](SAGA_ARCHITECTURE_EXECUTION_PLAN_2026-05-01.md) | Saga Architecture — Execution Plan | historical |  |  |
| [`SPEC-explicit-runtime-summary`](SPEC-explicit-runtime-summary.md) | SPEC: Explicit Runtime Summary in Agent Control Bar | draft |  |  |
| [`SPEC_AGENT_GLOBAL_PORTABILITY_2026-06-16`](SPEC_AGENT_GLOBAL_PORTABILITY_2026-06-16.md) | SPEC: Globally Portable Agents — Final Implementation | final |  |  |
| [`SPEC_AGENT_PANE_VIRTUALIZATION_REDESIGN`](SPEC_AGENT_PANE_VIRTUALIZATION_REDESIGN.md) | SPEC_AGENT_PANE_VIRTUALIZATION_REDESIGN.md | none |  |  |
| [`SPEC_AGENT_SHELL_PSREADLINE_THAW_VISIBLE_RESIZE_2026-08-14`](SPEC_AGENT_SHELL_PSREADLINE_THAW_VISIBLE_RESIZE_2026-08-14.md) | Agent shell drawer: PSReadLine thaw resize causes a visible ~9px width blip ~300-350ms after open | implemented |  |  |
| [`SPEC_AGENT_SHELL_ZOOM_SEED_RACE_2026-08-10`](SPEC_AGENT_SHELL_ZOOM_SEED_RACE_2026-08-10.md) | Agent shell drawer: font-size seed race causes zoom jerk on open | implemented |  |  |
| [`SPEC_BACKEND_LIFECYCLE`](SPEC_BACKEND_LIFECYCLE.md) | Backend Process Lifecycle — Analysis & Fix Spec | draft |  |  |
| [`SPEC_BROWSER_DOM_API`](SPEC_BROWSER_DOM_API.md) | SPEC: Browser-pane DOM API (`/agentmux/browser/*`) | implemented |  |  |
| [`SPEC_BROWSER_PANE_FAVICON_TITLE_2026-05-15`](SPEC_BROWSER_PANE_FAVICON_TITLE_2026-05-15.md) | Browser Pane: Live Favicon + Page Title in Pane Header | proposed |  |  |
| [`SPEC_BROWSER_PANE_FOCUS_LOCK`](SPEC_BROWSER_PANE_FOCUS_LOCK.md) | SPEC: Browser Pane Focus Lock | draft |  |  |
| [`SPEC_BROWSER_PANE_LIFECYCLE`](SPEC_BROWSER_PANE_LIFECYCLE.md) | SPEC: Browser Pane Lifecycle & State Machine | analysis |  |  |
| [`SPEC_BROWSER_PANE_LIFECYCLE_TESTS`](SPEC_BROWSER_PANE_LIFECYCLE_TESTS.md) | SPEC: Browser Pane Lifecycle — Automated Test Coverage | draft |  |  |
| [`SPEC_BROWSER_PANE_MODULARIZATION`](SPEC_BROWSER_PANE_MODULARIZATION.md) | SPEC: Browser Pane Code Modularization | draft |  |  |
| [`SPEC_COMPOSER_SHIFT_UP_SELECTION_VS_HISTORY_RACE_2026-08-11`](SPEC_COMPOSER_SHIFT_UP_SELECTION_VS_HISTORY_RACE_2026-08-11.md) | Composer: Shift+ArrowUp triggers history recall before the top line is fully selected | implemented |  |  |
| [`SPEC_CROSS_CHANNEL_AGENT_PERSISTENCE_2026-06-13`](SPEC_CROSS_CHANNEL_AGENT_PERSISTENCE_2026-06-13.md) | SPEC — Cross-Channel Agent Persistence | none |  |  |
| [`SPEC_CROSS_PROCESS_DISPATCH_2026-05-01`](SPEC_CROSS_PROCESS_DISPATCH_2026-05-01.md) | Cross-Process Dispatch — Launcher → Host Command Pipe | draft |  |  |
| [`SPEC_DEFAULT_AGENT_NAME`](SPEC_DEFAULT_AGENT_NAME.md) | SPEC_DEFAULT_AGENT_NAME.md | none |  |  |
| [`SPEC_DEV_ENV_ISOLATION.fix-plan`](SPEC_DEV_ENV_ISOLATION.fix-plan.md) | Fix Plan: Dev Environment Isolation — macOS LaunchServices Gap | none |  |  |
| [`SPEC_DEV_ENV_ISOLATION`](SPEC_DEV_ENV_ISOLATION.md) | Dev-Build Environment Isolation | implemented |  |  |
| [`SPEC_DYNAMIC_TOOL_SUMMARY_TRUNCATION`](SPEC_DYNAMIC_TOOL_SUMMARY_TRUNCATION.md) | Dynamic ellipsis truncation for tool summaries | implemented |  |  |
| [`SPEC_EDITOR_FILE_TREE_2026-05-26`](SPEC_EDITOR_FILE_TREE_2026-05-26.md) | Spec: Editor Pane — File Tree Explorer + Extensions | implemented |  |  |
| [`SPEC_EDITOR_LSP_AND_THEMES_2026-05-26`](SPEC_EDITOR_LSP_AND_THEMES_2026-05-26.md) | Spec: Editor Pane — LSP integration + VS Code themes | draft |  |  |
| [`SPEC_FLOATING_PANE_REDOCK_2026-05-27`](SPEC_FLOATING_PANE_REDOCK_2026-05-27.md) | Spec: Floating pane re-dock (with multi-window + drop-target highlighting) | draft |  |  |
| [`SPEC_FLOATING_PANE_REDOCK_PHASE_4A_SCOPING_2026-05-27`](SPEC_FLOATING_PANE_REDOCK_PHASE_4A_SCOPING_2026-05-27.md) | Phase 4a Re-dock — MVP scope decision | proposed |  |  |
| [`SPEC_FLOATING_PANE_TEAROFF_CROSS_PLATFORM_2026-05-26`](SPEC_FLOATING_PANE_TEAROFF_CROSS_PLATFORM_2026-05-26.md) | Floating pane tear-off — cross-platform recipes | proposed |  |  |
| [`SPEC_HOST_REDUCER_5PR_PLAN_2026-05-02`](SPEC_HOST_REDUCER_5PR_PLAN_2026-05-02.md) | SPEC: Host Reducer Buildout — 5-PR Plan | draft |  |  |
| [`SPEC_HOST_REDUCER_PHASE_H_2026-05-02`](SPEC_HOST_REDUCER_PHASE_H_2026-05-02.md) | SPEC: Host Reducer Buildout — Phase H | draft |  |  |
| [`SPEC_LAUNCHER_DEV_INTEGRATION_2026-05-13`](SPEC_LAUNCHER_DEV_INTEGRATION_2026-05-13.md) | SPEC: Integrating `agentmux-launcher` into `task dev` | draft |  |  |
| [`SPEC_LAUNCHER_SAGA_DURABILITY_2026-05-01`](SPEC_LAUNCHER_SAGA_DURABILITY_2026-05-01.md) | Launcher Saga Durability + Recovery | superseded |  | replaced by [`SPEC_PILLAR1_STEP6_SAGA_COLLAPSE_2026_07_16`](SPEC_PILLAR1_STEP6_SAGA_COLLAPSE_2026_07_16.md) |
| [`SPEC_LAYOUT_HEAL_ROOTNODE_ORPHAN`](SPEC_LAYOUT_HEAL_ROOTNODE_ORPHAN.md) | SPEC: Layout Healer Misses Rootnode-Is-Orphan Case | draft |  |  |
| [`SPEC_LINUX_TEAROFF_HEADER_ONLY_2026-06-20`](SPEC_LINUX_TEAROFF_HEADER_ONLY_2026-06-20.md) | Fix Spec: Linux pane tear-off restricted to header only | none |  |  |
| [`SPEC_MACOS_ACCESSIBILITY_ROBUSTNESS_2026-06-03`](SPEC_MACOS_ACCESSIBILITY_ROBUSTNESS_2026-06-03.md) | SPEC: macOS Accessibility Robustness — surviving external AX clients without crashing | draft |  |  |
| [`SPEC_MACOS_NATIVE_MENU_BAR_2026-06-03`](SPEC_MACOS_NATIVE_MENU_BAR_2026-06-03.md) | SPEC: Native macOS menu bar (File / Edit / View / Window / Help) | draft |  |  |
| [`SPEC_MACOS_RESIZE_HANDLES_V2`](SPEC_MACOS_RESIZE_HANDLES_V2.md) | macOS Window Resize Handles — Root Cause Analysis v2 | pr |  |  |
| [`SPEC_MACOS_WINDOW_CLOSE_LIFECYCLE_2026-06-04`](SPEC_MACOS_WINDOW_CLOSE_LIFECYCLE_2026-06-04.md) | SPEC: macOS window-close lifecycle — "closes but stays open hidden" | draft |  |  |
| [`SPEC_MAGNIFY_ZOOM_IMPLEMENTATION_2026-05-21`](SPEC_MAGNIFY_ZOOM_IMPLEMENTATION_2026-05-21.md) | SPEC: Magnify & Zoom — Implementation Plan | draft |  |  |
| [`SPEC_MAGNIFY_ZOOM_REGRESSION_AND_DEFAULTS_2026-05-21`](SPEC_MAGNIFY_ZOOM_REGRESSION_AND_DEFAULTS_2026-05-21.md) | SPEC: Magnify zoom regression + magnified-pane defaults | draft |  |  |
| [`SPEC_MAXIMIZE_ZOOM_ARCHITECTURE_2026-05-21`](SPEC_MAXIMIZE_ZOOM_ARCHITECTURE_2026-05-21.md) | SPEC: Maximize & Zoom — Architecture Analysis | draft |  |  |
| [`SPEC_MULTIWINDOW_TASKBAR_GROUPING`](SPEC_MULTIWINDOW_TASKBAR_GROUPING.md) | SPEC: Multi-Window Taskbar Behaviour — Full Instances + Sub-Windows | proposed |  |  |
| [`SPEC_OBJ_UPDATE_BRIDGE_2026-05-14`](SPEC_OBJ_UPDATE_BRIDGE_2026-05-14.md) | SPEC: Internal-event → frontend WaveObjUpdate bridge | draft |  |  |
| [`SPEC_PANE_FOCUS_STRESS_TEST`](SPEC_PANE_FOCUS_STRESS_TEST.md) | SPEC: Pane Focus Stress Test | draft |  |  |
| [`SPEC_PERFORMANCE_INSTRUMENTATION_AND_OPTIMIZATION`](SPEC_PERFORMANCE_INSTRUMENTATION_AND_OPTIMIZATION.md) | Performance instrumentation + optimization strategy | proposed |  |  |
| [`SPEC_PERSISTENCE_LAYER_ANALYSIS_2026-05-14`](SPEC_PERSISTENCE_LAYER_ANALYSIS_2026-05-14.md) | SPEC: Persistence layer analysis — keep SQLite, or move? | historical |  |  |
| [`SPEC_PHASE_E4_LAYOUT_REDUCER_2026-05-01`](SPEC_PHASE_E4_LAYOUT_REDUCER_2026-05-01.md) | SPEC: Phase E.4 — Layout reducer migration | implemented |  |  |
| [`SPEC_PHASE_E_SAGAS_2026-04-30`](SPEC_PHASE_E_SAGAS_2026-04-30.md) | Phase E Sagas — Full Specification | implemented |  |  |
| [`SPEC_PHASE_F_HOST_REDUCER_2026-05-01`](SPEC_PHASE_F_HOST_REDUCER_2026-05-01.md) | SPEC: Phase F — host reducer (third reducer in the multi-reducer architecture) | draft |  | replaces part of [`SPEC_PHASE_E_SRV_REDUCER_2026_04_29`](SPEC_PHASE_E_SRV_REDUCER_2026_04_29.md) |
| [`SPEC_PROVIDER_MODELS_EFFORT_GENERALIZATION_2026-06-14`](SPEC_PROVIDER_MODELS_EFFORT_GENERALIZATION_2026-06-14.md) | SPEC: Per-Provider Models + Generalized Reasoning/Effort | none |  |  |
| [`SPEC_REACTIVE_WORKSPACE_SYNC_2026-05-14`](SPEC_REACTIVE_WORKSPACE_SYNC_2026-05-14.md) | SPEC: Reactive Workspace + Object Sync (frontend reactivity gap) | draft |  |  |
| [`SPEC_REMOVE_PIN_FEATURE`](SPEC_REMOVE_PIN_FEATURE.md) | SPEC: Remove Tab Pinning, Uniform Inter-Tab Separator | proposed |  |  |
| [`SPEC_REMOVE_WEBVIEW`](SPEC_REMOVE_WEBVIEW.md) | Spec: Remove Built-in Browser (Webview) and Tsunami | preimplementation |  |  |
| [`SPEC_RENAME_DRAG_REGION_ATTR`](SPEC_RENAME_DRAG_REGION_ATTR.md) | SPEC: Rename `data-tauri-drag-region` → `data-drag-region` | draft |  |  |
| [`SPEC_REPLACECHILD_CRASH_FULL_ANALYSIS_AND_FIX_2026-06-06`](SPEC_REPLACECHILD_CRASH_FULL_ANALYSIS_AND_FIX_2026-06-06.md) | Spec: `replaceChild` crash in the agent-pane virtualizer — full analysis and fix plan | implemented |  |  |
| [`SPEC_SAGA_ARCHITECTURE_TARGET_2026-05-01`](SPEC_SAGA_ARCHITECTURE_TARGET_2026-05-01.md) | Saga + Reducer + IPC Architecture — Target End State | historical |  |  |
| [`SPEC_SAGA_DURABILITY_2026-05-01`](SPEC_SAGA_DURABILITY_2026-05-01.md) | SPEC: Saga durability — durable saga log | implemented |  |  |
| [`SPEC_SETTINGS_WIDGET`](SPEC_SETTINGS_WIDGET.md) | Spec: Settings Widget | draft |  |  |
| [`SPEC_TAB_COLORS`](SPEC_TAB_COLORS.md) | Spec: Tab Color System | none |  |  |
| [`SPEC_TAB_CONTENT_AWARE_SIZING_2026-06-14`](SPEC_TAB_CONTENT_AWARE_SIZING_2026-06-14.md) | Spec: Content-Aware Tab Sizing (VS Code Model) | draft |  |  |
| [`SPEC_TAB_CONTENT_REVEAL_GATE`](SPEC_TAB_CONTENT_REVEAL_GATE.md) | Tab content reveal gate | implemented |  |  |
| [`SPEC_TAB_TEAROFF_NATIVE_DRAG_LOOP_2026-05-07`](SPEC_TAB_TEAROFF_NATIVE_DRAG_LOOP_2026-05-07.md) | Tab tear-off — native drag loop (Chrome's Win32/X11 model) | proposed |  |  |
| [`SPEC_TAB_TEAROFF_POSITION_AND_PAINT_2026-05-07`](SPEC_TAB_TEAROFF_POSITION_AND_PAINT_2026-05-07.md) | Tab tear-off — position match + Chrome-style paint | draft |  |  |
| [`SPEC_TEST_API_ACCESS`](SPEC_TEST_API_ACCESS.md) | SPEC: Test-Harness Access to MuxAPI (+ /wave → /agentmux rename) | draft |  |  |
| [`SPEC_THEME_PICKER_AND_MIDNIGHT_AGENT_BG`](SPEC_THEME_PICKER_AND_MIDNIGHT_AGENT_BG.md) | Theme picker in hamburger menu + midnight agent-pane black background | implemented |  |  |
| [`SPEC_TOOLCHAIN_MANAGER_2026-06-15`](SPEC_TOOLCHAIN_MANAGER_2026-06-15.md) | SPEC: Toolchain Manager + GUI-launch PATH enrichment | none |  |  |
| [`SPEC_WARDEN_WIDGET_2026-05-25`](SPEC_WARDEN_WIDGET_2026-05-25.md) | Spec: Warden Widget | draft |  |  |
| [`SPEC_WAVE_TO_MUX_RENAME_2026-05-14`](SPEC_WAVE_TO_MUX_RENAME_2026-05-14.md) | SPEC: `Wave*` → `Mux*` rename (purge Wave Terminal branding) | none |  |  |
| [`SPEC_WIDGET_ICON_COLORS_2026-05-26`](SPEC_WIDGET_ICON_COLORS_2026-05-26.md) | SPEC: Top-bar widget icons — theme-driven, monochrome by default | draft |  |  |
| [`SPEC_WIDGET_LABEL_CASING_2026-05-27`](SPEC_WIDGET_LABEL_CASING_2026-05-27.md) | Widget & Pane Label Casing — Title-Case the User-Visible Names | draft |  |  |
| [`SPEC_WINDOW_DRAG_DPI_FIX_2026-05-13`](SPEC_WINDOW_DRAG_DPI_FIX_2026-05-13.md) | SPEC: Robust DPI Handling for Window-Header Drag | draft |  |  |
| [`SPEC_WINDOW_INSTANCE_NAMING_CLEANUP_2026-05-14`](SPEC_WINDOW_INSTANCE_NAMING_CLEANUP_2026-05-14.md) | SPEC: Window/Instance Naming Cleanup | draft |  |  |
| [`SPEC_WINDOW_TITLE_FORMAT_2026-05-13`](SPEC_WINDOW_TITLE_FORMAT_2026-05-13.md) | SPEC: Window Title Format — `Window - Tab - AgentMux` | draft |  |  |
| [`SPEC_WINDOW_TRANSPARENCY`](SPEC_WINDOW_TRANSPARENCY.md) | Spec: Full Window Transparency | draft |  |  |
| [`SPEC_WORKSPACE_TAB_SIZING_2026-05-27`](SPEC_WORKSPACE_TAB_SIZING_2026-05-27.md) | Spec: Workspace Tab Sizing — Editor-Tab Parity | draft |  |  |
| [`VSCODE_MENUBAR_REFERENCE`](VSCODE_MENUBAR_REFERENCE.md) | VS Code Menu Bar — Reference for AgentMux | none |  |  |
| [`agent-6-buttons-plan`](agent-6-buttons-plan.md) | Plan: Agent Pane — 6 Provider Buttons (Raw + Styled) | none |  |  |
| [`agent-health-codebase-audit`](agent-health-codebase-audit.md) | Agent Health/Liveness Detection — Codebase Audit | none |  |  |
| [`agent-input-auto-grow`](agent-input-auto-grow.md) | Agent Input Auto-Grow Textarea | proposed |  |  |
| [`agent-pane-cleanup-plan`](agent-pane-cleanup-plan.md) | Agent Pane Architecture & Cleanup Plan | proposed |  |  |
| [`agent-pane-document-reducer-2026-05-03`](agent-pane-document-reducer-2026-05-03.md) | Agent Pane Document Reducer — root-cause + architecture spec | implemented |  |  |
| [`agent-pane-icon-debug`](agent-pane-icon-debug.md) | Agent Pane Icon Buttons — Debug Log | draft |  |  |
| [`agent-pane-runtime-controls`](agent-pane-runtime-controls.md) | Agent Pane Runtime Controls | proposed |  |  |
| [`agent-pane-slash-commands`](agent-pane-slash-commands.md) | Agent Pane Slash Commands | proposed |  |  |
| [`agent-pane-title-buttons`](agent-pane-title-buttons.md) | Agent Pane Title Buttons + Git Identity | proposed |  |  |
| [`agent-widget-forge-integration`](agent-widget-forge-integration.md) | Spec: Agent Widget — Forge Integration | none |  | replaces [`responsive-agent-pane`](responsive-agent-pane.md) |
| [`agentmux-isolated-auth`](agentmux-isolated-auth.md) | Spec: AgentMux Isolated Claude/Anthropic Authentication | draft |  |  |
| [`agentmux-local-url-injection`](agentmux-local-url-injection.md) | AGENTMUX_LOCAL_URL Pane Injection | proposed |  |  |
| [`app-api-extension`](app-api-extension.md) | MuxAPI Extension Spec | implemented |  |  |
| [`app-api-pane-open`](app-api-pane-open.md) | MuxAPI — `pane.open` Spec | none |  |  |
| [`app-api-status`](app-api-status.md) | MuxAPI — Implementation Status | living |  |  |
| [`app-update-check`](app-update-check.md) | App Update Check | none |  |  |
| [`backend-status-tests`](backend-status-tests.md) | Test Spec: Backend Status Atom (`backendStatusAtom`) | none |  |  |
| [`browser-pane-reducer-roadmap`](browser-pane-reducer-roadmap.md) | Browser-pane reducer migration — diagnostic-first roadmap | implemented |  |  |
| [`browser-pane-state-catalog`](browser-pane-state-catalog.md) | Browser pane state catalog | historical |  |  |
| [`cef-drag-window-management`](cef-drag-window-management.md) | Spec: CEF Drag, Drop, and Window Management | analysis |  |  |
| [`cef-isolation-audit`](cef-isolation-audit.md) | CEF Version Isolation Audit | bug |  |  |
| [`cef-portable-build`](cef-portable-build.md) | Spec: CEF Portable Build Pipeline | implemented |  |  |
| [`cef-portable-layout`](cef-portable-layout.md) | CEF Portable Layout — Clean Directory Spec | proposed |  |  |
| [`cef-size-reduction`](cef-size-reduction.md) | CEF Portable Size Reduction Spec | proposed |  |  |
| [`cef-transparency-architecture`](cef-transparency-architecture.md) | Spec: CEF Transparency Architecture | analysis |  |  |
| [`cef-ui-thread-dispatch`](cef-ui-thread-dispatch.md) | Spec: CEF UI Thread Dispatch for IPC Handlers | proposed |  |  |
| [`cef-white-flash-testbed`](cef-white-flash-testbed.md) | CEF White Flash Testbed — Spec | none |  |  |
| [`chrome-zoom-pane-headers`](chrome-zoom-pane-headers.md) | Spec: Chrome Zoom Includes Pane Headers | proposed |  |  |
| [`chrome-zoom`](chrome-zoom.md) | Chrome Zoom: Status Bar + Title Bar | none |  |  |
| [`cli-install-research`](cli-install-research.md) | CLI Installation Research (March 2026) | npm |  |  |
| [`cli-install-spec`](cli-install-spec.md) | CLI Install Spec — Per-Version Isolated Installs | none |  |  |
| [`clipboard-cef-impl`](clipboard-cef-impl.md) | Clipboard for CEF — Implementation Spec | proposed |  |  |
| [`codex-gemini-cli-integration`](codex-gemini-cli-integration.md) | Spec: Codex CLI & Gemini CLI — Install, Auth, and Launch Integration | draft |  |  |
| [`command-palette`](command-palette.md) | Command Palette — Spec | implemented |  |  |
| [`computer-use-pane`](computer-use-pane.md) | computer-use-pane.md | none |  |  |
| [`console-flash-report`](console-flash-report.md) | Console Window Flash Report | no |  |  |
| [`container-agent-runtime`](container-agent-runtime.md) | Spec: Container Agent Runtime | historical |  |  |
| [`dead-code-removal`](dead-code-removal.md) | Spec: Dead Code Removal & Treeshake | none |  |  |
| [`dead-code-strip`](dead-code-strip.md) | Dead Code Strip — AgentMux Pre-SolidJS Cleanup | none |  |  |
| [`default-agent-roster`](default-agent-roster.md) | Default Agent Roster Spec | proposed |  |  |
| [`dev-build-env-isolation`](dev-build-env-isolation.md) | Dev-Build Env Isolation | implemented |  |  |
| [`dnd-debug-logging`](dnd-debug-logging.md) | Drag-and-Drop Debug Logging Spec | none |  |  |
| [`double-click-maximize`](double-click-maximize.md) | Double-Click Window Header to Maximize/Restore | none |  |  |
| [`drag-drop-files-into-panes`](drag-drop-files-into-panes.md) | Spec: Drag & Drop Files Into Panes | proposed |  |  |
| [`embedded-browser-panes-linux-macos-2026-05-03`](embedded-browser-panes-linux-macos-2026-05-03.md) | Embedded Browser Panes — Linux & macOS Port | proposed |  |  |
| [`env-tilde-expansion-bug`](env-tilde-expansion-bug.md) | Bug: Tilde (`~`) Not Expanded in `cmd:env` Values | open |  |  |
| [`focus-border-tab-switch-bug`](focus-border-tab-switch-bug.md) | Spec: Focus Border Breaks After Tab Switch | proposed |  |  |
| [`forge-responsive`](forge-responsive.md) | Spec: Responsive Forge Pane | none |  |  |
| [`forge-widget`](forge-widget.md) | Spec: Forge Widget | none |  |  |
| [`frontend-log-pipe`](frontend-log-pipe.md) | Spec: Frontend Log Pipe | implemented |  |  |
| [`frontend-reducer-architecture-2026-05-03`](frontend-reducer-architecture-2026-05-03.md) | Frontend Reducer Architecture — spec roadmap | superseded |  | replaced by [`frontend-reducer-conventions-2026-05-03`](frontend-reducer-conventions-2026-05-03.md) |
| [`frontend-reducer-conventions-2026-05-03`](frontend-reducer-conventions-2026-05-03.md) | Frontend Reducer Conventions | living |  | replaces [`frontend-reducer-architecture-2026-05-03`](frontend-reducer-architecture-2026-05-03.md), [`frontend-reducer-implementation-plan-2026-05-03`](frontend-reducer-implementation-plan-2026-05-03.md) |
| [`frontend-reducer-implementation-plan-2026-05-03`](frontend-reducer-implementation-plan-2026-05-03.md) | Frontend Reducer Implementation Plan | superseded |  | replaced by [`frontend-reducer-conventions-2026-05-03`](frontend-reducer-conventions-2026-05-03.md) |
| [`gpu-and-extended-system-metrics`](gpu-and-extended-system-metrics.md) | Spec: GPU Monitoring & Extended System Metrics | superseded |  | replaced by [`SPEC_STATUS_BAR_GPU_PANEL_2026_11_15`](SPEC_STATUS_BAR_GPU_PANEL_2026_11_15.md) |
| [`hostname-popover`](hostname-popover.md) | Hostname Popover — Network & Instance Info | proposed |  |  |
| [`identity-implementation-plan`](identity-implementation-plan.md) | Identity Pane — Implementation Plan (Phase 1) | all |  |  |
| [`instance-indicator`](instance-indicator.md) | Spec: Window Instance Indicator | draft |  |  |
| [`instance-panel-floating-panes`](instance-panel-floating-panes.md) | Spec: Instance Panel — Floating-Pane Focus Fix, Opacity Controls, Condensed Rows | implemented |  |  |
| [`integration-vision`](integration-vision.md) | AgentMux Integration Vision | none |  |  |
| [`interactive-maximize`](interactive-maximize.md) | Spec: Interactive Maximize (Pane Magnify Overhaul) | proposed |  |  |
| [`jekt-auto-registration`](jekt-auto-registration.md) | Jekt Auto-Registration via AGENTMUX_AGENT_ID | historical |  |  |
| [`jekt-inject-timing`](jekt-inject-timing.md) | Jekt Inject Timing Spec | implemented |  |  |
| [`jekt-visibility-completion`](jekt-visibility-completion.md) | Spec: Jekt Visibility Completion — persistent-agent visibility + outgoing echo | implemented |  |  |
| [`lan-awareness-and-embedded-jekt-api`](lan-awareness-and-embedded-jekt-api.md) | Analysis: LAN Instance Awareness & Embedded Jekt API | historical |  |  |
| [`lan-discovery-toggle`](lan-discovery-toggle.md) | Spec: LAN Discovery Toggle (HostPopover) | implemented |  |  |
| [`launch-modal-rearchitecture-2026-05-01`](launch-modal-rearchitecture-2026-05-01.md) | Launch Agent Modal — Performance & Per-Tab Scoping | proposed |  |  |
| [`layoutmodel-modularization`](layoutmodel-modularization.md) | LayoutModel Modularization Spec | proposed |  |  |
| [`linux-appimage-cold-launch-tax-2026-05-08`](linux-appimage-cold-launch-tax-2026-05-08.md) | Linux AppImage cold-launch tax | draft |  |  |
| [`linux-icon-and-desktop-2026-05-03`](linux-icon-and-desktop-2026-05-03.md) | Linux Taskbar Icon & Desktop Registration | proposed |  |  |
| [`linux-pool-startup-fill-2026-05-08`](linux-pool-startup-fill-2026-05-08.md) | Linux/macOS: wire startup-time window-pool fill | active |  |  |
| [`local-messagebus-architecture`](local-messagebus-architecture.md) | Local MessageBus Architecture | historical |  |  |
| [`magnify-bugs`](magnify-bugs.md) | Spec: Magnify Button + Z-Index Bugs | proposed |  |  |
| [`magnify-z-index-analysis`](magnify-z-index-analysis.md) | Analysis: Magnified Pane Z-Index Stacking Bug | proposed |  |  |
| [`modal-cleanup-migration-2026-05-01`](modal-cleanup-migration-2026-05-01.md) | Modal Cleanup — Migration Audit & Plan | historical |  |  |
| [`multi-window-pane-and-newwindow-fixes-linux-2026-05-15`](multi-window-pane-and-newwindow-fixes-linux-2026-05-15.md) | Multi-window correctness on Linux: pane RequestContext, new-window client, tab-switch overlay visibility | implemented |  |  |
| [`network-top-hosts-visibility`](network-top-hosts-visibility.md) | Spec: Per-Host Network Visibility (Top External Hosts + Data Transferred) | proposed |  |  |
| [`node-timestamp-hover`](node-timestamp-hover.md) | Node Timestamp Hover | proposed |  |  |
| [`nodejs-detection-notification`](nodejs-detection-notification.md) | Spec: Node.js Detection & User Notification | proposed |  |  |
| [`openclaw-agent-runtime`](openclaw-agent-runtime.md) | OpenClaw Agent Runtime Integration | draft |  | replaced by [`SPEC_ACP_CONTROLLER_2026_04_16`](SPEC_ACP_CONTROLLER_2026_04_16.md) |
| [`openclaw-widget`](openclaw-widget.md) | OpenClaw Widget Spec | none |  |  |
| [`pane-highlight-fix-plan`](pane-highlight-fix-plan.md) | Pane Highlight Border — Fix Implementation Plan | none |  |  |
| [`pane-popout-to-new-window`](pane-popout-to-new-window.md) | Spec: Pane Pop-Out to New Window | none |  |  |
| [`patched-libcef-bundling-2026-05-08`](patched-libcef-bundling-2026-05-08.md) | Patched libcef.so Bundling for Linux | proposed |  |  |
| [`per-pane-cpu-memory`](per-pane-cpu-memory.md) | Spec: Per-Pane CPU + Memory Metrics Badge | proposed |  |  |
| [`per-pane-process-tree-metrics`](per-pane-process-tree-metrics.md) | Spec: Per-Pane Process Tree CPU + Memory Metrics | draft |  |  |
| [`per-pane-zoom-hover`](per-pane-zoom-hover.md) | Per-Pane Zoom: Hover-Aware Scroll Wheel | none |  |  |
| [`persistent-process-mode`](persistent-process-mode.md) | Persistent Process Mode for Agent Pane | proposed |  |  |
| [`portable-agent-working-dirs`](portable-agent-working-dirs.md) | Portable Agent Working Dirs | proposed |  |  |
| [`portable-build-spec`](portable-build-spec.md) | AgentMux Windows Portable Build — Spec | none |  |  |
| [`portable-data-dir`](portable-data-dir.md) | Portable Data Directory | proposed |  |  |
| [`pr179-cross-platform-verification`](pr179-cross-platform-verification.md) | PR #179 Cross-Platform Verification Report | none |  |  |
| [`process-lifecycle-v2`](process-lifecycle-v2.md) | Process Lifecycle v2: OS-Level Parent-Child Binding | none |  |  |
| [`process-state-tracker`](process-state-tracker.md) | Process State Tracker — Spec | none |  |  |
| [`provider-auth-isolation`](provider-auth-isolation.md) | Spec: Provider Auth Isolation per AgentMux Version | draft |  | replaced by [`SPEC_PROVIDER_PINNED_AUTH_2026_06_05`](SPEC_PROVIDER_PINNED_AUTH_2026_06_05.md) |
| [`readme-rewrite`](readme-rewrite.md) | Spec: README.md Rewrite | none |  |  |
| [`rename-db-and-default-layout`](rename-db-and-default-layout.md) | Spec: Rename wave.db → objects.db + Default 2-column launch layout | draft |  |  |
| [`replace-pane-widget`](replace-pane-widget.md) | Replace Pane Context Menu | historical |  |  |
| [`responsive-agent-pane`](responsive-agent-pane.md) | Spec: Responsive Agent Pane | none |  | replaced by [`agent-widget-forge-integration`](agent-widget-forge-integration.md) |
| [`runtime-logging`](runtime-logging.md) | Spec: Runtime Logging Infrastructure Rewrite | none |  |  |
| [`secondary-windows-cef-views`](secondary-windows-cef-views.md) | Secondary Windows: Switch from Native to CEF Views | proposed |  |  |
| [`secondary-windows-impl-plan`](secondary-windows-impl-plan.md) | Secondary Windows CEF Views — Implementation Plan | none |  |  |
| [`service-update-consolidation`](service-update-consolidation.md) | Analysis: Consolidate Object Update Return Paths | historical |  |  |
| [`settings-cleanup`](settings-cleanup.md) | Spec: Settings Cleanup (Dead Code + Drift) | draft |  |  |
| [`settings-json-template-sync`](settings-json-template-sync.md) | Spec: Settings.json Template Sync | none |  |  |
| [`settings-jsonc-live-reload`](settings-jsonc-live-reload.md) | Spec: JSONC Settings with Live Reload | draft |  |  |
| [`settings-modal`](settings-modal.md) | Spec: Settings Modal UI | draft |  |  |
| [`settings-open-in-editor`](settings-open-in-editor.md) | Spec: Open Settings in Code Editor | none |  |  |
| [`single-instance-new-window`](single-instance-new-window.md) | Single Instance + New Window on Re-launch | proposed |  |  |
| [`srv-phase-e4b-formal-spec-2026-05-03`](srv-phase-e4b-formal-spec-2026-05-03.md) | SPEC: srv Phase E.4.B — Layout Tree as Reducer State | formal |  |  |
| [`srv-phase-e4b-implementation-plan-2026-05-03`](srv-phase-e4b-implementation-plan-2026-05-03.md) | srv Phase E.4.B — Implementation Plan | proposed |  |  |
| [`status-bar-redesign`](status-bar-redesign.md) | Spec: Status Bar Redesign | proposed |  |  |
| [`statusbar-hostname`](statusbar-hostname.md) | Spec: Hostname Display in Status Bar | draft |  |  |
| [`swarm-active-pane-sync`](swarm-active-pane-sync.md) | Swarm ↔ Pane Two-Way Active-Row Sync | implemented |  |  |
| [`swarm-analysis`](swarm-analysis.md) | Swarm Observability — Subagent Watcher Analysis | none |  |  |
| [`swarm-orchestration`](swarm-orchestration.md) | swarm-orchestration.md | none |  |  |
| [`swarm-redesign-active-retired-2026-05-03`](swarm-redesign-active-retired-2026-05-03.md) | Swarm Pane Redesign — Active / Retired + Pane-Flip Detail | proposed |  |  |
| [`sysinfo-body-context-menu`](sysinfo-body-context-menu.md) | Spec: Sysinfo Body Context Menu — Metric Selection | proposed |  |  |
| [`sysinfo-continuous-monitor-animation-2026-05-03`](sysinfo-continuous-monitor-animation-2026-05-03.md) | Sysinfo Plot — Continuous-Monitor Animation | historical |  |  |
| [`sysinfo-history-length`](sysinfo-history-length.md) | Sysinfo CPU History Length Setting | none |  |  |
| [`sysinfo-scrollbar-investigation`](sysinfo-scrollbar-investigation.md) | Sysinfo Scrollbar Regression — Investigation | none |  |  |
| [`tab-styling`](tab-styling.md) | Spec: Tab Styling Improvements | none |  |  |
| [`tearoff-pane-size`](tearoff-pane-size.md) | Spec: Pane Tear-Off Window Sizing | draft |  |  |
| [`term-modularization`](term-modularization.md) | Term View Modularization Spec | proposed |  |  |
| [`termwrap-refactor-race-fix`](termwrap-refactor-race-fix.md) | Spec: TermWrap Refactor — Fix Terminal Init Race Condition | proposed |  |  |
| [`themes-spec`](themes-spec.md) | Spec: Theme System | none |  |  |
| [`tool-collapse`](tool-collapse.md) | SPEC: Tool Call Collapsed-by-Default with Hover Expand | none |  |  |
| [`uptime-adaptive-width-help-zoom`](uptime-adaptive-width-help-zoom.md) | Spec: Adaptive Uptime Width + Help View Zoom | proposed |  |  |
| [`uptime-clock-sync`](uptime-clock-sync.md) | Spec: Robust Multi-Window Uptime Clock Sync | proposed |  |  |
| [`versioned-process-names`](versioned-process-names.md) | Versioned Process Names Spec | draft |  |  |
| [`web-widget`](web-widget.md) | Web Widget Implementation Spec - Tauri v2 | draft |  |  |
| [`websocket-modularization`](websocket-modularization.md) | Spec: websocket.rs Modularization | none |  |  |
| [`widget-bar-opacity-submenu`](widget-bar-opacity-submenu.md) | Spec: Widget Bar Context Menu — Opacity Submenu | none |  |  |
| [`widget-dnd-reorder`](widget-dnd-reorder.md) | Widget Drag-and-Drop Reorder | draft |  |  |
| [`widget-pinning`](widget-pinning.md) | Spec: Widget Bar Pinning & "More" Dropdown | none |  |  |
| [`widget-visibility-rearchitecture`](widget-visibility-rearchitecture.md) | Widget Visibility Re-Architecture | proposed |  |  |
| [`window-close-process-cleanup`](window-close-process-cleanup.md) | Window Close Process Cleanup Spec | proposed |  |  |
| [`window-drag-dead-spots`](window-drag-dead-spots.md) | Spec: Eliminate Window Drag Dead Spots | proposed |  |  |
| [`windows-firewall-fix`](windows-firewall-fix.md) | Windows Firewall Popup — Root Cause & Fix | historical |  |  |
| [`ws-robustness-impl`](ws-robustness-impl.md) | WebSocket Robustness — Implementation Plan | none |  |  |
| [`xterm-v6-size-opacity-fix`](xterm-v6-size-opacity-fix.md) | xterm v6: Terminal Size & Opacity Regression Fix | none |  |  |
| [`xterm-v6-upgrade-spec`](xterm-v6-upgrade-spec.md) | xterm.js v6.0.0 Upgrade Spec | proposed |  |  |
| [`zoom-architecture`](zoom-architecture.md) | AgentMux Zoom System Architecture | none |  |  |

<!-- END GENERATED INDEX -->
