// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Types for @agentmuxai/widget-sdk v1, the client of the AgentMux widget bridge,
 * protocol 1 (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §6, §7).
 */

export declare const SDK_VERSION: string;
export declare const PROTOCOL: 1;

export type ErrorName =
    | "parse_error"
    | "invalid_request"
    | "method_not_found"
    | "invalid_params"
    | "permission_denied"
    | "limit_exceeded"
    | "not_found"
    | "network_error"
    | "unavailable"
    | "cancelled"
    | "not_ready"
    | "internal"
    | "error";

/** An error answer from AgentMux: what a call rejects with when it is refused or fails. Tell the cases apart by `name`.
 *  Any call can reject with `limit_exceeded` (`inFlight`: 64 calls of this pane wait for their answer; `request`: the call
 *  is too large to hand over), `not_ready` (the pane has closed) and `internal` (AgentMux failed; `message` says how). */
export declare class AgentMuxError extends Error {
    readonly code: number;
    readonly name: ErrorName;
    /** `{ permission: "storage" }` for `permission_denied`: what `widget.json` doesn't list. `{ limit: "files" }` for
     *  `limit_exceeded`: which limit. */
    readonly data: Record<string, unknown> | null;
}

export type Visibility = "active" | "dormant" | "windowHidden";

/** The sections of AgentMux's own sectioned panes, by view. A pane opens on one when its meta
 *  holds `<view>:section` (see `panes.open`); any other id opens its default section. Warden's
 *  Vault, History and Audit sections are panes of their own now (`vault`, `audit`: History is Audit's
 *  Conversations section); an old call naming one of them (`"warden:section": "vault"`, or the view
 *  `history`) opens that pane. */
export interface PaneSections {
    swarm: "supervisor" | "broadcast";
    drone: "drones" | "runs";
    vault: "personal" | "cards" | "api-keys" | "logins" | "notes" | "kept" | "activity";
    connectors: "accounts" | "mcp" | "remotes" | "assistants";
    audit: "events" | "conversations" | "typed" | "storage";
    memory: "skills" | "global" | "personal" | "dreams" | "pollination" | "conversation-history";
    settings: "appearance" | "animations" | "window" | "browser" | "terminal" | "keyboard" | "sounds" | "notifications" | "recording" | "devices" | "widgets" | "agents" | "supervisor" | "kanban" | "advanced";
}

export interface Theme {
    mode: "dark" | "light";
    /** CSS custom properties: --am-bg, --am-fg, --am-fg-faint, --am-muted, --am-accent,
     *  --am-border, --am-surface-raised, --am-error, --am-warning, --am-success,
     *  --am-info, --am-font, --am-font-mono, --am-radius, --am-pane-hue. In a pane the
     *  user gave a backdrop, the colors are the backdrop's and `mode` is its side; they
     *  are sent again (the `theme` event) when it changes. `--am-fg` and `--am-muted` are
     *  for text (4.5:1 or better on a backdrop); `--am-fg-faint` is held to 3:1, for hints,
     *  placeholders and large text. */
    vars: Record<string, string>;
}

export interface HelloInfo {
    protocol: 1;
    widget: { id: string; version: string; pane: string };
    agentmux: { version: string; host: string };
    /** The permissions the user granted. */
    permissions: string[];
    theme: Theme;
    /** This pane's widget meta. */
    meta: Record<string, unknown>;
    visibility: Visibility;
    focused: boolean;
}

export interface HeaderAction {
    id: string;
    /** A Font Awesome icon name, e.g. "rotate". */
    icon: string;
    title: string;
}

export type MenuItem = { id: string; label: string; disabled?: boolean } | { separator: true };

/** How a status bar item looks now; a field left out shows the manifest's. */
export interface StatusItemLook {
    /** 1–40 characters. */
    text?: string;
    /** A Font Awesome icon name. */
    icon?: string;
    /** At most 120 characters; AgentMux shows it after the widget's name. */
    tooltip?: string;
    tone?: "info" | "success" | "warning" | "error";
    hidden?: boolean;
}

export interface FetchInit {
    method?: string;
    headers?: Record<string, string>;
    body?: string | Uint8Array | ArrayBuffer;
    /** Default 30 000, at most 120 000. */
    timeoutMs?: number;
}

export interface FetchResult {
    status: number;
    statusText: string;
    headers: Record<string, string>;
    /** The final URL, after redirects. */
    url: string;
    ok: boolean;
    text(): string;
    json<T = unknown>(): T;
    bytes(): Uint8Array;
}

export interface PickedFile {
    name: string;
    type: string;
    size: number;
    dataBase64: string;
    bytes(): Uint8Array;
}

export interface AgentInfo {
    id: string;
    name: string;
    state: "working" | "idle" | "stopped";
}

/** An agent, as `agents:details` shows it: never its messages, prompts, folder or account's email. A fact nobody has is
 *  `null`, which is not zero: an agent on another computer has only its name, state, seat and `computer`. */
export interface AgentDetails {
    /** What `agents.send` and a task's `agent` call it; `name@computer` for one on another computer. */
    id: string;
    name: string;
    /** `assistant`: one of an outside vendor the user connected. */
    kind: "agent" | "assistant";
    /** Which of the user's own other computers it is on; `null` for this one. */
    computer: string | null;
    /** `waiting`: on the user. `limited`: out of quota. `connected` and `paused` are an assistant's. */
    state: "working" | "waiting" | "idle" | "starting" | "stopped" | "limited" | "signed_out" | "error" | "connected" | "paused";
    /** `leads`: the main lead first; empty when it reports to the user. */
    seat: { role: string; qualifier: string | null; area: string | null; leads: string[] } | null;
    /** What it says it is doing, or the title of the task it claimed, and when it was set. */
    line: { text: string; state: "working" | "blocked" | "waiting" | "done" | null; at: number } | null;
    /** The tasks it holds, named as `TaskInfo.ref`. */
    tasks: string[] | null;
    /** For an agent paid by use. `stopped`: its cap for today is used up. */
    spend: { todayUsd: number; capUsd: number | null; stopped: boolean } | null;
    /** The account it runs on. Agents with the same `account` number share one, and its windows. */
    plan: {
        account: number;
        /** Needs `agents:accounts` as well. */
        accountName?: string;
        /** `observedAt`: when the percentage was read, which can be hours ago. */
        windows: { name: string; usedPercent: number; resetsAt: number | null; observedAt: number | null }[];
    } | null;
}

/** A Kanban task, as `tasks:read` shows it: not its prompt, the user's words or its result. */
export interface TaskInfo {
    /** The task's number on its board, `#12`. */
    num: number;
    /** How to name it: `#12` on the default board, else `work#12`. Numbers repeat across boards; this does not. */
    ref: string;
    /** The slug of the board it is on. */
    board: string;
    title: string;
    state: "open" | "held" | "claimed" | "blocked" | "review" | "done" | "failed" | "cancelled";
    /** The agent on it, else the one it waits for; `""` for anyone. */
    agent: string;
    /** `owner/repo`, when known. */
    repo: string;
    /** The PR's address, once linked. */
    pr: string;
    checklist: { done: number; total: number };
    createdAt: number;
    updatedAt: number;
}

/** One thing that waits on the user, as `waiting:read` shows it: never what is asked, which can name a site, a file or a
 *  Vault entry. */
export interface WaitingInfo {
    /** For `waiting.open`, in this pane, while it waits. */
    id: string;
    /** `ask`: a question, a permission or a consent. `sign_in`: an agent that is signed out. `quota`: one that is out of
     *  quota. `messages`: messages held for an agent that isn't running. `tasks`: the Kanban's, all in one row. */
    kind: "ask" | "browser" | "vault" | "sign_in" | "quota" | "messages" | "tasks";
    /** `null` when it isn't an agent's. */
    agent: string | null;
    /** Unix ms; `null` when nobody knows. */
    since: number | null;
    /** How many things the row stands for: 1, but for `tasks`. */
    count: number;
}

/** A drone, or a schedule of one, as `drones:read` shows it: not what it tells its agent, nor what a run answered. */
export interface DroneInfo {
    id: string;
    name: string;
    /** `cloud`: an approved drone that runs elsewhere and reports in. */
    source: "cron" | "drone" | "cloud";
    /** What a run does: messages an agent, files a task, starts a worker, runs a drone. */
    action: "message" | "task" | "spawn" | "drone" | "cloud";
    /** The agent that made it; `null` when it is the user's. */
    owner: string | null;
    /** The agent it messages; `null` when it messages none, or more than one. */
    agent: string | null;
    trigger: { kind: "cron" | "every" | "once" | "manual"; cron: string | null; timezone: string | null; everySecs: number | null; onceAt: number | null };
    /** `paused_all`: the user paused every drone. `ended`: it reached its own limit. */
    state: "active" | "paused" | "paused_all" | "ended";
    nextRunAt: number | null;
    /** `null` when it never ran. */
    lastRun: {
        state: "scheduled" | "skipped" | "pending" | "running" | "finished" | "missed" | "lost";
        failed: boolean;
        /** Why it didn't start or was stopped. `closed`: AgentMux wasn't running. `busy`: other runs were in the way. `agent`: its
         *  agent was stopped or gone. `null` when it isn't one of these. */
        reason: "closed" | "paused" | "cap" | "busy" | "agent" | "not_started" | "no_report" | "timeout" | null;
        /** For a run that was due and didn't start (`missed` or `pending`): when it was due. */
        startedAt: number;
        endedAt: number | null;
    } | null;
    /** Its last run that says either way failed. */
    failing: boolean;
    missed: number;
    /** `null` when no run of the last seven days reported a cost, and `todayUsd` when none did today: unknown, not zero. */
    cost: { todayUsd: number | null; weekUsd: number } | null;
    /** `over`: it is over one of its caps today. `enforced`: false when its agent's provider reports no cost, so a cap can't stop it. */
    caps: { runUsd: number | null; dayUsd: number | null; over: boolean; enforced: boolean };
}

export interface EventMap {
    /** What waits on the user changed (`waiting:read`): read `waiting.list()` again. */
    waiting: Record<string, never>;
    visibility: { state: Visibility };
    focus: { focused: boolean };
    theme: Theme;
    meta: { meta: Record<string, unknown> };
    action: { id: string; source: "header" | "menu" };
    /** One of the widget's commands (`contributes.commands`) was run from the
     *  palette, or one of its status items was clicked. Sent to the pane it
     *  runs in, opened for it if none was. */
    command: { id: string; source: "palette" | "status" };
    /** The package's storage changed, from any of its panes in any window. */
    storage: { keys: string[] };
    dispose: Record<string, never>;
}

export interface AgentMux {
    readonly info: HelloInfo;
    on<E extends keyof EventMap>(event: E, cb: (params: EventMap[E]) => void): () => void;
    /** Any method, including ones this SDK has no wrapper for. */
    call<T = unknown>(method: string, params?: Record<string, unknown>): Promise<T>;
    meta: {
        get(): Promise<Record<string, unknown>>;
        /** A `null` value deletes the key. At most 64 KB per pane: more rejects with `limit_exceeded` (`meta`) and changes
         *  nothing. */
        set(patch: Record<string, unknown>): Promise<void>;
    };
    ui: {
        /** At most 200 characters, else `invalid_params`. */
        setTitle(text: string, icon?: string): Promise<void>;
        /** Up to 4, else `invalid_params`. A click comes back as the `action` event. */
        setHeaderActions(actions: HeaderAction[]): Promise<void>;
        /** Up to 20, else `invalid_params`. A click comes back as the `action` event. */
        setContextMenu(items: MenuItem[]): Promise<void>;
        /** At most 500 characters, else `invalid_params`. */
        toast(text: string, kind?: "info" | "success" | "warning" | "error"): Promise<void>;
        /** Opens an http(s) link in a browser pane next to the widget. Needs `links:open`, else `permission_denied`.
         *  Another kind of address is `invalid_params`. */
        openUrl(url: string): Promise<void>;
        /** Updates one of the widget's status bar items while this pane is
         *  open; with no look, the manifest's is shown again. An item the manifest
         *  doesn't declare is `not_found`. */
        setStatusItem(id: string, look?: StatusItemLook): Promise<void>;
    };
    theme: { get(): Promise<Theme> };
    panes: {
        /** Opens one of AgentMux's sectioned panes on a section (needs `panes`):
         *  `am.panes.open("swarm", { "swarm:section": "broadcast" })`, or the Vault's Cards with
         *  `am.panes.open("vault", { "vault:section": "cards" })`. */
        open<V extends keyof PaneSections>(
            view: V,
            meta?: { [K in `${V}:section`]?: PaneSections[V] },
            split?: "right" | "down" | "tab"
        ): Promise<{ pane: string }>;
        /** The package's own views need no permission; any other view needs `panes`.
         *  For an own view, `meta` becomes that pane's widget meta (what `meta.get` reads there).
         *  Another view gets only its section (`{ "swarm:section": "broadcast" }`; also `vault:`,
         *  `connectors:`, `memory:` and `settings:section`) or, for `browser`, an http(s) `url`;
         *  every other key is dropped.
         *  Another view without `panes` is `permission_denied`; over 64 KB of `meta` is `limit_exceeded` (`meta`). */
        open<V extends string>(
            // A sectioned pane's own name takes the typed overload above, so its sections are checked.
            view: V & (V extends keyof PaneSections ? never : unknown),
            meta?: Record<string, unknown>,
            split?: "right" | "down" | "tab"
        ): Promise<{ pane: string }>;
    };
    /** Needs `storage`, else `permission_denied`. Per package, at most 5 MB, values up to 1 MB. A key is 1 to 256 bytes,
     *  else `invalid_params`. */
    storage: {
        /** `null` when there is no such key. */
        get<T = unknown>(key: string): Promise<T | null>;
        /** Over a limit it rejects with `limit_exceeded` (`storageValue`: this value; `storage`: the package's 5 MB) and keeps
         *  what was stored. */
        set(key: string, value: unknown): Promise<void>;
        /** Resolves also when there is no such key. */
        delete(key: string): Promise<void>;
        list(prefix?: string): Promise<string[]>;
    };
    net: {
        /** Needs `net:<origin>` for the request's origin, else `permission_denied`. An address that isn't absolute is
         *  `invalid_params`. An error status (404, 500) resolves, with `ok: false`. No response is `network_error`: no such
         *  host, a refused connection, the timeout, or a redirect to an origin the widget didn't declare. A body over
         *  10 MB is `limit_exceeded`, for the request (`requestBody`, and nothing is sent) as for the response (`responseBody`). */
        fetch(url: string, init?: FetchInit): Promise<FetchResult>;
    };
    /** Needs `files`, else `permission_denied`. Both open a dialog only from a user's click, else they reject with
     *  `unavailable`. They answer Cancel differently. */
    files: {
        /** Rejects with `cancelled` when the user cancels the dialog: a choice, not an error to show. Files over 25 MB in all
         *  are `limit_exceeded` (`files`), once the user has picked them. */
        pick(opts?: { accept?: string[]; multiple?: boolean }): Promise<PickedFile[]>;
        /** Resolves to `false` when the user cancels the dialog. Where there is no save dialog the file is downloaded, and the
         *  answer is always `true`. Over 25 MB is `limit_exceeded` (`files`), before any dialog. */
        save(name: string, data: string | Uint8Array, type?: string): Promise<boolean>;
    };
    clipboard: {
        /** Needs `clipboard:write`, else `permission_denied`. Over 1,048,576 characters is `limit_exceeded`
         *  (`clipboard`). */
        writeText(text: string): Promise<void>;
    };
    agents: {
        /** Needs `agents:read`, else `permission_denied`. */
        list(): Promise<AgentInfo[]>;
        /** Needs `agents:details`, else `permission_denied`. Every agent, running or not. */
        details(): Promise<AgentDetails[]>;
        /** Needs `agents:send`, else `permission_denied`. Returns the message id. An agent that isn't running on this computer
         *  is `not_found`. Over 8 KB, or over 10 messages a minute from all the widget's panes, is `limit_exceeded`
         *  (`message`, `rate`). */
        send(agent: string, text: string): Promise<string>;
    };
    /** Needs `waiting:read`, else `permission_denied`. */
    waiting: {
        /** Oldest first. */
        list(): Promise<WaitingInfo[]>;
        /** Takes the user to where it is answered. Only from a user's click, else it rejects with `unavailable`. One that no
         *  longer waits is `not_found`. */
        open(id: string): Promise<void>;
    };
    drones: {
        /** Needs `drones:read`, else `permission_denied`. */
        list(): Promise<{ drones: DroneInfo[]; allPaused: boolean; allPausedSince: number | null }>;
    };
    tasks: {
        /** Needs `tasks:read`, else `permission_denied`. The Kanban's unfinished tasks and those finished in the last 7 days;
         *  of more than 500, the 500 changed last, with no error. */
        list(): Promise<TaskInfo[]>;
    };
}

/** Rejects with a plain `Error`, not an `AgentMuxError`, when the page isn't inside AgentMux or AgentMux doesn't connect
 *  within `timeoutMs` (default 10 000). */
export declare function connect(options?: { applyTheme?: boolean; timeoutMs?: number }): Promise<AgentMux>;

export declare function useVisibility(am: AgentMux, handlers?: { onActive?: () => void; onDormant?: () => void }): () => void;

export declare const base64: {
    encode(bytes: Uint8Array | ArrayBuffer): string;
    decode(text: string): Uint8Array;
};
