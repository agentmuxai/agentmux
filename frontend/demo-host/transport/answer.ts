// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { JobReportersResult } from "@/types/rpc/JobReportersResult";
import type { JobTemplatesResult } from "@/types/rpc/JobTemplatesResult";
import type { RunsListResult } from "@/types/rpc/RunsListResult";
import { DEMO_ALLOWED_VIEWS,DEMO_PICKER_VIEWS, DEMO_UNAVAILABLE_VIEW } from "../demo-views";
import { answerAgents } from "./agents";
import { emptyRead } from "./classify";
import { addPaneTab, answerPaneTabs, layouts } from "./pane-tabs";
import type { AnswerKind } from "./log";
import {
    AGENT_BLOCK_IDS,
    AGENTS,
    ASKER,
    DEMO,
    type DemoStoryState,
    seedAgentLines,
    seedEditorFile,
    seedKanban,
    seedNeutralAgentLines,
    seedObjects,
    seedRuntime,
    seedStageCounts,
    seedTaskDetail,
    seededCreatedBlock,
    spikeWidgets,
    STORY_DONE,
    storyRunning,
} from "./seed";
import { attachShell, runsShell, terminalEvent, type ShellState, typeInto } from "./shell";
import { addToTab, answerTabs, tabFor } from "./tabs";
import { createDealer, type Dealer } from "./mock-work";
import * as turns from "./turns";

export type ServiceCall = { service: string; method: string; args: unknown[] };

export type ServiceAnswer = {
    body: { data?: unknown; error?: string; updates?: unknown[] };
    answer: AnswerKind;
    target?: string;
};

type Obj = Record<string, unknown>;

/** The in-memory copy. Seeded objects are the ones an empty answer cannot boot. */
export function createStore(mode: "empty" | "seed"): {
    get: (oref: string) => Obj | undefined;
    put: (obj: Obj) => void;
    seeded: (oref: string) => boolean;
    nextBlockId: () => string;
    made: { agents: number; blocks: number };
    settings: Obj;
    saved: Record<string, string>;
    shells: Record<string, ShellState>;
    story: DemoStoryState;
    list: () => Obj[];
    /** Each agent's transcript and turn, by slug, and the way their events reach the page. */
    logs: Record<string, string[]>;
    turns: Record<string, turns.TurnState>;
    dealer: Dealer;
    io: turns.TurnIo;
    /** Counts the controller statuses sent, as srv numbers them. */
    statusVersion: number;
} {
    const seed = mode === "seed" ? seedObjects() : new Map<string, Obj>();
    const copy = new Map<string, Obj>(seed);
    const seeded = new Set(seed.keys());
    const made = { agents: 0, blocks: 0 };
    return {
        get: (oref) => copy.get(oref),
        put(obj) {
            const oref = `${String(obj.otype)}:${String(obj.oid)}`;
            copy.set(oref, obj);
        },
        seeded: (oref) => seeded.has(oref),
        nextBlockId: () => `block-made-${++made.blocks}`,
        /** Blocks made so far, and second views of an agent among them, so each shows the next teammate. */
        made,
        // No first-run factory card over the board, no countdown that answers for the visitor, no language server,
        // and no looping alert for the open question: the activity beeps stay, a web page has no business ringing.
        settings: {
            "factory:offer": "chosen",
            "agent:askquestiontimeoutms": 2_000_000_000,
            "editor:lsp.enabled": false,
            "notify:sound:agent.waiting.for.input": false,
        } as Obj,
        /** Files saved in the editor, by path, and each terminal pane's pretend shell: both live in the page. */
        saved: {} as Record<string, string>,
        shells: {} as Record<string, ShellState>,
        story: {
            paymentProvider: null,
            movedCard: false,
            phase: 0,
            moves: {},
            started: {},
            // The question is open when the page loads, so its agent is mid-turn.
            busy: [ASKER],
            filed: [],
        },
        list: () => [...copy.values()],
        logs: {},
        turns: {},
        dealer: createDealer(Date.now()),
        // The socket sets `emit`; until it does there is nobody to tell.
        io: { emit: () => {}, after: (ms, run) => void setTimeout(run, ms) },
        statusVersion: 1,
    };
}

export type DemoStore = ReturnType<typeof createStore>;

/** One service call's answer. `store` is updated when a write carries an object. */
export function answerService(call: ServiceCall, store: DemoStore, mode: "empty" | "seed"): ServiceAnswer {
    const { service, method, args } = call;
    const tabs = mode === "seed" ? answerTabs(call, store) : null;
    if (tabs) return tabs;
    if (service === "object" && method === "GetObject") return answerGet(String(args[0] ?? ""), store);
    if (service === "object" && method === "CreateBlock") return answerCreateBlock(args[0], store, mode, args[2]);
    if (service === "object" && method === "UpdateObject") return answerUpdate(args[0], store);
    if (service === "object" && method === "UpdateObjectMeta") return answerUpdateMeta(args[0], args[1], store);
    if (service === "client" && method === "GetClientData") return answerRow(store, `client:${DEMO.client}`);
    if (service === "window" && method === "GetWindow") return answerRow(store, `window:${String(args[0] ?? DEMO.window)}`);
    if (service === "window" && method === "CreateWindow") return answerRow(store, `window:${DEMO.window}`);
    if (service === "workspace" && method === "GetWorkspace") return answerRow(store, `workspace:${String(args[0] ?? DEMO.workspace)}`);
    if (service === "block" && method === "GetControllerStatus") return answerController(String(args[0] ?? ""), mode, store);
    if (method === "GetObjects" || method === "GetAllConnStatus") return { body: { data: [] }, answer: "empty" };
    if (commandLooksLikeRead(method)) return { body: { data: emptyRead(method) }, answer: "empty" };
    return { body: { data: null }, answer: "empty" };
}

function commandLooksLikeRead(method: string): boolean {
    return /^(get|list|read|fetch|load|check|probe|search|count)/i.test(method);
}

function answerGet(oref: string, store: DemoStore): ServiceAnswer {
    const obj = store.get(oref);
    if (!obj) return { body: { error: `not found: ${oref}` }, answer: "empty", target: oref };
    return { body: { data: obj }, answer: store.seeded(oref) ? "seed" : "copy", target: oref };
}

function answerRow(store: DemoStore, oref: string): ServiceAnswer {
    const obj = store.get(oref);
    if (!obj) return { body: { data: null }, answer: "empty", target: oref };
    return { body: { data: obj }, answer: "seed", target: oref };
}

function answerCreateBlock(def: unknown, store: DemoStore, mode: "empty" | "seed", inTab?: unknown): ServiceAnswer {
    if (mode === "empty") return { body: { data: null }, answer: "empty" };
    const requestedMeta = (def as { meta?: Obj } | null)?.meta ?? {};
    const requestedView = typeof requestedMeta.view === "string" ? requestedMeta.view : "";
    const seeded = seededCreatedBlock(def, shownBlocks(store), store.made.agents);
    if (seeded && !seeded.oid) store.made.agents++;
    const leftOut = Boolean(requestedView) && !DEMO_ALLOWED_VIEWS.has(requestedView) && !DEMO_PICKER_VIEWS.has(requestedView);
    const meta: Obj = leftOut
        ? { view: DEMO_UNAVAILABLE_VIEW, "demo-unavailable:view": requestedView }
        : seeded?.meta ?? requestedMeta;
    const oid = seeded?.oid ?? (leftOut ? `block-left-out-${store.nextBlockId()}` : store.nextBlockId());
    const tabId = tabFor(store, inTab);
    const obj: Obj = { otype: "block", oid, version: 1, meta, parentoref: `tab:${tabId}` };
    // A teammate brought back to a pane keeps its place in the first tab's list; a new pane joins its tab's.
    const known = store.get(`block:${oid}`) !== undefined;
    store.put(obj);
    const tab = known ? null : addToTab(store, tabId, oid);
    return {
        body: { data: oid, updates: [{ updatetype: "update", otype: "block", oid, obj }, ...(tab ? [tab] : [])] },
        answer: seeded ? "seed" : "shape",
        target: `block:${oid}`,
    };
}

function answerController(blockId: string, mode: "empty" | "seed", store: DemoStore): ServiceAnswer {
    if (mode === "empty") return { body: { data: null }, answer: "empty" };
    // A second view of an agent is in the same turn as its first.
    const agent = turns.agentFor(store, blockId);
    if (!agent) return { body: { data: null }, answer: "empty" };
    const turnActive = Boolean(store.story.busy?.includes(agent.slug));
    return {
        body: { data: { is_agent_pane: true, turn_active: turnActive, shellprocstatus: "running" } },
        answer: "seed",
        target: `block:${blockId}`,
    };
}

function answerUpdate(value: unknown, store: DemoStore): ServiceAnswer {
    if (value && typeof value === "object" && "otype" in value && "oid" in value) {
        const obj = value as Obj;
        store.put(obj);
        return { body: { data: null }, answer: "copy", target: `${String(obj.otype)}:${String(obj.oid)}` };
    }
    return { body: { data: null }, answer: "empty" };
}

function answerUpdateMeta(oref: unknown, meta: unknown, store: DemoStore): ServiceAnswer {
    const key = typeof oref === "string" ? oref : "";
    const existing = key ? store.get(key) : undefined;
    if (!existing || !meta || typeof meta !== "object") return { body: { data: null }, answer: "empty" };
    const nextMeta: Obj = { ...((existing.meta as Obj | undefined) ?? {}) };
    for (const [name, value] of Object.entries(meta as Obj)) {
        // A pane marks itself as waiting on the person, which turns its tab's moving bar into a still line. The
        // demo's tab stays in progress while it asks.
        if (name === "term:awaiting_user") continue;
        if (value === null) delete nextMeta[name];
        else nextMeta[name] = value;
    }
    // A higher version, or the app keeps the copy it has and the pane does not redraw.
    const obj: Obj = { ...existing, meta: nextMeta, version: Number(existing.version ?? 1) + 1 };
    store.put(obj);
    return {
        body: { data: null, updates: [{ updatetype: "update", otype: obj.otype, oid: obj.oid, obj }] },
        answer: "copy",
        target: key,
    };
}

/** The blocks some pane holds now, in any window tab. */
function shownBlocks(store: DemoStore): Set<string> {
    const shown = new Set<string>();
    const visit = (node?: Obj) => {
        if (!node) return;
        const data = node.data as { blockId?: unknown; blockStack?: unknown[] } | undefined;
        for (const block of [data?.blockId, ...(data?.blockStack ?? [])]) if (typeof block === "string") shown.add(block);
        treeChildren(node).forEach(visit);
    };
    for (const layout of layouts(store)) visit(layout.rootnode as Obj | undefined);
    return shown;
}

/** How long the pretend agent takes to start replying. Nothing else waits: srv pushes its updates at once. */
export const REPLY_DELAY_MS = 600;

/** An event the demo sends a while after the request that caused it. */
export type LaterEvents = { after: number; make: () => Obj[] };

function fullConfig(store?: DemoStore): Obj {
    return { settings: { ...(store ?? createStore("seed")).settings }, widgets: spikeWidgets(), connections: {} };
}

/** One RPC's `data`. A challenge needs a nonce; the full config needs the widgets and the demo's two settings. */
export function answerRpc(
    command: string,
    mode: "empty" | "seed",
    data?: unknown,
    store?: DemoStore
): { data: unknown; answer: AnswerKind; notice?: string; events?: Obj[]; delay?: number; later?: LaterEvents[] } {
    if (command === "operator.challenge") return { data: { nonce: "demo-nonce" }, answer: "shape" };
    if (command === "getfullconfig" && mode === "seed") {
        return { data: fullConfig(store), answer: "shape" };
    }
    // Pinning, unpinning and hiding a widget are settings: keep them in the page and tell the app, as srv does.
    if (command === "setconfig" && mode === "seed" && store && data && typeof data === "object") {
        for (const [name, value] of Object.entries(data as Obj)) {
            if (value === null) delete store.settings[name];
            else store.settings[name] = value;
        }
        return { data: null, answer: "copy", events: [{ event: "config", data: { fullconfig: fullConfig(store) } }] };
    }
    if (mode !== "seed") {
        if (commandLooksLikeRead(command) || command.includes(".") || command.includes(":")) {
            return { data: emptyRead(command), answer: "empty" };
        }
        return { data: null, answer: "empty" };
    }
    if (command === "setmeta" && store && data && typeof data === "object") {
        const { oref, meta } = data as { oref?: unknown; meta?: unknown };
        const updated = answerUpdateMeta(oref, meta, store);
        // Sent back as srv does: a pane's own switches (Memory's pages) redraw from it.
        if (updated.answer === "copy") {
            const events = (updated.body as { updates: Obj[] }).updates.map((data) => ({ event: "waveobj:update", data }));
            return { data: null, answer: "copy", events };
        }
    }
    if (command === "writeeditorfile" && store && data && typeof data === "object") {
        const { path, content } = data as { path?: unknown; content?: unknown };
        if (typeof path === "string") store.saved[path] = String(content ?? "");
        return { data: null, answer: "copy" };
    }
    if (command === "controllerresync" && store && data && typeof data === "object") {
        const id = String((data as { blockid?: unknown }).blockid ?? "");
        const meta = store.get(`block:${id}`)?.meta as Obj | undefined;
        if (!runsShell(meta)) return { data: null, answer: "empty" };
        return { data: null, answer: "seed", events: [attachShell(store.shells, id)] };
    }
    // A block inside a pane, with no place of its own in the layout: an agent pane's shell drawer.
    if (command === "createsubblock" && store && data && typeof data === "object") {
        const { parentblockid, blockdef } = data as { parentblockid?: unknown; blockdef?: { meta?: Obj } };
        const oid = store.nextBlockId();
        store.put({ otype: "block", oid, version: 1, meta: blockdef?.meta ?? {}, parentoref: `block:${String(parentblockid)}` });
        return { data: `block:${oid}`, answer: "shape" };
    }
    if (command === "deletesubblock" && store && data && typeof data === "object") {
        delete store.shells[String((data as { blockid?: unknown }).blockid ?? "")];
        return { data: null, answer: "copy" };
    }
    if (command === "agentinput" && data && typeof data === "object") {
        const took = store ? turns.input(store, data as turns.Input) : { handled: false };
        if (!took.handled) return { data: null, answer: "empty", notice: "This is a demo — nothing you type leaves the page." };
        return { data: null, answer: "copy", ...(took.notice ? { notice: took.notice } : {}) };
    }
    const turn = store && data && typeof data === "object" ? answerTurn(command, data as Obj, store) : null;
    if (turn) return turn;
    if (command === "agentanswer" && store && data && typeof data === "object") {
        const answers = (data as { answers?: Record<string, unknown> }).answers ?? {};
        const selected = Object.values(answers)[0];
        const provider = Array.isArray(selected) ? selected[0] : selected;
        if (typeof provider === "string" && provider.trim()) {
            return { data: null, answer: "copy", ...answerQuestion(store, provider.trim()) };
        }
        return { data: null, answer: "empty" };
    }
    // The "+" on a pane header: a new block, added to that pane as a tab.
    if (command === "pane.open" && store && data && typeof data === "object") {
        const req = data as { view?: string; meta?: Obj; tab_id?: string; stack_onto_block_id?: string };
        if (req.stack_onto_block_id) return openPaneTab(req, req.stack_onto_block_id, store);
    }
    if (command.startsWith("pane.") && store && data && typeof data === "object") {
        const result = answerPaneTabs(command, data as Obj, store);
        if (result) return { data: result, answer: "copy" };
    }
    if (command === "layout.applyIntent" && store && data && typeof data === "object") {
        const result = answerLayoutIntent(data as Obj, store);
        return { data: result, answer: "copy" };
    }
    if (command === "kanban.act" && store && data && typeof data === "object") {
        return answerKanbanAct(data as KanbanAct, store);
    }
    const agent = store && data && typeof data === "object" ? answerAgents(command, data as Obj, store) : null;
    if (agent) return agent;
    const seeded = seededRpc(command, data as Obj | undefined, store);
    if (seeded) return seeded;
    if (commandLooksLikeRead(command) || command.includes(".") || command.includes(":")) {
        return { data: emptyRead(command), answer: "empty" };
    }
    return { data: null, answer: "empty" };
}

/** Stop, taking a waiting message back, and closing the question without an answer. */
function answerTurn(command: string, data: Obj, store: DemoStore): { data: unknown; answer: AnswerKind } | null {
    const block = String(data.blockid ?? "");
    if (command === "controllerinput" && data.signame === "SIGINT") {
        turns.interrupt(store, block);
        return { data: null, answer: "copy" };
    }
    if (command === "agentstop") {
        turns.halt(store, block);
        return { data: null, answer: "copy" };
    }
    if (command === "agentwithdraw") {
        return { data: { withdrawn: turns.withdraw(store, block, String(data.message_id ?? "")) }, answer: "copy" };
    }
    if (command === "agentcancel") {
        if (turns.dismiss(store)) turns.drain(store, turns.agentFor(store, DEMO.askerBlock)!);
        return { data: null, answer: "copy" };
    }
    // The pane's own shutdown is answered by agents.ts; its turn ends first.
    if (command === "agentshutdown") turns.halt(store, block);
    return null;
}

type KanbanAct = { action?: string; id?: string; agent?: string; text?: string; rank?: number };

/** The Kanban's buttons and drags: the story's two moves, then any card onto a known agent. */
function answerKanbanAct(
    req: KanbanAct,
    store: DemoStore
): { data: unknown; answer: AnswerKind; notice?: string; events?: Obj[]; later?: LaterEvents[] } {
            const known = AGENTS.some((a) => a.name === req.agent);
    if (req.action === "move" && req.id === "demo-task-2" && req.agent === "web-frontend") {
        store.story.movedCard = true;
        return { data: { ok: true, id: "demo-task-2" }, answer: "copy", events: [boardChanged()] };
    }
    // A card dropped on an agent's name is started on it; one dropped in a waiting column or group stays there.
    if (req.action === "start" && req.id && known) {
        (store.story.started ??= {})[req.id] = req.agent!;
        return { data: { ok: true, id: req.id }, answer: "copy", events: [boardChanged()] };
    }
    if (req.action === "move" && req.id && typeof req.agent === "string" && (known || req.agent === "")) {
        (store.story.moves ??= {})[req.id] = { agent: req.agent, rank: req.rank };
        return { data: { ok: true, id: req.id }, answer: "copy", events: [boardChanged()] };
    }
    if (req.action === "answer" && req.id === "demo-task-5" && typeof req.text === "string") {
        const lower = req.text.toLowerCase();
        const provider = lower.includes("stripe")
            ? "Stripe"
            : lower.includes("paypal")
              ? "PayPal"
              : lower.includes("manual") || lower.includes("double")
                ? "Manual test double"
                : null;
        if (!provider) return { data: { ok: false }, answer: "empty", notice: "Changes are off in the demo." };
        return { data: { ok: true, id: "demo-task-5" }, answer: "copy", ...answerQuestion(store, provider) };
    }
    return { data: { ok: false }, answer: "empty", notice: "Changes are off in the demo." };
}

function openPaneTab(
    req: { view?: string; meta?: Obj; tab_id?: string },
    anchor: string,
    store: DemoStore
): { data: unknown; answer: AnswerKind } {
    const tabId = tabFor(store, String(store.get(`block:${anchor}`)?.parentoref ?? "").replace(/^tab:/, ""));
    const view = req.meta?.view ?? req.view;
    const made = answerCreateBlock({ meta: { ...req.meta, view } }, store, "seed", tabId);
    const blockId = (made.body as { data: string }).data;
    addPaneTab(store, anchor, blockId);
    return { data: { block_id: blockId, tab_id: tabId, view, created: true }, answer: made.answer };
}

/** The board re-reads on this, the same event srv publishes when a task changes. */
function boardChanged(): Obj {
    return { event: "workqueue:changed", data: null };
}

/**
 * The lines the story has added since phase `from`: written to the asking agent's transcript, and sent to its open
 * pane, which reads its history only once.
 */
function appended(store: DemoStore, from: number): Obj[] {
    const story = store.story;
    const agent = turns.agentFor(store, DEMO.askerBlock)!;
    const now = Date.now();
    const read = (at: DemoStoryState) => seedNeutralAgentLines(now, DEMO.askerBlock, at);
    const before = read({ ...story, phase: from, ...(from === 0 ? { paymentProvider: null } : {}) }).length;
    return turns.append(store, agent, read(story).slice(before));
}

/** When each later step of the story happens after the answer, in milliseconds. */
const STORY_STEPS = [2500, 5500, 8000];

/** After a reload, the work that followed the answer has no timers left to play it: the rest is written at once. */
export function finishStory(store: DemoStore): void {
    if (!storyRunning(store.story)) return;
    const from = store.story.phase ?? 1;
    store.story.phase = STORY_DONE;
    appended(store, from);
    store.story.busy = (store.story.busy ?? []).filter((slug) => slug !== ASKER);
}

/** Record the answer and, the first time, move the card on and have the agent carry on where the visitor can see it. */
function answerQuestion(store: DemoStore, provider: string): { events?: Obj[]; delay?: number; later?: LaterEvents[] } {
    const first = store.story.paymentProvider === null;
    if (!first) {
        store.story.paymentProvider = provider;
        return {};
    }
    const asker = turns.agentFor(store, DEMO.askerBlock)!;
    // Its transcript is read before the answer lands, and a turn it is in ends before the story writes.
    turns.transcript(store, asker);
    turns.cut(store, asker);
    Object.assign(store.story, { paymentProvider: provider, dismissed: false, halted: false, phase: 1 });
    const later = STORY_STEPS.map((after, i) => ({
        after,
        make: () => {
            if (store.story.halted) return [];
            const from = store.story.phase ?? 1;
            store.story.phase = i + 2;
            const events = appended(store, from);
            if (store.story.phase >= STORY_DONE) {
                events.push(boardChanged());
                // Once these events are out the turn is over, and whatever waited behind the story runs.
                store.io.after(0, () => {
                    turns.setWorking(store, asker, false);
                    turns.drain(store, asker);
                });
            }
            return events;
        },
    }));
    turns.setWorking(store, asker, true);
    const events = [...appended(store, 0), boardChanged()];
    return { events, delay: REPLY_DELAY_MS, later };
}

function treeChildren(node: Obj): Obj[] {
    return Array.isArray(node.children) ? (node.children as Obj[]) : [];
}

function removeFromTree(node: Obj, nodeId: string): boolean {
    const children = treeChildren(node);
    const at = children.findIndex((child) => child.id === nodeId);
    if (at >= 0) {
        children.splice(at, 1);
        node.children = children;
        return true;
    }
    for (const child of children) {
        if (removeFromTree(child, nodeId)) return true;
    }
    return false;
}

function findInTree(node: Obj, nodeId: string): { parent?: Obj; node?: Obj; index?: number } {
    if (node.id === nodeId) return { node };
    const children = treeChildren(node);
    for (let i = 0; i < children.length; i++) {
        if (children[i].id === nodeId) return { parent: node, node: children[i], index: i };
        const found = findInTree(children[i], nodeId);
        if (found.node) return found;
    }
    return {};
}

function replaceInTree(node: Obj, nodeId: string, next: Obj): boolean {
    if (node.id === nodeId) return false;
    const children = treeChildren(node);
    const at = children.findIndex((child) => child.id === nodeId);
    if (at >= 0) {
        children.splice(at, 1, next);
        node.children = children;
        return true;
    }
    for (const child of children) {
        if (replaceInTree(child, nodeId, next)) return true;
    }
    return false;
}

function insertIntoTree(root: Obj, parentId: string | undefined, index: number | undefined, node: Obj, actionId: unknown): { root: Obj; ok: boolean } {
    if (!parentId) {
        if (!Array.isArray(root.children)) {
            return { root: { id: `demo-branch-${String(actionId)}`, flexDirection: "row", size: 10, children: [root, node] }, ok: true };
        }
        (root.children as Obj[]).push(node);
        return { root, ok: true };
    }
    const target = findInTree(root, parentId).node;
    if (!target) return { root, ok: false };
    if (!Array.isArray(target.children)) {
        const branch: Obj = {
            id: `demo-branch-${String(actionId)}`,
            flexDirection: "row",
            size: 10,
            children: typeof index === "number" && index <= 0 ? [node, target] : [target, node],
        };
        if (root.id === parentId) return { root: branch, ok: true };
        replaceInTree(root, parentId, branch);
        return { root, ok: true };
    }
    const children = target.children as Obj[];
    const at = typeof index === "number" && index >= 0 && index <= children.length ? index : children.length;
    children.splice(at, 0, node);
    return { root, ok: true };
}

function layoutNewRoot(root: Obj, node: Obj, actionId: unknown): Obj {
    if (!Array.isArray(root.children)) {
        return { id: `demo-branch-${String(actionId)}`, flexDirection: "row", size: 10, children: [root, node] };
    }
    if (treeChildren(root).length === 0) return { ...root, children: [node] };
    return insertIntoTree(root, undefined, undefined, node, actionId).root;
}

function applyLayoutInsert(root: Obj, intent: Obj, type: string, actionId: unknown): { root: Obj; error?: string } {
    const node = intent.node as Obj | undefined;
    if (!node) return { root, error: "missing node" };
    if (type === "insertatindex" && Array.isArray(intent.indexArr)) {
        const path = intent.indexArr as number[];
        let parent: Obj | undefined = root;
        for (const idx of path.slice(0, -1)) parent = treeChildren(parent!)[idx];
        if (parent) {
            const at = Number(path[path.length - 1] ?? 0);
            return { root: insertIntoTree(root, String(parent.id), Number.isFinite(at) ? at : 0, node, actionId).root };
        }
        return { root: layoutNewRoot(root, node, actionId) };
    }
    if (type === "insert" && !root.children && root.id === node.id) return { root };
    if (type === "insert") return { root: layoutNewRoot(root, node, actionId) };
    const placed = insertIntoTree(root, String(root.id), undefined, node, actionId);
    return placed.ok ? { root: placed.root } : { root: layoutNewRoot(root, node, actionId) };
}

function moveLayoutToEdge(root: Obj, intent: Obj, actionId: unknown): Obj | null {
    const nodeId = String(intent.nodeId ?? "");
    const edge = String(intent.edge ?? "right");
    const found = findInTree(root, nodeId);
    if (!found.node) return null;
    if (root.id === nodeId) return root;
    removeFromTree(root, nodeId);
    const before = edge === "left" || edge === "top";
    return {
        id: `demo-branch-${String(actionId)}`,
        flexDirection: edge === "left" || edge === "right" ? "row" : "column",
        size: 10,
        children: before ? [found.node, root] : [root, found.node],
    };
}

/** The in-memory layout reducer for the demo's closed interactions (open, close, split, move). */
function answerLayoutIntent(data: Obj, store: DemoStore): { applied: boolean; version: number; error?: string } {
    const layout = store.get(`layout:${String(store.get(`tab:${tabFor(store, data.tab_id)}`)?.layoutstate)}`);
    if (!layout) return { applied: false, version: 0, error: "layout not found" };
    const intent = (data.intent ?? {}) as Obj;
    const type = String(intent.type ?? "");
    let root = (layout.rootnode as Obj | undefined) ?? { id: "demo-root", flexDirection: "row", size: 10, children: [] };
    const actionId = data.action_id ?? Date.now();
    if (type === "insert" || type === "insertatindex") {
        const inserted = applyLayoutInsert(root, intent, type, actionId);
        if (inserted.error) return { applied: false, version: layout.version as number, error: inserted.error };
        root = inserted.root;
    } else if (type === "movetoedge") {
        const moved = moveLayoutToEdge(root, intent, actionId);
        if (!moved) return { applied: false, version: layout.version as number, error: "missing node" };
        root = moved;
    } else if (type === "delete") {
        const nodeId = String(intent.nodeId ?? "");
        if (nodeId === root.id) root = { ...root, children: [] };
        else removeFromTree(root, nodeId);
    } else if (type === "replace") {
        const targetId = String(intent.targetNodeId ?? "");
        const next = intent.newNode as Obj | undefined;
        if (next) {
            if (root.id === targetId) root = next;
            else replaceInTree(root, targetId, next);
        }
    } else if (type === "splithorizontal" || type === "splitvertical") {
        const targetId = String(intent.targetNodeId ?? "");
        const added = intent.newNode as Obj | undefined;
        const { node: target, parent, index } = findInTree(root, targetId);
        const axis = type === "splithorizontal" ? "row" : "column";
        if (target && added && parent && index != null && parent.flexDirection === axis) {
            // Same axis as the parent: a nested branch would be flipped when the tree is rebalanced.
            treeChildren(parent).splice(intent.position === "before" ? index : index + 1, 0, added);
        } else if (target && added) {
            const branch: Obj = {
                id: `demo-branch-${String(data.action_id ?? Date.now())}`,
                flexDirection: axis,
                size: 10,
                children: intent.position === "before" ? [added, target] : [target, added],
            };
            if (root.id === targetId) root = branch;
            else replaceInTree(root, targetId, branch);
        }
    } else if (type === "move") {
        const nodeId = String(intent.nodeId ?? "");
        const found = findInTree(root, nodeId);
        if (found.node) {
            const node = found.node;
            removeFromTree(root, nodeId);
            const placed = insertIntoTree(
                root,
                intent.parentId ? String(intent.parentId) : undefined,
                typeof intent.index === "number" ? intent.index : undefined,
                node,
                actionId
            );
            root = placed.ok ? placed.root : insertIntoTree(root, undefined, undefined, node, actionId).root;
        }
    } else if (type === "swap") {
        const a = findInTree(root, String(intent.node1Id ?? ""));
        const b = findInTree(root, String(intent.node2Id ?? ""));
        if (a.node && b.node && a.parent && b.parent && a.index != null && b.index != null) {
            const aChildren = treeChildren(a.parent);
            const bChildren = treeChildren(b.parent);
            [aChildren[a.index], bChildren[b.index]] = [bChildren[b.index], aChildren[a.index]];
        }
    } else if (type === "view") {
        // focus/magnify only
    } else if (type === "clear") {
        root = { ...root, children: [] };
    }
    layout.rootnode = root;
    layout.version = (Number(layout.version) || 1) + 1;
    const focused = typeof data.focused_node_id === "string" && data.focused_node_id ? data.focused_node_id : layout.focusednodeid;
    layout.focusednodeid = focused;
    if (typeof data.magnified_node_id === "string") layout.magnifiednodeid = data.magnified_node_id;
    store.put(layout);
    return { applied: true, version: layout.version as number };
}

function seededRpc(command: string, data?: Obj, store?: DemoStore): { data: unknown; answer: AnswerKind } | null {
    // A Claude pane holds what is typed until it knows the model API can be reached.
    if (command === "connectivity.status") return { data: connectivityStatus(), answer: "shape" };
    // The Memory pages read these, and break without the lists; the demo keeps nothing yet.
    if (command === "globalmemory:import_sources") return { data: { list_id: "demo", scope: "", sources: [] }, answer: "shape" };
    if (command === "agent:memory:dreams_list") return { data: { dreams: [], second_model: false }, answer: "shape" };
    if (command === "agent:memory:pollination") return { data: { answer: {} }, answer: "shape" };
    // Drone reads these as objects, so the bare list an unknown read gets would break it: nothing has run in
    // the demo, and it has no cloud reporters or job templates.
    if (command === "runs.list") {
        const runs: RunsListResult = { next_runs: [], runs: [], paused_all: null, now_ms: Date.now(), dropped: [], has_more: false };
        return { data: runs, answer: "shape" };
    }
    if (command === "jobs.reporters.list") return { data: { reporters: [] } satisfies JobReportersResult, answer: "shape" };
    if (command === "jobs.templates.list") {
        return { data: { templates: [], publishers: [], catalogs: [] } satisfies JobTemplatesResult, answer: "shape" };
    }
    // The shell drawer's header lists what the agent left running: nothing, here.
    if (command === "agent.process-list") return { data: { block_id: String(data?.block_id ?? ""), confidence: "high", processes: [] }, answer: "shape" };
    if (command === "agent.tracked-blocks") return { data: { block_ids: AGENT_BLOCK_IDS, left_running: [] }, answer: "seed" };
    // An agent pane checks for its command-line tool as it opens; the demo's is always there.
    if (command === "resolvecli") return { data: { cli_path: "/acme-web/bin/agent", version: "1.0.0", source: "system" }, answer: "shape" };
    if (command === "agentruntime.list") return { data: seedRuntime(store?.story), answer: "seed" };
    if (command === "kanban.task") {
        const detail = seedTaskDetail(String(data?.id ?? ""), Date.now(), store?.story);
        return detail ? { data: detail, answer: "seed" } : null;
    }
    if (command === "swarm.other-instances") return { data: { hostname: "acme-web", channel: "demo", hosts: [], cloud: "off" }, answer: "shape" };
    if (command === "kanban.list") return { data: seedKanban(Date.now(), store?.story), answer: "seed" };
    if (command === "kanban.stage-counts") return { data: seedStageCounts(Date.now(), store?.story), answer: "seed" };
    if (command === "skill.catalog.list") return { data: [], answer: "empty" };
    if (command === "app_skills.here") return { data: { skill_id: "", found: false, version: null }, answer: "empty" };
    if (command === "geteditorroots") return { data: { home: "/acme-web", drives: [] }, answer: "shape" };
    if (command === "fs.places") return { data: { home: "/acme-web", sep: "/", places: [] }, answer: "shape" };
    if (command === "fileprobe") {
        const probe = fileProbe(data);
        return probe ? { data: probe, answer: "seed" } : null;
    }
    if (command === "readeditorfile") {
        const file = seedEditorFile(typeof data?.path === "string" ? data.path : undefined);
        if (typeof data?.path === "string" && data.path !== file.path) return null;
        return {
            data: {
                content: store?.saved[file.path] ?? file.content,
                encoding: "utf-8",
                bom: "none",
                line_ending: "lf",
                had_decode_errors: false,
                read_only: false,
            },
            answer: "seed",
        };
    }
    if (command === "blockfile:line_count" || command === "blockfile:read_range") {
        const blockId = typeof data?.block_id === "string" ? data.block_id : DEMO.agentBlock;
        const agent = store ? turns.agentFor(store, blockId) : undefined;
        const lines = agent
            ? turns.transcript(store!, agent)
            : blockId === DEMO.agentBlock
              ? seedAgentLines(Date.now())
              : seedNeutralAgentLines(Date.now(), blockId, store?.story);
        if (command === "blockfile:line_count") {
            return { data: { count: lines.length, stream: `b:${blockId}`, gen: "demo-gen-1" }, answer: "seed" };
        }
        const offset = typeof data?.offset === "number" ? data.offset : 0;
        const limit = typeof data?.limit === "number" ? data.limit : lines.length;
        return {
            data: {
                lines: lines.slice(offset, offset + limit),
                total: lines.length,
                stamps: lines.map(() => 0),
                stream: `b:${blockId}`,
                gen: "demo-gen-1",
            },
            answer: "seed",
        };
    }
    if (command === "agent:open_tail") return { data: null, answer: "empty" };
    if (command === "agent:session:read") return { data: { content: undefined, modts: 0 }, answer: "empty" };
    return null;
}

function connectivityStatus(): Obj {
    const online = (service: string, label: string) => ({ service, label, state: "online", since_ms: 0, last_error: null });
    return { revision: 1, services: [online("internet", "Internet"), online("model_api:anthropic", "Anthropic API")] };
}

function fileProbe(data?: Obj): Obj | null {
    const file = seedEditorFile(typeof data?.path === "string" ? data.path : undefined);
    if (typeof data?.path === "string" && data.path !== file.path) return null;
    return {
        size: file.content.length,
        mtime: 1_790_000_000_000,
        kind: "text",
        mime: "text/plain",
        text: { encoding: "utf-8", bom: "none" },
        read_only: false,
    };
}

/** Keys typed in a terminal pane: the events that show them and whatever the pretend shell answers. */
export function answerTerminalInput(store: DemoStore, blockId: unknown, data64: unknown): Obj[] {
    if (typeof blockId !== "string" || typeof data64 !== "string") return [];
    const shell = store.shells[blockId];
    if (!shell) return [];
    const bytes = Uint8Array.from(atob(data64), (c) => c.charCodeAt(0));
    const printed = typeInto(shell, new TextDecoder().decode(bytes), store.saved);
    return printed ? [terminalEvent(blockId, printed)] : [];
}
