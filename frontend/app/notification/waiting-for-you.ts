// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Everything an agent is waiting on the user for, in this window
 * (docs/reports/REPORT_AGENT_ATTENTION_CTA_CONTRAST_AND_TONE_2026_10_10.md §2).
 *
 * Each source of a call to action says when it starts and ends waiting:
 * - an AskUserQuestion (`useAgentQuestions`);
 * - a tool permission (`useAgentDecisions`);
 * - and, through srv's `userattention` event, a browser hand-off or
 *   approval, an SSH consent and a widget install.
 *
 * A pane is waiting while any of its sources is. On its first source the
 * pane's `waiting-for-input` event fires, which loops the waiting tone (the
 * sound service), shows the OS notification and badges the taskbar (the OS
 * bridge); on its last, `waiting-ended`.
 *
 * Requests that belong to no pane are kept under an `app:` key. They play the
 * tone only while this window isn't in front, and send no OS notification.
 */

import { createEffect, createRoot, createSignal, onCleanup, untrack } from "solid-js";
import { fireEvent as firePaneEvent } from "@/app/store/agent-pane-state-store";
import { MOS, workspace } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { windowId } from "@/app/store/window-identity";

import type { UserAttentionEvent } from "@/types/rpc/UserAttentionEvent";
import { BROWSER_WHAT, browserWaitsShown } from "./browser-waits";
import { APP_KEY_PREFIX } from "./waiting-keys";


interface WaitEntry {
    /** What it wants, for the notification and the tab. */
    text?: string;
    /** What it wants in a few words, led by a verb ("asks to approve a Bash call"), for the toast and the list. */
    what: string;
    /** The kind srv announced it as (`vault`, `browser`, `consent`…); absent for an agent's own question or permission. */
    kind?: string;
}

/** In a pane's `kinds`, a wait that srv did not announce: the agent's own question, permission or shutdown ask, or a pane's card. */
const OWN_WAIT = "own";

const waiting = new Map<string, Map<string, WaitEntry>>();
/** `blockId` → when its first source began waiting (unix ms). */
const since = new Map<string, number>();
// Bumped on every change, so the list of waiting panes can be read reactively.
const [version, setVersion] = createSignal(0);
const bump = () => setVersion((v) => v + 1);
/** `blockId\0source` → disposes the watch that ends that wait on its own. */
const watches = new Map<string, () => void>();
/** How long a pane must be out of its workspace to count as moved: a move between two of its tabs can arrive as two updates. */
const MOVED_SETTLE_MS = 1000;

/** A wait srv announced for a pane that another window shows: this window plays no tone for it, but its status bar lists it. */
export interface WaitingElsewhere {
    blockId: string;
    kind: string;
    what: string;
    /** When this window first heard of it (unix ms). */
    since: number;
}
/** srv's announcement key → the wait. */
const elsewhere = new Map<string, WaitingElsewhere>();

interface WaitingOptions {
    /** How many questions it asks, for the notification's "(+N more)". */
    questionCount?: number;
    /**
     * Whether it still waits, read reactively. The registry ends the wait
     * when this turns false or the pane is deleted, whether or not the pane
     * is mounted, so a wait outlives a tab switch but not its pane. It also
     * ends when the pane is moved out of the workspace it was asked in.
     */
    stillWaiting?: () => boolean;
    /** What it wants in a few words, led by a verb. Absent, a default from the source's name. */
    what?: string;
    /** The kind srv announced it as; the status bar's summary sorts a wait into a part by it. */
    kind?: string;
}

/** The default `what` of a source that gives none. */
function defaultWhat(source: string, text?: string): string {
    if (source === "question") return "asks you a question";
    if (source === "permission") {
        // A permission's text is "Allow <tool>?".
        const tool = /^Allow (.+)\?$/.exec(text ?? "")?.[1];
        return tool ? `asks to approve a ${tool} call` : "asks you to approve a tool call";
    }
    if (source === "shutdown") return "will stop unless you keep it running";
    return "needs you";
}

/** `source` (e.g. "question", "permission", "srv:<key>") now waits on the
 *  user in pane `blockId`; `text` says what it wants, for the notification. */
export function startWaitingForYou(blockId: string, source: string, text?: string, opts: WaitingOptions = {}): void {
    if (!blockId) return;
    let sources = waiting.get(blockId);
    if (!sources) {
        sources = new Map();
        waiting.set(blockId, sources);
    }
    const first = sources.size === 0;
    // A countdown does not stop the agent: what it asks while one runs is new to the person, so it is announced too.
    const overCountdown = !first && opts.kind !== "countdown" && [...sources.values()].every((e) => e.kind === "countdown");
    sources.set(source, { text, what: opts.what ?? defaultWhat(source, text), kind: opts.kind });
    if (first) since.set(blockId, Date.now());
    bump();
    console.info(`[waiting] start window=${windowId()} key=${blockId} source=${source} kind=${opts.kind || OWN_WAIT} first=${first}`);
    if (opts.stillWaiting) watch(blockId, source, opts.stillWaiting);
    if (first || overCountdown) {
        firePaneEvent(blockId, {
            type: "waiting-for-input",
            question: text,
            questionCount: opts.questionCount,
            // A countdown raises its own OS notification, with its buttons: a second one would say it has a question.
            ...(opts.kind === "countdown" ? { ownNotice: true } : {}),
        });
    }
}

/** Whether workspace `id` has `blockId` in one of its tabs; undefined while the workspace or a tab is not loaded to say. Reactive. */
function workspaceHolds(id: string, blockId: string): boolean | undefined {
    const ws = MOS.getObjectValue<Workspace>(MOS.makeORef("workspace", id));
    if (!ws) return undefined;
    let unknown = false;
    for (const tabId of [...(ws.pinnedtabids ?? []), ...(ws.tabids ?? [])]) {
        const tab = MOS.getObjectValue<Tab>(MOS.makeORef("tab", tabId));
        if (!tab) unknown = true;
        else if (tab.blockids?.includes(blockId)) return true;
    }
    return unknown ? undefined : false;
}

/** The workspace `blockId` is asked in, to tell when it is moved away; none when this window cannot place it. */
function askedIn(blockId: string): string | undefined {
    return untrack(() => {
        const id = workspace()?.oid;
        return id && workspaceHolds(id, blockId) ? id : undefined;
    });
}

function watch(blockId: string, source: string, stillWaiting: () => boolean): void {
    const key = `${blockId}\0${source}`;
    // A pane that mounts again brings its own check: the old one may read a
    // disposed mount's state.
    watches.get(key)?.();
    // A pane moved to another window takes its question with it, and that window asks again; what this window's old
    // mount reads never changes, so the move itself ends the wait here.
    const home = askedIn(blockId);
    const dispose = createRoot((d) => {
        let leaving: ReturnType<typeof setTimeout> | undefined;
        createEffect(() => {
            const gone = !MOS.getMuxObjectAtom<Block>(`block:${blockId}`)();
            if (gone || !stillWaiting()) queueMicrotask(() => endWaitingForYou(blockId, source, gone ? "closed" : "submitted"));
            clearTimeout(leaving);
            if (gone || !home || workspaceHolds(home, blockId) !== false) return;
            leaving = setTimeout(() => {
                if (workspaceHolds(home, blockId) === false) endWaitingForYou(blockId, source, "moved");
            }, MOVED_SETTLE_MS);
        });
        onCleanup(() => clearTimeout(leaving));
        return d;
    });
    watches.set(key, dispose);
}

/** A pane's last wait that has just ended: what it was and how long it lasted (the status bar's list of asks that already ended). */
export interface EndedWait {
    blockId: string;
    what: string;
    /** The kind srv announced it as, or [`OWN_WAIT`] for a question or permission. */
    kind: string;
    /** When it began (unix ms). */
    since: number;
    reason: "submitted" | "closed";
}

const endListeners = new Set<(ended: EndedWait) => void>();

/** Calls `listener` when a pane's last wait ends, with the pane still known to the rest of the window. Returns the way to stop. */
export function onWaitingEnded(listener: (ended: EndedWait) => void): () => void {
    endListeners.add(listener);
    return () => void endListeners.delete(listener);
}

/** `source` no longer waits in pane `blockId`: `submitted` when the user
 *  answered, `closed` when it went away unanswered, `moved` when the pane
 *  left for another window and still waits there. */
export function endWaitingForYou(blockId: string, source: string, reason: "submitted" | "closed" | "moved" = "submitted"): void {
    const key = `${blockId}\0${source}`;
    watches.get(key)?.();
    watches.delete(key);
    const sources = waiting.get(blockId);
    const entry = sources?.get(source);
    if (!sources?.delete(source)) return;
    console.info(`[waiting] end window=${windowId()} key=${blockId} source=${source} kind=${entry?.kind || OWN_WAIT} reason=${reason} left=${sources.size}`);
    if (sources.size > 0) {
        // What the pane still waits on changed (its kinds), though it still waits.
        bump();
        return;
    }
    const began = since.get(blockId) ?? 0;
    waiting.delete(blockId);
    since.delete(blockId);
    bump();
    firePaneEvent(blockId, { type: "waiting-ended", reason: reason === "moved" ? "closed" : reason });
    // A pane that moved has not stopped waiting: not an ask that ended.
    if (reason === "moved") return;
    const ended: EndedWait = { blockId, what: entry?.what ?? "", kind: entry?.kind || OWN_WAIT, since: began, reason };
    for (const listener of endListeners) listener(ended);
}

/** A pane that waits on the user in this window. */
export interface WaitingPane {
    blockId: string;
    /** What it wants, in a few words, led by a verb. */
    what: string;
    /** When it began to wait (unix ms). */
    since: number;
    /** The kind of each of its waits: srv's (`vault`, `browser`…), or [`OWN_WAIT`] for a question or permission. */
    kinds?: string[];
}

/** A call to action that belongs to no pane (an `app:` request): a consent, an install, an upgrade ask with no pane. */
export interface WaitingApp {
    /** srv's key for it. */
    key: string;
    kind: string;
    what: string;
    /** When it began (unix ms). */
    since: number;
}

/** The panes of this window that wait on the user, oldest first; reactive. A pane that belongs to no
 *  agent (an `app:` request) is not one of them. */
export function waitingPanes(): WaitingPane[] {
    version();
    const out: WaitingPane[] = [];
    for (const [blockId, sources] of waiting) {
        if (blockId.startsWith(APP_KEY_PREFIX)) continue;
        const held = [...sources.values()];
        // The agent waits on an ask, not on a countdown beside it, so the ask is what the pane says.
        const said = held.find((e) => e.kind !== "countdown") ?? held[0];
        if (!said) continue;
        const kinds = [...new Set(held.map((e) => e.kind || OWN_WAIT))];
        out.push({ blockId, what: said.what, since: since.get(blockId) ?? 0, kinds });
    }
    return out.sort((a, b) => a.since - b.since);
}

/** The requests that belong to no pane, oldest first; reactive. They play the tone while the window is not in front, so
 *  the status bar lists them: a tone must have a row to find. */
export function waitingApps(): WaitingApp[] {
    version();
    const out: WaitingApp[] = [];
    for (const [blockId, sources] of waiting) {
        if (!blockId.startsWith(APP_KEY_PREFIX)) continue;
        const first = sources.values().next().value;
        if (first) out.push({ key: blockId.slice(APP_KEY_PREFIX.length), kind: first.kind ?? "", what: first.what, since: since.get(blockId) ?? 0 });
    }
    return out.sort((a, b) => a.since - b.since);
}

/** The waits of panes that another window shows, oldest first; reactive. This window plays no tone for them. */
export function waitingElsewhere(): WaitingElsewhere[] {
    version();
    return [...elsewhere.values()].sort((a, b) => a.since - b.since);
}

export function isWaitingForYou(blockId: string): boolean {
    return (waiting.get(blockId)?.size ?? 0) > 0;
}

/** Whether any agent in this window waits for the user. */
export function anyAgentWaitingForYou(): boolean {
    for (const blockId of waiting.keys()) if (isAgentWaitingForYou(blockId)) return true;
    return false;
}

/** Whether the agent itself waits in this pane (a question, a tool
 *  permission, or one of srv's [`AGENT_WAITS`]), which the pane's
 *  `term:awaiting_user` meta reports. */
export function isAgentWaitingForYou(blockId: string): boolean {
    const s = waiting.get(blockId);
    return !!s && (s.has("question") || s.has("permission") || [...s.keys()].some((k) => k.startsWith(AGENT_SOURCE)));
}

/** srv's calls to action that are the agent's own wait, as a question is: its
 *  tool call waits on the answer. They set the pane's "Waiting for you" too, in
 *  its tab and the Swarm, so a pane in a tab not in front still shows it. */
const AGENT_WAITS = new Set(["vault"]);
const AGENT_SOURCE = "srv:agent:";

function whatForKind(kind: string, about?: string): string {
    // A password an agent already changed: nothing of the person's is wanted but a yes or no.
    if (about === "changed-password") return "asks to save a changed password";
    switch (kind) {
        case "browser":
            return BROWSER_WHAT;
        case "consent":
            return "asks for your consent";
        case "confirm":
            return "asks you to confirm";
        case "widget":
            return "asks to install a widget";
        case "vault":
            return "needs a secret from you";
        case "upgrade":
            return "asks to upgrade AgentMux";
        case "desktop":
            return "asks to use your desktop";
        case "countdown":
            return "will go ahead unless you stop it";
        default:
            return "needs you";
    }
}

/** srv's announcement of a call to action it holds open (`userattention`,
 *  crates/srv-core/src/backend/user_attention.rs), as its Rust type. */
export type UserAttention = UserAttentionEvent;

/** Apply one of srv's announcements, if it's for this window: one that
 *  names windows is for those; one that names none is for every window. */
export function applyUserAttention(a: UserAttention, thisWindow: string): void {
    if (!a?.key) return;
    if (a.window_ids?.length && !a.window_ids.includes(thisWindow)) {
        noteElsewhere(a, thisWindow);
        return;
    }
    if (elsewhere.delete(a.key)) bump();
    const blockId = a.block_id || `${APP_KEY_PREFIX}${a.key}`;
    // Browser hand-offs and approvals can be left out (Settings → Sounds);
    // an end is always applied.
    if (a.active && a.kind === "browser" && !browserWaitsShown()) return;
    const agentWaits = AGENT_WAITS.has(a.kind);
    const source = agentWaits ? `${AGENT_SOURCE}${a.key}` : `srv:${a.key}`;
    if (a.active) startWaitingForYou(blockId, source, a.text, { what: whatForKind(a.kind, a.about), kind: a.kind });
    else endWaitingForYou(blockId, source, "submitted");
    if (agentWaits && a.block_id) {
        // Loaded when used: the pane hooks that keep the meta import this registry.
        void import("@/app/view/agent/hooks/awaiting-user").then((m) => m.syncAwaitingUser(blockId)).catch(() => {});
    }
}

/** A wait that belongs to a pane in another window: kept for the status bar, which must show every wait a tone can be heard for,
 *  from whichever window it sounds. No pane event, so no tone and no notification here. An end is always applied. */
function noteElsewhere(a: UserAttention, thisWindow: string): void {
    const shown = a.active && !!a.block_id && !(a.kind === "browser" && !browserWaitsShown());
    if (!shown) {
        if (elsewhere.delete(a.key)) {
            bump();
            console.info(`[waiting] elsewhere-end window=${thisWindow} key=${a.key} kind=${a.kind}`);
        }
        return;
    }
    const known = elsewhere.get(a.key);
    elsewhere.set(a.key, { blockId: a.block_id, kind: a.kind, what: whatForKind(a.kind, a.about), since: known?.since ?? Date.now() });
    if (!known) {
        bump();
        console.info(`[waiting] elsewhere-start window=${thisWindow} key=${a.key} pane=${a.block_id} kind=${a.kind} in=${a.window_ids?.join(",")}`);
    }
}

let installed = false;

/** Follow srv's announcements. Call once per window. */
export function installWaitingForYou(): void {
    if (installed) return;
    installed = true;
    // The asks that end are kept for two minutes for the status bar's list. Loaded when used: it reads this registry's ends.
    void import("./ended-asks").then((m) => m.installEndedAsks()).catch(() => {});
    onMuxEvent(WpsEvent.UserAttention, (data) => applyUserAttention(data, windowId()));
    // What was already open when this window started.
    void RpcApi.NotifyAttentionCommand(TabRpcClient)
        .then((r) => {
            for (const a of r.attention ?? []) applyUserAttention(a, windowId());
        })
        .catch(() => {
            /* older srv without notify.attention */
        });
    // The toast that names who waits and links to it, over the same list.
    void import("./attention-toast").then((m) => m.installAttentionToast());
}

/** Test helper. */
export function __resetWaitingForYou(): void {
    for (const d of watches.values()) d();
    watches.clear();
    elsewhere.clear();
    waiting.clear();
    since.clear();
    bump();
}
