// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * What the user typed to an agent, kept with the agent by srv
 * (`agent.input-history*`, `agent.input-draft`; crates/srv-core/src/backend/storage/
 * agent_input_history.rs, docs/specs/SPEC_AGENT_INPUT_HISTORY_2026_10_18.md),
 * so ArrowUp recalls it and the draft comes back after a restart, an upgrade
 * or in a new pane. A pane without a defined agent (a quick-launch provider
 * pane) keeps the per-pane history of reload-persistence.ts instead.
 *
 * One cache per agent, shared by every pane showing it: `entries` oldest
 * first, the array the composer walks. srv's newest page arrives after the
 * pane mounts, older pages on demand, and sends from another pane or window
 * after the `agent:inputhistory` event; each arrival tells the composers
 * watching (`watchAgentHistory`) where entries went, so their cursors stay on
 * the same entry.
 */

import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { WpsEvent } from "@/app/store/mps-events";
import { onMuxEvent } from "@/app/store/mps";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { isBangCommand } from "./bang-command";
import { holdsWords, joinDraft } from "./composer-restore";
import { PROVIDERS } from "./providers";

/** Entries read from srv at a time. */
const PAGE = 200;
/** The longest draft srv keeps (64 KB; characters count at least one byte each). */
const DRAFT_MAX_BYTES = 64 * 1024;
/** How long the draft waits after the last keystroke before it is kept. */
const DRAFT_WRITE_DELAY_MS = 500;

/**
 * What changed in the entries shown: `older` ones went before them, `newer`
 * ones after, or `n` from index `at` were `removed` (forgotten, cleared).
 */
type Arrival = "older" | "newer" | "removed";

type Cache = {
    /** Oldest first: the array the composer walks. */
    entries: string[];
    /** srv's id for each entry, 0 while a send's id is on its way. */
    ids: number[];
    /** Nothing older left in srv. */
    complete: boolean;
    loading: Promise<void> | null;
    /** Bumped when the entries are thrown away, so a page still on its way is dropped. */
    epoch: number;
    /** Sends whose answer hasn't come back. */
    pending: number;
    watchers: Set<(where: Arrival, n: number, at: number) => void>;
};

const caches = new Map<string, Cache>();
let subscribed = false;

/** The agent a pane's input history belongs to: its definition id, not a quick-launch provider key. */
export function historyAgentId(meta: Record<string, unknown> | null | undefined): string | null {
    const id = meta?.["agentId"];
    return typeof id === "string" && id !== "" && !PROVIDERS[id] ? id : null;
}

/** The kind srv records a send as. */
export function sendKind(text: string): "message" | "slash" | "bang" {
    if (isBangCommand(text)) return "bang";
    return text.startsWith("/") ? "slash" : "message";
}

function tell(c: Cache, where: Arrival, n: number, at = 0): void {
    if (n > 0) for (const w of c.watchers) w(where, n, at);
}

/** Put `newestFirst` (srv's order) before what is shown; returns how many went in. */
function prepend(c: Cache, newestFirst: { id: number; text: string }[]): number {
    const known = new Set(c.ids);
    const fresh = newestFirst.filter((e) => !known.has(e.id)).reverse();
    c.entries.unshift(...fresh.map((e) => e.text));
    c.ids.unshift(...fresh.map((e) => e.id));
    return fresh.length;
}

function load(agentId: string, c: Cache, beforeId?: number): Promise<void> {
    const epoch = c.epoch;
    const p: Promise<void> = RpcApi.AgentInputHistoryCommand(TabRpcClient, { agent_id: agentId, before_id: beforeId, limit: PAGE })
        .then((res) => {
            if (epoch !== c.epoch) return;
            c.complete = res.entries.length < PAGE;
            tell(c, "older", prepend(c, res.entries));
        })
        .catch((e) => console.warn("[input-history] couldn't read", agentId, e))
        .finally(() => {
            if (c.loading === p) c.loading = null;
        });
    c.loading ??= p;
    return c.loading;
}

/** Another pane or window sent to an agent shown here: take what is newer than the newest shown. */
function onChanged(agentId: string): void {
    const c = caches.get(agentId);
    // A send of our own answers for itself; a load in flight brings it anyway.
    if (!c || c.pending > 0 || c.loading) return;
    const newest = Math.max(0, ...c.ids);
    void RpcApi.AgentInputHistoryCommand(TabRpcClient, { agent_id: agentId, limit: PAGE })
        .then((res) => {
            const fresh = res.entries.filter((e) => e.id > newest && !c.ids.includes(e.id)).reverse();
            c.entries.push(...fresh.map((e) => e.text));
            c.ids.push(...fresh.map((e) => e.id));
            tell(c, "newer", fresh.length);
        })
        .catch(() => {});
}

/** srv filled the agent's history from its past conversations: those are older than every entry shown. */
function onBackfilled(agentId: string): void {
    const c = caches.get(agentId);
    if (!c) return;
    c.complete = false;
    const oldest = c.ids.find((id) => id !== 0);
    void (c.loading ?? Promise.resolve()).then(() => load(agentId, c, oldest));
}

/**
 * Forgotten entries came back, some of them among older ones: read the newest
 * page again from scratch. The composers hear everything shown go, so no
 * cursor points at an entry that moved.
 */
function onRestored(agentId: string): void {
    const c = caches.get(agentId);
    if (!c) return;
    const n = c.entries.length;
    c.entries.length = 0;
    c.ids.length = 0;
    c.complete = false;
    // A page already asked for was read before the restore: drop it, and read afresh.
    c.epoch++;
    c.loading = null;
    tell(c, "removed", n, 0);
    void load(agentId, c);
}

function cacheFor(agentId: string): Cache {
    let c = caches.get(agentId);
    if (!c) {
        c = { entries: [], ids: [], complete: false, loading: null, epoch: 0, pending: 0, watchers: new Set() };
        caches.set(agentId, c);
        void load(agentId, c);
    }
    if (!subscribed) {
        subscribed = true;
        onMuxEvent(WpsEvent.AgentInputHistoryChanged, (data) => {
            if (data.what === "history") onChanged(data.agent_id);
            else if (data.what === "backfill") onBackfilled(data.agent_id);
            else if (data.what === "restored") onRestored(data.agent_id);
        });
    }
    return c;
}

/** The agent's entries, oldest first: the same array every call, filled as srv answers. */
export function agentHistory(agentId: string): string[] {
    return cacheFor(agentId).entries;
}

/** Hear where entries arrive in the agent's history; returns the stop. */
export function watchAgentHistory(agentId: string, watcher: (where: Arrival, n: number, at: number) => void): () => void {
    const c = cacheFor(agentId);
    c.watchers.add(watcher);
    return () => c.watchers.delete(watcher);
}

/** Read the page before the oldest entry shown, unless all are shown or one is on its way. */
export function loadOlderAgentHistory(agentId: string): Promise<void> {
    const c = cacheFor(agentId);
    if (c.complete || c.loading) return c.loading ?? Promise.resolve();
    // Ids of entries filled from past conversations go below zero.
    const oldest = c.ids.find((id) => id !== 0);
    return load(agentId, c, oldest);
}

/**
 * The user sent `text` to the agent: it goes at the end now (a repeat of the
 * newest is not added again), and srv keeps it. A send never waits on this.
 */
export function rememberSent(agentId: string, text: string): void {
    if (!text.trim()) return;
    const c = cacheFor(agentId);
    let at = c.entries.length - 1;
    if (c.entries[at] !== text) {
        c.entries.push(text);
        c.ids.push(0);
        at = c.entries.length - 1;
        // Every composer of this agent in this window shares the array.
        tell(c, "newer", 1);
    }
    c.pending++;
    void RpcApi.AgentInputHistoryAppendCommand(TabRpcClient, { agent_id: agentId, text, kind: sendKind(text) })
        .then((res) => {
            if (res.entry && c.entries[at] === text && c.ids[at] === 0) c.ids[at] = res.entry.id;
        })
        .catch((e) => console.warn("[input-history] couldn't keep a send", agentId, e))
        .finally(() => {
            c.pending--;
        });
}

/** Forget one entry, in srv and in every composer of the agent here. */
export async function forgetInputHistoryEntry(agentId: string, id: number): Promise<void> {
    await RpcApi.AgentInputHistoryDeleteCommand(TabRpcClient, { id });
    const c = caches.get(agentId);
    const at = c ? c.ids.indexOf(id) : -1;
    if (!c || at < 0) return;
    c.entries.splice(at, 1);
    c.ids.splice(at, 1);
    tell(c, "removed", 1, at);
}

/**
 * Bring a forgotten batch back; the composers of its agent read it again when
 * srv says so (`restored`). How many entries came back.
 */
export async function restoreInputHistory(batchId: string): Promise<number> {
    return (await RpcApi.AgentInputHistoryRestoreCommand(TabRpcClient, { batch_id: batchId })).restored;
}

/** Forget everything typed to the agent. */
export async function clearInputHistory(agentId: string): Promise<void> {
    await RpcApi.AgentInputHistoryClearCommand(TabRpcClient, { agent_id: agentId });
    const c = caches.get(agentId);
    if (!c) return;
    const n = c.entries.length;
    c.entries.length = 0;
    c.ids.length = 0;
    c.complete = true;
    tell(c, "removed", n, 0);
}

/** Where the composer's history cursor goes when entries change around it. */
export function movedCursor(pos: number, length: number, where: Arrival, n: number, at: number): number {
    if (where === "older") return pos + n;
    if (where === "newer") return pos === length - n ? pos + n : pos;
    return pos >= at + n ? pos - n : Math.min(pos, at);
}

/** The agent's draft as srv keeps it, and when it was stored. */
export async function agentDraft(agentId: string): Promise<{ text: string; savedAt: number } | undefined> {
    try {
        const { text, saved_at } = await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId });
        return text ? { text, savedAt: saved_at ?? 0 } : undefined;
    } catch {
        return undefined;
    }
}

/** Keep files with the agent's draft; false unless srv says the draft holds each one. */
export async function keepDraftFiles(agentId: string, files: AttachmentRef[]): Promise<boolean> {
    return addDraftFiles(agentId, files).catch(() => false);
}

/** As `keepDraftFiles`, for a caller that has to know why the call failed. */
export async function addDraftFiles(agentId: string, files: AttachmentRef[]): Promise<boolean> {
    const held = (await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId, add_files: files })).files;
    return files.every((file) => held?.some((h) => h.id === file.id));
}

/** The files kept with the agent's draft, which holds them no more. */
export async function takeDraftFiles(agentId: string): Promise<AttachmentRef[]> {
    try {
        return (await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId, take_files: true })).files ?? [];
    } catch {
        return [];
    }
}

const draftTimers = new Map<string, ReturnType<typeof setTimeout>>();
const draftPending = new Map<string, string>();
/** The latest draft write sent to srv, per agent: true once srv has it. */
const draftWrites = new Map<string, Promise<boolean>>();
/** The agents whose draft is too long for srv to keep. */
const tooLongDrafts = new Set<string>();

function flushDraft(agentId: string): Promise<boolean> | undefined {
    clearTimeout(draftTimers.get(agentId));
    draftTimers.delete(agentId);
    const text = draftPending.get(agentId);
    draftPending.delete(agentId);
    if (text !== undefined) {
        const write = RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId, text });
        draftWrites.set(agentId, write.then(() => true, () => false));
    }
    return draftWrites.get(agentId);
}

/**
 * Make the draft write still waiting now, and resolve when srv has answered it. For what has srv write the draft next
 * (Shut down): a write of ours landing later would replace what srv put there. False when srv does not have the draft
 * as last typed (the write failed, or the draft is too long to keep).
 */
export async function flushAgentDraft(agentId: string): Promise<boolean> {
    // `/shutdown` runs from inside the send that then empties the box: let that write be queued first.
    await Promise.resolve();
    await draftTurns.get(agentId);
    const written = (await flushDraft(agentId)) ?? true;
    return written && !tooLongDrafts.has(agentId);
}

/** Whether srv keeps a draft this long: it keeps none over 64 KB (a pasted file). */
export function draftFits(text: string): boolean {
    // srv counts bytes. A character here takes at most three of them, so a short text is not encoded at every key.
    return text.length * 3 <= DRAFT_MAX_BYTES || new TextEncoder().encode(text).length <= DRAFT_MAX_BYTES;
}

/** Keep the agent's draft in srv, a moment after the last change; an empty one removes it. */
export function saveAgentDraft(agentId: string, text: string): void {
    const tooLong = !draftFits(text);
    // Said once, not every half second.
    if (tooLong) tooLongDrafts.add(agentId);
    else tooLongDrafts.delete(agentId);
    draftPending.set(agentId, tooLong ? "" : text);
    clearTimeout(draftTimers.get(agentId));
    draftTimers.set(agentId, setTimeout(() => flushDraft(agentId), DRAFT_WRITE_DELAY_MS));
}

/** The last read-then-write of each agent's stored draft, settled or not. */
const draftTurns = new Map<string, Promise<unknown>>();

/**
 * Run a read-then-write of the agent's stored draft after any other this window has going: two at once would each write
 * without what the other added.
 */
export function inDraftTurn<T>(agentId: string, work: () => Promise<T>): Promise<T> {
    const turn = (draftTurns.get(agentId) ?? Promise.resolve()).then(work);
    draftTurns.set(
        agentId,
        turn.catch(() => {})
    );
    return turn;
}

/**
 * Put `words` in front of the agent's stored draft, which keeps what srv or another pane has put in it. False when srv
 * does not have them there.
 */
export function putDraftFirst(agentId: string, words: string): Promise<boolean> {
    const first = words.trimEnd();
    return inDraftTurn(agentId, async () => {
        // A keystroke's write still waiting goes first.
        await flushDraft(agentId);
        const held = (await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId })).text ?? "";
        if (!first || holdsWords(held, first)) return true;
        const text = held.trim() ? joinDraft(first, held) : first;
        if (!draftFits(text)) return false;
        await RpcApi.AgentInputDraftCommand(TabRpcClient, { agent_id: agentId, text });
        return true;
    }).catch(() => false);
}

if (typeof window !== "undefined") {
    window.addEventListener("pagehide", () => {
        for (const id of [...draftPending.keys()]) flushDraft(id);
    });
}

/** Test hook: forget every cache, as a new page does. */
export function resetAgentInputHistoryForTests(): void {
    caches.clear();
    subscribed = false;
    for (const t of draftTimers.values()) clearTimeout(t);
    draftTimers.clear();
    draftPending.clear();
    draftWrites.clear();
    draftTurns.clear();
    tooLongDrafts.clear();
}
