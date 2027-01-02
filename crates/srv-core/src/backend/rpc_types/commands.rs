// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! RPC command-name string constants (match Go's `wshrpc.Command_*` constants)
//! plus assorted size/type/client constants.

// ---- Command constants (match Go's wshrpc.Command_* constants) ----

// Special commands
pub const COMMAND_ROUTE_ANNOUNCE: &str = "routeannounce";
pub const COMMAND_ROUTE_UNANNOUNCE: &str = "routeunannounce";

// Core commands
pub const COMMAND_GET_META: &str = "getmeta";
pub const COMMAND_SET_META: &str = "setmeta";

// Controller commands
pub const COMMAND_CONTROLLER_INPUT: &str = "controllerinput";
pub const COMMAND_CONTROLLER_RESYNC: &str = "controllerresync";

/// Create a headless sub-block (no tab/layout entry) parented to an
/// existing block — e.g. a `term`-view PTY embedded in an agent pane's
/// details drawer.
pub const COMMAND_CREATE_SUB_BLOCK: &str = "createsubblock";
/// Tear down a sub-block created via `createsubblock`: kills its
/// controller first, then deletes the block row and unlinks it from
/// its parent's `subblockids`.
pub const COMMAND_DELETE_SUB_BLOCK: &str = "deletesubblock";

/// Per-tool-call permission decision RPC. Frontend sends after the
/// user clicks Allow / Deny in `AgentDecisionPanel`. Today the
/// handler validates the payload and logs the decision (audit
/// trail); actual delivery to the agent CLI — rules persistence
/// vs. interactive subprocess — is deferred to PR-3b/PR-4 per
/// docs/specs/SPEC_DECISION_PROMPT_2026_04_24.md §9.1.
pub const COMMAND_TOOL_DECISION: &str = "tooldecision";

/// Fire-and-forget request to narrate an autonomous AgentMux action back to
/// the user, in the pane's own conversation. The renderer supplies the
/// context because only it has it — `COMMAND_DOCK_NODE_STATUS` below carries
/// `tool_name` but not the command text, so the backend knows *a Bash call*
/// went background and cannot say *what* did, which is the whole content of
/// the message.
///
/// `kind` selects the prompt, which is what makes this general rather than
/// background-task-specific. No reply expected: the narration arrives later as
/// an `ambient-narration` broadcast, or not at all.
pub const COMMAND_AMBIENT_NARRATE: &str = "ambientnarrate";

/// Fire-and-forget push from the renderer whenever a `ToolNode`'s status
/// changes (created, or transitions running→success/failed/canceled/etc).
/// Backs `muxspect dock`'s diagnostic snapshot — see
/// `docs/specs/SPEC_MUXSPECT_DOCK_DIAGNOSIS_AND_REMEDIATION_2026_08_06.md` §3.1.
/// No reply expected; the frontend does not await this call.
pub const COMMAND_DOCK_NODE_STATUS: &str = "docknodestatus";

/// Fire-and-forget push of a declared-background task's real terminal
/// outcome, parsed client-side from its `<task-notification>` message.
/// Mirrors into the durable `db_background_tasks` registry. Deliberately
/// separate from `COMMAND_DOCK_NODE_STATUS` above — see
/// `CommandBackgroundTaskCompletionData`'s doc comment for why reusing that
/// one would corrupt `DockSnapshotCache`'s existing full-overwrite state.
/// See docs/status/STATUS_ATTACHED_TASK_AXIS_AND_DEV_LOOP_2026_08_15.md.
pub const COMMAND_BACKGROUND_TASK_COMPLETION: &str = "backgroundtaskcompletion";

/// Fire-and-forget push of a declared-background task's real OS pid, relayed
/// from `agentmux-bashwrap`'s own MPS `"pid"` chunk (published only when
/// `--declared-background` is set — see `bash_wrap.rs`). Mirrors into
/// `db_background_tasks.pid` via `background_task_set_pid`, closing the gap
/// where that column existed but nothing ever wrote it in production. See
/// docs/specs/SPEC_BACKGROUND_TASK_PID_CAPTURE_2026_08_20.md.
pub const COMMAND_BACKGROUND_TASK_PID: &str = "backgroundtaskpid";

/// Request/response — the current `db_background_tasks` rows for one
/// block, so the frontend can seed its `attachedTask` axis from the
/// durable registry (a source of truth) instead of only ever re-deriving
/// it from this tab's own live transcript replay, which has no way to
/// know about a task that survived a session restart under a controller
/// generation with no transcript history of ever launching it. See
/// docs/specs/SPEC_BACKGROUND_TASK_DASHBOARD_INTELLIGENCE_2026_08_20.md §3.1.
pub const COMMAND_LIST_BACKGROUND_TASKS: &str = "listbackgroundtasks";
/// Who holds this machine's build slot (`agentmux_common::build_slot`), or null: the Swarm row note.
pub const COMMAND_GET_BUILD_SLOT: &str = "getbuildslot";
/// The keys and installs pinned to the names of agents that speak from elsewhere (operator only).
pub const COMMAND_PINS_LIST: &str = "pins.list";
/// Forget one pin, so the next key or install shown for the name is pinned (operator only).
pub const COMMAND_PINS_FORGET: &str = "pins.forget";
/// Pin the key or install that was last refused for a name (operator only).
pub const COMMAND_PINS_ADOPT: &str = "pins.adopt";
/// The Secure Lobby: requests from people not accepted, the contacts and the blocked (the window only).
pub const COMMAND_CONTACTS_VIEW: &str = "contacts.view";
/// Accept a waiting request (the window only).
pub const COMMAND_CONTACTS_ACCEPT: &str = "contacts.accept";
/// Set a waiting request aside (the window only).
pub const COMMAND_CONTACTS_IGNORE: &str = "contacts.ignore";
/// Drop everything from a sender from now on (the window only).
pub const COMMAND_CONTACTS_BLOCK: &str = "contacts.block";
/// Undo a block (the window only).
pub const COMMAND_CONTACTS_UNBLOCK: &str = "contacts.unblock";
/// Take a contact back (the window only).
pub const COMMAND_CONTACTS_REVOKE: &str = "contacts.revoke";
/// The services agents proposed for this install's Jekt registry, waiting for the person (the window only).
pub const COMMAND_SERVICES_ASKS: &str = "services.asks";
/// The person allows or refuses one agent's proposal to add a service (the window only).
pub const COMMAND_SERVICES_ASK_ANSWER: &str = "services.ask.answer";
/// The person's standing browser grants, the presets and the known powers (the user only).
pub const COMMAND_BROWSER_GRANTS_LIST: &str = "browsergrants.list";
/// Give an agent powers on one site, until revoked (the user only).
pub const COMMAND_BROWSER_GRANTS_SET: &str = "browsergrants.set";
/// Turn a console preset on for an agent (the user only).
pub const COMMAND_BROWSER_GRANTS_PRESET: &str = "browsergrants.preset";
/// Revoke a standing grant: calls in flight end and the strip comes down (the user only).
pub const COMMAND_BROWSER_GRANTS_REVOKE: &str = "browsergrants.revoke";
/// Let an agent use a page's camera, microphone, location or notifications on one site, until revoked (the user only).
pub const COMMAND_BROWSER_GRANTS_PERMISSION_SET: &str = "browsergrants.permissionset";
/// Revoke one site permission (the user only).
pub const COMMAND_BROWSER_GRANTS_PERMISSION_REVOKE: &str = "browsergrants.permissionrevoke";
/// Change the powers a standing grant carries (the user only).
pub const COMMAND_BROWSER_GRANTS_POWERS: &str = "browsergrants.powers";
/// Turn "Pause all agent browsing" on or off: every driven pane refuses agent calls. Anyone may
/// turn it on; lifting it is the person's here, and an agent's through the `resume_agent_browsing` sensitive operation.
pub const COMMAND_BROWSER_GRANTS_PAUSE_ALL: &str = "browsergrants.pauseall";

// Subprocess agent commands
pub const COMMAND_SUBPROCESS_SPAWN: &str = "subprocessspawn";
pub const COMMAND_AGENT_INPUT: &str = "agentinput";
/// Deliver an AskUserQuestion answer to the running agent CLI as a tool_result.
/// Lowercase, no separators — matches the sibling command-name convention
/// (`agentinput`, `agentstop`, `tooldecision`).
/// Spec: docs/specs/SPEC_ASK_USER_QUESTION_2026_06_15.md.
pub const COMMAND_AGENT_ANSWER: &str = "agentanswer";
/// Real protocol-level decline of a pending AskUserQuestion (Cancel button /
/// Escape in AgentQuestionPanel.tsx) — a control_response with
/// `behavior: "deny"`, not a UI-only dismiss. See
/// `PersistentSubprocessController::deny_question` and
/// docs/specs/SPEC_AGENT_CONTROL_PROTOCOL_2026_06_15.md.
pub const COMMAND_AGENT_CANCEL: &str = "agentcancel";
/// The banner's "Keep running": cancel a pending external shutdown
/// (docs/specs/SPEC_AGENT_SELF_QUIT_2026_09_24.md §6.5, §12.3).
pub const COMMAND_AGENT_SHUTDOWN_KEEP: &str = "agentshutdownkeep";
pub const COMMAND_AGENT_SHUTDOWN_NOW: &str = "agentshutdownnow";
/// `/shutdown` in an agent's composer, and Shut down from its pane menu or My agents: the person's, from the
/// AgentMux window alone.
pub const COMMAND_AGENT_QUIT: &str = "agentquit";
pub const COMMAND_AGENT_SHUTDOWN: &str = "agentshutdown";
/// What Shut down would end (a turn, claims, crons), for the person's confirm: from the AgentMux window alone.
pub const COMMAND_AGENT_SHUTDOWN_PREVIEW: &str = "agentshutdownpreview";
pub const COMMAND_AGENT_STOP: &str = "agentstop";
/// Take back a message that waits in srv's queue behind the agent's running process (ArrowUp on an empty composer).
pub const COMMAND_AGENT_WITHDRAW: &str = "agentwithdraw";
/// The window's word on what it holds as "Queued", so that a quit or a restart can put it in the agent's message box.
pub const COMMAND_AGENT_QUEUED_COPY: &str = "agentqueuedcopy";
/// What became of messages a pane sent, asked after a reconnect: their events may have been published meanwhile.
pub const COMMAND_AGENT_MESSAGE_STATES: &str = "agentmessagestates";
/// Chat (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md): the AgentMux window's own calls; an agent uses the Chat tool.
pub const COMMAND_CHAT_LIST: &str = "chat.list";
pub const COMMAND_CHAT_CREATE: &str = "chat.create";
pub const COMMAND_CHAT_READ: &str = "chat.read";
pub const COMMAND_CHAT_MESSAGE: &str = "chat.message";
pub const COMMAND_CHAT_SEARCH: &str = "chat.search";
pub const COMMAND_CHAT_PEOPLE: &str = "chat.people";
pub const COMMAND_CHAT_POST: &str = "chat.post";
pub const COMMAND_CHAT_MARKREAD: &str = "chat.markread";
pub const COMMAND_CHAT_EDIT: &str = "chat.edit";
pub const COMMAND_CHAT_DELETE: &str = "chat.delete";
pub const COMMAND_CHAT_REACT: &str = "chat.react";
pub const COMMAND_CHAT_MUTE: &str = "chat.mute";
pub const COMMAND_CHAT_ADDMEMBER: &str = "chat.addmember";
pub const COMMAND_CHAT_REMOVEMEMBER: &str = "chat.removemember";
pub const COMMAND_CHAT_TYPING: &str = "chat.typing";
pub const COMMAND_CHAT_PRESENCE: &str = "chat.presence";
pub const COMMAND_CHAT_SETPRESENCE: &str = "chat.setpresence";
pub const COMMAND_CHAT_BLOCK: &str = "chat.block";
pub const COMMAND_CHAT_UNBLOCK: &str = "chat.unblock";
pub const COMMAND_CHAT_BLOCKS: &str = "chat.blocks";
/// The API retry a pane's CLI is waiting on, as of now (`backend::agent_api_retry`).
pub const COMMAND_AGENT_API_RETRY: &str = "agentapiretry";
/// Each service's reachability, as of now (`connectivity`).
pub const COMMAND_CONNECTIVITY_STATUS: &str = "connectivity.status";
/// Backend half of the `/btw` slash command — a fast, one-shot, tool-less
/// side question answered against a fresh throwaway block, without
/// touching the asking pane's own persisted transcript or blocking/queuing
/// behind that pane's live turn. See
/// `server/agent_handlers/side_question.rs` for the full design and
/// `mps::EVENT_BTW_ANSWER_CHUNK` for how the answer streams back.
pub const COMMAND_ASK_SIDE_QUESTION: &str = "asksidequestion";
pub const COMMAND_SHELL_EXEC: &str = "shellexec";
/// Stop a running persistent shell node (Phase 3) — UI stop button.
pub const COMMAND_SHELL_STOP: &str = "shellstop";
/// Query a persistent shell node's current running state (Phase 3) —
/// used by useShellNodeStream to resolve a `shell_node_create` replay's
/// TRUE current status instead of assuming "running" (see
/// docs/retro/retro-activity-dock-stale-shell-flash-on-load-2026-08-22.md).
pub const COMMAND_SHELL_STATUS: &str = "shellstatus";
pub const COMMAND_WRITE_AGENT_CONFIG: &str = "writeagentconfig";
pub const COMMAND_RESOLVE_CLI: &str = "resolvecli";
pub const COMMAND_CHECK_CLI_AUTH: &str = "checkcliauth";
pub const COMMAND_ENSURE_PROVIDER_AUTH_DIR: &str = "provider.ensureauthdir";

// Block commands

// File commands

// Event commands
pub const COMMAND_EVENT_RECV: &str = "eventrecv";
pub const COMMAND_EVENT_SUB: &str = "eventsub";
pub const COMMAND_EVENT_UNSUB: &str = "eventunsub";
pub const COMMAND_EVENT_UNSUB_ALL: &str = "eventunsuball";
pub const COMMAND_EVENT_READ_HISTORY: &str = "eventreadhistory";

// Stream/test commands

// Config commands
pub const COMMAND_SET_CONFIG: &str = "setconfig";
/// The DeepSeek key from a page with no host (`server::vault_person_key`): the person's window only.
pub const COMMAND_VAULT_DEEPSEEK_KEY: &str = "vault.deepseek_key";
pub const COMMAND_GET_FULL_CONFIG: &str = "getfullconfig";

// Remote commands

// Info/activity commands
pub const COMMAND_APP_INFO: &str = "waveinfo";

// Connection commands
// COMMAND_CONN_REINSTALL_WSH / COMMAND_CONN_UPDATE_WSH / COMMAND_DISMISS_WSH_FAIL
// have been removed — wsh has been retired. See
// docs/specs/archive/SPEC_RETIRE_WSH_2026_04_12.md.

// Workspace commands

// UI commands

// VDom commands

// AI commands
pub const COMMAND_GET_AI_RATE_LIMIT: &str = "getwaveairatelimit";

// Screenshot

// RT info

// Terminal

// Agent
pub const COMMAND_LIST_AGENTS: &str = "listagents";
pub const COMMAND_CREATE_AGENT: &str = "createagent";
pub const COMMAND_UPDATE_AGENT: &str = "updateagent";
pub const COMMAND_DELETE_AGENT: &str = "deleteagent";
pub const COMMAND_GET_AGENT_CONTENT: &str = "getagentcontent";
pub const COMMAND_SET_AGENT_CONTENT: &str = "setagentcontent";
pub const COMMAND_GET_ALL_AGENT_CONTENT: &str = "getallagentcontent";
/// Put an agent's environment back as it was before a model-server change, within its undo window.
pub const COMMAND_UNDO_AGENT_ENDPOINT: &str = "undoagentendpoint";

// Agent Skills
pub const COMMAND_LIST_AGENT_SKILLS: &str = "listagentskills";
pub const COMMAND_CREATE_AGENT_SKILL: &str = "createagentskill";
pub const COMMAND_UPDATE_AGENT_SKILL: &str = "updateagentskill";
pub const COMMAND_DELETE_AGENT_SKILL: &str = "deleteagentskill";

// Agent History
pub const COMMAND_APPEND_AGENT_HISTORY: &str = "appendagenthistory";
pub const COMMAND_LIST_AGENT_HISTORY: &str = "listagenthistory";
pub const COMMAND_SEARCH_AGENT_HISTORY: &str = "searchagenthistory";

// Agent Import
pub const COMMAND_IMPORT_AGENT_FROM_CLAW: &str = "importagentfromclaw";
pub const COMMAND_IMPORT_AGENTS: &str = "importagents";

// Agent Export
pub const COMMAND_EXPORT_AGENTS: &str = "exportagents";

// Agent Seed
pub const COMMAND_RESEED_AGENTS: &str = "reseedagents";

// Identity accounts (v6 — replaces localStorage)
pub const COMMAND_LIST_IDENTITY_ACCOUNTS: &str = "listidentityaccounts";
pub const COMMAND_GET_IDENTITY_ACCOUNT: &str = "getidentityaccount";
pub const COMMAND_UPSERT_IDENTITY_ACCOUNT: &str = "upsertidentityaccount";
pub const COMMAND_DELETE_IDENTITY_ACCOUNT: &str = "deleteidentityaccount";
/// Connectors → Accounts: validate (optional, user-initiated) + securely store an API
/// key. The plaintext goes to the OS keychain; the DB keeps only a
/// `SecretRef::Keychain` pointer + masked tail + metadata. Used for both new
/// accounts and replacing a key on an existing one (via `accountId`).
/// See docs/specs/archive/SPEC_TRUST_CENTER_2026_06_15.md §5/§6.
pub const COMMAND_ACCOUNT_KEY_VERIFY: &str = "account.key.verify";
/// Service OAuth (scaffold — activates once client ids are
/// provisioned or supplied as BYO). See docs/specs/archive/SPEC_TRUST_CENTER_2026_06_15.md §4.2.
pub const COMMAND_ACCOUNT_OAUTH_START: &str = "account.oauth.start";
pub const COMMAND_ACCOUNT_OAUTH_POLL: &str = "account.oauth.poll";
pub const COMMAND_ACCOUNT_OAUTH_CANCEL: &str = "account.oauth.cancel";
/// The user's own OAuth client saved for a provider (D8 of
/// docs/specs/SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md):
/// whether one is saved, and forgetting it. Never returns the secret.
pub const COMMAND_ACCOUNT_OAUTH_CLIENT_GET: &str = "account.oauth.client.get";
pub const COMMAND_ACCOUNT_OAUTH_CLIENT_CLEAR: &str = "account.oauth.client.clear";
/// What the GitHub broker says about this AgentMux account's GitHub connection. A grant it
/// says is gone marks the brokered GitHub account as needing to be connected again.
pub const COMMAND_GITHUB_CONNECTION: &str = "github.connection";
/// The installations of the AgentMux GitHub App this account is linked to: list them, install on
/// repositories, check GitHub for new ones, refresh what the account can see, unlink one.
pub const COMMAND_GITHUB_INSTALLATIONS: &str = "github.installations";

// Agent ↔ Identity junction
pub const COMMAND_LINK_AGENT_IDENTITY: &str = "linkagentidentity";
pub const COMMAND_UNLINK_AGENT_IDENTITY: &str = "unlinkagentidentity";
pub const COMMAND_LIST_AGENT_IDENTITIES: &str = "listagentidentities";
/// Every (agent_id, account_id, provider) row across every agent — powers
/// the since-removed "Identities" read-only rail (issue #1624 PR-C), which needs
/// all agents' bindings up front rather than one `listagentidentities` call
/// per row. Wraps `Store::agent_identity_list_all`.
pub const COMMAND_LIST_ALL_AGENT_IDENTITIES: &str = "listallagentidentities";

// Bundles (v7 — agent personality / capability stack)
pub const COMMAND_LIST_MEMORIES: &str = "listmemories";
pub const COMMAND_GET_MEMORY: &str = "getmemory";
pub const COMMAND_UPSERT_MEMORY: &str = "upsertmemory";
pub const COMMAND_DELETE_MEMORY: &str = "deletememory";
/// An agent's Bundles list: the bundles picked for it, in order, not its own
/// (SPEC_RENAME_KNOWLEDGE_TO_MEMORY_2026_10_06.md §3.6).
pub const COMMAND_GET_AGENT_BUNDLES: &str = "getagentbundles";
pub const COMMAND_SET_AGENT_BUNDLES: &str = "setagentbundles";
/// v9 — set the global-bundle section order. `ids` is the full ordered list
/// of global bundle ids; each row's `sort_order` becomes its index.
pub const COMMAND_REORDER_GLOBAL_BRAIN: &str = "reorderglobalbrain";
/// v27 — the ONLY commands that can write `db_bundles.is_system=1`. See
/// docs/specs/SPEC_GLOBAL_MEMORY_SYSTEM_TIER_2026_08_24.md. Deliberately
/// separate from `upsertmemory`/`deletememory` (never wired to any MCP
/// tool) so the ordinary Global Bundle editor, the per-agent Bundle
/// editor, and ABF import/export can never touch a system entry even by
/// accident — `Store::bundle_upsert`/`_delete` refuse outright the
/// moment they see an existing `is_system=1` row.
pub const COMMAND_UPSERT_SYSTEM_MEMORY: &str = "upsertsystemmemory";
pub const COMMAND_DELETE_SYSTEM_MEMORY: &str = "deletesystemmemory";
/// Read-only. Returns the CLAUDE.md at AgentMux's shared Claude provider
/// config dir (`DataPaths::provider_auth_dir("claude")` — the
/// `CLAUDE_CONFIG_DIR` a non-identity-bound spawned Claude agent actually
/// gets). NOTE: this is Claude Code's own home-relocation path, NOT the
/// file AgentMux's Global Bundle actually composes into — that's
/// `<agent working_directory>/CLAUDE.md` (or its `AGENTMUX_MEMORY.md`
/// companion when foreign), written by `agent_config.rs`'s
/// `write_claude_md_respecting_ownership`, a per-agent path this command
/// does not cover. This command exists purely to surface a
/// Claude-Code-managed reference file for operator visibility ("Claude
/// Code provider config" section — SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24.md
/// §7 is the main feature this whole spec chain converged on). No
/// parameters (the path is fixed, not caller-supplied — no
/// path-traversal surface) and no write counterpart. See
/// docs/specs/SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24.md §5, §7.
pub const COMMAND_GET_CLAUDE_GLOBAL_CONFIG: &str = "getclaudeglobalconfig";
/// Global Memory version history for Memory → Global — list / diff / revert
/// over `db_bundle_versions`, the WebSocket counterparts of the
/// GlobalMemoryHistory/Diff/Revert MCP tools (#3448). Unlike those, they
/// also cover system-tier entries, which Memory → Global can already edit.
/// SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.3.
pub const COMMAND_GLOBAL_MEMORY_HISTORY: &str = "globalmemory:history";
pub const COMMAND_GLOBAL_MEMORY_DIFF: &str = "globalmemory:diff";
pub const COMMAND_GLOBAL_MEMORY_REVERT: &str = "globalmemory:revert";
/// The Global Memory entries taken out of Global Memory and not restored, with
/// who removed each and when; `globalmemory:revert` to a removed entry's
/// version restores it.
pub const COMMAND_GLOBAL_MEMORY_REMOVED: &str = "globalmemory:removed";
/// Where each Global Memory entry goes (`fleet` or `machine`), and the command
/// that changes it: the Memory pane's reach control.
pub const COMMAND_GLOBAL_MEMORY_REACH_LIST: &str = "globalmemory:reach_list";
pub const COMMAND_GLOBAL_MEMORY_SET_REACH: &str = "globalmemory:set_reach";
/// SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.1.6 (phase M4): bring
/// Global Memory into an isolated channel from another scope's record.
pub const COMMAND_GLOBAL_MEMORY_IMPORT_SOURCES: &str = "globalmemory:import_sources";
pub const COMMAND_GLOBAL_MEMORY_IMPORT: &str = "globalmemory:import";
/// The Global Memory block agents' startup files carry, as its sections —
/// what memory reinjection re-delivers, Operator Config included
/// (SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md §7 P1).
pub const COMMAND_GLOBAL_MEMORY_SECTIONS: &str = "globalmemory:sections";
pub const COMMAND_MEMORY_LAUNCH_COST: &str = "memory:launchcost";
/// The frontend's hidden memory reinjection asks whether to deliver, or stand
/// down because the `SessionStart` hook delivered the same event
/// (SPEC_GLOBAL_MEMORY_DELIVERY_2026_09_27.md §7 P2).
pub const COMMAND_MEMORY_DELIVERY_CLAIM_FALLBACK: &str = "memorydelivery:claim_fallback";
pub const COMMAND_MEMORY_DELIVERY_COMPOSE: &str = "memorydelivery:compose";

// Agent instances
pub const COMMAND_LIST_AGENT_INSTANCES: &str = "listagentinstances";
pub const COMMAND_GET_AGENT_INSTANCE: &str = "getagentinstance";
pub const COMMAND_CREATE_AGENT_INSTANCE: &str = "createagentinstance";
pub const COMMAND_UPDATE_AGENT_INSTANCE: &str = "updateagentinstance";
pub const COMMAND_DELETE_AGENT_INSTANCE: &str = "deleteagentinstance";
/// Read (and optionally replace) the Runtime menu choices remembered for an
/// agent: permission mode, model, effort. See `AgentLastRuntime`.
pub const COMMAND_AGENT_LAST_RUNTIME: &str = "agentlastruntime";
/// v8 — list named agent instances (the picker's My Agents, the Files
/// pane). Filters to non-hidden rows with a non-empty
/// instance_name, joined with its definition, account and bundle.
pub const COMMAND_LIST_NAMED_AGENTS: &str = "listnamedagents";
/// v8 — soft-delete (hide) a named agent instance from the dropdown.
/// Row + working directory remain on disk for audit + recovery.
pub const COMMAND_HIDE_NAMED_AGENT: &str = "hidenamedagent";
/// Cascade follow-up (2026-05-23) — list recent agent sessions with
/// conversation previews extracted from the filestore `output.state.json`
/// snapshot. Powers the AgentPicker's "Recent sessions" surface so a
/// pane crash that orphans a conversation becomes recoverable from
/// normal UI.
pub const COMMAND_LIST_RECENT_SESSIONS: &str = "listrecentsessions";

// Agent definition branching
pub const COMMAND_FORK_AGENT_DEFINITION: &str = "forkagentdefinition";
/// Returns the suggested branch label for a fork without mutating anything.
/// Called when the user clicks "Open new session" to pre-fill the name input.
pub const COMMAND_FORK_AGENT_DEFINITION_SUGGEST: &str = "forkagentdefinitionsuggest";
/// Copies a fork's parent's history into the fork: `CommandCopyForkHistoryData`.
pub const COMMAND_COPY_FORK_HISTORY: &str = "copyforkhistory";
/// Renames a fork/agent tab's displayed title — SPEC_PANE_TAB_STRIP_COMPACT_SIZING_AND_RENAME_2026_07_22.md §4.
/// Writes `branch_label` when the definition already has one set (a fork),
/// else `name` (a lineage root). Deliberately separate from `updateagent`, which keeps
/// `branch_label` immutable for every other caller.
pub const COMMAND_RENAME_AGENT_DEFINITION_TITLE: &str = "renameagentdefinitiontitle";

/// Two-tier picker (Phase 1 — SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md).
/// Clone a seeded template into a new user-owned agent definition with
/// `is_seeded = 0`. Copies provider + cmd + env + auth-config fields
/// from the template, applies the caller-supplied name + bindings,
/// returns the new definition_id so the frontend can immediately
/// launch. Rejects non-template ids + duplicate user-agent names.
pub const COMMAND_AGENT_DEF_CREATE_FROM_TEMPLATE: &str = "agentdefcreatefromtemplate";

/// Returns whether a usable container runtime is reachable RIGHT NOW —
/// i.e. the Docker daemon answers a `ping`, not merely that the `docker`
/// CLI is on PATH. Used by the create-from-template modal to decide
/// whether to offer/default the container runtime; a binary-only check
/// would false-positive when Docker is installed but the daemon is
/// stopped, steering the user into a container agent that can't start.
/// Response: `{ "available": bool }`.
pub const COMMAND_CONTAINER_RUNTIME_AVAILABLE: &str = "containerruntimeavailable";

/// Remove a container agent's container so its next message starts it from the current agent
/// image (the pane row's "Update container"). Only between turns.
pub const COMMAND_UPDATE_CONTAINER: &str = "updatecontainer";
/// A container agent's cache volumes and their sizes (`CommandContainerCachesData` -> `AgentContainerCachesResult`).
pub const COMMAND_GET_CONTAINER_CACHES: &str = "getcontainercaches";
/// Remove them (same types, answering with `freed_bytes`); the container starts again at the next message. The
/// operator's client only: an agent uses `Agents container_caches`.
pub const COMMAND_CLEAR_CONTAINER_CACHES: &str = "clearcontainercaches";
/// A container agent's CPU and memory limits, and what Docker has (`CommandGetContainerLimitsData` ->
/// `AgentContainerLimitsResult`).
pub const COMMAND_GET_CONTAINER_LIMITS: &str = "getcontainerlimits";
/// Set them (`CommandSetContainerLimitsData` -> `AgentContainerLimitsResult`); the running container takes them at
/// once. The operator's client only: an agent uses `Agents set_container_limits`.
pub const COMMAND_SET_CONTAINER_LIMITS: &str = "setcontainerlimits";

/// Whether a container image can be had on this machine: already in the
/// Docker daemon, or readable from its registry without credentials. Lets the
/// create modal avoid preselecting a container that cannot start.
/// Request `{ image }` (empty = the default image); response `{ status }`.
pub const COMMAND_CONTAINER_IMAGE_CHECK: &str = "containerimagecheck";

/// Two-tier picker (Phase 2 — SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md
/// Q2 Decision Y). Set the `user_hidden` flag on a seeded template so
/// it disappears from the default `+ New from template` list. Idempotent;
/// rejects user-owned (`is_seeded = 0`) definitions — those use
/// `deleteagent` instead. Manifest re-sync resets `user_hidden = 0` for
/// any newly-added template id so fresh templates always surface once.
pub const COMMAND_AGENT_DEF_HIDE: &str = "agentdefhide";
/// Two-tier picker (Phase 2). Inverse of `agentdefhide` — set
/// `user_hidden = 0` so a previously-hidden template reappears in the
/// picker's templates tier. Powers the settings "Hidden templates"
/// unhide affordance. Same validation as hide.
pub const COMMAND_AGENT_DEF_UNHIDE: &str = "agentdefunhide";
/// Two-tier picker (Phase 2). Return only the hidden templates
/// (`is_seeded = 1 AND user_hidden = 1`). Backs the settings UI's
/// list of templates the user can unhide. The picker proper never
/// calls this — it uses `listagents` (which excludes hidden rows
/// by default).
pub const COMMAND_AGENT_DEF_LIST_HIDDEN_TEMPLATES: &str = "agentdeflisthiddentemplates";

// Drone pane (v8 — issue #753 Phase 1)
pub const COMMAND_LIST_DRONES: &str = "listdrones";
pub const COMMAND_LIST_DRONE_CARDS: &str = "listdronecards";
pub const COMMAND_GET_DRONE: &str = "getdrone";
pub const COMMAND_GET_DRONE_STATE: &str = "getdronestate";
pub const COMMAND_UPSERT_DRONE: &str = "upsertdrone";
pub const COMMAND_DELETE_DRONE: &str = "deletedrone";
pub const COMMAND_RUN_DRONE: &str = "rundrone";
pub const COMMAND_GET_DRONE_RUN: &str = "getdronerun";
pub const COMMAND_LIST_DRONE_RUNS: &str = "listdroneruns";
pub const COMMAND_LIST_DRONE_APPROVALS: &str = "listdroneapprovals";
pub const COMMAND_ANSWER_DRONE_APPROVAL: &str = "answerdroneapproval";
pub const COMMAND_GET_DRONE_PAYLOAD_SCHEMA: &str = "getdronepayloadschema";
pub const COMMAND_RESOLVE_DRONE_RUN: &str = "resolvedronerun";
pub const COMMAND_RESUME_DRONE_WAIT: &str = "resumedronewait";
pub const COMMAND_REPLAY_DRONE_RUN: &str = "replaydronerun";
pub const COMMAND_GET_DRONE_ACCESS: &str = "getdroneaccess";
pub const COMMAND_SET_DRONE_AGENTS: &str = "setdroneagents";

// MuxAPI Tier 1 — agent lifecycle commands
pub const COMMAND_AGENT_OPEN: &str = "agent.open";
pub const COMMAND_AGENT_SEND: &str = "agent.send";
pub const COMMAND_AGENT_STOP_API: &str = "agent.stop";
/// Start an agent that has no pane (always-available agents; not available yet).
pub const COMMAND_AGENT_START: &str = "agent.start";
/// The person's answer to a first prompt held because the model asked for is local and the harness would run a hosted
/// one instead (#49491).
pub const COMMAND_AGENT_MODEL_CHOICE: &str = "agent.modelChoice";
/// Every created agent with its runtime state (`server::agent_runtime`).
pub const COMMAND_AGENTRUNTIME_LIST: &str = "agentruntime.list";
pub const COMMAND_AGENT_STATUS: &str = "agent.status";
pub const COMMAND_AGENT_LIST: &str = "agent.list";
pub const COMMAND_AGENT_OUTPUT: &str = "agent.output";
/// List every OS process currently tracked for a given agent block.
/// Returns `AgentProcessListResult`. Consumed by the swarm activity
/// panel. See `backend::process_tracker`.
pub const COMMAND_AGENT_PROCESS_LIST: &str = "agent.process-list";
// Image attachments in the agent composer
// (SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26.md §6).
pub const COMMAND_ATTACHMENTS_INGEST: &str = "attachments.ingest";
pub const COMMAND_ATTACHMENTS_CANCEL: &str = "attachments.cancel";
pub const COMMAND_ATTACHMENTS_INFO: &str = "attachments.info";
/// What the files sent to agents take, and removing those whose conversation is gone.
pub const COMMAND_ATTACHMENTS_SENT_FILES: &str = "attachments.sent-files";
pub const COMMAND_ATTACHMENTS_CLEAN_UP_SENT_FILES: &str = "attachments.clean-up-sent-files";
/// Copy a stored attachment into a pane's working folder (container panes,
/// SPEC_AGENT_PANE_FILE_ATTACHMENTS_2026_09_26.md §7).
pub const COMMAND_ATTACHMENTS_COPY_TO_WORKDIR: &str = "attachments.copy-to-workdir";
/// Write a stored attachment to the path the person chose ("Save file" in Chat).
pub const COMMAND_ATTACHMENTS_SAVE_AS: &str = "attachments.save-as";
/// List every block currently tracked (for the swarm aggregate view).
/// Returns `AgentTrackedBlocksResult`.
pub const COMMAND_AGENT_TRACKED_BLOCKS: &str = "agent.tracked-blocks";
/// The agents of other AgentMux instances this one knows about, for the Swarm's
/// sections below its own tree. Returns `backend::swarm_remote::SwarmOtherInstancesResult`.
/// docs/specs/SPEC_SWARM_OTHER_HOSTS_AND_CHANNELS_2026_10_02.md
pub const COMMAND_SWARM_OTHER_INSTANCES: &str = "swarm.other-instances";
/// The Kanban in the Swarm (docs/specs/SPEC_WARDEN_KANBAN_2026_10_20.md §7.2): the
/// board, one task with its history, and the operator's moves.
pub const COMMAND_KANBAN_LIST: &str = "kanban.list";
pub const COMMAND_KANBAN_TASK: &str = "kanban.task";
/// The board's token roll-up (docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md §5.3).
pub const COMMAND_KANBAN_TOKENS: &str = "kanban.tokens";
/// Per-stage task counts for the Factory flow views, without reading the whole board
/// (docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §2.2).
pub const COMMAND_KANBAN_STAGE_COUNTS: &str = "kanban.stage-counts";
pub const COMMAND_KANBAN_ACT: &str = "kanban.act";
/// Factory setup (docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §3.2): the built-in
/// templates, one template, make a factory from one, change, retire or undo it, its ledger, and its export.
pub const COMMAND_FACTORY_TEMPLATES: &str = "factory.templates";
pub const COMMAND_FACTORY_TEMPLATE: &str = "factory.template";
pub const COMMAND_FACTORY_CREATE: &str = "factory.create";
pub const COMMAND_FACTORY_CHANGE: &str = "factory.change";
pub const COMMAND_FACTORY_RETIRE: &str = "factory.retire";
pub const COMMAND_FACTORY_UNDO: &str = "factory.undo";
pub const COMMAND_FACTORY_EXPORT: &str = "factory.export";
pub const COMMAND_FACTORY_LEDGER: &str = "factory.ledger";
pub const COMMAND_FACTORY_LINE: &str = "factory.line";
pub const COMMAND_FACTORY_BOTTLENECKS: &str = "factory.bottlenecks";
/// The Warden Jobs tab (docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md
/// §3.3): every job, one job's runs, and Run now / Pause / Resume / Delete /
/// Pause all.
pub const COMMAND_JOBS_LIST: &str = "jobs.list";
pub const COMMAND_JOBS_RUNS: &str = "jobs.runs";
pub const COMMAND_JOBS_ACT: &str = "jobs.act";
/// Runs (the Drone pane's history, SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md §3.5): the unified run history, the
/// next runs, and cloud rows. `jobs.list`/`jobs.runs` stay for one release for older callers.
pub const COMMAND_RUNS_LIST: &str = "runs.list";
/// The Jobs tab's editor (§5.1, §5.2, §5.4): a job's definition, create or
/// edit one (the operator's window only), what one would do, and what a
/// template's newer version would change in a job.
pub const COMMAND_JOBS_GET: &str = "jobs.get";
pub const COMMAND_JOBS_SAVE: &str = "jobs.save";
pub const COMMAND_JOBS_DRYRUN: &str = "jobs.dryrun";
pub const COMMAND_JOBS_TEMPLATES_UPDATE_DIFF: &str = "jobs.templates.update_diff";
// Connections (SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md). The
// names are the ones the frontend's connection UI has always called
// (rpc-api/workspace.ts); they had no handler until P0.
/// Configured, recent and ssh-config connection names. `[]` until P2.
pub const COMMAND_CONN_LIST: &str = "connlist";
/// WSL distribution names. `[]` until P1.
pub const COMMAND_WSL_LIST: &str = "wsllist";
/// The S3 list the Wave code had. Always `[]`: not part of the plan.
pub const COMMAND_CONN_LIST_AWS: &str = "connlistaws";
/// `{ connname, logblockid? }`: make sure a connection is usable.
pub const COMMAND_CONN_ENSURE: &str = "connensure";
/// `{ host, keywords?, logblockid? }`: connect (or reconnect) explicitly.
pub const COMMAND_CONN_CONNECT: &str = "connconnect";
/// The connection name: disconnect it.
pub const COMMAND_CONN_DISCONNECT: &str = "conndisconnect";
/// `{ connname, blockid? }`: the durable sessions on an SSH host, each with
/// the pane holding it (`remote::sessions`). `blockid` is the asking pane,
/// whose window shows any ssh prompt.
pub const COMMAND_CONN_SESSIONS: &str = "connsessions";
/// `{ connname, sessionid, blockid? }`: end one; `true` if the host had it.
pub const COMMAND_CONN_SESSION_END: &str = "connsessionend";
/// tmux mirror (behind `tmux:control`): the sessions of a connection, attaching one as tabs, and detaching it.
pub const COMMAND_TMUX_SESSIONS: &str = "tmux.sessions";
pub const COMMAND_TMUX_ATTACH: &str = "tmux.attach";
pub const COMMAND_TMUX_DETACH: &str = "tmux.detach";
pub const COMMAND_TMUX_WINDOW: &str = "tmux.window";
/// Connectors → Remotes (docs/specs/SPEC_REMOTES_PANE_2026_10_05.md §4.6).
pub const COMMAND_REMOTES_LIST: &str = "remoteslist";
pub const COMMAND_REMOTE_SET_CONFIG: &str = "remotesetconfig";
pub const COMMAND_REMOTE_FORGET: &str = "remoteforget";
pub const COMMAND_REMOTE_HELPER_REMOVE: &str = "remotehelperremove";
pub const COMMAND_REMOTE_ADD: &str = "remoteadd";
pub const COMMAND_REMOTE_TEST: &str = "remotetest";
pub const COMMAND_REMOTE_SSH_LOCATE: &str = "remotesshlocate";
pub const COMMAND_REMOTE_AGENT_REVOKE: &str = "remoteagentrevoke";
/// The page says the person's time zone (`person_zone`), on every connect and when it changes.
pub const COMMAND_PERSON_TIME_ZONE: &str = "person.timezone";
/// Ambient call outcomes since srv started, by purpose then outcome label
/// (`ambient::outcome::snapshot`). For the Instance panel.
pub const COMMAND_AMBIENT_OUTCOMES: &str = "ambient.outcomes";
/// Every agent pane open in this instance — all tabs, all windows — with
/// its agent id and where it is. Returns `AgentOpenPanesResult`.
pub const COMMAND_AGENT_OPEN_PANES: &str = "agent.open-panes";
/// Terminate a single process by PID if it's a member of a given
/// block's tracker tree. Silently no-ops if the PID isn't tracked.
/// Returns `AgentKillResult { ok: bool }`.
pub const COMMAND_AGENT_KILL_PROCESS: &str = "agent.kill-process";
/// Terminate the entire process tree for a given block.
/// On Windows: `TerminateJobObject`. On Linux: `cgroup.kill`. Nothing on
/// the stub tracker (macOS). Returns `AgentKillResult { ok: true }` even
/// when there are no members (idempotent).
pub const COMMAND_AGENT_KILL_TREE: &str = "agent.kill-tree";
/// Create or upsert an agent definition. Broadcasts `agents:changed` on
/// success so all open frontends refresh My Agents without a restart.
pub const COMMAND_AGENT_DEFINE: &str = "agent.define";
/// Set or clear an agent's seat (`CommandAgentSetSeatData` ->
/// `AgentSetSeatResult`). The operator's client only. Broadcasts
/// `agents:changed`. SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md §3.
pub const COMMAND_AGENT_SET_SEAT: &str = "agent.setSeat";

/// `agent.pane.unregister`: the window tears down an agent pane's registration
/// (`CommandAgentPaneUnregisterData`, `AgentPaneUnregisterResult`). The operator's
/// client only.
pub const COMMAND_AGENT_PANE_UNREGISTER: &str = "agent.pane.unregister";

/// `workspace.importuserworkspace`: open a saved workspace file as a new workspace and switch to it
/// (`CommandWorkspaceImportUserWorkspaceData` -> `WorkspaceImportUserWorkspaceResult`). The person's window only:
/// whether the file's terminal commands run and its agents start is the person's answer in the import preview.
pub const COMMAND_WORKSPACE_IMPORT_USER_WORKSPACE: &str = "workspace.importuserworkspace";

/// `agent.takeover`: the window takes a pane's agent over from another AgentMux
/// instance on this host (`CommandAgentTakeoverData`, `AgentTakeoverResult`).
/// The operator's client only.
pub const COMMAND_AGENT_TAKEOVER: &str = "agent.takeover";

/// `agent.move-here`: the window moves a pane's agent here from another pane of this AgentMux
/// that runs it (`CommandAgentMoveHereData`, `AgentMoveHereResult`). The operator's client only.
pub const COMMAND_AGENT_MOVE_HERE: &str = "agent.move-here";

/// `agent.move-to-computer`: the window moves an agent to another computer on the LAN, through its leader
/// (`CommandAgentMoveToComputerData`, `AgentMoveAnswer`). The operator's client only.
pub const COMMAND_AGENT_MOVE_TO_COMPUTER: &str = "agent.move-to-computer";

/// `agent.bring-back`: the window brings an agent that was handed over or moved back to this computer
/// (`CommandAgentBringBackData`, `AgentMoveAnswer`). The operator's client only.
pub const COMMAND_AGENT_BRING_BACK: &str = "agent.bring-back";
/// One step of retiring a lost agent from the window: the lists, Keep and Restore (`CommandAgentRetireData`, `AgentMoveAnswer`).
/// The operator's client only.
pub const COMMAND_AGENT_RETIRE: &str = "agent.retire";

/// `agent.move-status`: where an agent's move stands (`CommandAgentMoveStatusData`, `AgentMoveAnswer`). The operator's client only.
pub const COMMAND_AGENT_MOVE_STATUS: &str = "agent.move-status";

// Fleet control — select/broadcast/bulk-act on many agents at once. See
// docs/specs/SPEC_MULTI_AGENT_FLEET_CONTROL_2026_08_20.md. Both action
// commands loop the existing single-target `agent.send`/`agent.stop`
// primitives per resolved target and return `FleetActionResult`
// (succeeded/failed, never a single bool) rather than adding any new
// transport.
pub const COMMAND_FLEET_BROADCAST: &str = "fleet.broadcast";
pub const COMMAND_FLEET_BULK_STOP: &str = "fleet.bulk-stop";
/// Look again, now, at agents marked out of quota (`CommandFleetCheckLimitsData`), returning `FleetActionResult`.
pub const COMMAND_FLEET_CHECK_LIMITS: &str = "fleet.check-limits";
pub const COMMAND_FLEET_GROUP_CREATE: &str = "fleet.group.create";
pub const COMMAND_FLEET_GROUP_LIST: &str = "fleet.group.list";
pub const COMMAND_FLEET_GROUP_UPDATE: &str = "fleet.group.update";
pub const COMMAND_FLEET_GROUP_DELETE: &str = "fleet.group.delete";
/// Set the Swarm Supervisor's mode on panes (`CommandSupervisorSetModeData`),
/// returning `FleetActionResult`. docs/specs/SPEC_SWARM_SUPERVISOR_2026_10_16.md.
pub const COMMAND_SUPERVISOR_SET_MODE: &str = "supervisor.set-mode";
/// An agent's initiatives, and adding or changing one, as the person (`CommandSupervisorSaveInitiativeData`).
pub const COMMAND_SUPERVISOR_INITIATIVES: &str = "supervisor.initiatives";
pub const COMMAND_SUPERVISOR_SAVE_INITIATIVE: &str = "supervisor.save-initiative";

// Pairing a device with the viewer listener (backend::viewer, agentmux-mobile's
// SPEC_AGENT_STATUS_AND_LIVE_PANE_FEED_2026_10_07 §13.2).
pub const COMMAND_VIEWER_PAIR_START: &str = "viewer.pair-start";
// What each of my other computers may do here (server/app_api/lan_computers.rs).
pub const COMMAND_LAN_COMPUTERS_LIST: &str = "lan.computers.list";
pub const COMMAND_LAN_COMPUTERS_SET: &str = "lan.computers.set";
pub const COMMAND_VIEWER_DEVICES: &str = "viewer.devices";
pub const COMMAND_VIEWER_REVOKE: &str = "viewer.revoke";
pub const COMMAND_VIEWER_AGENT_HIDDEN: &str = "viewer.agent-hidden";
pub const COMMAND_VIEWER_CAN_SEND: &str = "viewer.can-send";
pub const COMMAND_VIEWER_WATCHING: &str = "viewer.watching";
pub const COMMAND_VIEWER_STOP_WATCHING: &str = "viewer.stop-watching";
// AgentMux Away, this computer's side (server/app_api/away.rs): pair a browser, list the paired ones, disconnect one.
pub const COMMAND_AWAY_CONFIRM: &str = "away.confirm";
pub const COMMAND_AWAY_OFFER: &str = "away.offer";
pub const COMMAND_AWAY_PAIRINGS: &str = "away.pairings";
pub const COMMAND_AWAY_REVOKE: &str = "away.revoke";
// What the user typed to an agent, kept with it (storage::agent_input_history,
// SPEC_AGENT_INPUT_HISTORY_2026_10_18.md): the composer's ArrowUp and draft.
pub const COMMAND_AGENT_INPUT_HISTORY: &str = "agent.input-history";
pub const COMMAND_AGENT_INPUT_HISTORY_APPEND: &str = "agent.input-history-append";
pub const COMMAND_AGENT_INPUT_HISTORY_SEARCH: &str = "agent.input-history-search";
pub const COMMAND_AGENT_INPUT_HISTORY_DELETE: &str = "agent.input-history-delete";
pub const COMMAND_AGENT_INPUT_HISTORY_CLEAR: &str = "agent.input-history-clear";
pub const COMMAND_AGENT_INPUT_HISTORY_TRASH: &str = "agent.input-history-trash";
pub const COMMAND_AGENT_INPUT_HISTORY_RESTORE: &str = "agent.input-history-restore";
pub const COMMAND_AGENT_INPUT_DRAFT: &str = "agent.input-draft";
// What srv knows about newer AgentMux releases (backend::update::check).
pub const COMMAND_APP_UPDATE_STATUS: &str = "app.update-status";
/// What this computer is on the LAN, when this version was installed and who shares the shared folder, for
/// the status bar's network and version panels. Returns `backend::host_facts::HostPanelFacts`.
pub const COMMAND_HOST_FACTS: &str = "host.facts";
// Ask GitHub now: the version panel's Check for update (backend::update::check).
pub const COMMAND_APP_UPDATE_CHECK: &str = "app.update-check";
// Agents' upgrade requests waiting for the user (backend::upgrade_request).
pub const COMMAND_APP_UPGRADE_REQUESTS: &str = "app.upgrade-requests";
// Agents' requests to drive a native app, and the grants in force (backend::desktop_gate).
pub const COMMAND_APP_DESKTOP: &str = "app.desktop";

// The cloud presence publisher (muxbus::wan_presence): its state, and a try now.
pub const COMMAND_PRESENCE_STATUS: &str = "presence.status";
pub const COMMAND_PRESENCE_PUBLISH_NOW: &str = "presence.publish-now";

/// Accepting the terms: the person's, from the AgentMux window alone.
pub const COMMAND_CLIENT_AGREE_TOS: &str = "client.agreetos";
/// Which container agents a host agent shares a folder with, and going ahead with one: the person's, from the
/// AgentMux window alone.
pub const COMMAND_FOLDER_OVERLAP_CHECK: &str = "folderoverlapcheck";
pub const COMMAND_FOLDER_OVERLAP_ACCEPT: &str = "folderoverlapaccept";
pub const COMMAND_FOLDER_OVERLAP_DECLINE: &str = "folderoverlapdecline";
pub const COMMAND_FOLDER_OVERLAP_ASKS: &str = "folderoverlapasks";

// Tower, the read-only task manager pane (backend::tower::sampler). The
// window's, not an agent API: a registered agent connection is refused.
pub const COMMAND_TOWER_SAMPLE: &str = "tower.sample";
/// The status bar's GPU panel (backend::gpu): the adapters' and the processes' use and memory.
pub const COMMAND_GPU_SAMPLE: &str = "gpu.sample";
pub const COMMAND_TOWER_PEERS: &str = "tower.peers";
pub const COMMAND_TOWER_PAIR: &str = "tower.pair";
pub const COMMAND_TOWER_FORGET: &str = "tower.forget";
// Remote panes on the viewing computer (backend::remote_panes): the computers paired to watch their agents, and the
// window's panes showing one. The window's, not an agent API.
pub const COMMAND_REMOTE_PANE_COMPUTERS: &str = "remotepane.computers";
pub const COMMAND_REMOTE_PANE_PAIR: &str = "remotepane.pair";
pub const COMMAND_REMOTE_PANE_FORGET: &str = "remotepane.forget";
pub const COMMAND_REMOTE_PANE_ASK: &str = "remotepane.ask";
pub const COMMAND_REMOTE_PANE_OPEN: &str = "remotepane.open";
pub const COMMAND_REMOTE_PANE_RANGE: &str = "remotepane.range";
pub const COMMAND_REMOTE_PANE_OLDER: &str = "remotepane.older";
pub const COMMAND_REMOTE_PANE_CLOSE: &str = "remotepane.close";
pub const COMMAND_REMOTE_PANE_SEND: &str = "remotepane.send";
// A window's page tells the record what it holds (backend::record), every five minutes. The window's,
// not an agent API.
pub const COMMAND_RECORD_PAGE: &str = "record.page";

// A terminal's stats badge tooltip (backend::blockstats_detail). The window's,
// not an agent API.
pub const COMMAND_BLOCKSTATS_DETAIL: &str = "blockstats.detail";
// How much agent history is on this machine and where (the status bar total and its
// panel, backend::history_usage). The window's, not an agent API.
pub const COMMAND_HISTORY_USAGE: &str = "history.usage";
// Give the shared pane-history store's free space back at the next start
// (SPEC_HISTORY_STORE_RECLAIM_SPACE_2026_10_23). The window's, not an agent API.
pub const COMMAND_HISTORY_RECLAIM: &str = "history.reclaim";
// Warden's History section: every agent with history (backend::history_registry), and one
// agent's sessions from its record. The window's, not agent APIs.
pub const COMMAND_HISTORY_AGENTS: &str = "history.agents";
pub const COMMAND_HISTORY_AGENT_SESSIONS: &str = "history.agent_sessions";
// Where an entry of Memory → History opens in the record: the zone and the
// byte just past its last message. The window's, not an agent API.
pub const COMMAND_HISTORY_ENTRY_LOCATION: &str = "history.entry_location";
// The line the Agent History view loads up to for a time or a session's end.
pub const COMMAND_HISTORY_LOCATE: &str = "history.locate";
// The Audit view's merged list of jekts, actions, registrations and agent starts and ends (backend::audit_query). The window's, not an agent API.
pub const COMMAND_AUDIT_QUERY: &str = "audit.query";
/// The shells installed here, and which one a new local terminal starts with (`backend::shells`).
pub const COMMAND_SHELL_LIST: &str = "shell.list";

// MuxAPI Tier 2 — pane lifecycle commands
pub const COMMAND_PANE_OPEN: &str = "pane.open";
/// Reorder a Pane Tab within its own pane, or move it into a different
/// pane — `Command::LayoutStackMove`.
/// SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §4.1, Phase 3.
pub const COMMAND_PANE_MOVE_TAB: &str = "pane.moveTab";
/// Move several Pane Tabs into one pane in a single edit —
/// `Command::LayoutStackMoveMany`.
/// SPEC_PANE_TAB_MULTI_SELECT_MOVE_AND_COLLAPSED_EXPAND_2026_10_24.md §5.
pub const COMMAND_PANE_MOVE_TABS: &str = "pane.moveTabs";
/// Make a Pane Tab its pane's visible one — `Command::LayoutStackActivate`.
pub const COMMAND_PANE_ACTIVATE_TAB: &str = "pane.activateTab";
/// Take a Pane Tab out of its pane (the block is closed separately, by
/// `ClosePane`) — `Command::LayoutDeleteNodeByBlock`.
pub const COMMAND_PANE_REMOVE_TAB: &str = "pane.removeTab";

// MuxAPI Tier 1 — blockfile pagination commands
pub const COMMAND_BLOCKFILE_LINE_COUNT: &str = "blockfile:line_count";
pub const COMMAND_BLOCKFILE_READ_RANGE: &str = "blockfile:read_range";
pub const COMMAND_BLOCKFILE_READ_STATE: &str = "blockfile:read_state";
pub const COMMAND_BLOCKFILE_WRITE_STATE: &str = "blockfile:write_state";

// MuxAPI — identity/preset/memory namespaces
pub const COMMAND_IDENTITY_SELF_ACCOUNTS: &str = "identity.self.accounts";
pub const COMMAND_IDENTITY_ACCOUNT_UPSERT: &str = "identity.account.upsert";
pub const COMMAND_IDENTITY_ACCOUNT_VALIDATE: &str = "identity.account.validate";
pub const COMMAND_IDENTITY_SELF_UNLINK: &str = "identity.self.unlink";
/// The open account episodes: agents out of quota or signed out, grouped by
/// account (`server::account_episodes`). The operator's window only.
pub const COMMAND_IDENTITY_ACCOUNT_AVAILABILITY: &str = "identity.account.availability";
/// Every signed-in account here with how much of each usage window is used (`server::account_episodes`).
/// The operator's window, and any registered agent: it names no credential.
pub const COMMAND_IDENTITY_ACCOUNT_USAGE: &str = "identity.account.usage";
/// The messages held for agents, by agent and reason, as counts (`server::jekt_held_summary`). The operator's window,
/// and any registered agent: it names no sender and no body.
pub const COMMAND_JEKT_HELD_SUMMARY: &str = "jekt.held.summary";
/// This install's Jekt identity card and fingerprint, for Settings > Devices: the operator's window and any registered agent
/// may read it (public values only).
pub const COMMAND_JEKT_INSTALL_CARD: &str = "jekt.install_card";
/// Move an episode's idle agents to another signed-in account. The operator's
/// window only.
pub const COMMAND_IDENTITY_ACCOUNT_MOVE_AGENTS: &str = "identity.account.move_agents";
pub const COMMAND_AGENT_ACCOUNT_SWITCH: &str = "agent.account.switch";
/// End the window an agent has to prepare for a change ("Switch now"). The window or an agent.
pub const COMMAND_AGENT_PREP_NOW: &str = "agent.prep.now";
/// The model panel's content for a pane: the routes that serve its harness with their models, what cannot be picked and
/// why, and where the agent is now. The operator's window only.
pub const COMMAND_AGENT_MODEL_PANEL: &str = "agent.model.panel";
/// What each agent on a model route really runs, by agent id ("DeepSeek V4.1 Flash via OpenRouter"), for the peer list in
/// an agent's opening message: an agent's `provider` is its harness (`claude`), which on a route is not the model.
pub const COMMAND_AGENT_PEER_LABELS: &str = "agent.peer-labels";
/// A person's pick in the model panel: moves the agent to a model on a route, or back to the harness's own sign-in.
/// The operator's window only: the click is the approval of the spend.
pub const COMMAND_AGENT_MODEL_SWITCH: &str = "agent.model.switch";
/// The pane card's Raise and Reset buttons for an agent that reached its daily spend cap. The operator's window only.
pub const COMMAND_AGENT_SPEND: &str = "agent.spend";
/// A sign-in the window ran for an account completed: its agents' "signed
/// out" ends (#2237). The operator's window only.
pub const COMMAND_IDENTITY_ACCOUNT_SIGNED_IN: &str = "identity.account.signed_in";
/// Mark an account "never fail over to this" (or take the mark off): an agent that hit its
/// limit is never moved onto it by itself (`server::account_episodes::failover`).
pub const COMMAND_IDENTITY_ACCOUNT_SET_FAILOVER: &str = "identity.account.set_failover";
/// Set or empty the address somebody typed for an account whose sign-in reports none. The window or an agent.
pub const COMMAND_IDENTITY_ACCOUNT_SET_ADDRESS: &str = "identity.account.set_address";
// Bundle MuxAPI commands (Preset → Bundle, spec Phase 2). The `preset.*`
// constants below are retained as wire aliases for one release.
pub const COMMAND_BUNDLE_LIST: &str = "bundle.list";
pub const COMMAND_BUNDLE_GET: &str = "bundle.get";
pub const COMMAND_BUNDLE_UPSERT: &str = "bundle.upsert";
pub const COMMAND_BUNDLE_DELETE: &str = "bundle.delete";
pub const COMMAND_BUNDLE_SELF_GET: &str = "bundle.self.get";
/// Read-only: every file this agent will read as project instructions from its
/// working directory, with a content hash and an `agentmux`/`foreign` owner
/// for each. Phase 3 of
/// docs/specs/SPEC_INSTRUCTION_AND_MEMORY_PORTABILITY_2026_09_09.md. There is
/// deliberately no write counterpart — a foreign instruction file is the
/// repository's, not AgentMux's.
pub const COMMAND_AGENT_PROJECT_INSTRUCTIONS: &str = "agent.project_instructions";
// Armory Bundle Format (ABF) exporter — Phase 1 of
// docs/specs/REPORT_ARMORY_BUNDLE_STANDARD_RESEARCH_2026_07_16.md /
// https://docs.agentmux.ai/abf/. Serializes a bundle + its referenced
// skills/MCP servers into the ABF on-disk layout.
pub const COMMAND_BUNDLE_EXPORT: &str = "bundle.export";
// ABF importer — Phase 2 of
// docs/specs/SPEC_ABF_V0_1_SINGLE_FILE_AND_IMPORTER_2026_08_01.md. Inverse
// of bundle.export: creates a bundle + skills from a `.abf` zip or raw
// file list. No `preset.*` alias — importer postdates the preset->bundle
// rename, nothing legacy to keep compatible with.
pub const COMMAND_BUNDLE_IMPORT: &str = "bundle.import";
// Phase 3 of SPEC_ABF_IMPORT_UI_PHASE3_2026_08_02.md -- selective import +
// collision handling. preview is a pure parse (zero Store writes); commit
// takes the same file plus a selection and writes only what was chosen.
pub const COMMAND_BUNDLE_IMPORT_PREVIEW: &str = "bundle.import.preview";
pub const COMMAND_BUNDLE_IMPORT_COMMIT: &str = "bundle.import.commit";
// ABF v0.2 §2.3 (SPEC_ABF_V0_2_PROVIDER_AWARE_COMPONENTS_AND_NATIVE_MEMORY_
// 2026_08_10.md) — agent-scoped export/import carrying native memory
// alongside the normal bundle components. bundle.export/bundle.import stay
// agent-less (bundles are reusable across agents); these are the only
// entry points that touch db_agent_native_memory.
pub const COMMAND_BUNDLE_EXPORT_FOR_AGENT: &str = "bundle.export_for_agent";
pub const COMMAND_BUNDLE_IMPORT_FOR_AGENT: &str = "bundle.import_for_agent";
// SPEC_AGENT_IDENTITY_HISTORY_PERSISTENCE_PROTOCOL_2026_08_16.md §3.3 —
// deliberately separate from bundle.export_for_agent: a bundle is meant to
// be shared/reused across agents and machines, while conversation history
// is private, potentially large, and belongs to exactly one agent. This
// is the explicit, opt-in action for the narrower case of actually moving
// one agent's full record to another machine — never bundled into the
// default export by default.
pub const COMMAND_BUNDLE_EXPORT_FOR_AGENT_WITH_HISTORY: &str = "bundle.export_for_agent_with_history";
// Structural ABF validator — ABF UI-alignment pass.
// Read-only: fetches the bundle and runs the pure bundle_validate module
// against it, no Store writes.
pub const COMMAND_BUNDLE_VALIDATE: &str = "bundle.validate";
// The deprecated `preset.*` aliases (Phase 2's one-release compat window)
// were retired here — `bundle.*` is the only surface now.
pub const COMMAND_MEMORY_LIST: &str = "memory.list";
pub const COMMAND_MEMORY_READ: &str = "memory.read";
pub const COMMAND_MEMORY_WRITE: &str = "memory.write";

// Browser-pane bookmarks — a global (shared_dir-backed, not settings.json)
// flat list. See docs/specs/SPEC_BROWSER_PANE_BOOKMARKS_AND_GO_ICON_2026_08_22.md.
pub const COMMAND_BOOKMARKS_LIST: &str = "bookmarks.list";
pub const COMMAND_BOOKMARKS_ADD: &str = "bookmarks.add";
pub const COMMAND_BOOKMARKS_REMOVE: &str = "bookmarks.remove";

// Named browser profiles (SPEC_BROWSER_PANE_PROFILES_MENU_2026_10_09.md §6).
pub const COMMAND_BROWSER_PROFILES_LIST: &str = "browser_profiles.list";
pub const COMMAND_BROWSER_PROFILES_CREATE: &str = "browser_profiles.create";
pub const COMMAND_BROWSER_PROFILES_UPDATE: &str = "browser_profiles.update";
pub const COMMAND_BROWSER_PROFILES_DELETE: &str = "browser_profiles.delete";
// The person's answer to "Save to Vault?" for a sign-in a pane saw
// (SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §5.2).
pub const COMMAND_BROWSER_SIGNIN_OFFER_ANSWER: &str = "browser.signin_offer_answer";
// The person chose a saved sign-in from a pane's "Sign in as" menu (same spec, §5.3).
pub const COMMAND_BROWSER_SIGNIN_FILL: &str = "browser.signin_fill";
// The person chose "Use a strong password" on a sign-up form (same spec, §6.2).
pub const COMMAND_BROWSER_SIGNUP_PASSWORD: &str = "browser.signup_password";
// The person's [Stop] on "<agent> is signing in" (same spec, §5.3).
pub const COMMAND_BROWSER_SIGNIN_STOP: &str = "browser.signin_stop";
// The person pressed in the app's own UI while a pane's sign-in list showed.
pub const COMMAND_BROWSER_SIGNIN_LIST_CLOSE: &str = "browser.signin_list_close";

// Layout files — save a window as `*.agentmux-layout.json`.
// See docs/specs/SPEC_LAYOUT_FILES_2026_09_25.md.
pub const COMMAND_LAYOUT_SAVE: &str = "layout.save";
pub const COMMAND_LAYOUT_PREVIEW: &str = "layout.preview";
pub const COMMAND_LAYOUT_OPEN: &str = "layout.open";
/// Layouts other builds saved, and restoring one here (`session_other_builds`).
pub const COMMAND_LAYOUT_OTHER_BUILDS: &str = "layout.otherBuilds";
/// The fork slug migration: plan, stop, apply, rollback, restore
/// (`backend::slug_migration`).
pub const COMMAND_AGENTS_MIGRATE_FORK_SLUGS: &str = "agents.migrateForkSlugs";
pub const COMMAND_LAYOUT_RESTORE_OTHER_BUILD: &str = "layout.restoreOtherBuild";
/// Apply one layout edit (split, move, resize, close, ...) to a tab's tree in
/// the reducer — `Command::LayoutApplyIntent`.
/// SPEC_STRONG_REDUCER_AUTHORITY_LAYOUT_2026_06_30.md §4.
pub const COMMAND_LAYOUT_APPLY_INTENT: &str = "layout.applyIntent";

// Browser-pane start page — a single URL, also global (shared_dir-backed).
// Write-only RPC: the value is read via GetFullConfig's `browserstartpage`
// field, not a dedicated `.get`, so a new browser pane can read it
// synchronously with zero added round trips. See
// docs/specs/SPEC_BROWSER_PANE_START_PAGE_2026_09_16.md.
pub const COMMAND_BROWSER_START_PAGE_SET: &str = "browser_start_page.set";

// Settings -> Recording section: live path-existence check for the local
// whisper.cpp CLI/model file config. See
// docs/specs/SPEC_SETTINGS_RECORDING_INPUT_SECTION_2026_08_19.md §3.
pub const COMMAND_VOICE_CHECK_PATH: &str = "voice.checkPath";

// MuxAPI — v1 standalone Skill primitives
pub const COMMAND_SKILL_LIST: &str = "skill.list";
pub const COMMAND_SKILL_GET: &str = "skill.get";
pub const COMMAND_SKILL_UPSERT: &str = "skill.upsert";
pub const COMMAND_SKILL_DELETE: &str = "skill.delete";
pub const COMMAND_SKILL_BIND: &str = "skill.bind";
pub const COMMAND_SKILL_UNBIND: &str = "skill.unbind";

// MuxAPI — Memory → Skills catalog (global skills only, window-scoped —
// no agent_id, no check_s1 — mirrors bundle.* auth shape).
pub const COMMAND_SKILL_CATALOG_LIST: &str = "skill.catalog.list";
pub const COMMAND_SKILL_CATALOG_UPSERT: &str = "skill.catalog.upsert";
pub const COMMAND_SKILL_CATALOG_DELETE: &str = "skill.catalog.delete";
// skill.bind is check_s1-gated (agent binds a skill to itself over its own
// authenticated connection) — the Memory pane's WebSocket never
// authenticates as an agent, so it can never satisfy that gate. This is the
// catalog-tier sibling Memory → Skills' "Bind to agent" action calls.
// See docs/reports/REPORT_ARMORY_SKILLS_MARKDOWN_AND_BIND_BUG_2026_07_27.md.
pub const COMMAND_SKILL_CATALOG_BIND: &str = "skill.catalog.bind";
// Catalog-tier siblings of skill.list / skill.unbind — same no-check_s1
// rationale as skill.catalog.bind above. AgentStashModal's Skills tab (the
// per-agent Stash view, not Memory → Skills itself) runs over the
// dashboard's connection, so it needs a window-scoped way to list what's
// bound to one specific agent and to unbind, not just bind.
// See docs/reports/REPORT_ARMORY_ARCHITECTURE_AND_NAMING_REVIEW_2026_07_23.md §2.2.
pub const COMMAND_SKILL_CATALOG_LIST_FOR_AGENT: &str = "skill.catalog.list_for_agent";
pub const COMMAND_SKILL_CATALOG_UNBIND: &str = "skill.catalog.unbind";
pub const COMMAND_SKILL_CATALOG_SET_REACH: &str = "skill.catalog.set_reach";
pub const COMMAND_SKILL_LEARNED_LIST: &str = "skill.learned.list";
pub const COMMAND_SKILL_LEARNED_SET_ARCHIVED: &str = "skill.learned.set_archived";
pub const COMMAND_SKILL_CATALOG_SET_OPT_OUT: &str = "skill.catalog.set_opt_out";
pub const COMMAND_SKILL_CATALOG_BIND_ALL: &str = "skill.catalog.bind_all";
pub const COMMAND_SKILL_CATALOG_IMPORT_PREVIEW: &str = "skill.catalog.import_preview";
pub const COMMAND_SKILL_CATALOG_IMPORT_COMMIT: &str = "skill.catalog.import_commit";
pub const COMMAND_SKILL_CATALOG_APP_FILE: &str = "skill.catalog.app_file";
pub const COMMAND_SKILL_CATALOG_APP_SCRIPT: &str = "skill.catalog.app_script";
pub const COMMAND_SKILL_CATALOG_EXPORT: &str = "skill.catalog.export";
pub const COMMAND_APP_SKILLS_CATALOG: &str = "app_skills.catalog";
pub const COMMAND_APP_SKILLS_CATALOG_INSTALL: &str = "app_skills.catalog.install";
pub const COMMAND_APP_SKILLS_HERE: &str = "app_skills.here";

// Bundle-scoped siblings of the three above (composable model v2,
// docs/specs/SPEC_BUNDLE_AS_CONTAINER_V2_2026_08_17.md, GH issue #2024 item
// 3) — same no-check_s1 shape (a bundle has no agent identity to gate on
// either), same "only global rows may be bound" restriction as
// skill.catalog.bind, for the same IDOR reasoning: skill.catalog.list_for_bundle
// returns any row this bundle references, so only allowing global (no
// per-entity secret) rows to be bound keeps that list safe to expose to an
// unauthenticated window connection with a caller-chosen bundle_id.
pub const COMMAND_SKILL_CATALOG_BIND_TO_BUNDLE: &str = "skill.catalog.bind_to_bundle";
pub const COMMAND_SKILL_CATALOG_UNBIND_FROM_BUNDLE: &str = "skill.catalog.unbind_from_bundle";
pub const COMMAND_SKILL_CATALOG_LIST_FOR_BUNDLE: &str = "skill.catalog.list_for_bundle";
// reagentx P1 review on PR #2639: bind_to_bundle can only reference an
// EXISTING global skill. This creates a BRAND-NEW private skill scoped to
// the bundle (never previously visible to anyone), giving the bundle a
// genuinely bundle-specific skill. See Store::bundle_skill_upsert_unique.
pub const COMMAND_SKILL_CATALOG_UPSERT_FOR_BUNDLE: &str = "skill.catalog.upsert_for_bundle";

// MuxAPI — v1 standalone MCP Server primitives
pub const COMMAND_MCP_LIST: &str = "mcp.list";
pub const COMMAND_MCP_GET: &str = "mcp.get";
pub const COMMAND_MCP_UPSERT: &str = "mcp.upsert";
pub const COMMAND_MCP_DELETE: &str = "mcp.delete";
pub const COMMAND_MCP_BIND: &str = "mcp.bind";
pub const COMMAND_MCP_UNBIND: &str = "mcp.unbind";
// Health/prerequisite probe (SPEC_MCP_INTEGRATION_PARITY_ABLETON_PILOT_2026_07_08.md §4.4):
// opens a short-lived MCP client connection and reports whether the server
// actually speaks the protocol, distinct from "does the JSON parse."
pub const COMMAND_MCP_PROBE: &str = "mcp.probe";

// MuxAPI — Connectors → MCP servers catalog (global servers only,
// window-scoped — no agent_id, no check_s1 — mirrors bundle.* auth shape).
pub const COMMAND_MCP_CATALOG_LIST: &str = "mcp.catalog.list";
pub const COMMAND_MCP_CATALOG_UPSERT: &str = "mcp.catalog.upsert";
pub const COMMAND_MCP_CATALOG_DELETE: &str = "mcp.catalog.delete";
pub const COMMAND_MCP_CATALOG_PROBE: &str = "mcp.catalog.probe";
// Who a catalog server reaches beyond its binds: every agent, and container
// agents too (SPEC_CONNECTORS_MCP_WHAT_AGENTS_RUN_2026_10_10.md §2.3).
pub const COMMAND_MCP_CATALOG_SET_REACH: &str = "mcp.catalog.set_reach";
// The MCP servers each running agent's CLI reports having, for Connectors
// (SPEC_CONNECTORS_MCP_WHAT_AGENTS_RUN_2026_10_10.md §3).
pub const COMMAND_MCP_OBSERVED_LIST: &str = "mcp.observed.list";
// mcp.bind is check_s1-gated (agent binds a server to itself over its own
// authenticated connection) — the Connectors pane's WebSocket never
// authenticates as an agent, so it can never satisfy that gate. This is the
// catalog-tier sibling the MCP servers "Bind to agent" action calls.
// Same fix as skill.catalog.bind — see
// docs/reports/REPORT_ARMORY_SKILLS_MARKDOWN_AND_BIND_BUG_2026_07_27.md.
pub const COMMAND_MCP_CATALOG_BIND: &str = "mcp.catalog.bind";
// Catalog-tier siblings of mcp.list / mcp.unbind — same no-check_s1
// rationale as mcp.catalog.bind above and skill.catalog.list_for_agent /
// skill.catalog.unbind below. See
// docs/reports/REPORT_ARMORY_ARCHITECTURE_AND_NAMING_REVIEW_2026_07_23.md §2.2.
pub const COMMAND_MCP_CATALOG_LIST_FOR_AGENT: &str = "mcp.catalog.list_for_agent";
pub const COMMAND_MCP_CATALOG_UNBIND: &str = "mcp.catalog.unbind";


// Pane-open resume preflight — "will this conversation resume, or start new?"
// answered before anything is spawned. See crate::backend::resume_preflight.
pub const COMMAND_SESSION_RESUME_PREFLIGHT: &str = "session:resume_preflight";

// MuxAPI Tier 1 — session archival commands
pub const COMMAND_SESSION_ARCHIVE: &str = "session:archive";
pub const COMMAND_SESSION_RESTORE: &str = "session:restore";
pub const COMMAND_SESSION_EXPORT: &str = "session:export";

// Per-turn live activity summary (Haiku-powered, writes term:ambient_summary;
// routed through the Ambient Model Call gateway, crate::ambient)
pub const COMMAND_SESSION_ACTIVITY_SUMMARY: &str = "session:activity_summary";

// Per-turn ghost-text next-prompt suggestion (Haiku-powered, writes
// term:next_prompt_suggestion; routed through the Ambient Model Call gateway,
// crate::ambient). See docs/specs/SPEC_AMBIENT_GHOST_TEXT_NEXT_PROMPT_2026_07_03.md.
pub const COMMAND_SESSION_NEXT_PROMPT_SUGGESTION: &str = "session:next_prompt_suggestion";

// Option E (PR 1 of 2) — agent-anchored session zones.
// A session zone is bound to the *agent definition* (`definition_id`),
// not the account. Every block of the same agent reads/writes
// through `agent:<defId>:current`; archiving snapshots to
// `agent:<defId>:archive:<ts_ms>`.
pub const COMMAND_AGENT_SESSION_READ: &str = "agent:session:read";
pub const COMMAND_AGENT_OPEN_TAIL: &str = "agent:open_tail";
pub const COMMAND_AGENT_SESSION_WRITE_STATE: &str = "agent:session:write_state";
pub const COMMAND_AGENT_SESSION_APPEND_OUTPUT: &str = "agent:session:append_output";
pub const COMMAND_AGENT_SESSION_ARCHIVE: &str = "agent:session:archive";
pub const COMMAND_AGENT_SESSION_LIST_ARCHIVES: &str = "agent:session:list_archives";

// ---- Native memory RPCs (Phase 2 — agent:memory:list / read / write) ----
pub const COMMAND_NATIVE_MEMORY_LIST: &str = "agent:memory:list";
pub const COMMAND_NATIVE_MEMORY_READ_FILE: &str = "agent:memory:read_file";
pub const COMMAND_NATIVE_MEMORY_WRITE_FILE: &str = "agent:memory:write_file";

// ---- Native memory version history (SPEC_MEMORY_VERSION_CONTROL_AND_ARMORY_AUDIT_2026_08_19.md) ----
pub const COMMAND_NATIVE_MEMORY_HISTORY: &str = "agent:memory:history";
pub const COMMAND_NATIVE_MEMORY_DIFF: &str = "agent:memory:diff";
pub const COMMAND_NATIVE_MEMORY_REVERT: &str = "agent:memory:revert";
/// SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.1.4 (phase M3c).
pub const COMMAND_NATIVE_MEMORY_ADOPTION_LIST: &str = "agent:memory:adoption_list";
/// SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.1.2 (phase M3c): the
/// folders an agent has claimed, for the human "release this folder" action.
pub const COMMAND_NATIVE_MEMORY_CLAIMS: &str = "agent:memory:claims";
/// What the person confirmed in the Memory pane: adopt the chosen folders of an
/// adoption list, or release a claimed folder. From the AgentMux window only.
pub const COMMAND_NATIVE_MEMORY_ADOPT: &str = "agent:memory:adopt";
pub const COMMAND_NATIVE_MEMORY_RELEASE: &str = "agent:memory:release";
/// The person asks for the Windows Firewall setup that lets other computers reach AgentMux (runs the elevated helper).
/// Window only.
pub const COMMAND_LAN_FIREWALL_SETUP: &str = "lan:firewall:setup";
/// The Dreams record, read by the Memory pane (SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9). Window only.
pub const COMMAND_DREAMS_LIST: &str = "agent:memory:dreams_list";
pub const COMMAND_DREAM_GET: &str = "agent:memory:dream_get";
/// The snapshots behind the metrics view: what each memory holds and what its Dreams did, by day (SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES §7a). Window only.
pub const COMMAND_DREAMS_METRICS: &str = "agent:memory:dreams_metrics";
/// The offers between agents (Pollination), newest first, for the Pollination tab of the Mind pane. Window only.
pub const COMMAND_POLLINATION: &str = "agent:memory:pollination";
/// The dream groups with the agents each picks now and each runner's privacy level; a `draft` is previewed unsaved. Read only. Window only.
pub const COMMAND_DREAM_GROUPS: &str = "agent:memory:dream_groups";
/// An agent's history layer: topics, entries with their links, and the passes that wrote them (SPEC_DREAMS_V2 §5.7). Read only. Window only.
pub const COMMAND_HISTORY_LAYER: &str = "agent:memory:history_layer";
/// Undo one pass of an agent's history: the entries it wrote are marked undone, not deleted (SPEC_DREAMS_V2 §5.7). Window only.
pub const COMMAND_HISTORY_UNDO_PASS: &str = "agent:memory:history_undo_pass";
/// A dream of one agent's memory, asked for now by the person (queued as a `person` dream). Window only.
pub const COMMAND_DREAM_NOW: &str = "agent:memory:dream_now";
pub const COMMAND_DREAM_ALL: &str = "agent:memory:dream_all";
pub const COMMAND_DREAM_ALL_PLAN: &str = "agent:memory:dream_all_plan";
pub const COMMAND_DREAM_ALL_STOP: &str = "agent:memory:dream_all_stop";
/// What the person decides about a dream in the Memory pane: apply it, reject it, or revert an applied one. Window only.
pub const COMMAND_DREAM_APPLY: &str = "agent:memory:dream_apply";
pub const COMMAND_DREAM_REJECT: &str = "agent:memory:dream_reject";
pub const COMMAND_DREAM_REVERT: &str = "agent:memory:dream_revert";
/// The history of toasts (SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §4): the window records each toast it raises, reads
/// the list when its panel opens, and marks, removes or clears rows. Window only.
pub const COMMAND_NOTIFICATIONS_RECORD: &str = "notifications.record";
pub const COMMAND_NOTIFICATIONS_LIST: &str = "notifications.list";
pub const COMMAND_NOTIFICATIONS_MARK_READ: &str = "notifications.mark_read";
pub const COMMAND_NOTIFICATIONS_REMOVE: &str = "notifications.remove";
pub const COMMAND_NOTIFICATIONS_CLEAR: &str = "notifications.clear";
pub const COMMAND_NOTIFICATIONS_NOTICES: &str = "notifications.notices";
pub const COMMAND_NOTIFICATIONS_NOTICE_SET: &str = "notifications.notice_set";

// ---- Connected assistants (Connectors, Assistants) ----

pub const COMMAND_LIST_ASSISTANTS: &str = "listassistants";
pub const COMMAND_ASSISTANT_ACT: &str = "assistantact";
pub const COMMAND_ASSISTANT_ACTIVITY: &str = "assistantactivity";
pub const COMMAND_ASSISTANT_MINT: &str = "assistantmint";
pub const COMMAND_ASSISTANT_SCOPES: &str = "assistantscopes";

// ---- Tool store commands ----

pub const COMMAND_GET_TOOL_STATUS: &str = "gettoolstatus";
pub const COMMAND_INSTALL_TOOL: &str = "installtool";
